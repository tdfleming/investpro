//! Unknown outcomes and reconciliation (SAFETY.md §5, S-12).
//!
//! When a submit times out, the connection drops or the answer can't be trusted, the
//! orders are written to `unknown_orders` (state `checking`, by `safety::submit`) and
//! handed to [`Reconciler::track`], which looks them up by client ID
//! (`GET …/orders?order_ids=…`) immediately and then at 2 s, 5 s, 15 s, 30 s and 60 s.
//!
//! - Found → `found` with the broker order id; `order-update` is emitted.
//! - Still missing after the last attempt, **and that attempt got an answer** →
//!   `not_found`. If the last attempt failed (network, 401…), the row stays `checking`:
//!   failing to look is not the same as not finding. It is picked up again by
//!   [`Reconciler::resume`] (app start / reconnect) or "Check now".
//! - Nothing is ever resent automatically. "Send again" ([`Reconciler::resubmit`]) only
//!   builds a **new preview** (new client ID) from the stored leg draft, after a fresh
//!   lookup still finds nothing; the user then submits it through the full gate.
//!
//! A late automatic result never overwrites a decision already made (manual check,
//! dismiss, resend): state changes are conditional (`db::transition_unknown_order`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use tokio::time::Instant;

use rust_decimal::Decimal;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{NewOrderRequest, Order, OrderStatus};
use crate::db::{self, AuditAction, Db, UnknownOrder, UnknownState};
use crate::error::{AppError, ErrorKind};
use crate::orders::OrderDraft;
use crate::pollers::orders::{
    OrderListStatus, OrderPage, OrderUpdateEvent, UnknownCheckState, UnknownOrderStatus,
    build_order_update, fetch_orders_page, unknown_from_db,
};
use crate::safety::audit;
use crate::safety::preview::{PreviewDeps, PreviewResult, preview_batch};

/// SAFETY.md §5 step 2: lookups at these offsets from the start.
pub const SCHEDULE: [Duration; 6] = [
    Duration::from_secs(0),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// `found` rows stay in `order-update` this long so the UI can show UNKNOWN → NEW.
const FOUND_VISIBLE_FOR: chrono::Duration = chrono::Duration::minutes(5);

pub const MSG_NO_SUCH_ORDER: &str = "That order isn't in the list of orders being checked.";
pub const MSG_ALREADY_HANDLED: &str = "This order was already dismissed or sent again.";
pub const MSG_DISMISS_NEEDS_CHECK: &str =
    "An order can only be dismissed after a check didn't find it. Check it first.";
pub const MSG_RESEND_NEEDS_CHECK: &str =
    "An order can only be sent again after a check didn't find it. Check it first.";
pub const MSG_FOUND_AFTER_ALL: &str =
    "ClearStreet has this order after all, so it wasn't sent again.";
pub const MSG_OTHER_ACCOUNT: &str =
    "This order belongs to another account. Switch to it to send the order again.";

/// Result of `check_unknown_order` (IPC.md): `{ found, order? }`. The order is passed
/// through as ClearStreet returned it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Value>,
}

/// Called with the account id whenever a row of that account changes state.
pub type ChangeHook = Arc<dyn Fn(i64) + Send + Sync>;

/// `GET /v1/accounts/{id}/orders?order_ids=<ids>` (client IDs; the spec accepts `id` or
/// `client_order_id`). Returns the orders as sent by ClearStreet.
pub async fn lookup(
    api: &dyn ClearStreetApi,
    account_id: i64,
    client_order_ids: &[String],
) -> Result<Vec<Value>, AppError> {
    let env = api
        .get_json(
            &format!("/v1/accounts/{account_id}/orders"),
            &[("order_ids", client_order_ids.join(","))],
        )
        .await?;
    Ok(match env.data {
        Some(Value::Array(items)) => items,
        _ => vec![],
    })
}

/// The order in `items` with `client_order_id` (or `id`) equal to `client_order_id`.
fn find<'a>(items: &'a [Value], client_order_id: &str) -> Option<&'a Value> {
    items.iter().find(|o| {
        o.get("client_order_id").and_then(Value::as_str) == Some(client_order_id)
            || o.get("id").and_then(Value::as_str) == Some(client_order_id)
    })
}

fn broker_id(order: &Value) -> Option<String> {
    order.get("id").and_then(Value::as_str).map(str::to_owned)
}

fn check_state(state: UnknownState) -> Option<UnknownCheckState> {
    match state {
        UnknownState::Checking => Some(UnknownCheckState::Checking),
        UnknownState::Found => Some(UnknownCheckState::Found),
        UnknownState::NotFound => Some(UnknownCheckState::NotFound),
        UnknownState::PendingSend | UnknownState::Dismissed | UnknownState::Resubmitted => None,
    }
}

/// `order-update.unknown` for one account: `checking` and `not_found` rows, plus rows
/// found in the last few minutes (never `dismissed` / `resubmitted`). Blocking SQLite read:
/// call it from a blocking thread ([`unknown_from_db`] does). The only query path for
/// these rows; the orders poller and reconciliation both use it.
pub fn unknown_statuses(db: &Db, account_id: i64) -> Result<Vec<UnknownOrderStatus>, AppError> {
    let cutoff = Utc::now() - FOUND_VISIBLE_FOR;
    Ok(db::list_unknown_orders(
        db,
        &[
            UnknownState::Checking,
            UnknownState::Found,
            UnknownState::NotFound,
        ],
    )?
    .into_iter()
    .filter(|o| o.account_id == account_id)
    .filter(|o| o.state != UnknownState::Found || o.updated_at >= cutoff)
    .filter_map(|o| {
        check_state(o.state).map(|state| UnknownOrderStatus {
            client_order_id: o.client_order_id,
            state,
        })
    })
    .collect())
}

