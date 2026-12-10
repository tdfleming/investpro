//! Static learning content shipped with the app (N1-05): the glossary (`learn_glossary`,
//! UI_SPEC §10.16) and the curated broad-fund list (`guided_broad_funds`, NOVICE_REDESIGN
//! §8, OQ-4; SAFETY.md §9.1 "core funds").
//!
//! Both files live in `src-tauri/resources/` and are embedded at build time, so they can't
//! go missing or be edited on disk. They are user-reviewed content: `status` / `reviewedOn`
//! record the review (UI_SPEC §10.14 item 7).
//!
//! The broad-fund list resolves each symbol to a ClearStreet instrument id with read-only
//! `GET /v1/instruments/{symbol}` calls, once per app run. A symbol ClearStreet doesn't
//! know is logged and gets `instrumentId: null`; it is never an error.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::clearstreet::ClearStreetApi;
use crate::commands::market::fetch_instrument;
use crate::error::{AppError, ErrorKind};

const GLOSSARY_JSON: &str = include_str!("../resources/glossary.json");
const BROAD_FUNDS_JSON: &str = include_str!("../resources/broad_funds.json");

/// One glossary entry (IPC.md `learn_glossary`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GlossaryTerm {
    /// Stable kebab-case id (`"pe-ratio"`), used by `Term` and later `coach_explain_term`.
    pub id: String,
    /// Display name (`"P/E ratio"`).
    pub term: String,
    /// One or two sentences for the hover/focus tooltip.
    pub short: String,
    /// A short paragraph (coach context, lesson links).
    pub long: String,
    /// Linked lesson (N6), when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GlossaryFile {
    #[allow(dead_code)]
    status: String,
    #[allow(dead_code)]
    reviewed_on: Option<String>,
    terms: Vec<GlossaryTerm>,
}

/// One shipped broad fund, before its instrument id is resolved.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BroadFund {
    /// Exact ClearStreet symbol (`"VTI"`).
    pub symbol: String,
    pub name: String,
    /// Plain "what it is" line, shown after "Broad fund: " (UI_SPEC §10.3).
    pub what_it_is: String,
    /// Why it is on the list, for the person reviewing the file. Not sent to the UI.
    #[serde(default)]
    pub review_note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BroadFundsFile {
    #[allow(dead_code)]
    status: String,
    #[allow(dead_code)]
    reviewed_on: Option<String>,
    funds: Vec<BroadFund>,
}

/// One row of `guided_broad_funds` (IPC.md). `instrument_id` is `null` when the symbol
/// didn't resolve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadFundEntry {
    pub symbol: String,
    pub instrument_id: Option<String>,
    pub name: String,
    pub what_it_is: String,
}

fn parse_glossary(json: &str) -> Result<Vec<GlossaryTerm>, String> {
    let file: GlossaryFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut ids = std::collections::BTreeSet::new();
    for t in &file.terms {
        if t.id.trim().is_empty()
            || t.term.trim().is_empty()
            || t.short.trim().is_empty()
            || t.long.trim().is_empty()
        {
            return Err(format!("glossary term {:?} has an empty field", t.id));
        }
        if !ids.insert(t.id.as_str()) {
            return Err(format!("duplicate glossary id {:?}", t.id));
        }
    }
    Ok(file.terms)
}

fn parse_broad_funds(json: &str) -> Result<Vec<BroadFund>, String> {
    let file: BroadFundsFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut symbols = std::collections::BTreeSet::new();
    for f in &file.funds {
        // Symbols are matched exactly (SAFETY.md §9.1): no padding, no lower case.
        if f.symbol.is_empty()
            || f.symbol.trim() != f.symbol
            || f.symbol.to_ascii_uppercase() != f.symbol
            || f.name.trim().is_empty()
            || f.what_it_is.trim().is_empty()
        {
            return Err(format!("broad fund {:?} is malformed", f.symbol));
        }
        if !symbols.insert(f.symbol.as_str()) {
            return Err(format!("duplicate broad fund {:?}", f.symbol));
        }
    }
    Ok(file.funds)
}

