//! `cancel_order` and `cancel_all_orders` (SAFETY.md S-2, S-4, S-12, S-16, §5; UI_SPEC
//! §6.3 "Cancel one" / "Cancel all").
//!
//! Cancels are allowed with live trading **off** (S-2) but always need the native dialog
//! (S-4). Each sends one request through `trading.rs` and is never retried (S-12):
//!
//! 1. Read the order(s) fresh from ClearStreet (GET only) for the dialog text.
//! 2. Native dialog; the safe button sends nothing (`cancelled_by_user`, audited).
//! 3. The selected account is checked again after the dialog closes.
//! 4. `audit_log` `cancel` / `cancel_all` row **before** the call (if it can't be written,
//!    nothing is sent), outcome filled in after.
//! 5. One `DELETE`. Right before it leaves the app the client checks again that the same
//!    account is still selected (the guard's precheck; never live trading, S-2), plus its
//!    app-wide checks (session connected, no pasted key under validation, no 429 pause).
//!    If any fails, nothing was sent: the `blocked` message is shown, never
//!    `outcome_unknown`. A 4xx answer is shown as ClearStreet's message (e.g. an order that
//!    closed meanwhile). A timeout / 5xx / dropped connection is an unknown outcome: the
//!    order is read again and its real status reported in the `outcome_unknown` error.
//!
//! The real API answers a cancel with `PENDING_CANCEL`; the Prism mock with `CANCELED`.
//! Both are success here; the orders poller shows the final status.

use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};

use super::trading;
use crate::clearstreet::models::{Order, OrderStatus};
use crate::clearstreet::{ClearStreetApi, Envelope};
use crate::db::{AuditAction, Db};
use crate::error::{AppError, ErrorKind};
use crate::orders::summary::existing_order_line;
use crate::pollers::orders::fetch_open_orders;
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;

pub const CANCEL_ONE_TITLE: &str = "Cancel this order?";
pub const CANCEL_ONE_SAFE: &str = "Keep order";
pub const CANCEL_ONE_CONFIRM: &str = "Cancel order";
pub const CANCEL_ALL_SAFE: &str = "Keep orders";
pub const CANCEL_ALL_CONFIRM: &str = "Cancel all";
pub const CANCEL_ALL_FOOTER: &str = "Filled shares are not reversed.";
/// Most order lines listed in the cancel-all dialog; the rest are counted.
pub const CANCEL_ALL_MAX_LINES: usize = 20;

pub const MSG_ACCOUNT_CHANGED: &str =
    "The account changed while you were confirming. Nothing was sent.";
pub const MSG_CANCEL_PENDING: &str = "A cancel is already pending for this order.";
pub const MSG_BAD_ORDER_ID: &str = "That isn't a valid order ID.";

/// IPC.md `cancel_all_orders` result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelAllResult {
    /// Orders ClearStreet accepted a cancel request for (0 when nothing was open).
    pub requested: usize,
}

pub struct CancelDeps<'a> {
    pub api: &'a dyn ClearStreetApi,
    pub dialog: Arc<dyn ConfirmDialog>,
    pub db: Arc<Db>,
    /// The selected account when the command started.
    pub account_id: i64,
    /// The selected account now; re-read after the dialog closes.
    pub current_account: &'a (dyn Fn() -> Option<i64> + Send + Sync),
}

/// Order IDs go into a URL path: only the characters ClearStreet IDs use (UUIDs and our
/// `ip-<uuidv7>` client IDs).
pub fn check_order_id(order_id: &str) -> Result<(), AppError> {
    let ok = !order_id.is_empty()
        && order_id.len() <= 64
        && order_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(AppError::blocked(MSG_BAD_ORDER_ID))
    }
}

/// `GET /v1/accounts/{account_id}/orders/{order_id}` (`id` or, while open,
/// `client_order_id`). Read-only.
pub async fn fetch_order(
    api: &dyn ClearStreetApi,
    account_id: i64,
    order_id: &str,
) -> Result<Order, AppError> {
    check_order_id(order_id)?;
    let env = api
        .get_json(&format!("/v1/accounts/{account_id}/orders/{order_id}"), &[])
        .await?;
    match env.data {
        Some(data) if !data.is_null() => Ok(serde_json::from_value(data)?),
        _ => Err(AppError::api("ClearStreet didn't return that order.")),
    }
}