/// A full `order-update` payload for `account_id`, built exactly like the orders poller
/// builds it (`pollers::orders::build_order_update`): open orders and today's fills fresh
/// from ClearStreet, unknown rows from SQLite.
pub async fn order_update_event(
    api: &dyn ClearStreetApi,
    db: &Arc<Db>,
    account_id: i64,
) -> Result<OrderUpdateEvent, AppError> {
    build_order_update(api, account_id, &unknown_from_db(db.clone()), Utc::now()).await
}

/// An `Order`-shaped row for an unknown outcome (IPC.md `list_orders`): the stored request
/// with status `UNKNOWN`, nothing filled. `id` is the client ID (there is no broker id).
/// `None` if the stored request can't be read.
fn unknown_as_order(row: &UnknownOrder) -> Option<Order> {
    let req: NewOrderRequest = match serde_json::from_str(&row.request_json) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, client_order_id = %row.client_order_id, "stored request unreadable; not listed");
            return None;
        }
    };
    Some(Order {
        id: row.client_order_id.clone(),
        client_order_id: row.client_order_id.clone(),
        account_id: row.account_id,
        symbol: req.symbol,
        instrument_id: req.instrument_id,
        instrument_type: None,
        side: req.side,
        status: OrderStatus::Unknown,
        order_type: req.order_type,
        time_in_force: req.time_in_force,
        quantity: req.quantity,
        filled_quantity: Decimal::ZERO,
        leaves_quantity: req.quantity,
        average_fill_price: None,
        limit_price: req.limit_price,
        stop_price: req.stop_price,
        limit_offset: req.limit_offset,
        trailing_offset: req.trailing_offset,
        trailing_offset_type: req.trailing_offset_type,
        trailing_limit_px: None,
        trailing_stop_px: None,
        trailing_watermark_px: None,
        trailing_watermark_ts: None,
        strategy: req.strategy,
        extended_hours: req.extended_hours,
        expires_at: req.expires_at,
        releases_at: None,
        details: vec![],
        venue: String::new(),
        created_at: row.created_at,
        updated_at: row.updated_at,
        underlying_instrument_id: None,
        underlying_instrument_type: None,
    })
}

/// The account's `checking` and `not_found` rows as `UNKNOWN` orders, newest first
/// (never `found`: those are real orders now; never `dismissed` / `resubmitted`).
/// Blocking SQLite read.
pub fn unknown_order_rows(db: &Db, account_id: i64) -> Result<Vec<Order>, AppError> {
    let mut rows: Vec<UnknownOrder> =
        db::list_unknown_orders(db, &[UnknownState::Checking, UnknownState::NotFound])?
            .into_iter()
            .filter(|o| o.account_id == account_id)
            .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.created_at));
    Ok(rows.iter().filter_map(unknown_as_order).collect())
}

/// Service behind `list_orders` (IPC.md): one page from ClearStreet; for `open` and `all`,
/// the **first** page also starts with the local `UNKNOWN` rows. Page tokens are
/// ClearStreet's and unaffected. If SQLite can't be read the API page is returned alone.
pub async fn list_orders_page(
    api: &dyn ClearStreetApi,
    db: &Arc<Db>,
    account_id: i64,
    status: OrderListStatus,
    page_token: Option<String>,
    now: chrono::DateTime<Utc>,
) -> Result<OrderPage, AppError> {
    let first_page = page_token.as_deref().is_none_or(str::is_empty);
    let mut page = fetch_orders_page(api, account_id, status, page_token, now).await?;
    if !first_page || status == OrderListStatus::Today {
        return Ok(page);
    }
    let db = db.clone();
    match blocking(move || unknown_order_rows(&db, account_id)).await {
        Ok(mut rows) => {
            // Already listed by ClearStreet (found meanwhile): show the real order only.
            rows.retain(|r| {
                !page
                    .items
                    .iter()
                    .any(|o| o.client_order_id == r.client_order_id)
            });
            rows.append(&mut page.items);
            page.items = rows;
        }
        Err(e) => {
            tracing::warn!(error = %e.message, "couldn't read unknown orders for list_orders")
        }
    }
    Ok(page)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppError::internal(format!("Background task failed: {e}")))?
}

pub struct Reconciler {
    api: Arc<dyn ClearStreetApi>,
    db: Arc<Db>,
    on_change: ChangeHook,
    /// Client IDs an automatic schedule is running for.
    in_flight: Mutex<HashSet<String>>,
}

impl Reconciler {
    pub fn new(api: Arc<dyn ClearStreetApi>, db: Arc<Db>, on_change: ChangeHook) -> Self {
        Self {
            api,
            db,
            on_change,
            in_flight: Mutex::new(HashSet::new()),
        }
    }

    fn in_flight(&self) -> MutexGuard<'_, HashSet<String>> {
        self.in_flight.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// True while an automatic schedule is running for `client_order_id`.
    pub fn is_checking(&self, client_order_id: &str) -> bool {
        self.in_flight().contains(client_order_id)
    }

