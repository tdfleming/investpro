//! Orders poller (docs/PLAN.md §11, docs/TASKS.md P3-08).
//!
//! Polls the selected account's open orders (`GET …/orders?status=<open set>`) and today's
//! fills (`GET …/executions?from=<New York midnight>`), and emits `order-update`. Runs
//! every 2 s while the account has open orders, else every 30 s, whatever the market
//! state. **Read-only**: it only ever calls `get_json`; submitting, replacing and
//! cancelling live in `safety/` (CLAUDE.md rule 4).
//!
//! Also holds the read service behind `list_orders` (`fetch_orders_page`), so the poller
//! and the command share one definition of "open" and "today".

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, SecondsFormat, TimeZone, Utc};
use serde::Serialize;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{Execution, Order};
use crate::clearstreet::pagination::fetch_all;
use crate::commands::accounts::{MAX_PAGE_SIZE, new_york_date};
use crate::db::{self, Db, UnknownState};
use crate::error::AppError;
use crate::pollers::portfolio::SelectedAccount;
use crate::pollers::{CadenceFn, Intervals, PollFn, PollerHub, PollerKind};

/// Interval while the account has at least one open order (PLAN.md §11).
pub const ORDERS_ACTIVE_INTERVAL: Duration = Duration::from_secs(2);
/// Interval when there are no open orders (PLAN.md §11), market open or closed.
pub const ORDERS_IDLE_INTERVAL: Duration = Duration::from_secs(30);

/// Base intervals; [`OrdersCadence`] overrides them with 2 s while orders are open.
pub const ORDERS_INTERVALS: Intervals = Intervals::fixed(ORDERS_IDLE_INTERVAL);

/// The "open" statuses of IPC.md `list_orders` (same set as `OrderStatus::is_open`), as
/// sent in the `status` query parameter.
pub const OPEN_STATUSES: [&str; 7] = [
    "PENDING_NEW",
    "QUEUED",
    "PENDING_TRIGGER",
    "NEW",
    "PARTIALLY_FILLED",
    "PENDING_CANCEL",
    "PENDING_REPLACE",
];

/// Page size of one `list_orders` page (the UI pages through "All orders").
pub const ORDERS_PAGE_SIZE: u32 = 100;

/// State of a local unknown-outcome row as carried by `order-update` (IPC.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownCheckState {
    Checking,
    Found,
    NotFound,
}

/// One entry of `order-update.unknown`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnknownOrderStatus {
    pub client_order_id: String,
    pub state: UnknownCheckState,
}

/// Payload of the `order-update` Tauri event (docs/IPC.md § Events). API objects keep
/// their snake_case field names and decimal strings.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderUpdateEvent {
    pub at: String,
    /// The account these orders belong to, so the UI can key its cache per account even
    /// when `open` is empty.
    pub account_id: i64,
    pub open: Vec<Order>,
    pub recent_executions: Vec<Execution>,
    pub unknown: Vec<UnknownOrderStatus>,
}

pub type OrderUpdateEmitter = Arc<dyn Fn(&OrderUpdateEvent) + Send + Sync>;

/// Future returned by an [`UnknownSource`].
pub type UnknownFuture =
    Pin<Box<dyn Future<Output = Result<Vec<UnknownOrderStatus>, AppError>> + Send>>;

/// Reads the account's unknown-outcome rows (SQLite `unknown_orders`, SAFETY.md §5). The
/// production source runs the blocking query on a blocking thread.
pub type UnknownSource = Arc<dyn Fn(i64) -> UnknownFuture + Send + Sync>;

/// An [`UnknownSource`] that always returns nothing (tests, or before P3-07 exists).
pub fn no_unknown_orders() -> UnknownSource {
    Arc::new(|_| Box::pin(async { Ok(vec![]) }))
}

/// The production [`UnknownSource`]: the account's `checking` / `found` / `not_found` rows
/// from SQLite, read on a blocking thread so the async runtime never blocks.
pub fn unknown_from_db(db: Arc<Db>) -> UnknownSource {
    Arc::new(move |account_id| {
        let db = db.clone();
        Box::pin(async move {
            let rows = tokio::task::spawn_blocking(move || {
                db::list_unknown_orders(
                    &db,
                    &[
                        UnknownState::Checking,
                        UnknownState::Found,
                        UnknownState::NotFound,
                    ],
                )
            })
            .await
            .map_err(|e| AppError::internal(format!("Unknown-order lookup failed: {e}")))??;
            Ok(rows
                .into_iter()
                .filter(|r| r.account_id == account_id)
                .filter_map(|r| {
                    let state = match r.state {
                        UnknownState::Checking => UnknownCheckState::Checking,
                        UnknownState::Found => UnknownCheckState::Found,
                        UnknownState::NotFound => UnknownCheckState::NotFound,
                        UnknownState::Dismissed | UnknownState::Resubmitted => return None,
                    };
                    Some(UnknownOrderStatus {
                        client_order_id: r.client_order_id,
                        state,
                    })
                })
                .collect())
        })
    })
}