/// UI badge text of a status (`PENDING_CANCEL`).
pub fn status_text(status: OrderStatus) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "OTHER".to_string())
}

/// Raises the dialog on a blocking thread (S-4). `true` only for the confirm button.
pub(super) async fn ask(
    dialog: &Arc<dyn ConfirmDialog>,
    title: &str,
    message: &str,
    safe: &str,
    confirm: &str,
) -> Result<bool, AppError> {
    let dialog = dialog.clone();
    let (title, message, safe, confirm) = (
        title.to_string(),
        message.to_string(),
        safe.to_string(),
        confirm.to_string(),
    );
    tokio::task::spawn_blocking(move || dialog.confirm(&title, &message, &safe, &confirm))
        .await
        .map_err(AppError::from)
}

/// How one order-changing answer is classified.
pub(super) enum Answer {
    /// 2xx: ClearStreet accepted it; `data` as returned.
    Accepted(Option<Value>, Option<String>),
    /// ClearStreet answered and refused (4xx with an envelope error, 403). Nothing changed.
    Refused(AppError),
    /// The client refused before sending (`blocked`: a precheck failed or the rate limiter
    /// is paused; `not_connected`). Nothing was sent.
    NotSent(AppError),
    /// Timeout, dropped connection, 401, 429, 5xx: we can't know what happened.
    Unknown(AppError),
}

pub(super) fn classify(response: Result<Envelope<Value>, AppError>) -> Answer {
    match response {
        Ok(env) if (200..300).contains(&env.http_status) => {
            let rid = env.request_id().map(str::to_owned);
            Answer::Accepted(env.data, rid)
        }
        Ok(env) => {
            let message = env
                .error
                .as_ref()
                .map_or("ClearStreet refused the request.", |e| e.message.as_str());
            let mut err = AppError::api(message).with_http_status(env.http_status);
            if let Some(rid) = env.request_id() {
                err = err.with_request_id(rid);
            }
            Answer::Refused(err)
        }
        Err(e) => match e.kind {
            ErrorKind::Blocked | ErrorKind::NotConnected => Answer::NotSent(e),
            ErrorKind::Forbidden => Answer::Refused(e),
            _ => Answer::Unknown(e),
        },
    }
}

/// `outcome_unknown` after a cancel/replace timeout (SAFETY.md §5): the order is read again
/// (GET, never the DELETE/PATCH) and its real status reported.
pub(super) async fn unknown_outcome(
    api: &dyn ClearStreetApi,
    account_id: i64,
    order_id: &str,
    what: &str,
    cause: &AppError,
) -> AppError {
    tracing::warn!(kind = ?cause.kind, request_id = ?cause.request_id, what, "order change outcome unknown");
    let message = match fetch_order(api, account_id, order_id).await {
        Ok(order) => format!(
            "ClearStreet didn't confirm the {what}. The order now shows as {}. Nothing was retried. Check the order list for the final status.",
            status_text(order.status)
        ),
        Err(_) => format!(
            "ClearStreet didn't confirm the {what}, and the order couldn't be read back. Nothing was retried. Check the order list for the final status before you act on it again."
        ),
    };
    let mut err = AppError::new(ErrorKind::OutcomeUnknown, message);
    err.request_id = cause.request_id.clone();
    err
}

/// Finishes the audit row of a request the client refused to send (outcome `rejected`,
/// detail `notSent`) and returns the error to show.
pub(super) async fn not_sent(db: &Arc<Db>, row: i64, err: AppError) -> AppError {
    tracing::warn!(reason = %err.message, "order change not sent");
    audit::finish(
        db,
        row,
        "rejected",
        None,
        Some(json!({ "notSent": err.message }).to_string()),
    )
    .await;
    err
}

/// The guard's precheck for cancels: the account the user confirmed is still selected.
/// No live-trading check (S-2: cancels are always allowed).
fn same_account<'a>(
    deps: &'a CancelDeps<'_>,
) -> impl Fn() -> Result<(), AppError> + Send + Sync + 'a {
    let account_id = deps.account_id;
    let current = deps.current_account;
    move || {
        if current() != Some(account_id) {
            return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
        }
        Ok(())
    }
}

/// Audit row for a declined dialog.
async fn declined(db: &Arc<Db>, account_id: i64, ids: Vec<String>, title: &str, safe: &str) {
    audit::record(
        db,
        audit::entry(
            AuditAction::DialogDeclined,
            Some(account_id),
            None,
            ids,
            format!("{title} {safe}"),
        ),
        "declined",
        None,
    )
    .await;
}

