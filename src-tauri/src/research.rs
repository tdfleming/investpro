//! Research (P6-01) and news (P6-02) services: read-only GETs through the shared client
//! (rate limiter, retries, error mapping), plus the allow-list of news links the UI may
//! ask Rust to open in the system browser (`open_news_link`, docs/IPC.md).

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::Value;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{
    AnalystConsensus, ApiNewsItem, EarningsTranscript, Fundamentals, InstrumentEvents,
    NewsInstrument, NewsType, StatementPeriod,
};
use crate::error::AppError;

/// Statement periods (columns) per page. "Show older periods" loads the next page.
pub const STATEMENT_PAGE_SIZE: u32 = 8;
/// Transcripts per page: each is a whole earnings call (the spec defaults to 1, max 5).
pub const TRANSCRIPT_PAGE_SIZE: u32 = 1;
/// News items per page.
pub const NEWS_PAGE_SIZE: u32 = 20;
/// Most instrument ids one `get_news` call may filter by.
pub const MAX_NEWS_INSTRUMENTS: usize = 50;
/// Longest URL we pass to the system browser.
const MAX_URL_LEN: usize = 2048;
/// How many recently returned news links `open_news_link` accepts.
pub const NEWS_LINK_CAPACITY: usize = 1000;

fn invalid(field: &str, message: &str) -> AppError {
    let mut details = BTreeMap::new();
    details.insert(field.to_string(), message.to_string());
    AppError::validation(details)
}

/// The instrument id must be a hyphenated UUID (research is opened from an instrument the
/// app already loaded). Symbols are refused so a ticker or OSI string never reaches a path.
pub fn validate_instrument_uuid(field: &str, id: &str) -> Result<(), AppError> {
    if id.len() == 36 && uuid::Uuid::try_parse(id).is_ok() {
        Ok(())
    } else {
        Err(invalid(field, "That isn't a valid instrument id."))
    }
}

/// Paging tokens from an earlier response: printable, non-space ASCII, 1–512 characters.
fn validate_page_token(token: &str) -> Result<(), AppError> {
    let ok = (1..=512).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic());
    if ok {
        Ok(())
    } else {
        Err(invalid(
            "pageToken",
            "That page token isn't valid. Reload the list.",
        ))
    }
}

// ---------------------------------------------------------------------------------------
// get_research
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResearchKind {
    Fundamentals,
    Income,
    Balance,
    Cashflow,
    Analysts,
    Transcripts,
    Events,
}

impl ResearchKind {
    pub fn parse(kind: &str) -> Result<Self, AppError> {
        Ok(match kind {
            "fundamentals" => Self::Fundamentals,
            "income" => Self::Income,
            "balance" => Self::Balance,
            "cashflow" => Self::Cashflow,
            "analysts" => Self::Analysts,
            "transcripts" => Self::Transcripts,
            "events" => Self::Events,
            _ => return Err(invalid("kind", "Unknown research view.")),
        })
    }

    /// Path suffix under `/v1/instruments/{id}/`.
    fn endpoint(self) -> &'static str {
        match self {
            Self::Fundamentals => "fundamentals",
            Self::Income => "income-statements",
            Self::Balance => "balance-sheets",
            Self::Cashflow => "cash-flow-statements",
            Self::Analysts => "analyst-reporting",
            Self::Transcripts => "earnings-transcripts",
            Self::Events => "events",
        }
    }

    fn page_size(self) -> Option<u32> {
        match self {
            Self::Income | Self::Balance | Self::Cashflow => Some(STATEMENT_PAGE_SIZE),
            Self::Transcripts => Some(TRANSCRIPT_PAGE_SIZE),
            _ => None,
        }
    }
}

/// One page of a paged list.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_page_token: Option<String>,
}

/// `get_research` result: `{ kind, data }`, typed per kind (docs/IPC.md).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Research {
    /// `null` when ClearStreet has none (404) or they don't apply (400, e.g. an index).
    Fundamentals(Option<Fundamentals>),
    Income(Page<StatementPeriod>),
    Balance(Page<StatementPeriod>),
    Cashflow(Page<StatementPeriod>),
    /// `null` when ClearStreet has no consensus (404).
    Analysts(Option<AnalystConsensus>),
    Transcripts(Page<EarningsTranscript>),
    Events(InstrumentEvents),
}

