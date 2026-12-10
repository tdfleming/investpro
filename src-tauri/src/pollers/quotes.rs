//! Quote poller and subscription registry (docs/PLAN.md §11, docs/TASKS.md P2-03).
//!
//! Views tell Rust which instruments are on screen with `set_quote_subscriptions(owner,
//! ids)`. The poller takes the union of every owner's ids, fetches
//! `GET /v1/market-data/snapshot` in chunks of 100 ids, and emits one `market-data` event
//! per poll. With nothing subscribed it makes no API call at all.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use serde::Serialize;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::MarketDataSnapshot;
use crate::error::{AppError, ErrorKind};
use crate::pollers::{Intervals, PollFn, PollerHub, PollerKind};

/// Open-market quote interval. PLAN.md §11 allows 2–5 s; change it here (and in
/// `src/features/shell/pollerStatus.ts`) if needed. The bounds are checked at compile time.
pub const QUOTE_OPEN_INTERVAL: Duration = Duration::from_secs(3);
/// Allowed range for [`QUOTE_OPEN_INTERVAL`].
pub const QUOTE_OPEN_INTERVAL_MIN: Duration = Duration::from_secs(2);
pub const QUOTE_OPEN_INTERVAL_MAX: Duration = Duration::from_secs(5);
/// Closed-market quote interval.
pub const QUOTE_CLOSED_INTERVAL: Duration = Duration::from_secs(60);

const _: () = assert!(
    QUOTE_OPEN_INTERVAL.as_millis() >= QUOTE_OPEN_INTERVAL_MIN.as_millis()
        && QUOTE_OPEN_INTERVAL.as_millis() <= QUOTE_OPEN_INTERVAL_MAX.as_millis(),
    "QUOTE_OPEN_INTERVAL must be 2–5 s (PLAN.md §11)"
);

pub const QUOTE_INTERVALS: Intervals = Intervals::new(QUOTE_OPEN_INTERVAL, QUOTE_CLOSED_INTERVAL);

/// Quote owners set from Rust only, polled even while the window is hidden: the alerts
/// engine and the practice engine (open paper orders and positions, N2-02).
pub const BACKGROUND_OWNERS: [&str; 2] = [
    crate::alerts::QUOTE_OWNER,
    crate::paper::engine::QUOTE_OWNER,
];

/// The snapshot endpoint accepts 1–100 `instrument_ids` per call (spec `get_snapshots`).
pub const SNAPSHOT_CHUNK: usize = 100;

const SNAPSHOT_PATH: &str = "/v1/market-data/snapshot";

/// Payload of the `market-data` Tauri event (docs/IPC.md § Events). Snapshots keep their
/// snake_case API field names and decimal strings.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketDataEvent {
    pub at: String,
    pub snapshots: Vec<MarketDataSnapshot>,
}

pub type MarketDataEmitter = Arc<dyn Fn(&MarketDataEvent) + Send + Sync>;

/// Which instruments each view (owner) has on screen. Ids are kept byte-for-byte (OSI
/// symbols have significant spaces, CLAUDE.md rule 6).
#[derive(Debug, Default)]
pub struct QuoteSubscriptions {
    owners: Mutex<BTreeMap<String, BTreeSet<String>>>,
    /// True while the main window is hidden (tray mode): only the alerts engine's ids are
    /// polled; the views' subscriptions stay registered but are skipped until it is shown.
    alerts_only: AtomicBool,
    /// Alert ids ClearStreet refused on their own (see [`AlertQuoteHealth`]).
    alert_health: Mutex<AlertQuoteHealth>,
}

/// After a refused (4xx) alerts chunk, the poller fetches the alert ids one by one, at most
/// once every this many polls, to find the id(s) ClearStreet refuses.
pub const ALERT_FALLBACK_EVERY_POLLS: u64 = 10;
/// An alert id refused on its own is left out of the alerts chunk for this many polls,
/// then tried again.
pub const ALERT_BENCH_POLLS: u64 = 20;

/// Per-id back-off for alert instruments ClearStreet refuses (e.g. delisted): one bad id
/// would otherwise fail the whole alerts chunk every poll and stop every price alert.
#[derive(Debug, Default)]
struct AlertQuoteHealth {
    /// Polls run so far.
    poll: u64,
    /// Poll of the last one-by-one fallback.
    last_fallback: Option<u64>,
    /// Refused id → poll from which it is tried again.
    benched: BTreeMap<String, u64>,
}

/// What one poll fetches: the views' ids, and the alerts engine's ids that no view also
/// holds. They are fetched in separate chunks so a bad alert id can't break the quotes on
/// every screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollPlan {
    pub views: Vec<String>,
    pub alerts: Vec<String>,
}

impl PollPlan {
    pub fn is_empty(&self) -> bool {
        self.views.is_empty() && self.alerts.is_empty()
    }
}