/// Service behind `cancel_order` (see the module docs).
pub async fn cancel_order(deps: &CancelDeps<'_>, order_id: &str) -> Result<(), AppError> {
    let account_id = deps.account_id;
    // 1. Fresh read for the dialog text (and to refuse what isn't open).
    let order = fetch_order(deps.api, account_id, order_id).await?;
    if order.status == OrderStatus::PendingCancel {
        return Err(AppError::blocked(MSG_CANCEL_PENDING));
    }
    if !order.status.is_open() {
        return Err(AppError::blocked(format!(
            "This order is no longer open ({}). Nothing was sent.",
            status_text(order.status)
        )));
    }
    let line = existing_order_line(&order);
    let ids = vec![order.client_order_id.clone()];

    // 2. S-4: native dialog. No live-trading check (S-2: cancels are always allowed).
    let confirmed = ask(
        &deps.dialog,
        CANCEL_ONE_TITLE,
        &line,
        CANCEL_ONE_SAFE,
        CANCEL_ONE_CONFIRM,
    )
    .await?;
    if !confirmed {
        declined(&deps.db, account_id, ids, CANCEL_ONE_TITLE, CANCEL_ONE_SAFE).await;
        return Err(AppError::cancelled_by_user());
    }
    // 3. The account may have changed while the dialog was open.
    if (deps.current_account)() != Some(account_id) {
        return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
    }
    // 4. S-16: audit before sending.
    let row = audit::start(
        &deps.db,
        audit::entry(AuditAction::Cancel, Some(account_id), None, ids, line),
    )
    .await?;

    // 5. One DELETE (S-12), by the broker id.
    tracing::info!(account_id, order_id = %order.id, "cancelling order");
    let precheck = same_account(deps);
    let response = trading::cancel_order(deps.api, account_id, &order.id, &precheck).await;
    let http_status = match &response {
        Ok(env) => Some(env.http_status),
        Err(e) => e.http_status,
    };
    match classify(response) {
        Answer::Accepted(data, rid) => {
            let status = data
                .as_ref()
                .and_then(|d| d.get("status"))
                .and_then(Value::as_str)
                .unwrap_or("OTHER")
                .to_string();
            let detail = json!({ "httpStatus": http_status, "status": status }).to_string();
            audit::finish(&deps.db, row, "ok", rid, Some(detail)).await;
            tracing::info!(account_id, status, "cancel accepted");
            Ok(())
        }
        Answer::Refused(err) => {
            let detail = json!({ "httpStatus": http_status, "message": err.message }).to_string();
            audit::finish(
                &deps.db,
                row,
                "rejected",
                err.request_id.clone(),
                Some(detail),
            )
            .await;
            Err(err)
        }
        Answer::NotSent(err) => Err(not_sent(&deps.db, row, err).await),
        Answer::Unknown(cause) => {
            let detail = json!({ "httpStatus": http_status, "kind": cause.kind }).to_string();
            audit::finish(
                &deps.db,
                row,
                "unknown",
                cause.request_id.clone(),
                Some(detail),
            )
            .await;
            Err(unknown_outcome(deps.api, account_id, &order.id, "cancel", &cause).await)
        }
    }
}

/// UI_SPEC §6.3 "Cancel all": title and message for `orders`.
pub fn cancel_all_copy(orders: &[Order]) -> (String, String) {
    let n = orders.len();
    let mut lines: Vec<String> = orders
        .iter()
        .take(CANCEL_ALL_MAX_LINES)
        .map(existing_order_line)
        .collect();
    if n > CANCEL_ALL_MAX_LINES {
        lines.push(format!("…and {} more", n - CANCEL_ALL_MAX_LINES));
    }
    (
        if n == 1 {
            "Cancel 1 open order?".to_string()
        } else {
            format!("Cancel all {n} open orders?")
        },
        format!("{}\n\n{CANCEL_ALL_FOOTER}", lines.join("\n")),
    )
}