fn parse_list<T: serde::de::DeserializeOwned>(data: Option<Value>) -> Result<Vec<T>, AppError> {
    match data {
        Some(v) if !v.is_null() => Ok(serde_json::from_value(v)?),
        _ => Ok(vec![]),
    }
}

/// `GET /v1/instruments/{id}/{endpoint}` for one research view.
pub async fn fetch_research(
    api: &dyn ClearStreetApi,
    instrument_id: &str,
    kind: &str,
    page_token: Option<&str>,
) -> Result<Research, AppError> {
    validate_instrument_uuid("instrumentId", instrument_id)?;
    let kind = ResearchKind::parse(kind)?;
    let mut query: Vec<(&str, String)> = vec![];
    if let Some(token) = page_token {
        if kind.page_size().is_none() {
            return Err(invalid("pageToken", "This view has only one page."));
        }
        validate_page_token(token)?;
        // With page_token the spec ignores page_size, so it isn't sent.
        query.push(("page_token", token.to_string()));
    } else if let Some(size) = kind.page_size() {
        query.push(("page_size", size.to_string()));
    }

    let path = format!("/v1/instruments/{instrument_id}/{}", kind.endpoint());
    let env = match api.get_json(&path, &query).await {
        Ok(env) => env,
        Err(e)
            if (kind == ResearchKind::Fundamentals && matches!(e.http_status, Some(400 | 404)))
                || (kind == ResearchKind::Analysts && e.is_not_found()) =>
        {
            return Ok(match kind {
                ResearchKind::Fundamentals => Research::Fundamentals(None),
                _ => Research::Analysts(None),
            });
        }
        Err(e) => return Err(e),
    };
    let next = env
        .metadata
        .next_page_token
        .clone()
        .filter(|t| !t.is_empty());
    let data = env.data;
    let page = |items| Page {
        items,
        next_page_token: next.clone(),
    };
    Ok(match kind {
        ResearchKind::Fundamentals => Research::Fundamentals(match data {
            Some(v) if !v.is_null() => Some(serde_json::from_value(v)?),
            _ => None,
        }),
        ResearchKind::Analysts => Research::Analysts(match data {
            Some(v) if !v.is_null() => Some(serde_json::from_value(v)?),
            _ => None,
        }),
        ResearchKind::Income => Research::Income(page(parse_list(data)?)),
        ResearchKind::Balance => Research::Balance(page(parse_list(data)?)),
        ResearchKind::Cashflow => Research::Cashflow(page(parse_list(data)?)),
        ResearchKind::Transcripts => Research::Transcripts(Page {
            items: parse_list(data)?,
            next_page_token: next.clone(),
        }),
        ResearchKind::Events => match data {
            Some(v) if !v.is_null() => Research::Events(serde_json::from_value(v)?),
            _ => {
                return Err(AppError::api(
                    "ClearStreet didn't return events for this instrument.",
                ));
            }
        },
    })
}

// ---------------------------------------------------------------------------------------
// get_news + open_news_link
// ---------------------------------------------------------------------------------------

/// `get_news` params (camelCase from TS).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsParams {
    #[serde(default)]
    pub instrument_ids: Option<Vec<String>>,
    #[serde(default)]
    pub page_token: Option<String>,
}

/// A news item for the UI: the API's fields (snake_case) minus `image_url` (the CSP
/// blocks remote images), with `url` set only when it is a safe http(s) link (else `null`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NewsItem {
    pub instruments: Vec<NewsInstrument>,
    pub news_type: NewsType,
    pub published_at: chrono::DateTime<chrono::Utc>,
    pub publisher: String,
    pub site: Option<String>,
    pub text: Option<String>,
    pub title: String,
    pub url: Option<String>,
}

