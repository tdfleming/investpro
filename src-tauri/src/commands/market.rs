//! `commands/market.rs` group (docs/IPC.md). `get_market_status` lands in P1-02;
//! instrument search, instrument detail and borrow rates in P2-02; snapshots and option
//! chains arrive later in Phase 2.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use tauri::State;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{Instrument, LocateRate, MarketHoursDetail};
use crate::error::AppError;
use crate::pollers::clock::fetch_market_hours;
use crate::state::AppState;

#[tauri::command]
pub async fn get_market_status(state: State<'_, AppState>) -> Result<MarketHoursDetail, AppError> {
    let detail = fetch_market_hours(state.api.as_ref()).await?;
    state.pollers.set_market_open(detail.status.is_open);
    Ok(detail)
}

/// `get_economic_events(params?)` (docs/IPC.md, P8-01): US economic calendar, today and
/// the next 7 days (New York) by default. Read-only.
#[tauri::command]
pub async fn get_economic_events(
    params: Option<crate::economic_calendar::EconomicEventsParams>,
    state: State<'_, AppState>,
) -> Result<Vec<crate::clearstreet::models::EconomicEvent>, AppError> {
    crate::economic_calendar::fetch_economic_events(
        state.api.as_ref(),
        &params.unwrap_or_default(),
        chrono::Utc::now(),
    )
    .await
}

/// `get_snapshots` (docs/IPC.md): one-off snapshots, chunked at 100 ids per API call.
#[tauri::command]
pub async fn get_snapshots(
    state: State<'_, AppState>,
    instrument_ids: Vec<String>,
) -> Result<Vec<crate::clearstreet::models::MarketDataSnapshot>, AppError> {
    crate::pollers::quotes::validate_ids(&instrument_ids)?;
    crate::pollers::quotes::fetch_snapshots(state.api.as_ref(), &instrument_ids).await
}

/// `set_quote_subscriptions` (docs/IPC.md): no API call; tells the quote poller which
/// instruments `owner` has on screen. An empty list removes the owner.
#[tauri::command]
pub fn set_quote_subscriptions(
    state: State<'_, AppState>,
    owner: String,
    instrument_ids: Vec<String>,
) -> Result<(), AppError> {
    crate::pollers::quotes::set_subscriptions(&state.quotes, &state.pollers, &owner, instrument_ids)
}

/// `get_option_expiries` (docs/IPC.md): distinct contract expiries for an underlying.
#[tauri::command]
pub async fn get_option_expiries(
    state: State<'_, AppState>,
    underlying_id: String,
) -> Result<Vec<chrono::NaiveDate>, AppError> {
    crate::option_chain::fetch_option_expiries(state.api.as_ref(), &underlying_id).await
}

/// `get_option_chain` (docs/IPC.md): contracts + snapshots for one underlying and expiry.
#[tauri::command]
pub async fn get_option_chain(
    state: State<'_, AppState>,
    underlying_id: String,
    expiry: String,
) -> Result<crate::option_chain::OptionChain, AppError> {
    crate::option_chain::fetch_option_chain(state.api.as_ref(), &underlying_id, &expiry).await
}

// ---------------------------------------------------------------------------------------
// Instrument search, detail and borrow rate (task P2-02)
// ---------------------------------------------------------------------------------------

/// Most results `search_instruments` returns (docs/IPC.md).
pub const SEARCH_LIMIT: usize = 20;

/// Longest search term or instrument id we pass on. OSI symbols are 21 characters and
/// UUIDs 36; anything far longer is a mistake, not a lookup.
const MAX_INPUT_LEN: usize = 64;

fn invalid(field: &str, message: &str) -> AppError {
    let mut details = BTreeMap::new();
    details.insert(field.to_string(), message.to_string());
    AppError::validation(details)
}

/// Checks an instrument id (UUID, ticker or OSI symbol) and percent-encodes it as a
/// single URL path segment. The id is never trimmed: OSI symbols contain significant
/// spaces (CLAUDE.md rule 6). `.` and `..` are refused so an id can't walk the path.
pub fn instrument_path_segment(instrument_id: &str) -> Result<String, AppError> {
    if instrument_id.trim().is_empty() {
        return Err(invalid("instrumentId", "Choose an instrument."));
    }
    if instrument_id.len() > MAX_INPUT_LEN || instrument_id == "." || instrument_id == ".." {
        return Err(invalid("instrumentId", "That isn't a valid instrument."));
    }
    let mut out = String::with_capacity(instrument_id.len());
    for b in instrument_id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(out)
}