    async fn row(&self, client_order_id: &str) -> Result<UnknownOrder, AppError> {
        let db = self.db.clone();
        let id = client_order_id.to_string();
        blocking(move || db::get_unknown_order(&db, &id))
            .await?
            // A `pending_send` row's request is still in flight: not an unknown order.
            .filter(|r| r.state != UnknownState::PendingSend)
            .ok_or_else(|| AppError::blocked(MSG_NO_SUCH_ORDER))
    }

    async fn transition(
        &self,
        client_order_id: &str,
        from: &'static [UnknownState],
        to: UnknownState,
        broker: Option<String>,
        attempts: u32,
        last_error: Option<String>,
    ) -> Result<bool, AppError> {
        let db = self.db.clone();
        let id = client_order_id.to_string();
        blocking(move || {
            db::transition_unknown_order(
                &db,
                &id,
                from,
                to,
                broker.as_deref(),
                attempts,
                last_error.as_deref(),
            )
        })
        .await
    }

    async fn audit_reconcile(
        &self,
        account_id: i64,
        client_order_id: &str,
        summary: String,
        outcome: &'static str,
    ) {
        audit::record(
            &self.db,
            audit::entry(
                AuditAction::Reconcile,
                Some(account_id),
                None,
                vec![client_order_id.to_string()],
                summary,
            ),
            outcome,
            None,
        )
        .await;
    }

    /// Starts the §5 schedule for rows already written as `checking`. IDs that already
    /// have a schedule running are skipped. Needs a tokio runtime.
    pub fn track(self: &Arc<Self>, account_id: i64, client_order_ids: Vec<String>) {
        let ids: Vec<String> = {
            let mut running = self.in_flight();
            client_order_ids
                .into_iter()
                .filter(|id| running.insert(id.clone()))
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::error!("no runtime to reconcile unknown orders on");
            let mut running = self.in_flight();
            ids.iter().for_each(|id| {
                running.remove(id);
            });
            return;
        };
        let me = self.clone();
        handle.spawn(async move { me.run(account_id, ids).await });
    }

    /// SAFETY.md §5 step 5: restarts the schedule for every `checking` row (app start and
    /// every reconnect). Returns how many rows it picked up.
    pub async fn resume(self: &Arc<Self>) -> Result<usize, AppError> {
        // Snapshot what is running *before* reading the rows: a schedule that finishes
        // while the read is in flight has either already settled its row (not listed) or
        // is in this snapshot, so it is never counted or restarted twice.
        let running_before: HashSet<String> = self.in_flight().clone();
        let db = self.db.clone();
        let rows =
            blocking(move || db::list_unknown_orders(&db, &[UnknownState::Checking])).await?;
        let mut by_account: HashMap<i64, Vec<String>> = HashMap::new();
        for r in rows {
            if !running_before.contains(&r.client_order_id) {
                by_account
                    .entry(r.account_id)
                    .or_default()
                    .push(r.client_order_id);
            }
        }
        let count = by_account.values().map(Vec::len).sum();
        for (account_id, ids) in by_account {
            tracing::info!(
                account_id,
                count = ids.len(),
                "resuming unknown-order checks"
            );
            self.track(account_id, ids);
        }
        Ok(count)
    }

    async fn run(self: Arc<Self>, account_id: i64, ids: Vec<String>) {
        let result = self.run_schedule(account_id, &ids).await;
        if let Err(e) = result {
            tracing::error!(error = %e.message, account_id, "reconciliation stopped");
        }
        let mut running = self.in_flight();
        for id in &ids {
            running.remove(id);
        }
    }