impl QuoteSubscriptions {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, BTreeSet<String>>> {
        // Holds only plain collections; a poisoned lock still has consistent data.
        self.owners.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Replaces `owner`'s ids. An empty list removes the owner. Returns true when the
    /// union gained an id nobody was subscribed to before (the caller can poll at once).
    pub fn set(&self, owner: &str, ids: Vec<String>) -> bool {
        let mut owners = self.lock();
        let before: BTreeSet<String> = owners.values().flatten().cloned().collect();
        let ids: BTreeSet<String> = ids.into_iter().collect();
        let added = ids.iter().any(|id| !before.contains(id));
        if ids.is_empty() {
            owners.remove(owner);
        } else {
            owners.insert(owner.to_string(), ids);
        }
        added
    }

    /// Every owner's ids, deduplicated and sorted.
    pub fn union(&self) -> Vec<String> {
        let owners = self.lock();
        let all: BTreeSet<&String> = owners.values().flatten().collect();
        all.into_iter().cloned().collect()
    }

    /// Owners that currently hold at least one id.
    pub fn owners(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    /// Hidden-to-tray mode on/off. Returns true when it changed.
    pub fn set_alerts_only(&self, on: bool) -> bool {
        self.alerts_only.swap(on, Ordering::SeqCst) != on
    }

    pub fn is_alerts_only(&self) -> bool {
        self.alerts_only.load(Ordering::SeqCst)
    }

    fn health(&self) -> std::sync::MutexGuard<'_, AlertQuoteHealth> {
        // Plain counters and a map; a poisoned lock is still consistent.
        self.alert_health.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Alert instrument ids ClearStreet currently refuses (left out of polling for a while).
    /// Shown on the rule in the Alerts list.
    pub fn unquotable_alert_ids(&self) -> BTreeSet<String> {
        self.health().benched.keys().cloned().collect()
    }

    /// Starts a poll: counts it, forgets benched ids nobody watches any more, and drops
    /// from `alerts` the ids still benched (a bench that ran out is tried again).
    fn begin_alert_poll(&self, alerts: Vec<String>) -> Vec<String> {
        let mut h = self.health();
        h.poll += 1;
        let poll = h.poll;
        h.benched.retain(|id, _| alerts.contains(id));
        h.benched.retain(|_, until| *until > poll);
        alerts
            .into_iter()
            .filter(|id| !h.benched.contains_key(id))
            .collect()
    }

    /// Whether this poll may fetch alert ids one by one (bounded, see
    /// [`ALERT_FALLBACK_EVERY_POLLS`]); records it if so.
    fn take_fallback(&self) -> bool {
        let mut h = self.health();
        let poll = h.poll;
        let allowed = h
            .last_fallback
            .is_none_or(|last| poll >= last + ALERT_FALLBACK_EVERY_POLLS);
        if allowed {
            h.last_fallback = Some(poll);
        }
        allowed
    }

    pub(crate) fn bench(&self, id: &str) {
        let mut h = self.health();
        let until = h.poll + ALERT_BENCH_POLLS;
        h.benched.insert(id.to_string(), until);
    }

    /// The ids the next poll fetches (see [`PollPlan`]). While alerts-only, the views'
    /// ids are skipped. The Rust-owned background owners ([`BACKGROUND_OWNERS`]: the
    /// alerts engine and the practice engine's resting orders, N2-02) go in the `alerts`
    /// list, so they keep polling while the window is hidden and a bad id among them
    /// can't break the views' quotes.
    pub fn plan(&self) -> PollPlan {
        let alerts_only = self.is_alerts_only();
        let owners = self.lock();
        let views: BTreeSet<&String> = if alerts_only {
            BTreeSet::new()
        } else {
            owners
                .iter()
                .filter(|(owner, _)| !BACKGROUND_OWNERS.contains(&owner.as_str()))
                .flat_map(|(_, ids)| ids)
                .collect()
        };
        let background: BTreeSet<&String> = BACKGROUND_OWNERS
            .iter()
            .filter_map(|owner| owners.get(*owner))
            .flatten()
            .filter(|id| !views.contains(id))
            .collect();
        let alerts: Vec<String> = background.into_iter().cloned().collect();
        PollPlan {
            views: views.into_iter().cloned().collect(),
            alerts,
        }
    }
}

/// Validates a list of instrument ids: none may be blank. Ids are not trimmed (OSI).
pub fn validate_ids(ids: &[String]) -> Result<(), AppError> {
    validate_subscription("ids", ids)
}

/// Validates `set_quote_subscriptions` input: `owner` must be non-blank and every id
/// non-empty. Ids are not trimmed (OSI symbols).
pub fn validate_subscription(owner: &str, ids: &[String]) -> Result<(), AppError> {
    let mut details = BTreeMap::new();
    if owner.trim().is_empty() {
        details.insert("owner".to_string(), "Owner is required.".to_string());
    }
    if ids.iter().any(|id| id.trim().is_empty()) {
        details.insert(
            "instrumentIds".to_string(),
            "Instrument IDs can't be blank.".to_string(),
        );
    }
    if details.is_empty() {
        Ok(())
    } else {
        Err(AppError::validation(details))
    }
}

/// `GET /v1/market-data/snapshot` for `ids`: deduplicated, split into chunks of
/// [`SNAPSHOT_CHUNK`], fetched one chunk after another (through the shared rate limiter).
/// No call when `ids` is empty. Any failed chunk fails the whole fetch.
pub async fn fetch_snapshots(
    api: &dyn ClearStreetApi,
    ids: &[String],
) -> Result<Vec<MarketDataSnapshot>, AppError> {
    let mut seen = BTreeSet::new();
    let unique: Vec<&String> = ids.iter().filter(|id| seen.insert(id.as_str())).collect();
    let mut out = Vec::with_capacity(unique.len());
    for chunk in unique.chunks(SNAPSHOT_CHUNK) {
        let joined = chunk
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let env = api
            .get_json(SNAPSHOT_PATH, &[("instrument_ids", joined)])
            .await?;
        let list: Vec<MarketDataSnapshot> = match env.data {
            Some(data) => serde_json::from_value(data)?,
            None => Vec::new(),
        };
        out.extend(list);
    }
    Ok(out)
}

/// One poll: snapshots for the [`PollPlan`], emitted as `market-data`. Does nothing (no
/// API call, no event) when nothing is to be polled.
///
/// The views' ids are fetched first; a failure there fails the poll (back-off). The alerts
/// engine's own ids are fetched in their own chunks afterwards: if that fails while views
/// were polled, the views' quotes are still emitted and the failure is only logged (so one
/// bad or unknown alert id can't stop the quotes on every screen).
///
/// If ClearStreet *refuses* the alerts chunk (a 4xx), the alert ids are fetched one by one
/// (at most once every [`ALERT_FALLBACK_EVERY_POLLS`] polls): the ones that work are
/// delivered, and each refused id is benched for [`ALERT_BENCH_POLLS`] polls (left out of
/// the chunk, shown on its rule) so the other price alerts keep working. Other failures
/// (network, 5xx, 429) are not followed by single fetches. These are read-only GETs; no
/// order endpoint is involved.
pub async fn poll_once(
    api: &dyn ClearStreetApi,
    subs: &QuoteSubscriptions,
    emit: &MarketDataEmitter,
) -> Result<(), AppError> {
    let mut plan = subs.plan();
    plan.alerts = subs.begin_alert_poll(plan.alerts);
    if plan.is_empty() {
        return Ok(());
    }
    let mut snapshots = fetch_snapshots(api, &plan.views).await?;
    match fetch_snapshots(api, &plan.alerts).await {
        Ok(more) => snapshots.extend(more),
        Err(e) if e.kind == ErrorKind::Api && subs.take_fallback() => {
            tracing::warn!(
                error = %e.message,
                request_id = ?e.request_id,
                ids = plan.alerts.len(),
                "alert quotes refused; fetching alert instruments one by one"
            );
            let mut any_ok = false;
            for id in &plan.alerts {
                match fetch_snapshots(api, std::slice::from_ref(id)).await {
                    Ok(one) => {
                        any_ok = true;
                        snapshots.extend(one);
                    }
                    Err(e) if e.kind == ErrorKind::Api => {
                        tracing::warn!(
                            error = %e.message,
                            request_id = ?e.request_id,
                            "ClearStreet refused quotes for an alert instrument; leaving it out for a while"
                        );
                        subs.bench(id);
                    }
                    // Network / 5xx / 429 / 401: stop; the poll's normal error handling applies.
                    Err(e) if plan.views.is_empty() && !any_ok => return Err(e),
                    Err(_) => break,
                }
            }
        }
        Err(e) if !plan.views.is_empty() => {
            tracing::warn!(
                error = %e.message,
                request_id = ?e.request_id,
                ids = plan.alerts.len(),
                "couldn't fetch quotes for alert rules; skipped this poll"
            );
        }
        Err(e) => return Err(e),
    }
    emit(&MarketDataEvent {
        at: Utc::now().to_rfc3339(),
        snapshots,
    });
    Ok(())
}

/// Registers the quote poller on `hub`.
pub fn register_quote_poller(
    hub: &PollerHub,
    api: Arc<dyn ClearStreetApi>,
    subs: Arc<QuoteSubscriptions>,
    emit: MarketDataEmitter,
) {
    let run_once: PollFn = Arc::new(move || {
        let api = api.clone();
        let subs = subs.clone();
        let emit = emit.clone();
        Box::pin(async move { poll_once(api.as_ref(), &subs, &emit).await })
    });
    hub.register(PollerKind::Quotes, QUOTE_INTERVALS, run_once);
}

/// The main window was hidden or shown. While hidden (in tray mode; with tray mode off
/// the poller is paused anyway) only the alerts engine's ids are polled; on show the
/// views' ids poll again at once.
pub fn set_window_hidden(subs: &QuoteSubscriptions, hub: &PollerHub, hidden: bool) {
    hub.set_window_hidden(hidden);
    if subs.set_alerts_only(hidden) && !hidden {
        hub.trigger(PollerKind::Quotes);
    }
}

/// Service behind `set_quote_subscriptions`: validate, update the registry, and poll at
/// once when a new id appeared (so a new view doesn't wait up to 60 s for its first quote).
pub fn set_subscriptions(
    subs: &QuoteSubscriptions,
    hub: &PollerHub,
    owner: &str,
    ids: Vec<String>,
) -> Result<(), AppError> {
    validate_subscription(owner, &ids)?;
    // The alerts and practice engines own their subscriptions (set from Rust); a view
    // can't replace them.
    if BACKGROUND_OWNERS.contains(&owner) {
        let mut details = BTreeMap::new();
        details.insert("owner".to_string(), "This owner is reserved.".to_string());
        return Err(AppError::validation(details));
    }
    if subs.set(owner, ids) {
        hub.trigger(PollerKind::Quotes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::Value;

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::error::ErrorKind;
    use crate::pollers::{HealthEmitter, HealthState, PollerHealth};
    use crate::safety::TradingGuard;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Answers every snapshot call with one spec-example snapshot per requested id,
    /// recording the `instrument_ids` query of each call.
    struct FakeSnapshotApi {
        calls: Mutex<Vec<Vec<String>>>,
        fail: AtomicBool,
        /// A call naming any of these ids is refused with a 400 (like an unknown id).
        bad: Mutex<Vec<String>>,
    }

    impl FakeSnapshotApi {
        fn new() -> Self {
            Self {
                calls: Mutex::new(vec![]),
                fail: AtomicBool::new(false),
                bad: Mutex::new(vec![]),
            }
        }

        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().expect("lock").clone()
        }
    }

    fn example_snapshot() -> Value {
        let path = format!(
            "{}/tests/fixtures/snapshot.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(&path).expect("snapshot fixture");
        let all: serde_json::Map<String, Value> = serde_json::from_str(&text).expect("json");
        let first = all.values().next().expect("an example");
        first["data"][0].clone()
    }

    #[async_trait]
    impl ClearStreetApi for FakeSnapshotApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            assert_eq!(path, SNAPSHOT_PATH);
            let requested: Vec<String> = query
                .iter()
                .find(|(k, _)| *k == "instrument_ids")
                .map(|(_, v)| v.split(',').map(String::from).collect())
                .expect("instrument_ids param");
            self.calls.lock().expect("lock").push(requested.clone());
            if self.fail.load(Ordering::SeqCst) {
                return Err(AppError::network("offline"));
            }
            let bad = self.bad.lock().expect("lock").clone();
            if requested.iter().any(|id| bad.contains(id)) {
                return Err(AppError::api("Invalid instrument id").with_http_status(400));
            }
            let template = example_snapshot();
            let data: Vec<Value> = requested
                .iter()
                .map(|id| {
                    let mut s = template.clone();
                    s["instrument_id"] = Value::from(id.as_str());
                    s
                })
                .collect();
            Ok(Envelope {
                data: Some(Value::from(data)),
                error: None,
                metadata: ResponseMetadata::default(),
                http_status: 200,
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
            unreachable!("the quote poller never sends")
        }
    }

    // ---- subscription set ----

    #[test]
    fn union_merges_owners_and_dedupes() {
        let subs = QuoteSubscriptions::new();
        subs.set("instrument:AAPL", ids(&["AAPL-ID"]));
        subs.set(
            "watchlist:1",
            ids(&["AAPL-ID", "XLE-ID", "TSLA  270115C00250000"]),
        );
        assert_eq!(
            subs.union(),
            ids(&["AAPL-ID", "TSLA  270115C00250000", "XLE-ID"])
        );
        assert_eq!(subs.owners(), ids(&["instrument:AAPL", "watchlist:1"]));
    }

    #[test]
    fn set_replaces_an_owners_ids() {
        let subs = QuoteSubscriptions::new();
        subs.set("ticket", ids(&["A", "B"]));
        subs.set("ticket", ids(&["C"]));
        assert_eq!(subs.union(), ids(&["C"]));
    }

    #[test]
    fn empty_list_removes_the_owner_but_keeps_ids_others_hold() {
        let subs = QuoteSubscriptions::new();
        subs.set("instrument:AAPL", ids(&["AAPL-ID"]));
        subs.set("watchlist:1", ids(&["AAPL-ID", "XLE-ID"]));

        subs.set("watchlist:1", vec![]);
        assert_eq!(subs.owners(), ids(&["instrument:AAPL"]));
        assert_eq!(subs.union(), ids(&["AAPL-ID"]), "AAPL still on screen");

        subs.set("instrument:AAPL", vec![]);
        assert!(subs.owners().is_empty());
        assert!(subs.union().is_empty());

        // Removing an unknown owner is a no-op.
        assert!(!subs.set("nobody", vec![]));
    }

    #[test]
    fn set_reports_whether_a_new_id_joined_the_union() {
        let subs = QuoteSubscriptions::new();
        assert!(subs.set("a", ids(&["X"])));
        assert!(!subs.set("b", ids(&["X"])), "X already polled");
        assert!(subs.set("b", ids(&["X", "Y"])));
        assert!(!subs.set("a", vec![]));
    }

    #[test]
    fn osi_symbols_are_kept_byte_for_byte() {
        let subs = QuoteSubscriptions::new();
        subs.set("chain", ids(&["TSLA  270115C00250000"]));
        assert_eq!(subs.union()[0], "TSLA  270115C00250000");
    }

    #[test]
    fn validation_rejects_blank_owner_and_blank_ids() {
        assert!(validate_subscription("ticket", &ids(&["A"])).is_ok());
        assert!(
            validate_subscription("ticket", &[]).is_ok(),
            "empty = remove"
        );

        let err = validate_subscription("  ", &ids(&["A"])).expect_err("blank owner");
        assert_eq!(err.kind, ErrorKind::Validation);
        let err = validate_subscription("ticket", &ids(&["A", " "])).expect_err("blank id");
        assert_eq!(err.kind, ErrorKind::Validation);
    }

    // ---- fetching ----

    #[tokio::test]
    async fn fetch_chunks_at_100_ids() {
        let api = FakeSnapshotApi::new();
        let all: Vec<String> = (0..250).map(|i| format!("id-{i:03}")).collect();
        let got = fetch_snapshots(&api, &all).await.expect("ok");

        let calls = api.calls();
        assert_eq!(
            calls.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![100, 100, 50]
        );
        assert_eq!(calls.concat(), all, "every id once, in order");
        assert_eq!(got.len(), 250);
        assert_eq!(got[249].instrument_id, "id-249");
    }

    #[tokio::test]
    async fn fetch_exactly_100_is_one_call_and_duplicates_collapse() {
        let api = FakeSnapshotApi::new();
        let mut all: Vec<String> = (0..100).map(|i| format!("id-{i}")).collect();
        all.extend(ids(&["id-0", "id-1"]));
        fetch_snapshots(&api, &all).await.expect("ok");
        assert_eq!(api.calls().len(), 1);
        assert_eq!(api.calls()[0].len(), 100);
    }

    #[tokio::test]
    async fn no_call_and_no_event_when_nothing_is_subscribed() {
        let api = FakeSnapshotApi::new();
        let subs = QuoteSubscriptions::new();
        let events = Arc::new(Mutex::new(Vec::<MarketDataEvent>::new()));
        let seen = events.clone();
        let emit: MarketDataEmitter = Arc::new(move |e| seen.lock().expect("lock").push(e.clone()));

        poll_once(&api, &subs, &emit).await.expect("ok");
        assert!(api.calls().is_empty());
        assert!(events.lock().expect("lock").is_empty());

        assert!(fetch_snapshots(&api, &[]).await.expect("ok").is_empty());
        assert!(api.calls().is_empty());
    }

    #[test]
    fn event_serialises_camel_case_wrapper_with_snake_case_snapshots() {
        let snap: MarketDataSnapshot = serde_json::from_value(example_snapshot()).expect("s");
        let v = serde_json::to_value(MarketDataEvent {
            at: "2026-12-05T15:00:00+00:00".into(),
            snapshots: vec![snap],
        })
        .expect("ser");
        assert_eq!(v["at"], "2026-12-05T15:00:00+00:00");
        assert!(v["snapshots"][0]["instrument_id"].is_string());
        assert!(
            v["snapshots"][0]["last_quote"]["bid"].is_string(),
            "price as string"
        );
        assert!(v["snapshots"][0]["session"]["change_percent"].is_string());
    }

    // ---- poller cadence ----

    struct Harness {
        hub: Arc<PollerHub>,
        api: Arc<FakeSnapshotApi>,
        subs: Arc<QuoteSubscriptions>,
        events: Arc<Mutex<Vec<MarketDataEvent>>>,
        health: Arc<Mutex<Vec<PollerHealth>>>,
    }

    fn harness(market_open: bool) -> Harness {
        let health = Arc::new(Mutex::new(Vec::new()));
        let seen_health = health.clone();
        let health_emit: HealthEmitter =
            Arc::new(move |h| seen_health.lock().expect("lock").push(h.clone()));
        let hub = Arc::new(PollerHub::new(health_emit));
        hub.set_market_open(market_open);
        let api = Arc::new(FakeSnapshotApi::new());
        let subs = Arc::new(QuoteSubscriptions::new());
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        register_quote_poller(
            &hub,
            api.clone(),
            subs.clone(),
            Arc::new(move |e| seen.lock().expect("lock").push(e.clone())),
        );
        Harness {
            hub,
            api,
            subs,
            events,
            health,
        }
    }

    async fn advance(dur: Duration) {
        tokio::time::advance(dur).await;
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }

    fn event_count(h: &Harness) -> usize {
        h.events.lock().expect("lock").len()
    }

    #[test]
    fn open_interval_is_3s_within_the_allowed_range_and_closed_is_60s() {
        assert_eq!(QUOTE_INTERVALS.open, Duration::from_secs(3));
        assert_eq!(QUOTE_INTERVALS.closed, Duration::from_secs(60));
        assert!(QUOTE_OPEN_INTERVAL >= QUOTE_OPEN_INTERVAL_MIN);
        assert!(QUOTE_OPEN_INTERVAL <= QUOTE_OPEN_INTERVAL_MAX);
    }

    #[tokio::test(start_paused = true)]
    async fn polls_every_3s_while_open() {
        let h = harness(true);
        h.subs.set("instrument:AAPL", ids(&["AAPL-ID"]));
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1, "first poll runs immediately");

        advance(Duration::from_secs(2)).await;
        assert_eq!(event_count(&h), 1);
        advance(Duration::from_secs(1)).await;
        assert_eq!(event_count(&h), 2);
        advance(Duration::from_secs(3)).await;
        assert_eq!(event_count(&h), 3);

        let events = h.events.lock().expect("lock");
        assert_eq!(events[2].snapshots[0].instrument_id, "AAPL-ID");
        drop(events);
        assert!(
            h.health
                .lock()
                .expect("lock")
                .iter()
                .all(|e| e.poller == PollerKind::Quotes && e.state == HealthState::Ok)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn polls_every_60s_while_closed() {
        let h = harness(false);
        h.subs.set("instrument:AAPL", ids(&["AAPL-ID"]));
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1);

        advance(Duration::from_secs(59)).await;
        assert_eq!(event_count(&h), 1);
        advance(Duration::from_secs(1)).await;
        assert_eq!(event_count(&h), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn idle_poller_makes_no_calls_and_a_new_subscription_polls_at_once() {
        let h = harness(false);
        advance(Duration::from_secs(600)).await;
        assert!(h.api.calls().is_empty(), "nothing subscribed → no API call");
        assert_eq!(event_count(&h), 0);

        set_subscriptions(&h.subs, &h.hub, "instrument:AAPL", ids(&["AAPL-ID"])).expect("ok");
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1, "no 60 s wait for the first quote");

        // Same id from a second owner: no extra poll.
        set_subscriptions(&h.subs, &h.hub, "watchlist:1", ids(&["AAPL-ID"])).expect("ok");
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1);

        // Leaving every view stops the API calls.
        set_subscriptions(&h.subs, &h.hub, "instrument:AAPL", vec![]).expect("ok");
        set_subscriptions(&h.subs, &h.hub, "watchlist:1", vec![]).expect("ok");
        let calls_before = h.api.calls().len();
        advance(Duration::from_secs(600)).await;
        assert_eq!(h.api.calls().len(), calls_before);

        // The alerts engine's owner can't be set or cleared from the UI.
        h.subs.set(crate::alerts::QUOTE_OWNER, ids(&["AAPL-ID"]));
        let err = set_subscriptions(&h.subs, &h.hub, crate::alerts::QUOTE_OWNER, vec![])
            .expect_err("reserved owner");
        assert_eq!(err.kind, crate::error::ErrorKind::Validation);
        assert_eq!(h.subs.union(), ids(&["AAPL-ID"]));
    }

    #[tokio::test(start_paused = true)]
    async fn errors_back_off_and_recovery_resumes_the_3s_cadence() {
        let h = harness(true);
        h.subs.set("ticket", ids(&["AAPL-ID"]));
        h.api.fail.store(true, Ordering::SeqCst);
        advance(Duration::ZERO).await;
        assert_eq!(h.api.calls().len(), 1);
        assert_eq!(event_count(&h), 0, "failed poll emits nothing");
        let last = h.health.lock().expect("lock").last().cloned().expect("h");
        assert_eq!(last.state, HealthState::BackingOff);

        // 3 s × 2 = 6 s after one failure.
        advance(Duration::from_secs(5)).await;
        assert_eq!(h.api.calls().len(), 1);
        advance(Duration::from_secs(1)).await;
        assert_eq!(h.api.calls().len(), 2);

        // Second failure → 12 s.
        h.api.fail.store(false, Ordering::SeqCst);
        advance(Duration::from_secs(11)).await;
        assert_eq!(h.api.calls().len(), 2);
        advance(Duration::from_secs(1)).await;
        assert_eq!(h.api.calls().len(), 3);
        assert_eq!(event_count(&h), 1);

        // Recovered: back to every 3 s.
        advance(Duration::from_secs(3)).await;
        assert_eq!(event_count(&h), 2);
    }

    // ---- alerts owner and tray mode ----

    const ALERTS: &str = crate::alerts::QUOTE_OWNER;

    #[test]
    fn plan_keeps_alert_only_ids_apart_and_skips_views_while_alerts_only() {
        let subs = QuoteSubscriptions::new();
        subs.set("watchlist:1", ids(&["A", "B"]));
        subs.set(ALERTS, ids(&["B", "C"]));
        assert_eq!(
            subs.plan(),
            PollPlan {
                views: ids(&["A", "B"]),
                alerts: ids(&["C"]),
            },
            "B is fetched with the views, C on its own"
        );

        assert!(subs.set_alerts_only(true));
        assert!(!subs.set_alerts_only(true), "no change");
        assert_eq!(
            subs.plan(),
            PollPlan {
                views: vec![],
                alerts: ids(&["B", "C"]),
            }
        );
        assert_eq!(
            subs.owners(),
            ids(&[ALERTS, "watchlist:1"]),
            "views stay registered"
        );

        assert!(subs.set_alerts_only(false));
        assert_eq!(subs.plan().views, ids(&["A", "B"]));
    }

    /// N2-02: the practice engine's owner polls in the background list (also while the
    /// window is hidden) and can't be set from the UI.
    #[test]
    fn paper_owner_is_a_reserved_background_owner() {
        let subs = QuoteSubscriptions::new();
        let quiet: HealthEmitter = Arc::new(|_| {});
        let hub = PollerHub::new_paused(quiet);
        subs.set("watchlist:1", ids(&["A"]));
        subs.set(ALERTS, ids(&["C"]));
        subs.set(crate::paper::engine::QUOTE_OWNER, ids(&["A", "P"]));
        assert_eq!(
            subs.plan(),
            PollPlan {
                views: ids(&["A"]),
                alerts: ids(&["C", "P"]),
            }
        );
        subs.set_alerts_only(true);
        assert_eq!(subs.plan().alerts, ids(&["A", "C", "P"]));
        let err = set_subscriptions(&subs, &hub, crate::paper::engine::QUOTE_OWNER, vec![])
            .expect_err("reserved");
        assert_eq!(err.kind, crate::error::ErrorKind::Validation);
        assert!(subs.union().contains(&"P".to_string()));
    }

    fn recorder() -> (MarketDataEmitter, Arc<Mutex<Vec<MarketDataEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::<MarketDataEvent>::new()));
        let seen = events.clone();
        let emit: MarketDataEmitter = Arc::new(move |e| seen.lock().expect("lock").push(e.clone()));
        (emit, events)
    }

    fn last_ids(events: &Arc<Mutex<Vec<MarketDataEvent>>>) -> Vec<String> {
        events
            .lock()
            .expect("lock")
            .last()
            .expect("event")
            .snapshots
            .iter()
            .map(|s| s.instrument_id.clone())
            .collect()
    }

    #[tokio::test]
    async fn a_refused_alert_id_is_found_benched_and_the_other_alerts_keep_working() {
        let api = FakeSnapshotApi::new();
        api.bad.lock().expect("lock").push("BAD".into());
        let subs = QuoteSubscriptions::new();
        subs.set("watchlist:1", ids(&["A"]));
        subs.set(ALERTS, ids(&["BAD", "C"]));
        let (emit, events) = recorder();

        // Poll 1: the alerts chunk is refused → one by one: C works, BAD is benched.
        poll_once(&api, &subs, &emit).await.expect("poll");
        assert_eq!(
            api.calls(),
            vec![ids(&["A"]), ids(&["BAD", "C"]), ids(&["BAD"]), ids(&["C"])]
        );
        assert_eq!(last_ids(&events), ids(&["A", "C"]));
        assert_eq!(subs.unquotable_alert_ids(), ["BAD".to_string()].into());

        // Following polls leave BAD out until its bench runs out.
        for _ in 1..ALERT_BENCH_POLLS {
            poll_once(&api, &subs, &emit).await.expect("poll");
            assert_eq!(api.calls().last(), Some(&ids(&["C"])));
        }
        // Bench over: BAD is tried again in the chunk, refused, and benched again.
        poll_once(&api, &subs, &emit).await.expect("poll");
        let calls = api.calls();
        assert_eq!(
            calls[calls.len() - 3..],
            [ids(&["BAD", "C"]), ids(&["BAD"]), ids(&["C"])]
        );
        assert_eq!(last_ids(&events), ids(&["A", "C"]));

        // Unsubscribing forgets the bench.
        subs.set(ALERTS, ids(&["C"]));
        poll_once(&api, &subs, &emit).await.expect("poll");
        assert!(subs.unquotable_alert_ids().is_empty());
    }

    #[tokio::test]
    async fn one_by_one_fallback_runs_at_most_once_every_n_polls() {
        let api = FakeSnapshotApi::new();
        let subs = QuoteSubscriptions::new();
        subs.set("watchlist:1", ids(&["A"]));
        subs.set(ALERTS, ids(&["C"]));
        let (emit, _) = recorder();
        poll_once(&api, &subs, &emit).await.expect("poll 1");

        // Now the whole chunk is refused but each id on its own works (e.g. a transient
        // refusal): the first refusal falls back, the next ones within N polls don't.
        api.bad.lock().expect("lock").push("C".into());
        let before = api.calls().len();
        poll_once(&api, &subs, &emit).await.expect("poll 2");
        assert_eq!(api.calls().len() - before, 3, "views, chunk, single");
        assert_eq!(subs.unquotable_alert_ids(), ["C".to_string()].into());
        subs.set(ALERTS, ids(&["D"]));
        api.bad.lock().expect("lock").push("D".into());
        let before = api.calls().len();
        poll_once(&api, &subs, &emit).await.expect("poll 3");
        assert_eq!(api.calls().len() - before, 2, "no fallback within N polls");
    }

    #[tokio::test]
    async fn alert_only_network_failure_backs_off_without_single_fetches() {
        let api = FakeSnapshotApi::new();
        api.fail.store(true, Ordering::SeqCst);
        let subs = QuoteSubscriptions::new();
        subs.set(ALERTS, ids(&["C", "D"]));
        let (emit, _) = recorder();
        let err = poll_once(&api, &subs, &emit).await.expect_err("fails");
        assert_eq!(err.kind, ErrorKind::Network);
        assert_eq!(api.calls(), vec![ids(&["C", "D"])]);
        assert!(subs.unquotable_alert_ids().is_empty());
    }

    #[tokio::test]
    async fn a_refused_alerts_chunk_without_fallback_still_emits_the_views() {
        let api = FakeSnapshotApi::new();
        api.bad
            .lock()
            .expect("lock")
            .extend(["C".to_string(), "E".to_string()]);
        let subs = QuoteSubscriptions::new();
        subs.set("watchlist:1", ids(&["A"]));
        subs.set(ALERTS, ids(&["C"]));
        let (emit, events) = recorder();
        poll_once(&api, &subs, &emit)
            .await
            .expect("poll 1 falls back");
        assert_eq!(last_ids(&events), ids(&["A"]));

        // Another refused alert id within the fallback window: logged and skipped.
        subs.set(ALERTS, ids(&["E"]));
        poll_once(&api, &subs, &emit)
            .await
            .expect("views still polled");
        assert_eq!(api.calls().last(), Some(&ids(&["E"])));
        assert_eq!(last_ids(&events), ids(&["A"]));
    }

    #[tokio::test(start_paused = true)]
    async fn hidden_to_tray_polls_only_alert_ids_and_showing_resumes_views_at_once() {
        let h = harness(false);
        h.hub.set_tray_mode(true);
        h.subs.set("watchlist:1", ids(&["A"]));
        h.subs.set(ALERTS, ids(&["C"]));
        advance(Duration::ZERO).await;
        assert_eq!(h.api.calls(), vec![ids(&["A"]), ids(&["C"])]);

        set_window_hidden(&h.subs, &h.hub, true);
        assert_eq!(
            h.hub.is_paused(PollerKind::Quotes),
            Some(false),
            "tray mode keeps polling"
        );
        advance(Duration::from_secs(60)).await;
        assert_eq!(
            h.api.calls().last(),
            Some(&ids(&["C"])),
            "only the alert id"
        );
        assert_eq!(h.api.calls().len(), 3);

        // Shown again: the views poll at once, no 60 s wait.
        set_window_hidden(&h.subs, &h.hub, false);
        advance(Duration::ZERO).await;
        let calls = h.api.calls();
        assert_eq!(calls.len(), 5);
        assert_eq!(calls[3..], [ids(&["A"]), ids(&["C"])]);
    }

    #[test]
    fn set_subscriptions_validates_before_touching_the_registry() {
        let hub = PollerHub::new(Arc::new(|_| {}));
        let subs = QuoteSubscriptions::new();
        assert!(set_subscriptions(&subs, &hub, "", ids(&["A"])).is_err());
        assert!(subs.union().is_empty());
    }
}