/// Parses an embedded file once. A broken file is a build mistake (unit tests parse both),
/// so the error is `internal` and logged.
fn cached<T: Clone>(
    cell: &'static OnceLock<Result<Vec<T>, String>>,
    parse: impl FnOnce() -> Result<Vec<T>, String>,
    what: &str,
) -> Result<Vec<T>, AppError> {
    cell.get_or_init(parse).clone().map_err(|e| {
        tracing::error!(error = %e, file = what, "couldn't read shipped content");
        AppError::internal("Couldn't load the app's built-in content.")
    })
}

/// The shipped glossary (IPC.md `learn_glossary`), in file order.
pub fn glossary() -> Result<Vec<GlossaryTerm>, AppError> {
    static CELL: OnceLock<Result<Vec<GlossaryTerm>, String>> = OnceLock::new();
    cached(&CELL, || parse_glossary(GLOSSARY_JSON), "glossary.json")
}

/// The shipped broad-fund list, without instrument ids.
pub fn broad_funds() -> Result<Vec<BroadFund>, AppError> {
    static CELL: OnceLock<Result<Vec<BroadFund>, String>> = OnceLock::new();
    cached(
        &CELL,
        || parse_broad_funds(BROAD_FUNDS_JSON),
        "broad_funds.json",
    )
}

/// Resolves each fund's instrument id (read-only `GET /v1/instruments/{symbol}`).
///
/// - Unknown symbol (ClearStreet answers 4xx), or an instrument whose symbol differs:
///   logged, `instrument_id: None`, and the lookup counts as done.
/// - Anything else (not connected, network, 401/403, 429, 5xx): logged, this and the
///   remaining funds get `None` without further calls (so a rate limit isn't hammered),
///   and the second value is `false` so the caller doesn't cache the result.
pub async fn resolve_broad_funds(
    api: &dyn ClearStreetApi,
    funds: &[BroadFund],
) -> (Vec<BroadFundEntry>, bool) {
    let mut out = Vec::with_capacity(funds.len());
    let mut complete = true;
    let mut unknown: Vec<&str> = Vec::new();
    for fund in funds {
        let instrument_id = if !complete {
            None
        } else {
            match fetch_instrument(api, &fund.symbol).await {
                Ok(inst) if inst.symbol == fund.symbol => Some(inst.id),
                Ok(inst) => {
                    tracing::warn!(symbol = %fund.symbol, instrument_symbol = %inst.symbol, "broad-fund symbol resolved to a different instrument; treated as unknown");
                    unknown.push(&fund.symbol);
                    None
                }
                Err(e) if matches!(e.kind, ErrorKind::Api | ErrorKind::Validation) => {
                    tracing::warn!(symbol = %fund.symbol, error = %e.message, request_id = ?e.request_id, http_status = ?e.http_status, "broad-fund symbol not found at ClearStreet");
                    unknown.push(&fund.symbol);
                    None
                }
                Err(e) => {
                    tracing::warn!(symbol = %fund.symbol, kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "couldn't resolve broad-fund instrument ids; will try again later");
                    complete = false;
                    None
                }
            }
        };
        out.push(BroadFundEntry {
            symbol: fund.symbol.clone(),
            instrument_id,
            name: fund.name.clone(),
            what_it_is: fund.what_it_is.clone(),
        });
    }
    if !unknown.is_empty() {
        tracing::warn!(symbols = ?unknown, "broad-fund symbols ClearStreet doesn't know (check resources/broad_funds.json)");
    }
    (out, complete)
}

/// Shortest wait between an incomplete resolution and the next try (same floor as the
/// daily-close recorder, `history::RETRY_AFTER`).
pub const RETRY_AFTER: TimeDelta = TimeDelta::minutes(5);

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// The broad-fund list and whether every id lookup finished (`complete`). When it is
/// `false`, a `null` `instrument_id` means "not known yet", not "unknown at ClearStreet":
/// a position with that symbol may or may not be the listed fund.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BroadFundList {
    pub entries: Vec<BroadFundEntry>,
    pub complete: bool,
}

#[derive(Default)]
struct FundsState {
    /// A complete run (cached for the app run).
    resolved: Option<Vec<BroadFundEntry>>,
    /// The last incomplete run's list (some ids may have resolved before it stopped).
    partial: Option<Vec<BroadFundEntry>>,
    last_failure: Option<DateTime<Utc>>,
}