/// Returns the normalised URL when `raw` is a link we're willing to hand to the system
/// browser: `http`/`https` only, with a host, no user name or password, at most 2048
/// characters. Everything else (`file:`, `javascript:`, `data:`, custom schemes,
/// relative paths) is `None`.
pub fn safe_link(raw: &str) -> Option<String> {
    if raw.len() > MAX_URL_LEN {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    let scheme_ok = matches!(url.scheme(), "http" | "https");
    let host_ok = url.host_str().is_some_and(|h| !h.is_empty());
    let no_credentials = url.username().is_empty() && url.password().is_none();
    let normalised = url.to_string();
    (scheme_ok && host_ok && no_credentials && normalised.len() <= MAX_URL_LEN)
        .then_some(normalised)
}

/// The news links Rust returned recently. `open_news_link` opens only these, so the
/// webview can't use it to open arbitrary URLs. Bounded: the oldest are forgotten first.
#[derive(Default)]
pub struct NewsLinks {
    inner: Mutex<LinkSet>,
}

#[derive(Default)]
struct LinkSet {
    order: VecDeque<String>,
    set: HashSet<String>,
}

impl NewsLinks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn remember<'a>(&self, urls: impl IntoIterator<Item = &'a str>) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        for url in urls {
            if inner.set.contains(url) {
                continue;
            }
            inner.set.insert(url.to_string());
            inner.order.push_back(url.to_string());
            while inner.order.len() > NEWS_LINK_CAPACITY {
                if let Some(old) = inner.order.pop_front() {
                    inner.set.remove(&old);
                }
            }
        }
    }

    pub fn contains(&self, url: &str) -> bool {
        self.inner
            .lock()
            .map(|i| i.set.contains(url))
            .unwrap_or(false)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.inner.lock().map(|i| i.order.len()).unwrap_or(0)
    }
}

/// `GET /v1/news` (page size 20, optional `instrument_ids`). Safe links are remembered in
/// `links` for `open_news_link`.
pub async fn fetch_news(
    api: &dyn ClearStreetApi,
    links: &NewsLinks,
    params: &NewsParams,
) -> Result<Page<NewsItem>, AppError> {
    let mut query: Vec<(&str, String)> = vec![];
    if let Some(ids) = params.instrument_ids.as_ref().filter(|ids| !ids.is_empty()) {
        if ids.len() > MAX_NEWS_INSTRUMENTS {
            return Err(invalid("instrumentIds", "Choose at most 50 instruments."));
        }
        for id in ids {
            validate_instrument_uuid("instrumentIds", id)?;
        }
        query.push(("instrument_ids", ids.join(",")));
    }
    match params.page_token.as_deref() {
        Some(token) => {
            validate_page_token(token)?;
            query.push(("page_token", token.to_string()));
        }
        None => query.push(("page_size", NEWS_PAGE_SIZE.to_string())),
    }

    let env = api.get_json("/v1/news", &query).await?;
    let next_page_token = env
        .metadata
        .next_page_token
        .clone()
        .filter(|t| !t.is_empty());
    let raw: Vec<ApiNewsItem> = parse_list(env.data)?;
    let items: Vec<NewsItem> = raw
        .into_iter()
        .map(|n| NewsItem {
            url: safe_link(&n.url),
            instruments: n.instruments,
            news_type: n.news_type,
            published_at: n.published_at,
            publisher: n.publisher,
            site: n.site,
            text: n.text,
            title: n.title,
        })
        .collect();
    links.remember(items.iter().filter_map(|i| i.url.as_deref()));
    Ok(Page {
        items,
        next_page_token,
    })
}