/// Service behind `cancel_all_orders` (see the module docs). Nothing open → `requested:
/// 0` without a dialog or a request.
pub async fn cancel_all_orders(deps: &CancelDeps<'_>) -> Result<CancelAllResult, AppError> {
    let account_id = deps.account_id;
    // 1. Fresh open orders for the dialog.
    let open = fetch_open_orders(deps.api, account_id).await?;
    if open.is_empty() {
        return Ok(CancelAllResult { requested: 0 });
    }
    let (title, message) = cancel_all_copy(&open);
    let ids: Vec<String> = open.iter().map(|o| o.client_order_id.clone()).collect();

    // 2. S-4 dialog; allowed with live trading off (S-2).
    let confirmed = ask(
        &deps.dialog,
        &title,
        &message,
        CANCEL_ALL_SAFE,
        CANCEL_ALL_CONFIRM,
    )
    .await?;
    if !confirmed {
        declined(&deps.db, account_id, ids, &title, CANCEL_ALL_SAFE).await;
        return Err(AppError::cancelled_by_user());
    }
    // 3.
    if (deps.current_account)() != Some(account_id) {
        return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
    }
    // 4.
    let row = audit::start(
        &deps.db,
        audit::entry(AuditAction::CancelAll, Some(account_id), None, ids, message),
    )
    .await?;

    // 5. One DELETE with no filters (S-12).
    tracing::info!(
        account_id,
        listed = open.len(),
        "cancelling all open orders"
    );
    let precheck = same_account(deps);
    let response = trading::cancel_all_orders(deps.api, account_id, &precheck).await;
    let http_status = match &response {
        Ok(env) => Some(env.http_status),
        Err(e) => e.http_status,
    };
    match classify(response) {
        Answer::Accepted(data, rid) => {
            let requested = data.as_ref().and_then(Value::as_array).map_or(0, Vec::len);
            let detail = json!({ "httpStatus": http_status, "requested": requested }).to_string();
            audit::finish(&deps.db, row, "ok", rid, Some(detail)).await;
            Ok(CancelAllResult { requested })
        }
        // "No orders match the specified filters": everything closed meanwhile.
        Answer::Refused(err) if err.http_status == Some(404) => {
            let detail = json!({ "httpStatus": 404, "requested": 0 }).to_string();
            audit::finish(&deps.db, row, "ok", err.request_id.clone(), Some(detail)).await;
            Ok(CancelAllResult { requested: 0 })
        }
        Answer::Refused(err) => {
            let detail = json!({ "httpStatus": http_status, "message": err.message }).to_string();
            audit::finish(
                &deps.db,
                row,
                "rejected",
                err.request_id.clone(),
                Some(detail),
            )
            .await;
            Err(err)
        }
        Answer::NotSent(err) => Err(not_sent(&deps.db, row, err).await),
        Answer::Unknown(cause) => {
            let detail = json!({ "httpStatus": http_status, "kind": cause.kind }).to_string();
            audit::finish(
                &deps.db,
                row,
                "unknown",
                cause.request_id.clone(),
                Some(detail),
            )
            .await;
            tracing::warn!(kind = ?cause.kind, request_id = ?cause.request_id, "cancel-all outcome unknown");
            // Read back (GET only) how many are still open; never repeat the DELETE.
            let message = match fetch_open_orders(deps.api, account_id).await {
                Ok(still) => format!(
                    "ClearStreet didn't confirm the cancel. {} order(s) still show as open. Nothing was retried. Check the order list for the final status.",
                    still.len()
                ),
                Err(_) => "ClearStreet didn't confirm the cancel, and the open orders couldn't be read back. Nothing was retried. Check the order list for the final status before you act on it again.".to_string(),
            };
            let mut err = AppError::new(ErrorKind::OutcomeUnknown, message);
            err.request_id = cause.request_id;
            Err(err)
        }
    }
}