    async fn run_schedule(&self, account_id: i64, ids: &[String]) -> Result<(), AppError> {
        let mut attempts: HashMap<String, u32> = HashMap::new();
        let mut pending: Vec<String> = vec![];
        for id in ids {
            let row = self.row(id).await?;
            if row.state == UnknownState::Checking {
                attempts.insert(id.clone(), row.attempts);
                pending.push(id.clone());
            }
        }
        let start = Instant::now();
        let mut last_answered = false;
        for offset in SCHEDULE {
            tokio::time::sleep_until(start + offset).await;
            // Drop rows decided elsewhere meanwhile (manual check, dismiss).
            let mut still = vec![];
            for id in pending {
                if self.row(&id).await?.state == UnknownState::Checking {
                    still.push(id);
                }
            }
            pending = still;
            if pending.is_empty() {
                return Ok(());
            }
            match lookup(self.api.as_ref(), account_id, &pending).await {
                Ok(items) => {
                    last_answered = true;
                    let mut changed = false;
                    let mut left = vec![];
                    for id in pending {
                        let n = attempts.entry(id.clone()).or_default();
                        *n += 1;
                        match find(&items, &id) {
                            Some(order) => {
                                let broker = broker_id(order);
                                if self
                                    .transition(
                                        &id,
                                        &[UnknownState::Checking],
                                        UnknownState::Found,
                                        broker.clone(),
                                        *n,
                                        None,
                                    )
                                    .await?
                                {
                                    tracing::info!(client_order_id = %id, broker_order_id = ?broker, "unknown order found");
                                    self.audit_reconcile(
                                        account_id,
                                        &id,
                                        format!("Found {id} after {n} check(s)"),
                                        "ok",
                                    )
                                    .await;
                                    changed = true;
                                }
                            }
                            None => {
                                self.transition(
                                    &id,
                                    &[UnknownState::Checking],
                                    UnknownState::Checking,
                                    None,
                                    *n,
                                    None,
                                )
                                .await?;
                                left.push(id);
                            }
                        }
                    }
                    pending = left;
                    if changed {
                        (self.on_change)(account_id);
                    }
                }
                Err(e) => {
                    last_answered = false;
                    tracing::warn!(error = %e.message, kind = ?e.kind, account_id, "unknown-order lookup failed");
                    for id in &pending {
                        let n = attempts.get(id).copied().unwrap_or_default();
                        self.transition(
                            id,
                            &[UnknownState::Checking],
                            UnknownState::Checking,
                            None,
                            n,
                            Some(e.message.clone()),
                        )
                        .await?;
                    }
                    // No key / expired / not allowed: stop; resumes on reconnect.
                    if matches!(
                        e.kind,
                        ErrorKind::Unauthorized | ErrorKind::NotConnected | ErrorKind::Forbidden
                    ) {
                        break;
                    }
                }
            }
            if pending.is_empty() {
                return Ok(());
            }
        }
        if last_answered {
            let mut changed = false;
            for id in &pending {
                let n = attempts.get(id).copied().unwrap_or_default();
                if self
                    .transition(
                        id,
                        &[UnknownState::Checking],
                        UnknownState::NotFound,
                        None,
                        n,
                        None,
                    )
                    .await?
                {
                    tracing::warn!(client_order_id = %id, "unknown order not found after every check");
                    self.audit_reconcile(account_id, id, format!("Not found: {id}"), "unknown")
                        .await;
                    changed = true;
                }
            }
            if changed {
                (self.on_change)(account_id);
            }
        } else if !pending.is_empty() {
            tracing::warn!(
                account_id,
                count = pending.len(),
                "couldn't finish checking unknown orders; they stay 'checking' until the next reconnect, restart or Check now"
            );
        }
        Ok(())
    }

    /// Service behind `check_unknown_order`: one lookup now. Found → `found`. Not found →
    /// `not_found`, unless the automatic schedule for it is still running (then it stays
    /// `checking`).
    pub async fn check(&self, client_order_id: &str) -> Result<CheckResult, AppError> {
        let row = self.row(client_order_id).await?;
        if matches!(
            row.state,
            UnknownState::Dismissed | UnknownState::Resubmitted
        ) {
            return Err(AppError::blocked(MSG_ALREADY_HANDLED));
        }
        let items = lookup(
            self.api.as_ref(),
            row.account_id,
            &[client_order_id.to_string()],
        )
        .await?;
        let attempts = row.attempts + 1;
        if let Some(order) = find(&items, client_order_id) {
            if self
                .transition(
                    client_order_id,
                    &[
                        UnknownState::Checking,
                        UnknownState::NotFound,
                        UnknownState::Found,
                    ],
                    UnknownState::Found,
                    broker_id(order),
                    attempts,
                    None,
                )
                .await?
                && row.state != UnknownState::Found
            {
                self.audit_reconcile(
                    row.account_id,
                    client_order_id,
                    format!("Found {client_order_id} (Check now)"),
                    "ok",
                )
                .await;
            }
            (self.on_change)(row.account_id);
            return Ok(CheckResult {
                found: true,
                order: Some(order.clone()),
            });
        }
        match row.state {
            UnknownState::Checking if self.is_checking(client_order_id) => {}
            UnknownState::Checking | UnknownState::NotFound => {
                self.transition(
                    client_order_id,
                    &[UnknownState::Checking, UnknownState::NotFound],
                    UnknownState::NotFound,
                    None,
                    attempts,
                    None,
                )
                .await?;
                (self.on_change)(row.account_id);
            }
            _ => {}
        }
        Ok(CheckResult {
            found: false,
            order: None,
        })
    }

    /// Service behind `dismiss_unknown_order`: only after a check returned not found.
    pub async fn dismiss(&self, client_order_id: &str) -> Result<(), AppError> {
        let row = self.row(client_order_id).await?;
        if row.state != UnknownState::NotFound {
            return Err(AppError::blocked(MSG_DISMISS_NEEDS_CHECK));
        }
        if !self
            .transition(
                client_order_id,
                &[UnknownState::NotFound],
                UnknownState::Dismissed,
                None,
                row.attempts,
                None,
            )
            .await?
        {
            return Err(AppError::blocked(MSG_DISMISS_NEEDS_CHECK));
        }
        self.audit_reconcile(
            row.account_id,
            client_order_id,
            format!("Dismissed {client_order_id}: {}", row.summary),
            "ok",
        )
        .await;
        (self.on_change)(row.account_id);
        Ok(())
    }