/// The broad-fund list with ids resolved once per app run (IPC.md `guided_broad_funds`).
///
/// - A run whose lookups were cut short (not connected, network…) isn't cached; the next
///   try waits at least [`RETRY_AFTER`] (meanwhile the last partial list is returned,
///   marked incomplete), so a dead connection isn't hammered by every plan-health read.
/// - Single flight: while a resolution runs, other callers get the partial list (or the
///   unresolved static list) at once, marked incomplete, instead of waiting for it.
pub struct BroadFunds {
    state: Mutex<FundsState>,
    running: tokio::sync::Mutex<()>,
    clock: Clock,
}

impl Default for BroadFunds {
    fn default() -> Self {
        Self::new()
    }
}

impl BroadFunds {
    pub fn new() -> Self {
        Self::with_clock(Arc::new(Utc::now))
    }

    pub fn with_clock(clock: Clock) -> Self {
        Self {
            state: Mutex::new(FundsState::default()),
            running: tokio::sync::Mutex::new(()),
            clock,
        }
    }

    /// Plain fields: recover from poisoning.
    fn lock(&self) -> MutexGuard<'_, FundsState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The partial list, or the static list with no ids, marked incomplete.
    fn incomplete(state: &FundsState) -> Result<BroadFundList, AppError> {
        let entries = match &state.partial {
            Some(list) => list.clone(),
            None => broad_funds()?
                .into_iter()
                .map(|f| BroadFundEntry {
                    symbol: f.symbol,
                    instrument_id: None,
                    name: f.name,
                    what_it_is: f.what_it_is,
                })
                .collect(),
        };
        Ok(BroadFundList {
            entries,
            complete: false,
        })
    }

    /// `guided_broad_funds`: the entries only.
    pub async fn list(&self, api: &dyn ClearStreetApi) -> Result<Vec<BroadFundEntry>, AppError> {
        Ok(self.list_with_status(api).await?.entries)
    }

    /// The list and whether it is complete (plan health needs to know).
    pub async fn list_with_status(
        &self,
        api: &dyn ClearStreetApi,
    ) -> Result<BroadFundList, AppError> {
        {
            let st = self.lock();
            if let Some(list) = &st.resolved {
                return Ok(BroadFundList {
                    entries: list.clone(),
                    complete: true,
                });
            }
            if st
                .last_failure
                .is_some_and(|t| (self.clock)() - t < RETRY_AFTER)
            {
                return Self::incomplete(&st);
            }
        }
        let Ok(_running) = self.running.try_lock() else {
            return Self::incomplete(&self.lock());
        };
        // Another caller may have finished between the check and the lock.
        if let Some(list) = &self.lock().resolved {
            return Ok(BroadFundList {
                entries: list.clone(),
                complete: true,
            });
        }
        let funds = broad_funds()?;
        let (list, complete) = resolve_broad_funds(api, &funds).await;
        let mut st = self.lock();
        if complete {
            st.resolved = Some(list.clone());
            st.partial = None;
            st.last_failure = None;
        } else {
            st.partial = Some(list.clone());
            st.last_failure = Some((self.clock)());
        }
        Ok(BroadFundList {
            entries: list,
            complete,
        })
    }