/// Shared by the cancel and replace tests: the real HTTP client against a local script
/// server, so the client's own refusals (429 pause, app-wide precheck) are exercised.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::Arc;
    use std::time::Duration;

    use secrecy::SecretString;
    use serde_json::{Value, json};

    use crate::clearstreet::test_server::{Reply, TestServer};
    use crate::clearstreet::{HttpClient, RateLimiter};
    use crate::safety::dialog::ConfirmDialog;

    pub fn ok(data: Value) -> Reply {
        Reply::json(
            200,
            json!({ "data": data, "error": null, "metadata": { "request_id": "rid-1" } }),
        )
    }

    pub fn client(server: &TestServer, limiter: Arc<RateLimiter>) -> HttpClient {
        HttpClient::new(
            &server.base_url(),
            Arc::new(|| Some(SecretString::from("test-key-123".to_string()))),
            limiter,
        )
        .expect("client")
    }

    /// Confirms, but while the dialog is open a 429 pauses every request for 5 minutes
    /// (as if the orders poller had just been told to slow down).
    pub struct PausesLimiterThenConfirms(pub Arc<RateLimiter>);

    impl ConfirmDialog for PausesLimiterThenConfirms {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            tokio::runtime::Handle::current().block_on(self.0.pause_for(Duration::from_secs(300)));
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::safety::dialog::fake::FakeDialog;
    use crate::safety::live::test_support::live;
    use crate::testing::fake_api::{ACCOUNT, FakeApi, MutationBehaviour, order};
    use reqwest::Method;

    fn open_order(client: &str) -> Value {
        let mut o = order(client, "AAPL", "BUY", "10", "NEW");
        o["limit_price"] = json!("150.00");
        o
    }

    struct H {
        api: FakeApi,
        db: Arc<Db>,
    }

    impl H {
        fn new(api: FakeApi) -> Self {
            Self {
                api,
                db: Arc::new(Db::open_in_memory().expect("db")),
            }
        }

        async fn cancel(&self, dialog: Arc<FakeDialog>, id: &str) -> Result<(), AppError> {
            let current = || Some(ACCOUNT);
            cancel_order(
                &CancelDeps {
                    api: &self.api,
                    dialog,
                    db: self.db.clone(),
                    account_id: ACCOUNT,
                    current_account: &current,
                },
                id,
            )
            .await
        }

        async fn cancel_all(&self, dialog: Arc<FakeDialog>) -> Result<CancelAllResult, AppError> {
            let current = || Some(ACCOUNT);
            cancel_all_orders(&CancelDeps {
                api: &self.api,
                dialog,
                db: self.db.clone(),
                account_id: ACCOUNT,
                current_account: &current,
            })
            .await
        }

        fn audit(&self) -> Vec<(String, Option<String>)> {
            db::audit_rows(&self.db)
        }
    }

    fn yes() -> Arc<FakeDialog> {
        Arc::new(FakeDialog::answers([true]))
    }

    #[tokio::test]
    async fn s4_cancel_requires_dialog_confirm() {
        let h = H::new(FakeApi::new().with_open_orders(vec![open_order("ip-1")]));
        let dialog = yes();
        h.cancel(dialog.clone(), "broker-ip-1")
            .await
            .expect("cancelled");
        let shown = dialog.shown.lock().expect("lock").clone();
        assert_eq!(
            shown,
            vec![(
                "Cancel this order?".to_string(),
                "BUY 10 AAPL LMT 150.00 DAY".to_string()
            )]
        );
        let sent = h.api.mutations();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::DELETE);
        assert_eq!(sent[0].path, "/v1/accounts/19816/orders/broker-ip-1");
        assert!(sent[0].guarded, "TradingGuard attached");
        assert_eq!(sent[0].timeout, Some(trading::CANCEL_REPLACE_TIMEOUT));
        assert!(h.api.open_orders().is_empty(), "now CANCELED");
        assert_eq!(
            h.audit(),
            vec![("cancel".to_string(), Some("ok".to_string()))]
        );
    }

    #[tokio::test]
    async fn s4_cancel_safe_button_sends_nothing() {
        let h = H::new(FakeApi::new().with_open_orders(vec![open_order("ip-1")]));
        let err = h
            .cancel(Arc::new(FakeDialog::answers([false])), "broker-ip-1")
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(h.api.mutations().is_empty(), "nothing sent");
        assert_eq!(
            h.audit(),
            vec![("dialog_declined".to_string(), Some("declined".to_string()))]
        );
    }

    #[tokio::test]
    async fn s2_cancel_allowed_when_live_off() {
        // Live trading is off (never turned on); cancels don't consult it at all.
        let (live, _) = live();
        assert!(!live.is_on());
        let h =
            H::new(FakeApi::new().with_open_orders(vec![open_order("ip-1"), open_order("ip-2")]));
        h.cancel(yes(), "broker-ip-1").await.expect("single cancel");
        let out = h.cancel_all(yes()).await.expect("cancel all");
        assert_eq!(out.requested, 1);
        assert_eq!(h.api.mutations().len(), 2);
    }

    #[tokio::test]
    async fn cancel_accepts_pending_cancel_and_canceled() {
        for status in ["PENDING_CANCEL", "CANCELED"] {
            let h = H::new(
                FakeApi::new()
                    .with_open_orders(vec![open_order("ip-1")])
                    .on_mutation(MutationBehaviour::Ok(status)),
            );
            h.cancel(yes(), "broker-ip-1").await.expect(status);
        }
    }

    #[tokio::test]
    async fn s12_cancel_timeout_rereads_order_no_retry() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![open_order("ip-1")])
                .on_mutation(MutationBehaviour::Timeout { applied: true }),
        );
        let err = h.cancel(yes(), "broker-ip-1").await.expect_err("unknown");
        assert_eq!(err.kind, ErrorKind::OutcomeUnknown);
        assert_eq!(
            err.message,
            "ClearStreet didn't confirm the cancel. The order now shows as CANCELED. Nothing was retried. Check the order list for the final status."
        );
        assert_eq!(h.api.mutations().len(), 1, "exactly one DELETE");
        assert_eq!(
            h.audit(),
            vec![("cancel".to_string(), Some("unknown".to_string()))]
        );
    }

    #[tokio::test]
    async fn s12_cancel_server_error_is_unknown_no_retry() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![open_order("ip-1")])
                .on_mutation(MutationBehaviour::Err(AppError::server())),
        );
        let err = h.cancel(yes(), "broker-ip-1").await.expect_err("unknown");
        assert_eq!(err.kind, ErrorKind::OutcomeUnknown);
        assert!(err.message.contains("now shows as NEW"), "{}", err.message);
        assert_eq!(h.api.mutations().len(), 1);
    }

    #[tokio::test]
    async fn cancel_refused_shows_api_message_no_retry() {
        // Mock answers 400 for an order that closed meanwhile; the real code is undocumented.
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![open_order("ip-1")])
                .on_mutation(MutationBehaviour::Reply(
                    400,
                    json!({ "error": { "code": 400, "message": "Order is not open" }, "metadata": { "request_id": "rid-9" } }),
                )),
        );
        let err = h.cancel(yes(), "broker-ip-1").await.expect_err("refused");
        assert_eq!(err.kind, ErrorKind::Api);
        assert_eq!(err.message, "Order is not open");
        assert_eq!(err.request_id.as_deref(), Some("rid-9"));
        assert_eq!(h.api.mutations().len(), 1);
        assert_eq!(
            h.audit(),
            vec![("cancel".to_string(), Some("rejected".to_string()))]
        );
    }

    #[tokio::test]
    async fn cancel_closed_order_is_blocked_before_dialog() {
        let h = H::new(
            FakeApi::new().with_broker_orders(vec![order("ip-1", "AAPL", "BUY", "10", "FILLED")]),
        );
        let dialog = yes();
        let err = h
            .cancel(dialog.clone(), "broker-ip-1")
            .await
            .expect_err("closed");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "This order is no longer open (FILLED). Nothing was sent."
        );
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert!(h.api.mutations().is_empty());
    }

    #[tokio::test]
    async fn cancel_rejects_odd_order_ids() {
        let h = H::new(FakeApi::new());
        for bad in ["", "a/b", "x?y=1", "../orders"] {
            let err = h.cancel(yes(), bad).await.expect_err(bad);
            assert_eq!(err.kind, ErrorKind::Blocked);
        }
        assert!(h.api.calls().is_empty());
    }

    #[tokio::test]
    async fn cancel_account_switch_during_dialog_sends_nothing() {
        let h = H::new(FakeApi::new().with_open_orders(vec![open_order("ip-1")]));
        let current = || Some(22070);
        let err = cancel_order(
            &CancelDeps {
                api: &h.api,
                dialog: yes(),
                db: h.db.clone(),
                account_id: ACCOUNT,
                current_account: &current,
            },
            "broker-ip-1",
        )
        .await
        .expect_err("switched");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert!(h.api.mutations().is_empty());
    }

    /// Account switch right before the DELETE leaves the app (after the post-dialog
    /// check): the guard's precheck refuses, nothing is sent, reported as not sent.
    #[tokio::test]
    async fn cancel_account_switch_just_before_send_is_not_sent() {
        for all in [false, true] {
            let now = Arc::new(std::sync::Mutex::new(Some(ACCOUNT)));
            let n = now.clone();
            let api = FakeApi::new()
                .with_open_orders(vec![open_order("ip-1")])
                .before_guarded_send(Box::new(move || {
                    *n.lock().expect("lock") = Some(22070);
                }));
            let db = Arc::new(Db::open_in_memory().expect("db"));
            let current = || *now.lock().expect("lock");
            let deps = CancelDeps {
                api: &api,
                dialog: yes(),
                db: db.clone(),
                account_id: ACCOUNT,
                current_account: &current,
            };
            let err = if all {
                cancel_all_orders(&deps)
                    .await
                    .map(|_| ())
                    .expect_err("not sent")
            } else {
                cancel_order(&deps, "broker-ip-1")
                    .await
                    .expect_err("not sent")
            };
            assert_eq!(err.kind, ErrorKind::Blocked, "all={all}");
            assert_eq!(err.message, MSG_ACCOUNT_CHANGED);
            assert!(api.mutations().is_empty(), "nothing sent");
            let action = if all { "cancel_all" } else { "cancel" };
            assert_eq!(
                db::audit_rows(&db),
                vec![(action.to_string(), Some("rejected".to_string()))]
            );
        }
    }

    /// A 429 paused the client while the dialog was open: the DELETE is refused at once
    /// (never queued behind the pause), nothing reaches the server, and it is reported
    /// as not sent: no `outcome_unknown`, no read-back.
    #[tokio::test(flavor = "multi_thread")]
    async fn s12_cancel_refused_while_rate_limited_not_sent() {
        use crate::clearstreet::client::MSG_SLOW_DOWN;
        use crate::clearstreet::test_server::TestServer;
        for all in [false, true] {
            let reply = if all {
                test_support::ok(json!([open_order("ip-1")]))
            } else {
                test_support::ok(open_order("ip-1"))
            };
            let server = TestServer::start(vec![reply]).await;
            let limiter = Arc::new(crate::clearstreet::RateLimiter::default());
            let client = test_support::client(&server, limiter.clone());
            let db = Arc::new(Db::open_in_memory().expect("db"));
            let current = || Some(ACCOUNT);
            let deps = CancelDeps {
                api: &client,
                dialog: Arc::new(test_support::PausesLimiterThenConfirms(limiter)),
                db: db.clone(),
                account_id: ACCOUNT,
                current_account: &current,
            };
            let res = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                if all {
                    cancel_all_orders(&deps).await.map(|_| ())
                } else {
                    cancel_order(&deps, "broker-ip-1").await
                }
            })
            .await
            .expect("refused at once, not after the pause");
            let err = res.expect_err("refused");
            assert_eq!(err.kind, ErrorKind::Blocked, "all={all}");
            assert_eq!(err.message, MSG_SLOW_DOWN);
            let reqs = server.requests();
            assert_eq!(
                reqs.len(),
                1,
                "only the GET for the dialog reached the server"
            );
            assert_eq!(reqs[0].method, "GET");
            let action = if all { "cancel_all" } else { "cancel" };
            assert_eq!(
                db::audit_rows(&db),
                vec![(action.to_string(), Some("rejected".to_string()))]
            );
        }
    }

    /// A pasted key is being validated when the DELETE would leave: the client's app-wide
    /// precheck (`Session::guarded_precheck`) refuses; nothing is sent, reported as not
    /// sent.
    #[tokio::test]
    async fn cancel_refused_while_a_pasted_key_is_checked_not_sent() {
        use crate::clearstreet::test_server::TestServer;
        use crate::safety::live::KEY_CHECK_MESSAGE;
        for all in [false, true] {
            let reply = if all {
                test_support::ok(json!([open_order("ip-1")]))
            } else {
                test_support::ok(open_order("ip-1"))
            };
            let server = TestServer::start(vec![reply]).await;
            let client = test_support::client(
                &server,
                Arc::new(crate::clearstreet::RateLimiter::default()),
            );
            client.set_guarded_precheck(Arc::new(|| Err(AppError::blocked(KEY_CHECK_MESSAGE))));
            let db = Arc::new(Db::open_in_memory().expect("db"));
            let current = || Some(ACCOUNT);
            let deps = CancelDeps {
                api: &client,
                dialog: yes(),
                db: db.clone(),
                account_id: ACCOUNT,
                current_account: &current,
            };
            let err = if all {
                cancel_all_orders(&deps)
                    .await
                    .map(|_| ())
                    .expect_err("refused")
            } else {
                cancel_order(&deps, "broker-ip-1")
                    .await
                    .expect_err("refused")
            };
            assert_eq!(err.kind, ErrorKind::Blocked);
            assert_eq!(err.message, "Checking your new API key\u{2026}");
            assert_eq!(server.requests().len(), 1, "only the GET");
        }
    }

    #[tokio::test]
    async fn s4_cancel_all_requires_dialog_confirm() {
        let h =
            H::new(FakeApi::new().with_open_orders(vec![open_order("ip-1"), open_order("ip-2")]));
        let dialog = yes();
        let out = h.cancel_all(dialog.clone()).await.expect("cancelled");
        assert_eq!(out, CancelAllResult { requested: 2 });
        let shown = dialog.shown.lock().expect("lock").clone();
        assert_eq!(shown[0].0, "Cancel all 2 open orders?");
        assert_eq!(
            shown[0].1,
            "BUY 10 AAPL LMT 150.00 DAY\nBUY 10 AAPL LMT 150.00 DAY\n\nFilled shares are not reversed."
        );
        let sent = h.api.mutations();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::DELETE);
        assert_eq!(sent[0].path, "/v1/accounts/19816/orders");
        assert!(sent[0].guarded);
        assert_eq!(
            h.audit(),
            vec![("cancel_all".to_string(), Some("ok".to_string()))]
        );
    }

    #[tokio::test]
    async fn s4_cancel_all_safe_button_sends_nothing() {
        let h = H::new(FakeApi::new().with_open_orders(vec![open_order("ip-1")]));
        let err = h
            .cancel_all(Arc::new(FakeDialog::answers([false])))
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(h.api.mutations().is_empty());
        assert_eq!(
            h.audit(),
            vec![("dialog_declined".to_string(), Some("declined".to_string()))]
        );
    }

    #[tokio::test]
    async fn cancel_all_nothing_open_sends_nothing() {
        let h = H::new(FakeApi::new());
        let dialog = yes();
        let out = h.cancel_all(dialog.clone()).await.expect("ok");
        assert_eq!(out.requested, 0);
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert!(h.api.mutations().is_empty());
    }

    #[tokio::test]
    async fn cancel_all_404_means_nothing_to_cancel() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![open_order("ip-1")])
                .on_mutation(MutationBehaviour::Reply(
                    404,
                    json!({ "error": { "code": 404, "message": "No orders match the specified filters" }, "metadata": { "request_id": "r" } }),
                )),
        );
        let out = h.cancel_all(yes()).await.expect("not an error");
        assert_eq!(out.requested, 0);
        assert_eq!(
            h.audit(),
            vec![("cancel_all".to_string(), Some("ok".to_string()))]
        );
    }

    #[tokio::test]
    async fn s12_cancel_all_timeout_is_unknown_no_retry() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![open_order("ip-1"), open_order("ip-2")])
                .on_mutation(MutationBehaviour::Timeout { applied: false }),
        );
        let err = h.cancel_all(yes()).await.expect_err("unknown");
        assert_eq!(err.kind, ErrorKind::OutcomeUnknown);
        assert_eq!(
            err.message,
            "ClearStreet didn't confirm the cancel. 2 order(s) still show as open. Nothing was retried. Check the order list for the final status."
        );
        assert_eq!(h.api.mutations().len(), 1, "exactly one DELETE");
        assert_eq!(
            h.audit(),
            vec![("cancel_all".to_string(), Some("unknown".to_string()))]
        );
    }

    #[tokio::test]
    async fn cancel_all_forbidden_is_refused() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![open_order("ip-1")])
                .on_mutation(MutationBehaviour::Err(AppError::forbidden("nope"))),
        );
        let err = h.cancel_all(yes()).await.expect_err("forbidden");
        assert_eq!(err.kind, ErrorKind::Forbidden);
        assert_eq!(h.api.mutations().len(), 1);
    }

    #[test]
    fn cancel_all_copy_caps_the_list() {
        let orders: Vec<Order> = (0..25)
            .map(|i| serde_json::from_value(open_order(&format!("ip-{i}"))).expect("order"))
            .collect();
        let (title, message) = cancel_all_copy(&orders);
        assert_eq!(title, "Cancel all 25 open orders?");
        let one: Vec<Order> = vec![serde_json::from_value(open_order("ip-1")).expect("order")];
        assert_eq!(cancel_all_copy(&one).0, "Cancel 1 open order?");
        assert_eq!(message.lines().count(), 20 + 1 + 1 + 1);
        assert!(message.contains("…and 5 more\n\nFilled shares are not reversed."));
    }
}