    /// Service behind `resubmit_unknown_order`: for a `not_found` row of the selected
    /// account, looks it up once more; if ClearStreet still doesn't have it, creates a
    /// **new** preview (new client ID) from the stored leg draft and marks the row
    /// `resubmitted`. Nothing is sent: the user submits the preview normally.
    pub async fn resubmit(
        &self,
        client_order_id: &str,
        preview: &PreviewDeps<'_>,
        selected_account: Option<i64>,
    ) -> Result<PreviewResult, AppError> {
        let row = self.row(client_order_id).await?;
        if row.state != UnknownState::NotFound {
            return Err(AppError::blocked(MSG_RESEND_NEEDS_CHECK));
        }
        if selected_account != Some(row.account_id) {
            return Err(AppError::blocked(MSG_OTHER_ACCOUNT));
        }
        let items = lookup(
            self.api.as_ref(),
            row.account_id,
            &[client_order_id.to_string()],
        )
        .await?;
        if let Some(order) = find(&items, client_order_id) {
            self.transition(
                client_order_id,
                &[UnknownState::NotFound],
                UnknownState::Found,
                broker_id(order),
                row.attempts + 1,
                None,
            )
            .await?;
            (self.on_change)(row.account_id);
            return Err(AppError::blocked(MSG_FOUND_AFTER_ALL));
        }
        let draft: OrderDraft = serde_json::from_str(&row.draft_json).map_err(|e| {
            tracing::error!(error = %e, client_order_id, "stored draft is unreadable");
            AppError::internal("The stored order couldn't be read, so it can't be sent again.")
        })?;
        let result = preview_batch(preview, row.account_id, &[draft], Utc::now()).await?;
        if self
            .transition(
                client_order_id,
                &[UnknownState::NotFound],
                UnknownState::Resubmitted,
                None,
                row.attempts + 1,
                None,
            )
            .await?
        {
            self.audit_reconcile(
                row.account_id,
                client_order_id,
                format!(
                    "Send again: new preview {} for {client_order_id}",
                    result.token
                ),
                "ok",
            )
            .await;
        }
        (self.on_change)(row.account_id);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orders::draft::tests::limit_buy;
    use crate::safety::preview::PreviewEntry;
    use crate::safety::preview::test_support::store;
    use crate::testing::fake_api::{ACCOUNT, FakeApi, order};
    use reqwest::Method;

    struct H {
        api: Arc<FakeApi>,
        db: Arc<Db>,
        changes: Arc<Mutex<Vec<i64>>>,
        rec: Arc<Reconciler>,
    }

    fn harness(api: FakeApi) -> H {
        let api = Arc::new(api);
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let changes = Arc::new(Mutex::new(vec![]));
        let c = changes.clone();
        let rec = Arc::new(Reconciler::new(
            api.clone(),
            db.clone(),
            Arc::new(move |a| c.lock().expect("lock").push(a)),
        ));
        H {
            api,
            db,
            changes,
            rec,
        }
    }

    fn insert(h: &H, id: &str, state: UnknownState) {
        let mut draft = limit_buy();
        draft.quantity = "3".into();
        let now = Utc::now();
        db::insert_unknown_order(
            &h.db,
            &UnknownOrder {
                client_order_id: id.into(),
                account_id: ACCOUNT,
                draft_json: serde_json::to_string(&draft).expect("json"),
                request_json: format!(r#"{{"id":"{id}"}}"#),
                summary: "BUY 3 AAPL LMT 100.50 DAY · OPEN".into(),
                state,
                attempts: 0,
                broker_order_id: None,
                last_error: None,
                created_at: now,
                updated_at: now,
            },
        )
        .expect("insert");
    }

    fn state(h: &H, id: &str) -> UnknownOrder {
        db::get_unknown_order(&h.db, id).expect("get").expect("row")
    }

    fn lookups(h: &H) -> usize {
        h.api
            .calls_to(Method::GET, "/v1/accounts/19816/orders")
            .iter()
            .filter(|c| c.query.iter().any(|(k, _)| k == "order_ids"))
            .count()
    }

    async fn settle(h: &H) {
        // Paused clock: sleeping lets the schedule run to completion.
        tokio::time::sleep(Duration::from_secs(120)).await;
        while !h.rec.in_flight().is_empty() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    fn insert_request(h: &H, id: &str, state: UnknownState, request: serde_json::Value) {
        let now = Utc::now();
        db::insert_unknown_order(
            &h.db,
            &UnknownOrder {
                client_order_id: id.into(),
                account_id: ACCOUNT,
                draft_json: serde_json::to_string(&limit_buy()).expect("json"),
                request_json: request.to_string(),
                summary: "BUY 3 AAPL LMT 100.50 DAY · OPEN".into(),
                state,
                attempts: 0,
                broker_order_id: None,
                last_error: None,
                created_at: now,
                updated_at: now,
            },
        )
        .expect("insert");
    }

    fn limit_request(id: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id, "symbol": "AAPL", "side": "BUY", "quantity": "3", "order_type": "LIMIT",
            "limit_price": "100.50", "time_in_force": "DAY", "position_intent": "OPEN"
        })
    }

    #[tokio::test]
    async fn list_orders_prepends_unknown_rows_on_the_first_page_only() {
        // `checking` and `not_found` only: never `pending_send`, `found`, `dismissed`,
        // `resubmitted`.
        let h = harness(
            FakeApi::new().with_open_orders(vec![order("ip-open", "XLE", "SELL", "1", "NEW")]),
        );
        insert_request(
            &h,
            "ip-chk",
            UnknownState::Checking,
            limit_request("ip-chk"),
        );
        insert_request(&h, "ip-nf", UnknownState::NotFound, limit_request("ip-nf"));
        insert_request(
            &h,
            "ip-found",
            UnknownState::Found,
            limit_request("ip-found"),
        );
        insert_request(
            &h,
            "ip-dis",
            UnknownState::Dismissed,
            limit_request("ip-dis"),
        );
        // Still being sent (SAFETY.md §5 step 1): not an unknown order, never listed.
        insert_request(
            &h,
            "ip-pend",
            UnknownState::PendingSend,
            limit_request("ip-pend"),
        );
        insert_request(
            &h,
            "ip-resub",
            UnknownState::Resubmitted,
            limit_request("ip-resub"),
        );
        insert_request(
            &h,
            "ip-bad",
            UnknownState::Checking,
            serde_json::json!({"id": "ip-bad"}),
        );

        for status in [OrderListStatus::Open, OrderListStatus::All] {
            let page = list_orders_page(h.api.as_ref(), &h.db, ACCOUNT, status, None, Utc::now())
                .await
                .expect("page");
            let ids: Vec<&str> = page
                .items
                .iter()
                .map(|o| o.client_order_id.as_str())
                .collect();
            assert_eq!(ids.len(), 3, "{ids:?}");
            assert!(ids[..2].contains(&"ip-chk") && ids[..2].contains(&"ip-nf"));
            assert_eq!(ids[2], "ip-open");
            let unknown = &page.items[0];
            assert_eq!(unknown.status, OrderStatus::Unknown);
            assert_eq!(unknown.id, unknown.client_order_id);
            assert_eq!(unknown.symbol.as_deref(), Some("AAPL"));
            assert_eq!(unknown.quantity, Decimal::new(3, 0));
            assert_eq!(unknown.filled_quantity, Decimal::ZERO);
            assert_eq!(unknown.limit_price, Some(Decimal::new(10050, 2)));
            let json = serde_json::to_value(unknown).expect("json");
            assert_eq!(json["status"], "UNKNOWN");
        }
        // Later pages and the "today" filter are ClearStreet's only.
        let next = list_orders_page(
            h.api.as_ref(),
            &h.db,
            ACCOUNT,
            OrderListStatus::All,
            Some("p2".into()),
            Utc::now(),
        )
        .await
        .expect("page 2");
        assert!(next.items.iter().all(|o| o.status != OrderStatus::Unknown));
        let today = list_orders_page(
            h.api.as_ref(),
            &h.db,
            ACCOUNT,
            OrderListStatus::Today,
            None,
            Utc::now(),
        )
        .await
        .expect("today");
        assert!(today.items.iter().all(|o| o.status != OrderStatus::Unknown));
        assert!(h.api.calls().iter().all(|c| c.method == Method::GET));
    }

    #[tokio::test]
    async fn list_orders_does_not_repeat_an_unknown_row_clearstreet_lists() {
        let h = harness(
            FakeApi::new().with_open_orders(vec![order("ip-chk", "AAPL", "BUY", "3", "NEW")]),
        );
        insert_request(
            &h,
            "ip-chk",
            UnknownState::Checking,
            limit_request("ip-chk"),
        );
        let page = list_orders_page(
            h.api.as_ref(),
            &h.db,
            ACCOUNT,
            OrderListStatus::Open,
            None,
            Utc::now(),
        )
        .await
        .expect("page");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].status, OrderStatus::New);
    }

    #[test]
    fn api_unknown_status_is_never_the_local_one() {
        let s: OrderStatus = serde_json::from_value(serde_json::json!("UNKNOWN")).expect("parses");
        assert_eq!(s, OrderStatus::Other);
        assert!(!OrderStatus::Unknown.is_open());
    }

    #[tokio::test(start_paused = true)]
    async fn reconcile_found_on_second_try() {
        let h = harness(
            FakeApi::new()
                .with_broker_orders(vec![order("ip-a", "AAPL", "BUY", "3", "NEW")])
                .hide_lookups(1),
        );
        insert(&h, "ip-a", UnknownState::Checking);
        h.rec.track(ACCOUNT, vec!["ip-a".into()]);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(lookups(&h), 1, "immediate lookup");
        assert_eq!(state(&h, "ip-a").state, UnknownState::Checking);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let row = state(&h, "ip-a");
        assert_eq!(row.state, UnknownState::Found);
        assert_eq!(row.broker_order_id.as_deref(), Some("broker-ip-a"));
        assert_eq!(row.attempts, 2);
        assert_eq!(h.changes.lock().expect("lock").clone(), vec![ACCOUNT]);
        settle(&h).await;
        assert_eq!(lookups(&h), 2, "no more lookups once found");
        // The lookup used the client ID.
        let call = h.api.calls_to(Method::GET, "/v1/accounts/19816/orders")[0].clone();
        assert!(
            call.query
                .contains(&("order_ids".to_string(), "ip-a".to_string()))
        );
        // No order-changing request, ever.
        assert!(h.api.calls().iter().all(|c| c.method == Method::GET));
    }

    #[tokio::test(start_paused = true)]
    async fn reconcile_not_found_after_all_tries() {
        let h = harness(FakeApi::new());
        insert(&h, "ip-a", UnknownState::Checking);
        insert(&h, "ip-b", UnknownState::Checking);
        h.rec.track(ACCOUNT, vec!["ip-a".into(), "ip-b".into()]);
        tokio::time::sleep(Duration::from_secs(59)).await;
        assert_eq!(lookups(&h), 5);
        assert_eq!(state(&h, "ip-a").state, UnknownState::Checking);
        settle(&h).await;
        assert_eq!(lookups(&h), 6, "0, 2, 5, 15, 30, 60 s");
        for id in ["ip-a", "ip-b"] {
            let row = state(&h, id);
            assert_eq!(row.state, UnknownState::NotFound);
            assert_eq!(row.attempts, 6);
        }
        assert_eq!(h.changes.lock().expect("lock").clone(), vec![ACCOUNT]);
        // One lookup per attempt for both ids.
        let call = h.api.calls_to(Method::GET, "/v1/accounts/19816/orders")[0].clone();
        assert!(
            call.query
                .contains(&("order_ids".to_string(), "ip-a,ip-b".to_string()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn reconcile_resumes_on_startup() {
        // A previous run left a `checking` row behind (the app quit mid-schedule).
        let h = harness(
            FakeApi::new().with_broker_orders(vec![order("ip-a", "AAPL", "BUY", "3", "NEW")]),
        );
        insert(&h, "ip-a", UnknownState::Checking);
        insert(&h, "ip-done", UnknownState::NotFound);
        assert_eq!(h.rec.resume().await.expect("resume"), 1);
        // Resuming again while it runs doesn't start a second schedule.
        assert_eq!(h.rec.resume().await.expect("resume"), 0);
        settle(&h).await;
        assert_eq!(state(&h, "ip-a").state, UnknownState::Found);
        assert_eq!(state(&h, "ip-done").state, UnknownState::NotFound);
        assert_eq!(lookups(&h), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn reconcile_failed_lookups_never_mean_not_found() {
        let h = harness(FakeApi::new().lookup_error(AppError::unauthorized()));
        insert(&h, "ip-a", UnknownState::Checking);
        h.rec.track(ACCOUNT, vec!["ip-a".into()]);
        settle(&h).await;
        assert_eq!(lookups(&h), 1, "stops on 401; resumes after reconnect");
        let row = state(&h, "ip-a");
        assert_eq!(row.state, UnknownState::Checking);
        assert!(row.last_error.is_some());

        // Network errors keep trying; the final attempt failing keeps it `checking`.
        let h = harness(
            FakeApi::new()
                .hide_lookups(5)
                .fail_lookups_from(6, AppError::network("down")),
        );
        insert(&h, "ip-b", UnknownState::Checking);
        h.rec.track(ACCOUNT, vec!["ip-b".into()]);
        settle(&h).await;
        assert_eq!(lookups(&h), 6);
        assert_eq!(state(&h, "ip-b").state, UnknownState::Checking);
    }

    #[tokio::test(start_paused = true)]
    async fn manual_decisions_are_not_overwritten_by_the_schedule() {
        let h = harness(FakeApi::new());
        insert(&h, "ip-a", UnknownState::Checking);
        h.rec.track(ACCOUNT, vec!["ip-a".into()]);
        tokio::time::sleep(Duration::from_millis(100)).await;
        // While the schedule runs, Check now doesn't conclude "not found".
        let r = h.rec.check("ip-a").await.expect("check");
        assert!(!r.found);
        assert_eq!(state(&h, "ip-a").state, UnknownState::Checking);
        settle(&h).await;
        assert_eq!(state(&h, "ip-a").state, UnknownState::NotFound);
        // Dismissed rows stay dismissed even if resumed.
        h.rec.dismiss("ip-a").await.expect("dismiss");
        assert_eq!(h.rec.resume().await.expect("resume"), 0);
        assert_eq!(state(&h, "ip-a").state, UnknownState::Dismissed);
        assert_eq!(
            h.rec.check("ip-a").await.expect_err("handled").message,
            MSG_ALREADY_HANDLED
        );
    }

    #[tokio::test]
    async fn check_now_finds_or_marks_not_found() {
        let h = harness(
            FakeApi::new().with_broker_orders(vec![order("ip-a", "AAPL", "BUY", "3", "NEW")]),
        );
        insert(&h, "ip-a", UnknownState::Checking);
        insert(&h, "ip-b", UnknownState::Checking);
        let r = h.rec.check("ip-a").await.expect("check");
        assert!(r.found);
        assert_eq!(r.order.as_ref().expect("order")["status"], "NEW");
        assert_eq!(state(&h, "ip-a").state, UnknownState::Found);
        let json = serde_json::to_value(&r).expect("json");
        assert_eq!(json["found"], true);
        assert_eq!(json["order"]["client_order_id"], "ip-a");

        // No schedule running for ip-b: a successful empty lookup is a verdict.
        let r = h.rec.check("ip-b").await.expect("check");
        assert!(!r.found);
        assert_eq!(
            serde_json::to_value(&r).expect("json"),
            serde_json::json!({ "found": false })
        );
        assert_eq!(state(&h, "ip-b").state, UnknownState::NotFound);
        assert_eq!(
            h.rec.check("ip-none").await.expect_err("unknown").message,
            MSG_NO_SUCH_ORDER
        );
    }

    #[tokio::test]
    async fn dismiss_only_after_not_found() {
        let h = harness(FakeApi::new());
        insert(&h, "ip-a", UnknownState::Checking);
        let err = h.rec.dismiss("ip-a").await.expect_err("not checked yet");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_DISMISS_NEEDS_CHECK);
        h.rec.check("ip-a").await.expect("check");
        h.rec.dismiss("ip-a").await.expect("dismissed");
        assert_eq!(state(&h, "ip-a").state, UnknownState::Dismissed);
        assert!(db::audit_rows(&h.db).iter().any(|(a, _)| a == "reconcile"));
    }

    #[tokio::test]
    async fn resubmit_creates_a_new_preview_with_a_new_client_id() {
        let h = harness(FakeApi::new());
        insert(&h, "ip-a", UnknownState::NotFound);
        let (previews, _) = store();
        let deps = PreviewDeps {
            api: h.api.as_ref(),
            store: &previews,
            db: None,
        };
        let err = h
            .rec
            .resubmit("ip-a", &deps, Some(22070))
            .await
            .expect_err("other account");
        assert_eq!(err.message, MSG_OTHER_ACCOUNT);
        let res = h
            .rec
            .resubmit("ip-a", &deps, Some(ACCOUNT))
            .await
            .expect("preview");
        let PreviewEntry::Ready(entry) = &res.entries[0] else {
            panic!("ready entry")
        };
        assert_ne!(entry.client_order_id, "ip-a", "never reuses the client ID");
        assert!(entry.client_order_id.starts_with("ip-"));
        assert_eq!(entry.summary, "BUY 3 AAPL LMT 100.50 DAY \u{b7} OPEN");
        assert_eq!(state(&h, "ip-a").state, UnknownState::Resubmitted);
        // Nothing was sent: only GETs and the preview.
        assert!(h.api.submits().is_empty());
        let err = h
            .rec
            .resubmit("ip-a", &deps, Some(ACCOUNT))
            .await
            .expect_err("once");
        assert_eq!(err.message, MSG_RESEND_NEEDS_CHECK);
    }

    #[tokio::test]
    async fn resubmit_refuses_when_clearstreet_has_it_after_all() {
        let h = harness(
            FakeApi::new().with_broker_orders(vec![order("ip-a", "AAPL", "BUY", "3", "NEW")]),
        );
        insert(&h, "ip-a", UnknownState::NotFound);
        insert(&h, "ip-c", UnknownState::Checking);
        let (previews, _) = store();
        let deps = PreviewDeps {
            api: h.api.as_ref(),
            store: &previews,
            db: None,
        };
        let err = h
            .rec
            .resubmit("ip-a", &deps, Some(ACCOUNT))
            .await
            .expect_err("found");
        assert_eq!(err.message, MSG_FOUND_AFTER_ALL);
        assert_eq!(state(&h, "ip-a").state, UnknownState::Found);
        assert!(previews.is_empty(), "no preview created");
        assert!(h.api.calls_to(Method::POST, "/orders/preview").is_empty());
        let err = h
            .rec
            .resubmit("ip-c", &deps, Some(ACCOUNT))
            .await
            .expect_err("still checking");
        assert_eq!(err.message, MSG_RESEND_NEEDS_CHECK);
    }

    #[tokio::test]
    async fn order_update_event_matches_ipc_md() {
        let h = harness(
            FakeApi::new().with_open_orders(vec![order("ip-o", "AAPL", "BUY", "1", "NEW")]),
        );
        insert(&h, "ip-a", UnknownState::Checking);
        insert(&h, "ip-b", UnknownState::Dismissed);
        let e = order_update_event(h.api.as_ref(), &h.db, ACCOUNT)
            .await
            .expect("event");
        let v = serde_json::to_value(&e).expect("json");
        assert!(v["at"].as_str().is_some());
        assert_eq!(v["accountId"], ACCOUNT, "same payload as the orders poller");
        assert_eq!(v["open"][0]["client_order_id"], "ip-o");
        assert_eq!(v["recentExecutions"], serde_json::json!([]));
        assert_eq!(
            v["unknown"],
            serde_json::json!([{ "clientOrderId": "ip-a", "state": "checking" }])
        );
    }

    #[test]
    fn unknown_statuses_hide_old_found_handled_and_other_account_rows() {
        let db = Db::open_in_memory().expect("db");
        let now = Utc::now();
        let old = now - chrono::Duration::minutes(6);
        for (id, account_id, state, updated_at) in [
            ("ip-1", ACCOUNT, UnknownState::Checking, old),
            ("ip-2", ACCOUNT, UnknownState::NotFound, old),
            ("ip-3", ACCOUNT, UnknownState::Found, now),
            ("ip-4", ACCOUNT, UnknownState::Found, old),
            ("ip-5", ACCOUNT, UnknownState::Dismissed, now),
            ("ip-6", ACCOUNT, UnknownState::Resubmitted, now),
            ("ip-7", ACCOUNT + 1, UnknownState::Checking, now),
        ] {
            db::insert_unknown_order(
                &db,
                &UnknownOrder {
                    client_order_id: id.into(),
                    account_id,
                    draft_json: "{}".into(),
                    request_json: "{}".into(),
                    summary: "BUY 1 AAPL LMT 1.00 DAY".into(),
                    state,
                    attempts: 0,
                    broker_order_id: None,
                    last_error: None,
                    created_at: updated_at,
                    updated_at,
                },
            )
            .expect("insert");
        }
        let rows = unknown_statuses(&db, ACCOUNT).expect("rows");
        let got: Vec<(&str, UnknownCheckState)> = rows
            .iter()
            .map(|r| (r.client_order_id.as_str(), r.state))
            .collect();
        assert_eq!(
            got,
            vec![
                ("ip-1", UnknownCheckState::Checking),
                ("ip-2", UnknownCheckState::NotFound),
                ("ip-3", UnknownCheckState::Found),
            ]
        );
    }
}