    /// The instrument ids that resolved, from the complete cached list only (never a
    /// lookup, so no extra API calls): empty until a complete run. Funds whose id stayed
    /// `null` are skipped. Feeds the daily-close recorder's extra ids (N1-06).
    pub fn resolved_ids(&self) -> Vec<String> {
        self.lock()
            .resolved
            .as_ref()
            .map(|list| {
                list.iter()
                    .filter_map(|e| e.instrument_id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use reqwest::Method;

    use super::*;
    use crate::testing::fake_api::{FakeApi, instrument};

    const VTI_ID: &str = "2f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d";
    const VOO_ID: &str = "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5e";

    /// UI_SPEC §10.16 first set, in order.
    const FIRST_SET: [&str; 25] = [
        "stock",
        "fund",
        "index fund",
        "ETF",
        "diversification",
        "portfolio",
        "limit order",
        "market order",
        "bid",
        "ask",
        "spread",
        "dividend",
        "earnings",
        "P/E ratio",
        "market value",
        "gain/loss",
        "unrealized",
        "settled cash",
        "margin",
        "short selling",
        "option",
        "day trade",
        "wash sale",
        "volatility",
        "rebalancing",
    ];

    /// UI_SPEC §10.13 banned phrases (C-8 builds the real lint; this keeps shipped
    /// content clean meanwhile).
    const BANNED: [&str; 22] = [
        "you should buy",
        "you should sell",
        "you should invest",
        "i recommend",
        "i'd recommend",
        "my recommendation",
        "buy now",
        "sell now",
        "act now",
        "don't miss",
        "guaranteed",
        "can't lose",
        "risk-free",
        "sure thing",
        "will go up",
        "will go down",
        "will rise",
        "will fall",
        "best stock",
        "safe investment",
        "you can't go wrong",
        "get rich",
    ];

    fn assert_no_banned(text: &str) {
        let lower = text.to_lowercase();
        for b in BANNED {
            assert!(!lower.contains(b), "banned phrase {b:?} in {text:?}");
        }
    }

    fn fund(symbol: &str) -> BroadFund {
        BroadFund {
            symbol: symbol.into(),
            name: format!("{symbol} fund"),
            what_it_is: "Many companies.".into(),
            review_note: None,
        }
    }

    #[test]
    fn shipped_glossary_has_the_25_first_set_terms() {
        let terms = glossary().expect("glossary loads");
        assert_eq!(terms.len(), 25);
        let names: Vec<String> = terms.iter().map(|t| t.term.to_lowercase()).collect();
        for want in FIRST_SET {
            assert!(
                names.contains(&want.to_lowercase()),
                "missing glossary term {want:?}"
            );
        }
        for t in &terms {
            assert!(
                t.id.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "id {:?} isn't kebab-case",
                t.id
            );
            assert!(t.short.len() <= 160, "short for {:?} is too long", t.id);
            assert_no_banned(&t.short);
            assert_no_banned(&t.long);
        }
    }

    #[test]
    fn glossary_serialises_to_the_ipc_shape() {
        let terms = glossary().expect("glossary loads");
        let v = serde_json::to_value(&terms[0]).expect("json");
        let keys: Vec<&str> = v
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["id", "long", "short", "term"]);
        let with_lesson = GlossaryTerm {
            lesson_id: Some("what-is-a-fund".into()),
            ..terms[0].clone()
        };
        assert_eq!(
            serde_json::to_value(&with_lesson).expect("json")["lessonId"],
            "what-is-a-fund"
        );
    }

    #[test]
    fn glossary_rejects_duplicates_and_empty_fields() {
        let t = r#"{"id":"stock","term":"Stock","short":"s","long":"l"}"#;
        let dup = format!(r#"{{"status":"draft","reviewedOn":null,"terms":[{t},{t}]}}"#);
        assert!(parse_glossary(&dup).unwrap_err().contains("duplicate"));
        let empty = r#"{"status":"draft","reviewedOn":null,"terms":[{"id":"x","term":"X","short":" ","long":"l"}]}"#;
        assert!(parse_glossary(empty).unwrap_err().contains("empty"));
        let unknown_field = r#"{"status":"draft","reviewedOn":null,"terms":[{"id":"x","term":"X","short":"s","long":"l","extra":1}]}"#;
        assert!(parse_glossary(unknown_field).is_err());
    }

    #[test]
    fn shipped_broad_fund_list_loads() {
        let funds = broad_funds().expect("broad funds load");
        assert!(
            (10..=20).contains(&funds.len()),
            "OQ-4: about 15 funds, got {}",
            funds.len()
        );
        for f in &funds {
            assert_no_banned(&f.what_it_is);
            assert!(!f.what_it_is.ends_with(' '));
        }
    }

    #[test]
    fn broad_fund_list_rejects_bad_symbols_and_duplicates() {
        let row = |s: &str| format!(r#"{{"symbol":"{s}","name":"N","whatItIs":"W"}}"#);
        let file =
            |rows: &str| format!(r#"{{"status":"draft","reviewedOn":null,"funds":[{rows}]}}"#);
        assert!(parse_broad_funds(&file(&row("VTI"))).is_ok());
        assert!(parse_broad_funds(&file(&row(" VTI"))).is_err());
        assert!(parse_broad_funds(&file(&row("vti"))).is_err());
        assert!(parse_broad_funds(&file(&row(""))).is_err());
        let dup = format!("{},{}", row("VTI"), row("VTI"));
        assert!(
            parse_broad_funds(&file(&dup))
                .unwrap_err()
                .contains("duplicate")
        );
    }

    #[tokio::test]
    async fn resolves_ids_and_leaves_unknown_symbols_null() {
        let api = FakeApi::new()
            .with_instrument(instrument("VTI", VTI_ID))
            .with_instrument(instrument("VOO", VOO_ID));
        let funds = [fund("VTI"), fund("NOPE"), fund("VOO")];
        let (list, complete) = resolve_broad_funds(&api, &funds).await;
        assert!(complete, "an unknown symbol is not an error");
        let ids: Vec<(&str, Option<&str>)> = list
            .iter()
            .map(|e| (e.symbol.as_str(), e.instrument_id.as_deref()))
            .collect();
        assert_eq!(
            ids,
            [("VTI", Some(VTI_ID)), ("NOPE", None), ("VOO", Some(VOO_ID))]
        );
        assert_eq!(list[0].name, "VTI fund");
        assert_eq!(list[0].what_it_is, "Many companies.");
        // Read-only: only instrument GETs, by exact symbol.
        let calls = api.calls();
        assert_eq!(calls.len(), 3);
        assert!(calls.iter().all(|c| c.method == Method::GET && !c.guarded));
        assert_eq!(calls[0].path, "/v1/instruments/VTI");
    }

    #[tokio::test]
    async fn an_instrument_with_another_symbol_counts_as_unknown() {
        // ClearStreet resolves "VTI" to an instrument whose symbol is something else.
        let api = FakeApi::new().with_instrument(instrument("VTIX", "VTI"));
        let (list, complete) = resolve_broad_funds(&api, &[fund("VTI")]).await;
        assert!(complete);
        assert_eq!(list[0].instrument_id, None);
    }

    #[tokio::test]
    async fn a_transport_error_stops_lookups_and_isnt_cached() {
        let api = FakeApi::new()
            .with_instrument(instrument("VTI", VTI_ID))
            .with_instrument(instrument("VOO", VOO_ID))
            .instrument_error(AppError::network("timed out"));
        let funds = [fund("VTI"), fund("VOO")];
        let (list, complete) = resolve_broad_funds(&api, &funds).await;
        assert!(!complete);
        assert!(list.iter().all(|e| e.instrument_id.is_none()));
        assert_eq!(list.len(), 2);
        assert_eq!(
            api.calls().len(),
            1,
            "no more calls after a transport error"
        );
    }

    #[tokio::test]
    async fn broad_funds_resolve_once_per_run() {
        let shipped = broad_funds().expect("broad funds load");
        let mut api = FakeApi::new();
        for (i, f) in shipped.iter().enumerate() {
            api = api.with_instrument(instrument(&f.symbol, &format!("id-{i}")));
        }
        let cache = BroadFunds::new();
        let first = cache.list(&api).await.expect("list");
        assert_eq!(first.len(), shipped.len());
        assert!(first.iter().all(|e| e.instrument_id.is_some()));
        let calls = api.calls().len();
        assert_eq!(calls, shipped.len());
        let second = cache.list(&api).await.expect("list");
        assert_eq!(first, second);
        assert_eq!(api.calls().len(), calls, "second call uses the cache");
        let v = serde_json::to_value(&first[0]).expect("json");
        assert_eq!(v["symbol"], shipped[0].symbol.as_str());
        assert!(v.get("instrumentId").is_some());
        assert!(v.get("whatItIs").is_some());
        assert!(v.get("reviewNote").is_none());
    }

    #[tokio::test]
    async fn resolved_ids_come_from_the_cache_only_and_skip_nulls() {
        let shipped = broad_funds().expect("broad funds load");
        assert!(shipped.len() >= 2, "test needs two funds");
        // The first fund resolves, the second is unknown at ClearStreet (stays null).
        let mut api = FakeApi::new();
        for (i, f) in shipped.iter().enumerate() {
            if i != 1 {
                api = api.with_instrument(instrument(&f.symbol, &format!("id-{i}")));
            }
        }
        let cache = BroadFunds::new();
        assert!(cache.resolved_ids().is_empty(), "nothing cached yet");
        assert!(
            api.calls().is_empty(),
            "resolved_ids never looks anything up"
        );
        let list = cache.list(&api).await.expect("list");
        assert_eq!(list[1].instrument_id, None);
        let calls = api.calls().len();
        let ids = cache.resolved_ids();
        assert_eq!(ids.len(), shipped.len() - 1);
        assert_eq!(ids[0], "id-0");
        assert!(!ids.contains(&"id-1".to_string()));
        assert_eq!(api.calls().len(), calls, "no extra calls");
    }

    #[tokio::test]
    async fn resolved_ids_are_empty_after_an_incomplete_run() {
        let api = FakeApi::new().instrument_error(AppError::not_connected());
        let cache = BroadFunds::new();
        let _ = cache.list(&api).await.expect("list");
        assert!(cache.resolved_ids().is_empty());
    }

    /// A clock the test moves by hand.
    fn manual_clock() -> (Clock, Arc<Mutex<DateTime<Utc>>>) {
        let now = Arc::new(Mutex::new(
            DateTime::parse_from_rfc3339("2026-12-10T15:00:00Z")
                .expect("time")
                .with_timezone(&Utc),
        ));
        let n = now.clone();
        (Arc::new(move || *n.lock().expect("lock")), now)
    }

    #[tokio::test]
    async fn an_incomplete_run_is_retried_after_the_floor() {
        let api = FakeApi::new().instrument_error(AppError::not_connected());
        let (clock, now) = manual_clock();
        let cache = BroadFunds::with_clock(clock);
        let first = cache
            .list_with_status(&api)
            .await
            .expect("static list still returned");
        assert!(!first.complete);
        assert!(first.entries.iter().all(|e| e.instrument_id.is_none()));
        assert_eq!(api.calls().len(), 1);
        // Within RETRY_AFTER: the partial list, marked incomplete, without a lookup.
        *now.lock().expect("lock") += TimeDelta::minutes(4);
        let again = cache.list_with_status(&api).await.expect("list");
        assert!(!again.complete);
        assert_eq!(again.entries.len(), first.entries.len());
        assert_eq!(api.calls().len(), 1, "no retry within 5 minutes");
        // After it: tries again.
        *now.lock().expect("lock") += TimeDelta::minutes(2);
        let _ = cache.list_with_status(&api).await.expect("list");
        assert_eq!(api.calls().len(), 2, "not cached, so it tries again");
    }

    #[tokio::test]
    async fn a_partial_run_keeps_the_ids_that_resolved() {
        let shipped = broad_funds().expect("broad funds load");
        let first = &shipped[0];
        // The first lookup works, then the connection drops.
        let api = FakeApi::new()
            .with_instrument(instrument(&first.symbol, VTI_ID))
            .instrument_error_after(1, AppError::network("dropped"));
        let cache = BroadFunds::new();
        let list = cache.list_with_status(&api).await.expect("list");
        assert!(!list.complete);
        assert_eq!(list.entries[0].instrument_id.as_deref(), Some(VTI_ID));
        assert!(list.entries[1..].iter().all(|e| e.instrument_id.is_none()));
        let again = cache.list_with_status(&api).await.expect("list");
        assert_eq!(again, list, "the partial list is returned within the floor");
        assert!(
            cache.resolved_ids().is_empty(),
            "only complete runs feed the recorder"
        );
    }

    #[tokio::test]
    async fn resolution_is_single_flight() {
        let shipped = broad_funds().expect("broad funds load");
        let mut api = FakeApi::new();
        for (i, f) in shipped.iter().enumerate() {
            api = api.with_instrument(instrument(&f.symbol, &format!("id-{i}")));
        }
        let cache = BroadFunds::new();
        // A resolution is running (its lock is held): a second caller doesn't wait.
        let running = cache.running.try_lock().expect("free");
        let list = cache.list_with_status(&api).await.expect("list");
        assert!(!list.complete);
        assert_eq!(list.entries.len(), shipped.len());
        assert!(list.entries.iter().all(|e| e.instrument_id.is_none()));
        assert!(api.calls().is_empty(), "no second resolution");
        drop(running);
        let list = cache.list_with_status(&api).await.expect("list");
        assert!(list.complete);
    }
}