/// Remembers whether the last poll saw open orders, and turns that into the poller's
/// cadence: 2 s while any are open, otherwise the 30 s base.
#[derive(Debug, Default)]
pub struct OrdersCadence {
    has_open: AtomicBool,
}

impl OrdersCadence {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_has_open(&self, has_open: bool) {
        self.has_open.store(has_open, Ordering::SeqCst);
    }

    pub fn has_open(&self) -> bool {
        self.has_open.load(Ordering::SeqCst)
    }

    pub fn interval(&self) -> Duration {
        if self.has_open() {
            ORDERS_ACTIVE_INTERVAL
        } else {
            ORDERS_IDLE_INTERVAL
        }
    }
}

/// `filter.status` of `list_orders` (IPC.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderListStatus {
    Open,
    Today,
    All,
}

impl OrderListStatus {
    /// Parses the IPC value; missing means `all`. Anything else is a `validation` error on
    /// the `status` field.
    pub fn parse(value: Option<&str>) -> Result<Self, AppError> {
        match value {
            None | Some("all") => Ok(Self::All),
            Some("open") => Ok(Self::Open),
            Some("today") => Ok(Self::Today),
            Some(_) => {
                let mut details = std::collections::BTreeMap::new();
                details.insert(
                    "status".to_string(),
                    "Choose open, today or all.".to_string(),
                );
                Err(AppError::validation(details))
            }
        }
    }
}

/// Return type of `list_orders` (docs/IPC.md).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderPage {
    pub items: Vec<Order>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_page_token: Option<String>,
}

/// Start of the current New York trading day (00:00 America/New_York) as a UTC instant.
pub fn new_york_midnight_utc(now: DateTime<Utc>) -> DateTime<Utc> {
    let date = new_york_date(now);
    midnight_for(date).unwrap_or(now)
}

fn midnight_for(date: NaiveDate) -> Option<DateTime<Utc>> {
    let base = Utc.from_utc_datetime(&date.and_hms_opt(0, 0, 0)?);
    // New York is UTC-4 (EDT) or UTC-5 (EST); pick the offset at which the day starts.
    [4, 5].into_iter().find_map(|h| {
        let candidate = base + chrono::Duration::hours(h);
        let starts_day = new_york_date(candidate) == date
            && new_york_date(candidate - chrono::Duration::seconds(1)) != date;
        starts_day.then_some(candidate)
    })
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn orders_path(account_id: i64) -> String {
    format!("/v1/accounts/{account_id}/orders")
}

/// Every open order of the account (all pages). The API filters by `status`; the result
/// is filtered again locally so a server that ignores the filter can't leak closed orders
/// into the open list.
pub async fn fetch_open_orders(
    api: &dyn ClearStreetApi,
    account_id: i64,
) -> Result<Vec<Order>, AppError> {
    let orders: Vec<Order> = fetch_all(
        api,
        &orders_path(account_id),
        &[("status", OPEN_STATUSES.join(","))],
        MAX_PAGE_SIZE,
    )
    .await?;
    Ok(orders.into_iter().filter(|o| o.status.is_open()).collect())
}

/// Every fill of the account since New York midnight (all pages), newest first.
pub async fn fetch_today_executions(
    api: &dyn ClearStreetApi,
    account_id: i64,
    now: DateTime<Utc>,
) -> Result<Vec<Execution>, AppError> {
    let from = new_york_midnight_utc(now);
    let mut execs: Vec<Execution> = fetch_all(
        api,
        &format!("/v1/accounts/{account_id}/executions"),
        &[("from", rfc3339(from))],
        MAX_PAGE_SIZE,
    )
    .await?;
    execs.retain(|e| e.transaction_time >= from);
    execs.sort_by_key(|e| std::cmp::Reverse(e.transaction_time));
    Ok(execs)
}

/// One page of `GET …/orders` for `list_orders`. `open` filters by the open statuses,
/// `today` from New York midnight, `all` sends no filter.
pub async fn fetch_orders_page(
    api: &dyn ClearStreetApi,
    account_id: i64,
    status: OrderListStatus,
    page_token: Option<String>,
    now: DateTime<Utc>,
) -> Result<OrderPage, AppError> {
    let mut query: Vec<(&str, String)> = match status {
        OrderListStatus::Open => vec![("status", OPEN_STATUSES.join(","))],
        OrderListStatus::Today => vec![("from", rfc3339(new_york_midnight_utc(now)))],
        OrderListStatus::All => vec![],
    };
    match page_token.filter(|t| !t.is_empty()) {
        Some(t) => query.push(("page_token", t)),
        None => query.push(("page_size", ORDERS_PAGE_SIZE.to_string())),
    }
    let env = api.get_json(&orders_path(account_id), &query).await?;
    let mut items: Vec<Order> = match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => vec![],
    };
    if status == OrderListStatus::Open {
        items.retain(|o| o.status.is_open());
    }
    Ok(OrderPage {
        items,
        next_page_token: env.metadata.next_page_token.filter(|t| !t.is_empty()),
    })
}