/// `GET /v1/instruments/search?q=&page_size=20`, at most [`SEARCH_LIMIT`] results. The
/// query is sent exactly as typed (an OSI prefix like `"AAPL  2612"` keeps its spaces);
/// a blank query returns no results without calling the API.
pub async fn search_instruments_service(
    api: &dyn ClearStreetApi,
    q: &str,
) -> Result<Vec<Instrument>, AppError> {
    if q.trim().is_empty() {
        return Ok(vec![]);
    }
    if q.len() > MAX_INPUT_LEN {
        return Err(invalid("q", "Search terms are at most 64 characters."));
    }
    let query = [
        ("q", q.to_string()),
        ("page_size", SEARCH_LIMIT.to_string()),
    ];
    let env = api.get_json("/v1/instruments/search", &query).await?;
    let mut items: Vec<Instrument> = match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => vec![],
    };
    items.truncate(SEARCH_LIMIT);
    Ok(items)
}

/// `GET /v1/instruments/{id}`.
pub async fn fetch_instrument(
    api: &dyn ClearStreetApi,
    instrument_id: &str,
) -> Result<Instrument, AppError> {
    let segment = instrument_path_segment(instrument_id)?;
    let env = api
        .get_json(&format!("/v1/instruments/{segment}"), &[])
        .await?;
    match env.data {
        Some(data) if !data.is_null() => Ok(serde_json::from_value(data)?),
        _ => Err(AppError::api("ClearStreet didn't return that instrument.")),
    }
}

/// `GET /v1/locates/rates/{id}` → the borrow rate as a percent string (IPC.md), or `None`
/// when ClearStreet has no cached rate (it answers 404). See [`fetch_borrow_rate_percent`].
pub async fn fetch_borrow_rate(
    api: &dyn ClearStreetApi,
    instrument_id: &str,
) -> Result<Option<String>, AppError> {
    Ok(fetch_borrow_rate_percent(api, instrument_id)
        .await?
        .map(|r| r.to_string()))
}

/// `GET /v1/locates/rates/{id}` → the borrow rate **in percent**, or `None` when ClearStreet
/// has no cached rate (404). The spec gives `rate` as a decimal fraction ("0.037012" for
/// 3.7012 %), so it is multiplied by 100 here (exact `Decimal` arithmetic, normalised).
pub async fn fetch_borrow_rate_percent(
    api: &dyn ClearStreetApi,
    instrument_id: &str,
) -> Result<Option<Decimal>, AppError> {
    let segment = instrument_path_segment(instrument_id)?;
    let env = match api
        .get_json(&format!("/v1/locates/rates/{segment}"), &[])
        .await
    {
        Ok(env) => env,
        Err(e) if e.is_not_found() => return Ok(None),
        Err(e) => return Err(e),
    };
    if env.http_status == 404 {
        return Ok(None);
    }
    match env.data {
        Some(data) if !data.is_null() => {
            let rate: LocateRate = serde_json::from_value(data)?;
            Ok(Some((rate.rate * Decimal::ONE_HUNDRED).normalize()))
        }
        _ => Ok(None),
    }
}

#[tauri::command]
pub async fn search_instruments(
    q: String,
    state: State<'_, AppState>,
) -> Result<Vec<Instrument>, AppError> {
    search_instruments_service(state.api.as_ref(), &q).await
}

#[tauri::command]
pub async fn get_instrument(
    instrument_id: String,
    state: State<'_, AppState>,
) -> Result<Instrument, AppError> {
    fetch_instrument(state.api.as_ref(), &instrument_id).await
}

#[tauri::command]
pub async fn get_borrow_rate(
    instrument_id: String,
    state: State<'_, AppState>,
) -> Result<Option<String>, AppError> {
    fetch_borrow_rate(state.api.as_ref(), &instrument_id).await
}