/// Checks a link the UI wants opened: it must be one `get_news` returned recently, and
/// still pass [`safe_link`]. Returns the URL to open.
pub fn check_news_link(links: &NewsLinks, url: &str) -> Result<String, AppError> {
    match safe_link(url) {
        Some(normalised) if normalised == url && links.contains(url) => Ok(normalised),
        _ => {
            tracing::warn!("refused to open a link that get_news didn't return");
            Err(AppError::blocked(
                "That link can't be opened from here. Reload the news list and try again.",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::clearstreet::models::fixtures::data_of_all;
    use crate::error::ErrorKind;
    use crate::safety::TradingGuard;
    use crate::testing::fake_api::{AAPL_ID, RecordedCall, XLE_ID};

    /// Answers every GET with one canned reply and records each call. Research never
    /// sends (`send_json` panics), so it can't touch orders. Kept local (rather than
    /// extending the shared order-flow `FakeApi`) so research tests stay self-contained.
    struct FakeApi {
        reply: Result<(u16, Value, Option<String>), AppError>,
        calls: std::sync::Mutex<Vec<RecordedCall>>,
    }

    impl FakeApi {
        fn new() -> Self {
            Self::with_reply(Ok((200, Value::Null, None)))
        }
        fn with_reply(reply: Result<(u16, Value, Option<String>), AppError>) -> Self {
            Self {
                reply,
                calls: std::sync::Mutex::new(vec![]),
            }
        }
        fn with_get_reply(self, status: u16, data: Value, next: Option<&str>) -> Self {
            Self::with_reply(Ok((status, data, next.map(String::from))))
        }
        fn with_get_error(self, e: AppError) -> Self {
            Self::with_reply(Err(e))
        }
        fn calls(&self) -> Vec<RecordedCall> {
            self.calls.lock().expect("lock").clone()
        }
    }

    #[async_trait::async_trait]
    impl ClearStreetApi for FakeApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.calls.lock().expect("lock").push(RecordedCall {
                method: reqwest::Method::GET,
                path: path.to_string(),
                query: query
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
                body: None,
                guarded: false,
                timeout: None,
            });
            let (http_status, data, next_page_token) = self.reply.clone()?;
            Ok(Envelope {
                data: Some(data),
                error: None,
                metadata: ResponseMetadata {
                    request_id: "rid-research".into(),
                    next_page_token,
                    ..Default::default()
                },
                http_status,
            })
        }

        async fn send_json(
            &self,
            _: reqwest::Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: std::time::Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!("research never sends")
        }
    }

    fn fixture_data(file: &str) -> Value {
        let all: Vec<Value> = data_of_all(file);
        all[0].clone()
    }

    fn query(call: &RecordedCall) -> Vec<(&str, &str)> {
        call.query
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }

    #[tokio::test]
    async fn each_kind_calls_its_endpoint() {
        let cases = [
            ("fundamentals", "fundamentals", "research_fundamentals"),
            ("income", "income-statements", "research_income"),
            ("balance", "balance-sheets", "research_balance"),
            ("cashflow", "cash-flow-statements", "research_cashflow"),
            ("analysts", "analyst-reporting", "research_analysts"),
            (
                "transcripts",
                "earnings-transcripts",
                "research_transcripts",
            ),
            ("events", "events", "research_events"),
        ];
        for (kind, endpoint, file) in cases {
            let api = FakeApi::new().with_get_reply(200, fixture_data(file), Some("tok-2"));
            let r = fetch_research(&api, AAPL_ID, kind, None)
                .await
                .unwrap_or_else(|e| panic!("{kind}: {e}"));
            let calls = api.calls();
            assert_eq!(calls.len(), 1);
            assert_eq!(
                calls[0].path,
                format!("/v1/instruments/{AAPL_ID}/{endpoint}")
            );
            let v = serde_json::to_value(&r).expect("ser");
            assert_eq!(v["kind"], json!(kind));
            assert!(!v["data"].is_null(), "{kind}");
        }
    }

    #[tokio::test]
    async fn statements_page_by_eight_and_pass_the_token() {
        let api = FakeApi::new().with_get_reply(200, fixture_data("research_income"), Some("t2"));
        let r = fetch_research(&api, AAPL_ID, "income", None)
            .await
            .expect("ok");
        let Research::Income(page) = r else {
            panic!("wrong kind")
        };
        assert_eq!(page.next_page_token.as_deref(), Some("t2"));
        assert_eq!(page.items[0].values["revenue"], "94930000000");
        assert_eq!(query(&api.calls()[0]), vec![("page_size", "8")]);

        let _ = fetch_research(&api, AAPL_ID, "income", Some("t2"))
            .await
            .expect("ok");
        assert_eq!(query(&api.calls()[1]), vec![("page_token", "t2")]);

        let api = FakeApi::new().with_get_reply(200, fixture_data("research_transcripts"), None);
        let r = fetch_research(&api, AAPL_ID, "transcripts", None)
            .await
            .expect("ok");
        assert_eq!(query(&api.calls()[0]), vec![("page_size", "1")]);
        let v = serde_json::to_value(&r).expect("ser");
        assert!(v["data"].get("nextPageToken").is_none());
    }

    #[tokio::test]
    async fn rejects_bad_input_without_calling_the_api() {
        let api = FakeApi::new();
        for (id, kind, token) in [
            ("AAPL", "fundamentals", None),
            ("TSLA  250117C00190000", "income", None),
            ("../accounts/1/orders", "events", None),
            ("0f5a1a4e5b3e4d8f9b7a2b1d0e3f4a5b", "events", None),
            (AAPL_ID, "orders", None),
            (AAPL_ID, "income", Some("")),
            (AAPL_ID, "income", Some("a b")),
            (AAPL_ID, "fundamentals", Some("tok")),
        ] {
            let err = fetch_research(&api, id, kind, token)
                .await
                .expect_err("invalid");
            assert_eq!(err.kind, ErrorKind::Validation, "{id} {kind} {token:?}");
        }
        assert!(api.calls().is_empty());
    }

    #[tokio::test]
    async fn missing_fundamentals_and_analysts_are_null_not_errors() {
        for status in [400, 404] {
            let api = FakeApi::new().with_get_error(AppError::api("nope").with_http_status(status));
            let r = fetch_research(&api, AAPL_ID, "fundamentals", None)
                .await
                .expect("ok");
            assert_eq!(r, Research::Fundamentals(None));
        }
        let api = FakeApi::new().with_get_error(AppError::api("nope").with_http_status(404));
        let r = fetch_research(&api, AAPL_ID, "analysts", None)
            .await
            .expect("ok");
        assert_eq!(
            serde_json::to_value(&r).expect("ser"),
            json!({ "kind": "analysts", "data": null })
        );

        // Other kinds and other errors propagate.
        let api = FakeApi::new().with_get_error(AppError::api("nope").with_http_status(404));
        let err = fetch_research(&api, AAPL_ID, "events", None)
            .await
            .expect_err("404");
        assert_eq!(err.kind, ErrorKind::Api);
        let api = FakeApi::new().with_get_error(AppError::rate_limited());
        let err = fetch_research(&api, AAPL_ID, "fundamentals", None)
            .await
            .expect_err("429");
        assert_eq!(err.kind, ErrorKind::RateLimited);
    }

    #[tokio::test]
    async fn empty_statement_list_is_an_empty_page() {
        let api = FakeApi::new().with_get_reply(200, json!([]), None);
        let r = fetch_research(&api, AAPL_ID, "balance", None)
            .await
            .expect("ok");
        assert_eq!(
            serde_json::to_value(&r).expect("ser"),
            json!({ "kind": "balance", "data": { "items": [] } })
        );
    }

    #[test]
    fn safe_link_allows_only_http_and_https() {
        assert_eq!(
            safe_link("https://example.com/news/1").as_deref(),
            Some("https://example.com/news/1")
        );
        assert_eq!(
            safe_link("http://example.com").as_deref(),
            Some("http://example.com/")
        );
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<b>x</b>",
            "investpro://open",
            "chart://localhost/?symbol=NASDAQ:AAPL",
            "tauri://localhost",
            "/relative/path",
            "example.com/news",
            "https://user:pw@example.com/",
            "https://user@example.com/",
            "mailto:a@example.com",
            "ftp://example.com/x",
            "",
        ] {
            assert_eq!(safe_link(bad), None, "{bad}");
        }
        let long = format!("https://example.com/{}", "a".repeat(2100));
        assert_eq!(safe_link(&long), None);
    }

    #[tokio::test]
    async fn news_sends_filters_and_remembers_safe_links() {
        let mut data = fixture_data("news");
        let mut bad = data[0].clone();
        bad["url"] = json!("javascript:alert(1)");
        bad["title"] = json!("Bad link");
        data.as_array_mut().expect("array").push(bad);
        let api = FakeApi::new().with_get_reply(200, data, Some("n2"));
        let links = NewsLinks::new();
        let params = NewsParams {
            instrument_ids: Some(vec![AAPL_ID.into(), XLE_ID.into()]),
            page_token: None,
        };
        let page = fetch_news(&api, &links, &params).await.expect("ok");
        let call = &api.calls()[0];
        assert_eq!(call.path, "/v1/news");
        assert_eq!(
            query(call),
            vec![
                ("instrument_ids", format!("{AAPL_ID},{XLE_ID}").as_str()),
                ("page_size", "20")
            ]
        );
        assert_eq!(page.next_page_token.as_deref(), Some("n2"));
        assert_eq!(page.items.len(), 2);
        assert_eq!(
            page.items[0].url.as_deref(),
            Some("https://example.com/news/1")
        );
        assert_eq!(page.items[1].url, None);
        assert!(links.contains("https://example.com/news/1"));
        assert!(!links.contains("javascript:alert(1)"));

        let v = serde_json::to_value(&page).expect("ser");
        assert!(v["items"][0].get("image_url").is_none());
        assert_eq!(v["nextPageToken"], json!("n2"));

        // Next page: token only.
        let params = NewsParams {
            instrument_ids: None,
            page_token: Some("n2".into()),
        };
        fetch_news(&api, &links, &params).await.expect("ok");
        assert_eq!(query(&api.calls()[1]), vec![("page_token", "n2")]);
    }

    #[tokio::test]
    async fn news_rejects_bad_params() {
        let api = FakeApi::new();
        let links = NewsLinks::new();
        let too_many = NewsParams {
            instrument_ids: Some(vec![AAPL_ID.to_string(); 51]),
            page_token: None,
        };
        let symbol = NewsParams {
            instrument_ids: Some(vec!["AAPL".into()]),
            page_token: None,
        };
        let token = NewsParams {
            instrument_ids: None,
            page_token: Some("x\ny".into()),
        };
        for p in [too_many, symbol, token] {
            let err = fetch_news(&api, &links, &p).await.expect_err("invalid");
            assert_eq!(err.kind, ErrorKind::Validation);
        }
        assert!(api.calls().is_empty());
    }

    #[test]
    fn open_news_link_only_accepts_returned_links() {
        let links = NewsLinks::new();
        links.remember(["https://example.com/news/1"]);
        assert_eq!(
            check_news_link(&links, "https://example.com/news/1").expect("ok"),
            "https://example.com/news/1"
        );
        for bad in [
            "https://example.com/news/2",
            "https://example.com/news/1#x",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "",
        ] {
            let err = check_news_link(&links, bad).expect_err("refused");
            assert_eq!(err.kind, ErrorKind::Blocked, "{bad}");
        }
        // Even if a bad URL somehow got into the set, the scheme check still refuses it.
        links.remember(["file:///etc/passwd"]);
        assert!(check_news_link(&links, "file:///etc/passwd").is_err());
    }

    #[test]
    fn news_links_are_bounded() {
        let links = NewsLinks::new();
        let urls: Vec<String> = (0..NEWS_LINK_CAPACITY + 10)
            .map(|i| format!("https://example.com/{i}"))
            .collect();
        links.remember(urls.iter().map(String::as_str));
        assert_eq!(links.len(), NEWS_LINK_CAPACITY);
        assert!(!links.contains("https://example.com/0"));
        assert!(links.contains(&format!("https://example.com/{}", NEWS_LINK_CAPACITY + 9)));
        // Re-remembering a known link doesn't duplicate it.
        links.remember(["https://example.com/20"]);
        assert_eq!(links.len(), NEWS_LINK_CAPACITY);
    }
}