/// One poll: open orders, today's fills and unknown rows for the selected account, then
/// `order-update`. Updates `cadence` from the open orders. Skips the emit when nothing is
/// selected, or when the account changed while the requests were in flight.
pub async fn poll_once(
    api: &dyn ClearStreetApi,
    selected: &SelectedAccount,
    unknown: &UnknownSource,
    cadence: &OrdersCadence,
    emit: &OrderUpdateEmitter,
) -> Result<(), AppError> {
    let Some(account_id) = selected() else {
        cadence.set_has_open(false);
        return Ok(());
    };
    let now = Utc::now();
    let (open, recent_executions, unknown_rows) = tokio::try_join!(
        fetch_open_orders(api, account_id),
        fetch_today_executions(api, account_id, now),
        unknown(account_id),
    )?;
    if selected() != Some(account_id) {
        return Ok(());
    }
    cadence.set_has_open(!open.is_empty());
    emit(&OrderUpdateEvent {
        at: now.to_rfc3339(),
        account_id,
        open,
        recent_executions,
        unknown: unknown_rows,
    });
    Ok(())
}

/// Registers the orders poller on `hub` and returns its cadence state.
pub fn register_orders_poller(
    hub: &PollerHub,
    api: Arc<dyn ClearStreetApi>,
    selected: SelectedAccount,
    unknown: UnknownSource,
    emit: OrderUpdateEmitter,
) -> Arc<OrdersCadence> {
    let cadence = Arc::new(OrdersCadence::new());
    let poll_cadence = cadence.clone();
    let run_once: PollFn = Arc::new(move || {
        let api = api.clone();
        let selected = selected.clone();
        let unknown = unknown.clone();
        let cadence = poll_cadence.clone();
        let emit = emit.clone();
        Box::pin(async move { poll_once(api.as_ref(), &selected, &unknown, &cadence, &emit).await })
    });
    let read_cadence = cadence.clone();
    let cadence_fn: CadenceFn = Arc::new(move || Some(read_cadence.interval()));
    hub.register_with_cadence(
        PollerKind::Orders,
        ORDERS_INTERVALS,
        Some(cadence_fn),
        run_once,
    );
    cadence
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicI64};

    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::{Value, json};

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::clearstreet::models::OrderStatus;
    use crate::commands::accounts::tests::fixture;
    use crate::pollers::{HealthEmitter, HealthState, PollerHealth};
    use crate::safety::TradingGuard;

    type Call = (String, Vec<(String, String)>);

    /// Serves orders/executions for any account. `open` controls whether the open-orders
    /// call returns orders; `fail` makes every call a network error. Records every GET,
    /// and panics on any send (the poller must never send).
    struct FakeOrdersApi {
        calls: Mutex<Vec<Call>>,
        open: AtomicBool,
        fail: AtomicBool,
        orders: Mutex<Value>,
        executions: Mutex<Value>,
    }

    impl FakeOrdersApi {
        fn new(open: bool) -> Self {
            Self {
                calls: Mutex::new(vec![]),
                open: AtomicBool::new(open),
                fail: AtomicBool::new(false),
                orders: Mutex::new(fixture("orders", "ListOfOrders")),
                executions: Mutex::new(json!([])),
            }
        }

        fn calls_for(&self, suffix: &str) -> usize {
            self.calls
                .lock()
                .expect("lock")
                .iter()
                .filter(|(p, _)| p.ends_with(suffix))
                .count()
        }

        fn last_query(&self, suffix: &str) -> Vec<(String, String)> {
            self.calls
                .lock()
                .expect("lock")
                .iter()
                .rev()
                .find(|(p, _)| p.ends_with(suffix))
                .map(|(_, q)| q.clone())
                .expect("call")
        }
    }

    #[async_trait]
    impl ClearStreetApi for FakeOrdersApi {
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
            if self.fail.load(Ordering::SeqCst) {
                return Err(AppError::network("offline"));
            }
            let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
            let id: i64 = segs[2].parse().expect("account id");
            let data = match segs[3] {
                "orders" => {
                    if self.open.load(Ordering::SeqCst) {
                        let mut list = self.orders.lock().expect("lock").clone();
                        for o in list.as_array_mut().expect("array") {
                            o["account_id"] = Value::from(id);
                        }
                        list
                    } else {
                        json!([])
                    }
                }
                "executions" => self.executions.lock().expect("lock").clone(),
                other => panic!("unexpected path segment {other}"),
            };
            Ok(Envelope {
                data: Some(data),
                error: None,
                metadata: ResponseMetadata::default(),
                http_status: 200,
            })
        }

        async fn send_json(
            &self,
            method: Method,
            path: &str,
            _: Option<Value>,
            _: Option<&TradingGuard>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            panic!("the orders poller must never send ({method} {path})")
        }
    }

    struct Harness {
        hub: Arc<PollerHub>,
        api: Arc<FakeOrdersApi>,
        account: Arc<AtomicI64>,
        cadence: Arc<OrdersCadence>,
        events: Arc<Mutex<Vec<OrderUpdateEvent>>>,
        health: Arc<Mutex<Vec<PollerHealth>>>,
    }

    fn harness(open: bool, market_open: bool) -> Harness {
        let health = Arc::new(Mutex::new(Vec::new()));
        let seen_health = health.clone();
        let health_emit: HealthEmitter =
            Arc::new(move |h| seen_health.lock().expect("lock").push(h.clone()));
        let hub = Arc::new(PollerHub::new(health_emit));
        hub.set_market_open(market_open);

        let api = Arc::new(FakeOrdersApi::new(open));
        let account = Arc::new(AtomicI64::new(19816));
        let sel = account.clone();
        let selected: SelectedAccount = Arc::new(move || {
            let id = sel.load(Ordering::SeqCst);
            (id != 0).then_some(id)
        });
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let cadence = register_orders_poller(
            &hub,
            api.clone(),
            selected,
            no_unknown_orders(),
            Arc::new(move |ev| seen.lock().expect("lock").push(ev.clone())),
        );
        Harness {
            hub,
            api,
            account,
            cadence,
            events,
            health,
        }
    }

    async fn advance(dur: Duration) {
        tokio::time::advance(dur).await;
        // Let the poll's concurrent fetches and the emit finish.
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
    }

    fn event_count(h: &Harness) -> usize {
        h.events.lock().expect("lock").len()
    }

    #[tokio::test(start_paused = true)]
    async fn emits_every_2s_while_open_orders_exist() {
        let h = harness(true, false);
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1, "first poll runs immediately");
        assert!(h.cadence.has_open());

        advance(Duration::from_millis(1999)).await;
        assert_eq!(event_count(&h), 1);
        advance(Duration::from_millis(1)).await;
        assert_eq!(event_count(&h), 2);
        advance(Duration::from_secs(2)).await;
        assert_eq!(event_count(&h), 3);
        advance(Duration::from_secs(2)).await;
        assert_eq!(event_count(&h), 4);

        assert_eq!(h.api.calls_for("/orders"), 4);
        assert_eq!(h.api.calls_for("/executions"), 4);

        let events = h.events.lock().expect("lock");
        let last = events.last().expect("event");
        assert_eq!(last.account_id, 19816);
        // The fixture has one PARTIALLY_FILLED and one FILLED order; only the open one
        // reaches `open`.
        assert_eq!(last.open.len(), 1);
        assert_eq!(last.open[0].status, OrderStatus::PartiallyFilled);
        drop(events);

        let health = h.health.lock().expect("lock");
        assert!(
            health
                .iter()
                .all(|e| e.poller == PollerKind::Orders && e.state == HealthState::Ok)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn emits_every_30s_without_open_orders_open_or_closed_market() {
        for market_open in [false, true] {
            let h = harness(false, market_open);
            advance(Duration::ZERO).await;
            assert_eq!(event_count(&h), 1);
            assert!(!h.cadence.has_open());
            assert!(h.events.lock().expect("lock")[0].open.is_empty());

            advance(Duration::from_secs(29)).await;
            assert_eq!(event_count(&h), 1, "no poll before 30 s");
            advance(Duration::from_secs(1)).await;
            assert_eq!(event_count(&h), 2);
            advance(Duration::from_secs(30)).await;
            assert_eq!(event_count(&h), 3);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn switches_between_2s_and_30s_as_orders_open_and_close() {
        let h = harness(false, true);
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1);

        // An order is submitted elsewhere; the next 30 s poll sees it and speeds up.
        h.api.open.store(true, Ordering::SeqCst);
        advance(Duration::from_secs(30)).await;
        assert_eq!(event_count(&h), 2);
        advance(Duration::from_secs(2)).await;
        assert_eq!(event_count(&h), 3);

        // The order fills; after the next 2 s poll the cadence drops back to 30 s.
        h.api.open.store(false, Ordering::SeqCst);
        advance(Duration::from_secs(2)).await;
        assert_eq!(event_count(&h), 4);
        assert!(!h.cadence.has_open());
        advance(Duration::from_secs(29)).await;
        assert_eq!(event_count(&h), 4);
        advance(Duration::from_secs(1)).await;
        assert_eq!(event_count(&h), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn trigger_polls_at_once_for_a_new_account() {
        let h = harness(false, false);
        advance(Duration::ZERO).await;
        h.account.store(22070, Ordering::SeqCst);
        h.hub.trigger_all();
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 2);
        assert_eq!(h.events.lock().expect("lock")[1].account_id, 22070);
        assert_eq!(h.api.calls_for("/v1/accounts/22070/orders"), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn errors_back_off_from_the_current_cadence_and_emit_nothing() {
        let h = harness(true, true);
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1);

        h.api.fail.store(true, Ordering::SeqCst);
        advance(Duration::from_secs(2)).await;
        assert_eq!(event_count(&h), 1, "failed poll emits nothing");
        let last = h.health.lock().expect("lock").last().cloned().expect("h");
        assert_eq!(last.state, HealthState::BackingOff);

        // Backoff doubles the 2 s cadence to 4 s; recovery emits again.
        h.api.fail.store(false, Ordering::SeqCst);
        advance(Duration::from_secs(2)).await;
        assert_eq!(event_count(&h), 1);
        advance(Duration::from_secs(2)).await;
        assert_eq!(event_count(&h), 2);
    }

    #[tokio::test]
    async fn open_orders_query_uses_open_status_set_and_never_sends() {
        let api = FakeOrdersApi::new(true);
        let orders = fetch_open_orders(&api, 19816).await.expect("orders");
        assert!(orders.iter().all(|o| o.status.is_open()));
        let q = api.last_query("/orders");
        assert!(q.contains(&("status".to_string(), OPEN_STATUSES.join(","))));
        assert!(q.contains(&("page_size".to_string(), "1000".to_string())));
    }

    #[test]
    fn open_statuses_match_order_status_is_open() {
        for s in OPEN_STATUSES {
            let status: OrderStatus = serde_json::from_value(json!(s)).expect("status");
            assert!(status.is_open(), "{s}");
            assert_ne!(status, OrderStatus::Other, "{s}");
        }
        let open_count = [
            "PENDING_NEW",
            "QUEUED",
            "PENDING_TRIGGER",
            "NEW",
            "PARTIALLY_FILLED",
            "FILLED",
            "CANCELED",
            "REJECTED",
            "EXPIRED",
            "PENDING_CANCEL",
            "PENDING_REPLACE",
            "REPLACED",
            "DONE_FOR_DAY",
            "STOPPED",
            "SUSPENDED",
            "CALCULATED",
        ]
        .into_iter()
        .filter(|s| {
            serde_json::from_value::<OrderStatus>(json!(s))
                .map(OrderStatus::is_open)
                .unwrap_or(false)
        })
        .count();
        assert_eq!(open_count, OPEN_STATUSES.len());
    }

    #[test]
    fn status_tolerates_pending_cancel_replace_and_unknown_values() {
        let mut order = fixture("orders", "ListOfOrders")[0].clone();
        for (raw, want) in [
            ("PENDING_CANCEL", OrderStatus::PendingCancel),
            ("PENDING_REPLACE", OrderStatus::PendingReplace),
            ("SOMETHING_NEW", OrderStatus::Other),
        ] {
            order["status"] = json!(raw);
            let parsed: Order = serde_json::from_value(order.clone()).expect("order");
            assert_eq!(parsed.status, want, "{raw}");
        }
        let other: Order = serde_json::from_value(order).expect("order");
        assert!(!other.status.is_open(), "unknown statuses are not open");
        let v = serde_json::to_value(&other).expect("ser");
        assert_eq!(v["status"], "OTHER");
    }

    #[tokio::test]
    async fn today_executions_start_at_new_york_midnight_and_drop_older_fills() {
        let api = FakeOrdersApi::new(false);
        *api.executions.lock().expect("lock") = json!([
            {"id": "e1", "order_id": "o1", "symbol": "AAPL", "side": "BUY", "quantity": "1",
             "price": "100.00", "transaction_time": "2026-07-01T13:00:00Z"},
            {"id": "e0", "order_id": "o0", "symbol": "AAPL", "side": "BUY", "quantity": "1",
             "price": "99.00", "transaction_time": "2026-07-01T03:00:00Z"},
            {"id": "e2", "order_id": "o2", "symbol": "TSLA  250117C00190000", "side": "SELL",
             "quantity": "2", "price": "1.25", "transaction_time": "2026-07-01T15:00:00Z"}
        ]);
        let now = DateTime::parse_from_rfc3339("2026-07-01T16:00:00Z")
            .expect("ts")
            .with_timezone(&Utc);
        let execs = fetch_today_executions(&api, 19816, now).await.expect("e");
        let ids: Vec<&str> = execs.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["e2", "e1"], "newest first, pre-midnight fill dropped");
        assert_eq!(
            execs[0].symbol.as_deref(),
            Some("TSLA  250117C00190000"),
            "OSI kept"
        );
        let q = api.last_query("/executions");
        assert!(q.contains(&("from".to_string(), "2026-07-01T04:00:00Z".to_string())));
    }

    #[test]
    fn new_york_midnight_handles_est_edt_and_late_evening() {
        let utc = |s: &str| {
            DateTime::parse_from_rfc3339(s)
                .expect("ts")
                .with_timezone(&Utc)
        };
        assert_eq!(
            new_york_midnight_utc(utc("2026-07-01T16:00:00Z")),
            utc("2026-07-01T04:00:00Z")
        );
        assert_eq!(
            new_york_midnight_utc(utc("2026-01-10T16:00:00Z")),
            utc("2026-01-10T05:00:00Z")
        );
        // 02:00 UTC on Jan 11 is still Jan 10 in New York.
        assert_eq!(
            new_york_midnight_utc(utc("2026-01-11T02:00:00Z")),
            utc("2026-01-10T05:00:00Z")
        );
        // DST starts 2026-03-08 at 02:00 EST: that day still begins at 05:00 UTC.
        assert_eq!(
            new_york_midnight_utc(utc("2026-03-08T18:00:00Z")),
            utc("2026-03-08T05:00:00Z")
        );
    }

    #[tokio::test]
    async fn orders_page_filters_per_status_and_passes_page_token() {
        let now = DateTime::parse_from_rfc3339("2026-07-01T16:00:00Z")
            .expect("ts")
            .with_timezone(&Utc);
        let api = FakeOrdersApi::new(true);

        let page = fetch_orders_page(&api, 19816, OrderListStatus::Open, None, now)
            .await
            .expect("page");
        assert!(page.items.iter().all(|o| o.status.is_open()));
        let q = api.last_query("/orders");
        assert!(q.contains(&("status".to_string(), OPEN_STATUSES.join(","))));
        assert!(q.contains(&("page_size".to_string(), "100".to_string())));

        let page = fetch_orders_page(&api, 19816, OrderListStatus::All, None, now)
            .await
            .expect("page");
        assert_eq!(page.items.len(), 2, "all keeps closed orders");
        assert_eq!(api.last_query("/orders").len(), 1, "only page_size");

        fetch_orders_page(&api, 19816, OrderListStatus::Today, Some("tok".into()), now)
            .await
            .expect("page");
        let q = api.last_query("/orders");
        assert!(q.contains(&("from".to_string(), "2026-07-01T04:00:00Z".to_string())));
        assert!(q.contains(&("page_token".to_string(), "tok".to_string())));
        assert!(!q.iter().any(|(k, _)| k == "page_size"));
    }

    #[test]
    fn list_status_parses_ipc_values() {
        assert_eq!(
            OrderListStatus::parse(None).expect("ok"),
            OrderListStatus::All
        );
        assert_eq!(
            OrderListStatus::parse(Some("open")).expect("ok"),
            OrderListStatus::Open
        );
        assert_eq!(
            OrderListStatus::parse(Some("today")).expect("ok"),
            OrderListStatus::Today
        );
        let err = OrderListStatus::parse(Some("closed")).expect_err("bad");
        assert_eq!(err.kind, crate::error::ErrorKind::Validation);
    }

    #[tokio::test]
    async fn unknown_from_db_returns_open_states_for_the_account_only() {
        let store = Arc::new(Db::open_in_memory().expect("db"));
        let at = Utc::now();
        for (id, account_id, state) in [
            ("ip-1", 19816, UnknownState::Checking),
            ("ip-2", 19816, UnknownState::NotFound),
            ("ip-3", 19816, UnknownState::Dismissed),
            ("ip-4", 22070, UnknownState::Checking),
        ] {
            db::insert_unknown_order(
                &store,
                &db::UnknownOrder {
                    client_order_id: id.into(),
                    account_id,
                    draft_json: "{}".into(),
                    request_json: "{}".into(),
                    summary: "BUY 1 AAPL LMT 1.00 DAY".into(),
                    state,
                    attempts: 0,
                    broker_order_id: None,
                    last_error: None,
                    created_at: at,
                    updated_at: at,
                },
            )
            .expect("insert");
        }
        let rows = unknown_from_db(store)(19816).await.expect("rows");
        assert_eq!(
            rows,
            vec![
                UnknownOrderStatus {
                    client_order_id: "ip-1".into(),
                    state: UnknownCheckState::Checking
                },
                UnknownOrderStatus {
                    client_order_id: "ip-2".into(),
                    state: UnknownCheckState::NotFound
                },
            ]
        );
    }

    #[tokio::test]
    async fn poll_once_includes_unknown_rows_and_skips_stale_or_unselected() {
        let api = FakeOrdersApi::new(true);
        let cadence = OrdersCadence::new();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let emit: OrderUpdateEmitter =
            Arc::new(move |ev| seen.lock().expect("lock").push(ev.clone()));
        let unknown: UnknownSource = Arc::new(|account_id| {
            Box::pin(async move {
                assert_eq!(account_id, 19816);
                Ok(vec![UnknownOrderStatus {
                    client_order_id: "ip-0193".into(),
                    state: UnknownCheckState::Checking,
                }])
            })
        });

        let none: SelectedAccount = Arc::new(|| None);
        cadence.set_has_open(true);
        poll_once(&api, &none, &unknown, &cadence, &emit)
            .await
            .expect("ok");
        assert!(!cadence.has_open(), "nothing selected means idle cadence");
        assert_eq!(api.calls.lock().expect("lock").len(), 0);

        let fixed: SelectedAccount = Arc::new(|| Some(19816));
        poll_once(&api, &fixed, &unknown, &cadence, &emit)
            .await
            .expect("ok");
        let ev = events.lock().expect("lock")[0].clone();
        assert_eq!(ev.unknown.len(), 1);
        let v = serde_json::to_value(&ev).expect("ser");
        assert_eq!(v["accountId"], 19816);
        assert_eq!(v["unknown"][0]["clientOrderId"], "ip-0193");
        assert_eq!(v["unknown"][0]["state"], "checking");
        assert!(v["recentExecutions"].is_array());
        assert!(v["open"][0]["quantity"].is_string(), "qty as string");
        assert!(
            v["open"][0]["client_order_id"].is_string(),
            "API snake_case"
        );

        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let r = reads.clone();
        let switching: SelectedAccount = Arc::new(move || {
            Some(if r.fetch_add(1, Ordering::SeqCst) == 0 {
                19816
            } else {
                22070
            })
        });
        poll_once(&api, &switching, &unknown, &cadence, &emit)
            .await
            .expect("ok");
        assert_eq!(
            events.lock().expect("lock").len(),
            1,
            "stale result dropped"
        );
    }
}