#[cfg(test)]
mod instrument_tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::{Value, json};

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::commands::accounts::tests::fixture;
    use crate::error::ErrorKind;
    use crate::safety::TradingGuard;

    type Call = (String, Vec<(String, String)>);

    /// Answers every GET with one canned result; records (path, query).
    struct OneShotApi {
        reply: Result<(u16, Option<Value>), AppError>,
        calls: Mutex<Vec<Call>>,
    }

    impl OneShotApi {
        fn ok(data: Value) -> Self {
            Self::status(200, Some(data))
        }
        fn status(http_status: u16, data: Option<Value>) -> Self {
            Self {
                reply: Ok((http_status, data)),
                calls: Mutex::new(vec![]),
            }
        }
        fn err(e: AppError) -> Self {
            Self {
                reply: Err(e),
                calls: Mutex::new(vec![]),
            }
        }
        fn calls(&self) -> Vec<Call> {
            self.calls.lock().expect("lock").clone()
        }
    }

    #[async_trait]
    impl ClearStreetApi for OneShotApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.calls.lock().expect("lock").push((
                path.to_string(),
                query
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            ));
            let (http_status, data) = self.reply.clone()?;
            Ok(Envelope {
                data,
                error: None,
                metadata: ResponseMetadata::default(),
                http_status,
            })
        }

        async fn send_json(
            &self,
            _: Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!("market commands never send")
        }
    }

    fn many_results(n: usize) -> Value {
        let one = fixture("search", "ExactSymbolMatch")[0].clone();
        Value::Array(
            (0..n)
                .map(|i| {
                    let mut v = one.clone();
                    v["id"] = json!(format!("id-{i}"));
                    v
                })
                .collect(),
        )
    }

    #[tokio::test]
    async fn search_sends_query_exactly_and_caps_at_20() {
        let api = OneShotApi::ok(many_results(25));
        let results = search_instruments_service(&api, "AAPL  2612")
            .await
            .expect("results");
        assert_eq!(results.len(), SEARCH_LIMIT);
        assert_eq!(results[0].symbol, "AAPL");
        let calls = api.calls();
        assert_eq!(calls[0].0, "/v1/instruments/search");
        assert_eq!(
            calls[0].1,
            vec![
                ("q".to_string(), "AAPL  2612".to_string()),
                ("page_size".to_string(), "20".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn search_blank_query_skips_the_api() {
        let api = OneShotApi::ok(many_results(1));
        let results = search_instruments_service(&api, "   ").await.expect("ok");
        assert!(results.is_empty());
        assert!(api.calls().is_empty());
    }

    #[tokio::test]
    async fn search_handles_null_data_and_rejects_huge_query() {
        let api = OneShotApi::status(200, Some(Value::Null));
        let results = search_instruments_service(&api, "zz").await.expect("ok");
        assert!(results.is_empty());
        let err = search_instruments_service(&api, &"x".repeat(65))
            .await
            .expect_err("too long");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(err.details.expect("details").contains_key("q"));
    }

    #[tokio::test]
    async fn search_propagates_api_errors() {
        let api = OneShotApi::err(AppError::rate_limited());
        let err = search_instruments_service(&api, "AAPL")
            .await
            .expect_err("fails");
        assert_eq!(err.kind, ErrorKind::RateLimited);
    }

    #[tokio::test]
    async fn get_instrument_parses_detail_and_encodes_osi_symbol() {
        let api = OneShotApi::ok(fixture("instrument", "EasyToBorrowInstrument"));
        let inst = fetch_instrument(&api, "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b")
            .await
            .expect("instrument");
        assert_eq!(inst.symbol, "AAPL");
        assert!(inst.is_marginable);
        assert_eq!(
            api.calls()[0].0,
            "/v1/instruments/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b"
        );

        let _ = fetch_instrument(&api, "TSLA  270115C00250000").await;
        // Both spaces kept (encoded), never trimmed.
        assert_eq!(
            api.calls()[1].0,
            "/v1/instruments/TSLA%20%20270115C00250000"
        );
    }

    #[tokio::test]
    async fn get_instrument_rejects_bad_ids_without_calling_the_api() {
        let api = OneShotApi::ok(json!({}));
        let long = "a".repeat(65);
        for bad in ["", "  ", ".", "..", long.as_str()] {
            let err = fetch_instrument(&api, bad).await.expect_err("invalid");
            assert_eq!(err.kind, ErrorKind::Validation, "{bad:?}");
        }
        assert!(api.calls().is_empty());
        // Slashes can't escape the path segment.
        let _ = fetch_instrument(&api, "../accounts").await;
        assert_eq!(api.calls()[0].0, "/v1/instruments/..%2Faccounts");
    }

    #[tokio::test]
    async fn get_instrument_errors_when_data_missing_or_api_fails() {
        let api = OneShotApi::status(200, None);
        let err = fetch_instrument(&api, "AAPL").await.expect_err("no data");
        assert_eq!(err.kind, ErrorKind::Api);

        let api = OneShotApi::err(AppError::api("Instrument not found").with_http_status(404));
        let err = fetch_instrument(&api, "NOPE").await.expect_err("404");
        assert_eq!(err.message, "Instrument not found");
    }

    #[tokio::test]
    async fn borrow_rate_returns_percent_string() {
        let api = OneShotApi::ok(json!({
            "instrument_id": "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b",
            "rate": "0.037012",
            "as_of": "2026-04-15T13:30:00Z"
        }));
        // The spec's rate is a fraction: 0.037012 means 3.7012 %.
        let rate = fetch_borrow_rate(&api, "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b")
            .await
            .expect("rate");
        assert_eq!(rate.as_deref(), Some("3.7012"));
        assert_eq!(
            api.calls()[0].0,
            "/v1/locates/rates/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b"
        );
    }

    #[tokio::test]
    async fn borrow_rate_404_is_none_but_other_errors_propagate() {
        let api = OneShotApi::err(AppError::api("No rate cached").with_http_status(404));
        assert_eq!(fetch_borrow_rate(&api, "GME").await.expect("none"), None);

        let api = OneShotApi::status(404, None);
        assert_eq!(fetch_borrow_rate(&api, "GME").await.expect("none"), None);

        let api = OneShotApi::err(AppError::api("Bad request").with_http_status(400));
        let err = fetch_borrow_rate(&api, "GME").await.expect_err("400");
        assert_eq!(err.kind, ErrorKind::Api);

        let api = OneShotApi::err(AppError::server());
        let err = fetch_borrow_rate(&api, "GME").await.expect_err("5xx");
        assert_eq!(err.kind, ErrorKind::Server);
    }
}
