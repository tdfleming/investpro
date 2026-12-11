//! `submit_batch` (SAFETY.md §4, S-2, S-4, S-5, S-12, S-16; UI_SPEC §6.3).
//!
//! 1. Live trading must be on for the account.
//! 2. The token must exist, be unused, unexpired and for the same account.
//! 3. Only orders whose preview succeeded are sent.
//! 4. Native dialog; the safe button sends nothing and leaves the token valid.
//!    Live trading and the selected account are checked again after the dialog closes.
//!    Guided mode (N3-02, SAFETY.md N-5/N-6), from what the preview stored with the token:
//!    before the cool-off ends the submit is refused (`blocked`, token kept, no dialog);
//!    when the batch went over a plan limit, the "Go above your plan's limit?" dialog comes
//!    **first** (its safe button sends nothing: `cancelled_by_user`, token kept), then this
//!    dialog. A Pro batch has no stored decision and nothing changes.
//! 5. The token is consumed; `audit_log` `submit_started` and a `pending_send`
//!    `unknown_orders` row per order are written **before** the call (if either write
//!    fails, nothing is sent).
//! 6. `POST …/orders` with exactly the stored request JSON, once (`trading.rs`).
//! 7. The response is mapped to `SubmitResult` ([`map_response`]); rows of accepted and
//!    rejected orders are deleted, rows of unknown orders become `checking` and are handed
//!    to reconciliation (§5); `submit_finished` is audited.
//!
//! N3-04 (Guided batch previewed with a `guidedPlanId`): the dialog has the extra line
//! `Guided mode · reason: {label}` (UI_SPEC §10.11). After the dialog is confirmed and the
//! token consumed, **before** the audit row and the request, exactly one journal trade
//! entry is written (linked to the client order ids); if it can't be written nothing is
//! sent. After the response, before reconciliation starts, its outcome follows the result
//! (`guided::journal::real_outcome`: unknown → `unknown` until reconciled; never retried).
//! A declined dialog writes nothing; a Pro batch never has a journal part.

use std::collections::HashMap;
use std::sync::Arc;

use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::{Value, json};

use super::trading;
use crate::checked;
use crate::clearstreet::models::{OrderType, Side};
use crate::clearstreet::{ClearStreetApi, Envelope};
use crate::db::{self, AuditAction, Db, UnknownOrder, UnknownState};
use crate::error::{AppError, ErrorKind};
use crate::guided::journal::{self, TradeReason, WrittenTrade};
use crate::guided::rules::{ACK_CONFIRM_LABEL, ACK_SAFE_LABEL, ACK_TITLE};
use crate::orders::summary::fmt_money;
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::live::{LiveTrading, SelectedAccount, account_label};
use crate::safety::preview::{PREVIEW_EXPIRED_MESSAGE, PreviewOutcome, PreviewStore, StoredOrder};

pub const SAFE_LABEL: &str = "Cancel";
pub const MSG_NOTHING_READY: &str =
    "Nothing to send: every order in this preview was rejected. Fix them and preview again.";
pub const MSG_FORBIDDEN: &str = "This key isn't allowed to place orders.";
pub const MSG_ACCOUNT_CHANGED: &str =
    "The account changed while you were confirming. Nothing was sent.";
const MSG_ORDER_REJECTED: &str = "ClearStreet rejected this order.";

/// IPC.md `SubmitResult.accepted[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedOrder {
    pub client_order_id: String,
    pub order_id: String,
    /// The API status as returned (e.g. `NEW`, `PENDING_NEW`, or a value we don't know).
    pub status: String,
}

/// IPC.md `SubmitResult.rejected[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectedOrder {
    pub client_order_id: String,
    pub error_type: String,
    pub message: String,
}

/// IPC.md `SubmitResult.unknown[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnknownOrderRef {
    pub client_order_id: String,
}

/// IPC.md `SubmitResult`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitResult {
    pub accepted: Vec<AcceptedOrder>,
    pub rejected: Vec<RejectedOrder>,
    pub unknown: Vec<UnknownOrderRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

impl SubmitResult {
    fn reject(&mut self, order: &StoredOrder, error_type: &str, message: &str) {
        self.rejected.push(RejectedOrder {
            client_order_id: order.client_order_id.clone(),
            error_type: error_type.to_string(),
            message: message.to_string(),
        });
    }

    fn unknown(&mut self, order: &StoredOrder) {
        self.unknown.push(UnknownOrderRef {
            client_order_id: order.client_order_id.clone(),
        });
    }

    /// Audit outcome: any unknown → `unknown`; nothing accepted → `rejected`; else `ok`.
    pub fn outcome(&self) -> &'static str {
        if !self.unknown.is_empty() {
            "unknown"
        } else if self.accepted.is_empty() {
            "rejected"
        } else {
            "ok"
        }
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// The orders a 400 risk rejection names: `details[].subject = "order:<id>"` (with `type`
/// and `description`) or `details[].metadata.order_id` (with `reason`). Whether `<id>` is
/// our client ID or the broker's order ID is undocumented. Callers match only our client
/// ID (deliberately conservative): any other id leaves the whole batch unknown so it is
/// reconciled by lookup.
fn named_orders(details: &[Value]) -> HashMap<String, (String, String)> {
    let mut named: HashMap<String, (String, String)> = HashMap::new();
    for d in details {
        if let Some(id) = str_of(d, "subject").and_then(|s| s.strip_prefix("order:")) {
            let kind = str_of(d, "type").unwrap_or("REJECTED").to_string();
            let description = str_of(d, "description").unwrap_or_default().to_string();
            named.insert(id.to_string(), (kind, description));
        }
    }
    for d in details {
        if let Some(id) = d.get("metadata").and_then(|m| str_of(m, "order_id")) {
            named.entry(id.to_string()).or_insert_with(|| {
                (
                    str_of(d, "reason").unwrap_or("REJECTED").to_string(),
                    String::new(),
                )
            });
        }
    }
    named
}

/// SAFETY.md §4 "Interpreting the submit response". `orders` are exactly the orders that
/// were sent. When in doubt an order is **unknown** (reconciled), never "rejected": a
/// wrong "rejected" invites the user to send it twice.
pub fn map_response(
    orders: &[&StoredOrder],
    response: Result<Envelope<Value>, AppError>,
) -> SubmitResult {
    let mut result = SubmitResult::default();
    match response {
        Ok(env) => {
            result.request_id = env.request_id().map(str::to_owned);
            let status = env.http_status;
            if (200..300).contains(&status) {
                let Some(items) = env.data.as_ref().and_then(Value::as_array) else {
                    tracing::warn!(request_id = ?result.request_id, "submit 2xx without an order list");
                    orders.iter().for_each(|o| result.unknown(o));
                    return result;
                };
                for o in orders {
                    let item = items
                        .iter()
                        .find(|i| str_of(i, "client_order_id") == Some(o.client_order_id.as_str()));
                    match item {
                        None => result.unknown(o),
                        Some(i) if str_of(i, "status") == Some("REJECTED") => {
                            let details: Vec<&str> = i
                                .get("details")
                                .and_then(Value::as_array)
                                .map(|d| d.iter().filter_map(Value::as_str).collect())
                                .unwrap_or_default();
                            let message = if details.is_empty() {
                                MSG_ORDER_REJECTED.to_string()
                            } else {
                                details.join("; ")
                            };
                            result.reject(o, "REJECTED", &message);
                        }
                        Some(i) => match str_of(i, "id") {
                            Some(id) => result.accepted.push(AcceptedOrder {
                                client_order_id: o.client_order_id.clone(),
                                order_id: id.to_string(),
                                status: str_of(i, "status").unwrap_or("OTHER").to_string(),
                            }),
                            // Listed but without a broker id: can't be sure what it is.
                            None => result.unknown(o),
                        },
                    }
                }
                return result;
            }
            let error = env.error.as_ref();
            let message = error.map_or("ClearStreet rejected the request.", |e| e.message.as_str());
            let details = error
                .and_then(|e| e.details.as_deref())
                .filter(|d| !d.is_empty());
            match (status, details) {
                (400, Some(details)) => {
                    // Risk check: the named order is rejected; whether the others were
                    // accepted is undocumented, so they are all unknown.
                    let named = named_orders(details);
                    for o in orders {
                        let hit = named.get(&o.client_order_id);
                        match hit {
                            Some((kind, description)) => {
                                let text = if description.is_empty() {
                                    message
                                } else {
                                    description
                                };
                                result.reject(o, kind, text);
                            }
                            None => result.unknown(o),
                        }
                    }
                }
                (400 | 422, _) => {
                    // Malformed request: nothing was accepted. This is a bug on our side.
                    tracing::error!(status, request_id = ?result.request_id, message, "submit rejected as malformed");
                    for o in orders {
                        result.reject(o, "INVALID_REQUEST", message);
                    }
                }
                _ => {
                    tracing::warn!(status, request_id = ?result.request_id, "unexpected submit status; outcome unknown");
                    orders.iter().for_each(|o| result.unknown(o));
                }
            }
        }
        Err(e) => {
            result.request_id = e.request_id.clone();
            match e.kind {
                ErrorKind::Forbidden => {
                    for o in orders {
                        result.reject(o, "FORBIDDEN", MSG_FORBIDDEN);
                    }
                }
                // Refused before anything left the app.
                ErrorKind::Blocked | ErrorKind::NotConnected => {
                    for o in orders {
                        result.reject(o, "NOT_SENT", &e.message);
                    }
                }
                // 401, 429, 5xx, timeouts, dropped connections, unreadable responses.
                _ => {
                    tracing::warn!(kind = ?e.kind, request_id = ?e.request_id, "submit outcome unknown");
                    orders.iter().for_each(|o| result.unknown(o));
                }
            }
        }
    }
    result
}

/// Title, message, safe label, confirm label of the submit dialog (UI_SPEC §6.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitDialogCopy {
    pub title: String,
    pub message: String,
    pub safe_label: String,
    pub confirm_label: String,
}

fn priced_at_limit(t: OrderType) -> bool {
    matches!(
        t,
        OrderType::Limit | OrderType::StopLimit | OrderType::TrailingStopLimit
    )
}

/// UI_SPEC §6.3 "Submit batch". Lines come from the stored requests (what is sent).
///
/// The amounts come from ClearStreet's preview, so the sums are checked: an overflow is
/// `validation` "That amount is too large." (the submit stops before the dialog; nothing
/// is sent), never a panic.
pub fn submit_dialog_copy(
    account: SelectedAccount,
    orders: &[&StoredOrder],
) -> Result<SubmitDialogCopy, AppError> {
    submit_dialog_copy_guided(account, orders, None)
}

/// UI_SPEC §10.11 "Submit (real, Guided)": the extra line before the footer.
pub fn guided_reason_line(reason: TradeReason) -> String {
    format!("Guided mode \u{b7} reason: {}", reason.label())
}

/// [`submit_dialog_copy`], with the Guided line when the batch came from a Guided plan.
pub fn submit_dialog_copy_guided(
    account: SelectedAccount,
    orders: &[&StoredOrder],
    guided_reason: Option<TradeReason>,
) -> Result<SubmitDialogCopy, AppError> {
    let n = orders.len();
    let plural = if n == 1 { "" } else { "s" };
    let mut net = Decimal::ZERO;
    let mut bp: Option<Decimal> = None;
    let mut bp_change = Decimal::ZERO;
    for o in orders {
        if let PreviewOutcome::Ready(f) = &o.outcome {
            net = match o.request.side {
                Side::Sell => checked::sub(net, f.net_amount.abs())?,
                _ => checked::add(net, f.net_amount.abs())?,
            };
            bp.get_or_insert(f.buying_power_before);
            bp_change = checked::add(bp_change, f.buying_power_change)?;
        }
    }
    let estimate = if net.is_sign_negative() && !net.is_zero() {
        format!("Est. proceeds  {}", fmt_money(net.abs()))
    } else {
        format!("Est. cost  {}", fmt_money(net))
    };
    let bp_after = format!(
        "BP after  {}",
        fmt_money(checked::add(bp.unwrap_or_default(), bp_change)?)
    );
    let limit = orders
        .iter()
        .filter(|o| priced_at_limit(o.request.order_type))
        .count();
    let assumption = if limit == n {
        "Assumes a full fill at the limit price."
    } else if limit == 0 {
        "Assumes a full fill at the current price."
    } else {
        "Assumes a full fill at the limit price (market orders: the current price)."
    };
    let lines: Vec<&str> = orders.iter().map(|o| o.dialog_line.as_str()).collect();
    let guided = guided_reason
        .map(|r| format!("{}\n\n", guided_reason_line(r)))
        .unwrap_or_default();
    Ok(SubmitDialogCopy {
        title: format!("Send {n} live order{plural}?"),
        message: format!(
            "Account {}\n\n{}\n\n{estimate}\n{bp_after}\n\n{guided}{assumption} Not a guarantee of fill or final cost. Real money.",
            account_label(account),
            lines.join("\n"),
        ),
        safe_label: SAFE_LABEL.to_string(),
        confirm_label: format!("Send {n} order{plural}"),
    })
}

/// Starts reconciliation for unknown orders already written to `unknown_orders`.
pub type UnknownTracker<'a> = &'a (dyn Fn(i64, Vec<String>) + Send + Sync);

pub struct SubmitDeps<'a> {
    pub api: &'a dyn ClearStreetApi,
    pub previews: &'a PreviewStore,
    pub live: &'a LiveTrading,
    pub dialog: Arc<dyn ConfirmDialog>,
    pub db: Arc<Db>,
    /// The selected account when the command started (and its subtype for the dialog).
    pub account: SelectedAccount,
    /// The selected account now; re-read after the dialog closes.
    pub current_account: &'a (dyn Fn() -> Option<i64> + Send + Sync),
    pub track_unknown: UnknownTracker<'a>,
}

/// One `pending_send` row per order about to be sent (full request JSON). Written before
/// `POST /orders` so a crash during the request leaves a record (SAFETY.md §5 step 1).
fn pending_rows(account_id: i64, orders: &[&StoredOrder]) -> Vec<UnknownOrder> {
    let now = chrono::Utc::now();
    orders
        .iter()
        .map(|o| UnknownOrder {
            client_order_id: o.client_order_id.clone(),
            account_id,
            draft_json: serde_json::to_string(&o.leg_draft).unwrap_or_else(|_| "{}".into()),
            request_json: o.request_json.to_string(),
            summary: o.summary.clone(),
            state: UnknownState::PendingSend,
            attempts: 0,
            broker_order_id: None,
            last_error: None,
            created_at: now,
            updated_at: now,
        })
        .collect()
}

/// Writes every row or none (one transaction).
async fn write_pending(db: &Arc<Db>, rows: Vec<UnknownOrder>) -> Result<(), AppError> {
    let db = db.clone();
    tokio::task::spawn_blocking(move || db::insert_unknown_orders(&db, &rows))
        .await
        .map_err(AppError::from)?
}

/// After the response: rows of orders with a known outcome (accepted, rejected) are
/// deleted; rows of unknown orders become `checking`. Returns the ids now `checking`.
/// Failures are logged only: a row left `pending_send` becomes `checking` at the next
/// app start and is reconciled then.
async fn settle_pending(db: &Arc<Db>, known: Vec<String>, unknown: Vec<String>) -> Vec<String> {
    let db = db.clone();
    let res = tokio::task::spawn_blocking(move || {
        if let Err(e) = db::delete_pending_sends(&db, &known) {
            tracing::error!(error = %e.message, "couldn't clear pending-send rows");
        }
        unknown
            .into_iter()
            .filter(|id| {
                match db::transition_unknown_order(
                    &db,
                    id,
                    &[UnknownState::PendingSend],
                    UnknownState::Checking,
                    None,
                    0,
                    None,
                ) {
                    Ok(changed) => changed,
                    Err(e) => {
                        tracing::error!(error = %e.message, client_order_id = %id, "couldn't mark unknown order for checking");
                        false
                    }
                }
            })
            .collect::<Vec<_>>()
    })
    .await;
    res.unwrap_or_else(|e| {
        tracing::error!(error = %e, "couldn't record unknown orders");
        vec![]
    })
}

/// Journal entries were written but the request never left the app: `not_sent` (logged).
async fn journal_not_sent(db: &Arc<Db>, entries: &[WrittenTrade]) {
    for entry in entries {
        let (db, id) = (db.clone(), entry.id.clone());
        let done = tokio::task::spawn_blocking(move || {
            journal::mark_not_sent(&db, &id, chrono::Utc::now())
        })
        .await;
        if !matches!(done, Ok(Ok(_))) {
            tracing::error!("couldn't mark the journal entry not sent");
        }
    }
}

/// Service behind `submit_batch` (see the module docs for the steps).
pub async fn submit_batch(deps: &SubmitDeps<'_>, token: &str) -> Result<SubmitResult, AppError> {
    let account_id = deps.account.id;
    // 1. S-2: live trading on, for this account.
    deps.live.require_on_for(account_id)?;
    // 2. S-6: token valid (marks it "confirming").
    let batch = deps.previews.begin_submit(token, account_id)?;
    // N-6 (Guided): refused before the cool-off ends, before any dialog; token kept.
    if let Some(e) = batch.guided.as_ref().and_then(|g| g.cool_off_refusal()) {
        deps.previews.cancel_submit(token);
        return Err(e);
    }
    // Guided mode only sends batches the N-rules checked. (A mode change drops every
    // token, so this is a second line of defence.)
    if batch.guided.is_none() && deps.previews.money_gate().is_guided() {
        deps.previews.cancel_submit(token);
        return Err(AppError::blocked(PREVIEW_EXPIRED_MESSAGE));
    }
    // 3. Only READY orders.
    let ready = batch.ready_orders();
    if ready.is_empty() {
        deps.previews.cancel_submit(token);
        return Err(AppError::blocked(MSG_NOTHING_READY));
    }
    // 4. S-4: native dialog, raised from Rust on a blocking thread.
    let guided_reason = batch.journal.first().map(|j| j.reason);
    let copy = match submit_dialog_copy_guided(deps.account, &ready, guided_reason) {
        Ok(copy) => copy,
        Err(e) => {
            // M1: an estimate too large to add up; nothing was sent and the token stays
            // usable until it expires (like the safe button).
            deps.previews.cancel_submit(token);
            return Err(e);
        }
    };
    let ids: Vec<String> = ready.iter().map(|o| o.client_order_id.clone()).collect();
    // N-5 (Guided): "Go above your plan's limit?" first; declining sends nothing.
    if let Some(ack) = batch.guided.as_ref().and_then(|g| g.acknowledge()) {
        let dialog = deps.dialog.clone();
        let message = ack.dialog_message();
        let asked = tokio::task::spawn_blocking(move || {
            dialog.confirm(ACK_TITLE, &message, ACK_SAFE_LABEL, ACK_CONFIRM_LABEL)
        })
        .await;
        // DB_SCHEMA.md 0003: one `guided_ack` row per answer (`ok` / `declined`).
        let ack_row = |summary: String| {
            audit::entry(
                AuditAction::GuidedAck,
                Some(account_id),
                Some(token.to_string()),
                ids.clone(),
                summary,
            )
        };
        match asked {
            Ok(true) => {
                audit::record(
                    &deps.db,
                    ack_row(format!("{ACK_TITLE} {ACK_CONFIRM_LABEL}")),
                    "ok",
                    None,
                )
                .await;
            }
            Ok(false) => {
                deps.previews.cancel_submit(token);
                audit::record(
                    &deps.db,
                    ack_row(format!("{ACK_TITLE} {ACK_SAFE_LABEL}")),
                    "declined",
                    None,
                )
                .await;
                return Err(AppError::cancelled_by_user());
            }
            Err(e) => {
                deps.previews.cancel_submit(token);
                return Err(AppError::from(e));
            }
        }
    }
    let dialog = deps.dialog.clone();
    let shown = copy.clone();
    let confirmed = tokio::task::spawn_blocking(move || {
        dialog.confirm(
            &shown.title,
            &shown.message,
            &shown.safe_label,
            &shown.confirm_label,
        )
    })
    .await;
    let confirmed = match confirmed {
        Ok(c) => c,
        Err(e) => {
            deps.previews.cancel_submit(token);
            return Err(AppError::from(e));
        }
    };
    let lines = ready
        .iter()
        .map(|o| o.summary.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if !confirmed {
        deps.previews.cancel_submit(token);
        audit::record(
            &deps.db,
            audit::entry(
                AuditAction::DialogDeclined,
                Some(account_id),
                Some(token.to_string()),
                ids,
                format!("{} {SAFE_LABEL}", copy.title),
            ),
            "declined",
            None,
        )
        .await;
        return Err(AppError::cancelled_by_user());
    }
    // Things may have changed while the dialog was open.
    if let Err(e) = deps.live.require_on_for(account_id) {
        deps.previews.cancel_submit(token);
        return Err(e);
    }
    if (deps.current_account)() != Some(account_id) {
        deps.previews.cancel_submit(token);
        return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
    }
    // 5. Single use; then the audit row before anything is sent (S-16).
    let batch = deps.previews.consume(token, account_id)?;
    let ready = batch.ready_orders();
    // N5-05 (L3): a coach rebalance is sent once. Taken back below when nothing left the app.
    let claim = journal::claim_sent(&batch.journal)?;
    // N3-04: the Guided trade's journal entry (a coach rebalance: one per order), after the
    // dialog and before anything is sent. If it can't be written, nothing is sent (like the
    // audit row).
    let entries = if batch.journal.is_empty() {
        vec![]
    } else {
        let (db, seeds) = (deps.db.clone(), batch.journal.clone());
        let ready: Vec<(String, String)> = ready
            .iter()
            .map(|o| (o.draft_id.clone(), o.client_order_id.clone()))
            .collect();
        let now = chrono::Utc::now();
        let written = tokio::task::spawn_blocking(move || {
            journal::write_trades(&db, &seeds, Some(account_id), &ready, now)
        })
        .await
        .map_err(AppError::from)
        .and_then(|w| w);
        match written {
            Ok(entries) => entries,
            Err(e) => {
                claim.release();
                return Err(e);
            }
        }
    };
    let started = match audit::start(
        &deps.db,
        audit::entry(
            AuditAction::SubmitStarted,
            Some(account_id),
            Some(token.to_string()),
            ids.clone(),
            lines.clone(),
        ),
    )
    .await
    {
        Ok(id) => id,
        Err(e) => {
            journal_not_sent(&deps.db, &entries).await;
            claim.release();
            return Err(e);
        }
    };
    // ...and a `pending_send` row per order (SAFETY.md §5 step 1): if the app dies during
    // the request, the next start reconciles them. If they can't be written, nothing is
    // sent (like the audit row).
    if let Err(e) = write_pending(&deps.db, pending_rows(account_id, &ready)).await {
        tracing::error!(error = %e.message, "couldn't record orders before sending; nothing sent");
        journal_not_sent(&deps.db, &entries).await;
        claim.release();
        audit::finish(
            &deps.db,
            started,
            "error",
            None,
            Some(json!({ "notSent": e.message }).to_string()),
        )
        .await;
        return Err(e);
    }

    // 6. Exactly the stored JSON, once (S-5, S-12).
    let body = Value::Array(ready.iter().map(|o| o.request_json.clone()).collect());
    tracing::info!(account_id, orders = ready.len(), "submitting orders");
    // Checked again by the client right before the request leaves the app (after any
    // rate-limit wait): live trading still on for this account, account still selected.
    let still_allowed = || -> Result<(), AppError> {
        deps.live.require_on_for(account_id)?;
        if (deps.current_account)() != Some(account_id) {
            return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
        }
        Ok(())
    };
    let response = trading::submit_orders(deps.api, account_id, body, &still_allowed).await;
    let http_status = match &response {
        Ok(env) => Some(env.http_status),
        Err(e) => e.http_status,
    };

    // 7. Map, reconcile unknowns, audit.
    let result = map_response(&ready, response);
    let nothing_left = result.accepted.is_empty()
        && result.unknown.is_empty()
        && result.rejected.iter().all(|r| r.error_type == "NOT_SENT");
    if nothing_left {
        claim.release();
    }
    // The journal follows the result before reconciliation can start (N3-04).
    for entry in entries {
        let mine = |id: &String| entry.client_order_ids.contains(id);
        let accepted = result.accepted.iter().filter(|a| mine(&a.client_order_id));
        let brokers: Vec<String> = accepted.map(|a| a.order_id.clone()).collect();
        let unknown = result.unknown.iter().filter(|u| mine(&u.client_order_id));
        let outcome = journal::real_outcome(brokers.len(), unknown.count());
        let (db, id) = (deps.db.clone(), entry.id.clone());
        let done = tokio::task::spawn_blocking(move || {
            journal::record_real_result(&db, &id, outcome, &brokers, chrono::Utc::now())
        })
        .await;
        match done {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                tracing::error!(error = %e.message, "couldn't record the journal outcome")
            }
            Err(e) => tracing::error!(error = %e, "couldn't record the journal outcome"),
        }
    }
    let known: Vec<String> = result
        .accepted
        .iter()
        .map(|a| a.client_order_id.clone())
        .chain(result.rejected.iter().map(|r| r.client_order_id.clone()))
        .collect();
    let unknown: Vec<String> = result
        .unknown
        .iter()
        .map(|u| u.client_order_id.clone())
        .collect();
    let checking = settle_pending(&deps.db, known, unknown).await;
    if !checking.is_empty() {
        (deps.track_unknown)(account_id, checking);
    }
    let outcome = result.outcome();
    let detail = json!({
        "httpStatus": http_status,
        "accepted": result.accepted.iter().map(|a| json!({ "clientOrderId": a.client_order_id, "orderId": a.order_id, "status": a.status })).collect::<Vec<_>>(),
        "rejected": result.rejected.iter().map(|r| json!({ "clientOrderId": r.client_order_id, "errorType": r.error_type })).collect::<Vec<_>>(),
        "unknown": result.unknown.iter().map(|u| u.client_order_id.clone()).collect::<Vec<_>>(),
    })
    .to_string();
    audit::finish(
        &deps.db,
        started,
        outcome,
        result.request_id.clone(),
        Some(detail.clone()),
    )
    .await;
    match audit::start(
        &deps.db,
        audit::entry(
            AuditAction::SubmitFinished,
            Some(account_id),
            Some(token.to_string()),
            ids,
            lines,
        ),
    )
    .await
    {
        Ok(id) => {
            audit::finish(
                &deps.db,
                id,
                outcome,
                result.request_id.clone(),
                Some(detail),
            )
            .await
        }
        Err(e) => tracing::error!(error = %e.message, "couldn't write submit_finished audit row"),
    }
    tracing::info!(
        account_id,
        accepted = result.accepted.len(),
        rejected = result.rejected.len(),
        unknown = result.unknown.len(),
        request_id = ?result.request_id,
        "submit finished"
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::AccountSubtype;
    use crate::orders::OrderDraft;
    use crate::orders::draft::tests::limit_buy;
    use crate::safety::dialog::fake::FakeDialog;
    use crate::safety::live::test_support::{MARGIN, connected, live, turn_on};
    use crate::safety::preview::test_support::store;
    use crate::safety::preview::{PreviewDeps, PreviewResult, StoredBatch, preview_batch};
    use crate::testing::fake_api::{ACCOUNT, FakeApi, PreviewBehaviour, SubmitBehaviour};
    use reqwest::Method;
    use std::sync::Mutex;

    fn draft(id: &str, symbol: &str, qty: &str, price: &str) -> OrderDraft {
        OrderDraft {
            draft_id: id.into(),
            symbol: symbol.into(),
            quantity: qty.into(),
            limit_price: Some(price.into()),
            ..limit_buy()
        }
    }

    struct Harness {
        api: FakeApi,
        previews: Arc<PreviewStore>,
        live: Arc<LiveTrading>,
        db: Arc<Db>,
        tracked: Mutex<Vec<(i64, Vec<String>)>>,
        account_now: Mutex<Option<i64>>,
    }

    impl Harness {
        async fn new(api: FakeApi, live_on: bool) -> Self {
            let (previews, _) = store();
            let (live, _) = live();
            if live_on {
                turn_on(&live).await;
            } else {
                live.observe_session(&connected(MARGIN.id));
            }
            Self {
                api,
                previews,
                live,
                db: Arc::new(Db::open_in_memory().expect("db")),
                tracked: Mutex::new(vec![]),
                account_now: Mutex::new(Some(ACCOUNT)),
            }
        }

        async fn preview(&self, drafts: &[OrderDraft]) -> PreviewResult {
            preview_batch(
                &PreviewDeps {
                    api: &self.api,
                    store: &self.previews,
                    db: None,
                },
                ACCOUNT,
                drafts,
                chrono::Utc::now(),
            )
            .await
            .expect("preview")
        }

        async fn submit(
            &self,
            dialog: Arc<dyn ConfirmDialog>,
            token: &str,
        ) -> Result<SubmitResult, AppError> {
            let current = || *self.account_now.lock().expect("lock");
            let track =
                |a: i64, ids: Vec<String>| self.tracked.lock().expect("lock").push((a, ids));
            submit_batch(
                &SubmitDeps {
                    api: &self.api,
                    previews: &self.previews,
                    live: &self.live,
                    dialog,
                    db: self.db.clone(),
                    account: MARGIN,
                    current_account: &current,
                    track_unknown: &track,
                },
                token,
            )
            .await
        }

        fn audit(&self) -> Vec<(String, Option<String>)> {
            db::audit_rows(&self.db)
        }
    }

    /// The stored batch behind a token, without consuming it.
    fn peek(h: &Harness, token: &str) -> StoredBatch {
        let b = h.previews.begin_submit(token, ACCOUNT).expect("valid");
        h.previews.cancel_submit(token);
        (*b).clone()
    }

    #[tokio::test]
    async fn s1_submit_goes_through_trading_with_a_guard() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("submitted");
        let submits = h.api.submits();
        assert_eq!(submits.len(), 1);
        assert!(submits[0].guarded, "TradingGuard attached");
        assert_eq!(submits[0].path, "/v1/accounts/19816/orders");
        assert_eq!(submits[0].timeout, Some(trading::SUBMIT_TIMEOUT));
    }

    /// A harness whose store is in Guided mode (N3-02).
    async fn guided_harness(api: FakeApi) -> Harness {
        let mut h = Harness::new(api, true).await;
        h.previews = crate::safety::guided::test_support::guided_store();
        h
    }

    /// Long 200 AAPL: a SELL of 150 at 150 is 22.5 % of the 100,000 portfolio (cool-off,
    /// no acknowledgment: sells never need one).
    fn holding_aapl() -> FakeApi {
        FakeApi::new().with_positions(vec![crate::testing::fake_api::position(
            "AAPL",
            crate::testing::fake_api::AAPL_ID,
            "200",
            true,
        )])
    }

    fn big_sell() -> OrderDraft {
        OrderDraft {
            side: crate::clearstreet::models::Side::Sell,
            ..draft("d1", "AAPL", "150", "150")
        }
    }

    fn titles(dialog: &FakeDialog) -> Vec<String> {
        dialog
            .shown
            .lock()
            .expect("lock")
            .iter()
            .map(|s| s.0.clone())
            .collect()
    }

    /// N-5: over the plan's limit, "Go above your plan's limit?" comes first (exact
    /// UI_SPEC §10.11 copy); its safe button sends nothing and keeps the token; confirming
    /// both dialogs sends.
    #[tokio::test]
    async fn n5_ack_declined_sends_nothing() {
        let h = guided_harness(FakeApi::new()).await;
        // 100 × 150 = 15,000: 15 % of the portfolio, over the 10 % limit, under the 20 %
        // cool-off.
        let res = h.preview(&[draft("d1", "AAPL", "100", "150")]).await;
        let dialog = Arc::new(FakeDialog::answers([false]));
        let err = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert_eq!(
            dialog.shown.lock().expect("lock").clone(),
            vec![(
                "Go above your plan's limit?".to_string(),
                "This makes AAPL 15% of your portfolio. Your plan's limit is 10%.\n\nYou can \
                 change your limits in your plan."
                    .to_string()
            )],
            "only the acknowledgment; the submit dialog never opened"
        );
        assert!(h.api.submits().is_empty(), "nothing sent");
        // Review fix 5: the acknowledgment's answer is a `guided_ack` row (DB_SCHEMA.md).
        assert_eq!(
            h.audit(),
            vec![("guided_ack".to_string(), Some("declined".to_string()))]
        );
        peek(&h, &res.token);

        let dialog = Arc::new(FakeDialog::answers([true, true]));
        h.submit(dialog.clone(), &res.token)
            .await
            .expect("both confirmed");
        assert_eq!(
            titles(&dialog),
            vec!["Go above your plan's limit?", "Send 1 live order?"]
        );
        assert_eq!(h.api.submits().len(), 1);
        assert_eq!(
            h.audit()[1],
            ("guided_ack".to_string(), Some("ok".to_string())),
            "confirmed, before the submit rows"
        );
        assert_eq!(h.audit()[2].0, "submit_started");

        // The submit dialog's safe button after the acknowledgment also sends nothing.
        let res = h.preview(&[draft("d1", "AAPL", "100", "150")]).await;
        let dialog = Arc::new(FakeDialog::answers([true, false]));
        let err = h.submit(dialog, &res.token).await.expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert_eq!(h.api.submits().len(), 1, "still only the first");
    }

    /// N-6: before the cool-off ends the submit is `blocked` with the exact message, no
    /// dialog opens, nothing is sent and the token stays usable.
    #[tokio::test]
    async fn n6_submit_before_cool_off_blocked_token_kept() {
        let h = guided_harness(holding_aapl()).await;
        let res = h.preview(&[big_sell()]).await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect_err("cool-off");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Take a moment: this order is 22.5% of your portfolio. You can submit in 30 s."
        );
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.submits().is_empty());
        let batch = peek(&h, &res.token);
        assert!(batch.guided.is_some(), "token kept with its decision");
    }

    /// N-6: once the cool-off has passed (the token's clock), the submit goes on to the
    /// normal dialog and sends; the 60 s token life is unchanged.
    #[tokio::test(start_paused = true)]
    async fn n6_submit_after_cool_off_proceeds_to_dialog() {
        let h = guided_harness(holding_aapl()).await;
        let res = h.preview(&[big_sell()]).await;
        tokio::time::advance(std::time::Duration::from_secs(29)).await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect_err("1 s left");
        assert!(
            err.message.ends_with("You can submit in 1 s."),
            "{}",
            err.message
        );
        tokio::time::advance(std::time::Duration::from_secs(2)).await;
        h.submit(dialog.clone(), &res.token)
            .await
            .expect("after the cool-off");
        assert_eq!(titles(&dialog), vec!["Send 1 live order?"]);
        assert_eq!(h.api.submits().len(), 1);
    }

    /// Guided mode only sends what the N-rules checked: a Pro batch can't be submitted
    /// once the gate is Guided (a mode change also drops it).
    #[tokio::test]
    async fn guided_gate_refuses_a_batch_without_a_guided_decision() {
        use crate::mode::Mode;
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        h.previews.money_gate().set_mode(Mode::Guided);
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect_err("unchecked");
        assert_eq!(err.message, crate::safety::preview::PREVIEW_EXPIRED_MESSAGE);
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert!(h.api.submits().is_empty());
    }

    #[tokio::test]
    async fn s2_submit_blocked_when_live_off() {
        let h = Harness::new(FakeApi::new(), false).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect_err("live off");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Turn on live trading to submit.");
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.submits().is_empty(), "nothing sent");
        // The token is untouched: usable once live trading is on.
        turn_on(&h.live).await;
        h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("now it goes");
    }

    #[tokio::test]
    async fn n9_practice_blocks_real_submit() {
        use crate::mode::Money;
        use crate::safety::money::PRACTICE_MONEY_MESSAGE;
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        // Either half of the gate refuses: the live switch...
        h.live.money_gate().set(Money::Practice);
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect_err("practice");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        // ...and the token store.
        h.live.money_gate().set(Money::Real);
        h.previews.money_gate().set(Money::Practice);
        let err = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect_err("practice");
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.submits().is_empty(), "nothing sent");

        // Practice switched on while the submit dialog is open: nothing is sent.
        h.previews.money_gate().set(Money::Real);
        struct PracticeThenConfirm(Arc<LiveTrading>, Arc<PreviewStore>);
        impl ConfirmDialog for PracticeThenConfirm {
            fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
                self.0.money_gate().set(Money::Practice);
                self.1.money_gate().set(Money::Practice);
                true
            }
        }
        let err = h
            .submit(
                Arc::new(PracticeThenConfirm(h.live.clone(), h.previews.clone())),
                &res.token,
            )
            .await
            .expect_err("practice meanwhile");
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        assert!(h.api.submits().is_empty(), "nothing sent");
    }

    #[tokio::test]
    async fn s2_submit_blocked_when_live_is_on_for_another_account() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let current = || Some(22070);
        let track = |_: i64, _: Vec<String>| {};
        let other = SelectedAccount {
            id: 22070,
            subtype: Some(AccountSubtype::Cash),
        };
        let err = submit_batch(
            &SubmitDeps {
                api: &h.api,
                previews: &h.previews,
                live: &h.live,
                dialog: Arc::new(FakeDialog::answers([true])),
                db: h.db.clone(),
                account: other,
                current_account: &current,
                track_unknown: &track,
            },
            &res.token,
        )
        .await
        .expect_err("wrong account");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert!(h.api.submits().is_empty());
    }

    #[tokio::test]
    async fn s4_submit_requires_dialog_confirm() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h
            .preview(&[
                draft("d1", "AAPL", "1", "150"),
                draft("d2", "XLE", "10", "89.4"),
            ])
            .await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        let out = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect("submitted");
        assert_eq!(out.accepted.len(), 2);
        let shown = dialog.shown.lock().expect("lock").clone();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].0, "Send 2 live orders?");
        assert_eq!(
            shown[0].1,
            "Account Margin \u{2022}\u{2022}\u{2022}\u{2022}9816\n\n\
             BUY 1 AAPL LMT 150.00 DAY OPEN\n\
             BUY 10 XLE LMT 89.40 DAY OPEN\n\n\
             Est. cost  $1,044.00\n\
             BP after  $178,956.00\n\n\
             Assumes a full fill at the limit price. Not a guarantee of fill or final cost. Real money."
        );
        assert_eq!(h.api.submits().len(), 1);
    }

    #[tokio::test]
    async fn s4_dialog_safe_button_sends_nothing() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let err = h
            .submit(Arc::new(FakeDialog::answers([false])), &res.token)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(h.api.submits().is_empty(), "nothing sent");
        assert_eq!(
            h.audit(),
            vec![("dialog_declined".to_string(), Some("declined".to_string()))]
        );
        // SAFETY.md §4 step 4: the token stays valid until expiry.
        h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("second try");
        assert_eq!(h.api.submits().len(), 1);
    }

    /// Confirms, but turns live trading off (or switches account) while open.
    struct ChangesThenConfirms(Box<dyn Fn() + Send + Sync>);
    impl ConfirmDialog for ChangesThenConfirms {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            (self.0)();
            true
        }
    }

    #[tokio::test]
    async fn s4_live_turned_off_during_dialog_sends_nothing() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let live = h.live.clone();
        let dialog = Arc::new(ChangesThenConfirms(Box::new(move || {
            live.turn_off();
        })));
        let err = h
            .submit(dialog, &res.token)
            .await
            .expect_err("live went off");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert!(h.api.submits().is_empty());
    }

    /// Regression (Phase 5): hiding the window to the tray while the submit dialog is open
    /// forces live trading off; the post-dialog re-check refuses the send.
    #[tokio::test]
    async fn s4_hidden_to_tray_during_dialog_sends_nothing() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let live = h.live.clone();
        let dialog = Arc::new(ChangesThenConfirms(Box::new(move || {
            let quotes = crate::pollers::quotes::QuoteSubscriptions::new();
            let hub = crate::pollers::PollerHub::new(Arc::new(|_| {}));
            crate::tray::on_hidden_to_tray(&live, &quotes, &hub);
        })));
        let err = h
            .submit(dialog, &res.token)
            .await
            .expect_err("hidden to the tray");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert!(h.api.submits().is_empty());
    }

    #[tokio::test]
    async fn s4_account_switch_during_dialog_sends_nothing() {
        let h = Arc::new(Harness::new(FakeApi::new(), true).await);
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let hh = h.clone();
        let dialog = Arc::new(ChangesThenConfirms(Box::new(move || {
            *hh.account_now.lock().expect("lock") = Some(22070);
        })));
        let err = h
            .submit(dialog, &res.token)
            .await
            .expect_err("account changed");
        assert_eq!(err.message, MSG_ACCOUNT_CHANGED);
        assert!(h.api.submits().is_empty());
    }

    /// Live trading goes off (or the account changes) after the dialog, while the client
    /// would still be waiting to send: the client's precheck refuses, nothing is sent, and
    /// every order is reported "not sent" (rejected), never unknown.
    #[tokio::test]
    async fn s12_change_just_before_send_is_not_sent() {
        let (live, _) = crate::safety::live::test_support::live();
        let off = live.clone();
        let api = FakeApi::new().before_guarded_send(Box::new(move || {
            off.turn_off();
        }));
        let mut h = Harness::new(api, false).await;
        h.live = live;
        turn_on(&h.live).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let out = h
            .submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("result");
        assert!(h.api.submits().is_empty(), "nothing sent");
        assert!(out.accepted.is_empty() && out.unknown.is_empty());
        assert_eq!(out.rejected.len(), 1);
        assert_eq!(out.rejected[0].error_type, "NOT_SENT");
        assert_eq!(out.rejected[0].message, "Turn on live trading to submit.");
        assert_eq!(out.outcome(), "rejected");

        // Account switch at the same moment.
        let h = Arc::new(Harness::new(FakeApi::new(), true).await);
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let hh = h.clone();
        let api = FakeApi::new().before_guarded_send(Box::new(move || {
            *hh.account_now.lock().expect("lock") = Some(22070);
        }));
        let current = || *h.account_now.lock().expect("lock");
        let track = |_: i64, _: Vec<String>| {};
        let out = submit_batch(
            &SubmitDeps {
                api: &api,
                previews: &h.previews,
                live: &h.live,
                dialog: Arc::new(FakeDialog::answers([true])),
                db: h.db.clone(),
                account: MARGIN,
                current_account: &current,
                track_unknown: &track,
            },
            &res.token,
        )
        .await
        .expect("result");
        assert!(api.submits().is_empty());
        assert_eq!(out.rejected[0].error_type, "NOT_SENT");
        assert_eq!(out.rejected[0].message, MSG_ACCOUNT_CHANGED);
    }

    #[tokio::test]
    async fn s5_submit_sends_exact_stored_orders() {
        let h = Harness::new(
            FakeApi::new().with_preview(PreviewBehaviour::ErrorFor(vec!["XLE".into()])),
            true,
        )
        .await;
        let res = h
            .preview(&[
                draft("d1", "AAPL", "1", "150"),
                draft("d2", "XLE", "5", "80"),
                draft("d3", "AAPL", "2.5", "149.99"),
            ])
            .await;
        let stored = peek(&h, &res.token);
        let previewed = h.api.calls_to(Method::POST, "/orders/preview")[0]
            .body
            .clone()
            .expect("body");
        h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("submitted");
        let sent = h.api.submits()[0].body.clone().expect("body");
        // Only READY orders, byte-identical to what was stored and previewed.
        let expected: Vec<Value> = stored
            .orders
            .iter()
            .filter(|o| o.is_ready())
            .map(|o| o.request_json.clone())
            .collect();
        assert_eq!(expected.len(), 2);
        assert_eq!(
            serde_json::to_string(&sent).expect("json"),
            serde_json::to_string(&Value::Array(expected)).expect("json")
        );
        let previewed = previewed.as_array().expect("array");
        assert_eq!(sent[0], previewed[0]);
        assert_eq!(sent[1], previewed[2]);
        assert_eq!(sent[1]["quantity"], "2.5");
        assert_eq!(sent[1]["limit_price"], "149.99");
        // The token is single-use.
        let err = h
            .submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect_err("used");
        assert_eq!(err.message, "Preview expired. Preview again.");
        assert_eq!(h.api.submits().len(), 1);
    }

    #[tokio::test]
    async fn nothing_ready_means_nothing_sent() {
        let h = Harness::new(
            FakeApi::new().with_preview(PreviewBehaviour::ErrorFor(vec!["AAPL".into()])),
            true,
        )
        .await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = h
            .submit(dialog.clone(), &res.token)
            .await
            .expect_err("nothing ready");
        assert_eq!(err.message, MSG_NOTHING_READY);
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert!(h.api.submits().is_empty());
    }

    #[tokio::test]
    async fn s12_submit_timeout_marks_unknown_no_retry() {
        let h = Harness::new(
            FakeApi::new().on_submit(SubmitBehaviour::Timeout { stored: true }),
            true,
        )
        .await;
        let res = h
            .preview(&[
                draft("d1", "AAPL", "1", "150"),
                draft("d2", "XLE", "1", "80"),
            ])
            .await;
        let stored = peek(&h, &res.token);
        let out = h
            .submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("result");
        assert!(out.accepted.is_empty() && out.rejected.is_empty());
        let ids: Vec<String> = out
            .unknown
            .iter()
            .map(|u| u.client_order_id.clone())
            .collect();
        assert_eq!(
            ids,
            stored
                .orders
                .iter()
                .map(|o| o.client_order_id.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(h.api.submits().len(), 1, "never retried");

        // §5 step 1: written to SQLite with the exact request, then handed to reconcile.
        let rows = db::list_unknown_orders(&h.db, &[UnknownState::Checking]).expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].request_json,
            stored.orders[0].request_json.to_string()
        );
        assert_eq!(rows[0].account_id, ACCOUNT);
        let draft: OrderDraft = serde_json::from_str(&rows[0].draft_json).expect("draft json");
        assert_eq!(draft.quantity, "1");
        assert_eq!(
            h.tracked.lock().expect("lock").clone(),
            vec![(ACCOUNT, ids)]
        );
        assert_eq!(
            h.audit(),
            vec![
                ("submit_started".to_string(), Some("unknown".to_string())),
                ("submit_finished".to_string(), Some("unknown".to_string())),
            ]
        );
    }

    fn rows(h: &Harness, state: UnknownState) -> Vec<String> {
        db::list_unknown_orders(&h.db, &[state])
            .expect("rows")
            .into_iter()
            .map(|r| r.client_order_id)
            .collect()
    }

    /// SAFETY.md §5 step 1: a `pending_send` row per order exists while the POST is in
    /// flight, is never shown as UNKNOWN, and is settled by the outcome.
    #[tokio::test]
    async fn s12_rows_are_written_before_send_and_settled_after() {
        let mut h = Harness::new(FakeApi::new(), true).await;
        let db = h.db.clone();
        let seen = Arc::new(Mutex::new(None));
        let s = seen.clone();
        h.api = FakeApi::new()
            .on_submit(SubmitBehaviour::Statuses(vec!["NEW", "REJECTED"]))
            .before_guarded_send(Box::new(move || {
                let pending = db::list_unknown_orders(&db, &[UnknownState::PendingSend])
                    .expect("rows")
                    .len();
                let shown = crate::orders::reconcile::unknown_statuses(&db, ACCOUNT)
                    .expect("statuses")
                    .len();
                *s.lock().expect("lock") = Some((pending, shown));
            }));
        let res = h
            .preview(&[
                draft("d1", "AAPL", "1", "150"),
                draft("d2", "XLE", "1", "80"),
            ])
            .await;
        let out = h
            .submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("result");
        assert_eq!((out.accepted.len(), out.rejected.len()), (1, 1));
        assert_eq!(
            *seen.lock().expect("lock"),
            Some((2, 0)),
            "2 rows during the POST, none listed as UNKNOWN"
        );
        assert!(
            db::list_unknown_orders(&h.db, &[])
                .expect("rows")
                .is_empty(),
            "accepted and rejected rows removed"
        );
        assert!(h.tracked.lock().expect("lock").is_empty());

        // One order missing from the answer: its row becomes `checking` and is tracked.
        let h = Harness::new(FakeApi::new().on_submit(SubmitBehaviour::Omit(1)), true).await;
        let res = h
            .preview(&[
                draft("d1", "AAPL", "1", "150"),
                draft("d2", "XLE", "1", "80"),
            ])
            .await;
        let ids: Vec<String> = peek(&h, &res.token)
            .orders
            .iter()
            .map(|o| o.client_order_id.clone())
            .collect();
        h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("result");
        assert_eq!(rows(&h, UnknownState::Checking), vec![ids[1].clone()]);
        assert!(rows(&h, UnknownState::PendingSend).is_empty());
        assert_eq!(
            h.tracked.lock().expect("lock").clone(),
            vec![(ACCOUNT, vec![ids[1].clone()])]
        );
    }

    /// The app dies while `POST /orders` is in flight (ClearStreet got the orders). On the
    /// next start the rows are `checking` and reconciliation resumes them.
    #[tokio::test]
    async fn s12_crash_after_send_leaves_checking_rows_on_restart() {
        let h = Harness::new(FakeApi::new().on_submit(SubmitBehaviour::Hang), true).await;
        let res = h
            .preview(&[
                draft("d1", "AAPL", "1", "150"),
                draft("d2", "XLE", "1", "80"),
            ])
            .await;
        let crashed = tokio::time::timeout(
            std::time::Duration::from_millis(200),
            h.submit(Arc::new(FakeDialog::answers([true])), &res.token),
        )
        .await;
        assert!(crashed.is_err(), "never answered: the app 'crashed' here");
        assert_eq!(h.api.submits().len(), 1, "the POST went out");
        assert_eq!(rows(&h, UnknownState::PendingSend).len(), 2);
        assert!(
            crate::orders::reconcile::unknown_statuses(&h.db, ACCOUNT)
                .expect("statuses")
                .is_empty()
        );

        // Restart.
        assert_eq!(
            db::recover_pending_sends(&h.db, chrono::Utc::now()).expect("recover"),
            2
        );
        assert_eq!(rows(&h, UnknownState::Checking).len(), 2);
        assert_eq!(
            crate::orders::reconcile::unknown_statuses(&h.db, ACCOUNT)
                .expect("statuses")
                .len(),
            2,
            "shown as UNKNOWN (checking)"
        );
        let reconciler = Arc::new(crate::orders::reconcile::Reconciler::new(
            Arc::new(FakeApi::new()),
            h.db.clone(),
            Arc::new(|_| {}),
        ));
        assert_eq!(reconciler.resume().await.expect("resume"), 2);
    }

    #[tokio::test]
    async fn s16_rows_not_written_means_nothing_sent() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        let id = peek(&h, &res.token).orders[0].client_order_id.clone();
        // A row with the same id already exists: the insert fails.
        db::insert_unknown_order(
            &h.db,
            &UnknownOrder {
                client_order_id: id,
                account_id: ACCOUNT,
                draft_json: "{}".into(),
                request_json: "{}".into(),
                summary: "x".into(),
                state: UnknownState::NotFound,
                attempts: 0,
                broker_order_id: None,
                last_error: None,
                created_at: chrono::Utc::now(),
                updated_at: chrono::Utc::now(),
            },
        )
        .expect("seed");
        let err = h
            .submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect_err("not sent");
        assert_eq!(err.kind, ErrorKind::Internal);
        assert!(h.api.submits().is_empty(), "nothing sent");
        assert_eq!(
            h.audit(),
            vec![("submit_started".to_string(), Some("error".to_string()))]
        );
    }

    #[tokio::test]
    async fn s16_audit_rows_for_a_successful_submit() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h.preview(&[draft("d1", "AAPL", "1", "150")]).await;
        h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("ok");
        assert_eq!(
            h.audit(),
            vec![
                ("submit_started".to_string(), Some("ok".to_string())),
                ("submit_finished".to_string(), Some("ok".to_string())),
            ]
        );
    }

    // ---- response mapping (SAFETY.md §4, pure) ----

    async fn sent_orders(n: usize) -> (StoredBatch, Vec<String>) {
        let h = Harness::new(FakeApi::new(), true).await;
        let drafts: Vec<OrderDraft> = (0..n)
            .map(|i| draft(&format!("d{i}"), "AAPL", "1", "150"))
            .collect();
        let res = h.preview(&drafts).await;
        let b = peek(&h, &res.token);
        let ids = b.orders.iter().map(|o| o.client_order_id.clone()).collect();
        (b, ids)
    }

    fn envelope(status: u16, body: Value) -> Envelope<Value> {
        let mut e: Envelope<Value> = serde_json::from_value(body).expect("envelope");
        e.http_status = status;
        e
    }

    fn order_json(cid: &str, status: &str) -> Value {
        crate::testing::fake_api::order(cid, "AAPL", "BUY", "1", status)
    }

    #[tokio::test]
    async fn submit_200_mixed_statuses() {
        let (b, ids) = sent_orders(4).await;
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let mut rejected = order_json(&ids[1], "REJECTED");
        rejected["details"] = json!(["Security not found: AAPL"]);
        let env = envelope(
            200,
            json!({
                "data": [order_json(&ids[0], "NEW"), rejected, order_json(&ids[2], "PENDING_NEW"), order_json(&ids[3], "PENDING_CANCEL")],
                "metadata": { "request_id": "rid-200" }
            }),
        );
        let r = map_response(&orders, Ok(env));
        assert_eq!(r.request_id.as_deref(), Some("rid-200"));
        let accepted: Vec<(&str, &str)> = r
            .accepted
            .iter()
            .map(|a| (a.client_order_id.as_str(), a.status.as_str()))
            .collect();
        assert_eq!(
            accepted,
            vec![
                (ids[0].as_str(), "NEW"),
                (ids[2].as_str(), "PENDING_NEW"),
                (ids[3].as_str(), "PENDING_CANCEL")
            ]
        );
        assert_eq!(r.accepted[0].order_id, format!("broker-{}", ids[0]));
        assert_eq!(
            r.rejected,
            vec![RejectedOrder {
                client_order_id: ids[1].clone(),
                error_type: "REJECTED".into(),
                message: "Security not found: AAPL".into(),
            }]
        );
        assert!(r.unknown.is_empty());
        assert_eq!(r.outcome(), "ok");
    }

    #[tokio::test]
    async fn submit_200_unknown_status_is_accepted_as_returned() {
        let (b, ids) = sent_orders(1).await;
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let env = envelope(
            200,
            json!({ "data": [order_json(&ids[0], "BRAND_NEW_STATUS")] }),
        );
        let r = map_response(&orders, Ok(env));
        assert_eq!(r.accepted[0].status, "BRAND_NEW_STATUS");
    }

    #[tokio::test]
    async fn submit_200_missing_order_is_unknown() {
        let (b, ids) = sent_orders(3).await;
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let env = envelope(
            200,
            json!({ "data": [order_json(&ids[0], "NEW"), order_json(&ids[2], "NEW")] }),
        );
        let r = map_response(&orders, Ok(env));
        assert_eq!(r.accepted.len(), 2);
        assert_eq!(
            r.unknown,
            vec![UnknownOrderRef {
                client_order_id: ids[1].clone()
            }]
        );
        assert_eq!(r.outcome(), "unknown");
        // No order list at all: everything unknown.
        let r = map_response(&orders, Ok(envelope(200, json!({ "data": null }))));
        assert_eq!(r.unknown.len(), 3);
    }

    #[tokio::test]
    async fn submit_400_risk_detail_names_one_order_rest_unknown() {
        let (b, ids) = sent_orders(3).await;
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let body = json!({
            "error": { "code": 400, "message": "Risk check failed", "details": [
                { "subject": format!("order:{}", ids[1]), "type": "BUYING_POWER", "description": "Buying Power: required > available" },
                { "domain": "com.clearstreet.oems.risk", "reason": "BUYING_POWER", "metadata": { "order_id": ids[1] } }
            ]},
            "metadata": { "request_id": "rid-risk" }
        });
        let r = map_response(&orders, Ok(envelope(400, body)));
        assert_eq!(
            r.rejected,
            vec![RejectedOrder {
                client_order_id: ids[1].clone(),
                error_type: "BUYING_POWER".into(),
                message: "Buying Power: required > available".into(),
            }]
        );
        let unknown: Vec<&str> = r
            .unknown
            .iter()
            .map(|u| u.client_order_id.as_str())
            .collect();
        assert_eq!(unknown, vec![ids[0].as_str(), ids[2].as_str()]);
        assert!(r.accepted.is_empty());
        assert_eq!(r.request_id.as_deref(), Some("rid-risk"));
    }

    #[tokio::test]
    async fn submit_400_risk_detail_naming_a_broker_id_leaves_all_unknown() {
        let (b, _) = sent_orders(2).await;
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let body = json!({ "error": { "code": 400, "message": "Risk check failed", "details": [
            { "subject": "order:019dba52-6611-7b53-9bc9-18c410e5ebb8", "type": "SELF_MATCH", "description": "Self-Match" }
        ]}});
        let r = map_response(&orders, Ok(envelope(400, body)));
        assert!(r.rejected.is_empty());
        assert_eq!(r.unknown.len(), 2);
    }

    #[tokio::test]
    async fn submit_422_all_rejected() {
        let (b, ids) = sent_orders(2).await;
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let body = json!({ "error": { "code": 422, "message": "missing field `order_type`" }, "metadata": { "request_id": "rid-422" } });
        let r = map_response(&orders, Ok(envelope(422, body)));
        assert_eq!(r.rejected.len(), 2);
        assert!(r.rejected.iter().all(
            |x| x.error_type == "INVALID_REQUEST" && x.message == "missing field `order_type`"
        ));
        assert_eq!(r.rejected[0].client_order_id, ids[0]);
        assert!(r.unknown.is_empty() && r.accepted.is_empty());
        assert_eq!(r.outcome(), "rejected");
        // 400 without details: the same.
        let r = map_response(
            &orders,
            Ok(envelope(
                400,
                json!({ "error": { "code": 400, "message": "bad" } }),
            )),
        );
        assert_eq!(r.rejected.len(), 2);
    }

    #[tokio::test]
    async fn submit_errors_map_per_safety_md() {
        let (b, _) = sent_orders(2).await;
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let unknown = |e: AppError| map_response(&orders, Err(e)).unknown.len();
        assert_eq!(unknown(AppError::unauthorized()), 2, "401");
        assert_eq!(unknown(AppError::rate_limited()), 2, "429");
        assert_eq!(unknown(AppError::server()), 2, "5xx");
        assert_eq!(unknown(AppError::network("timeout")), 2, "timeout/drop");
        assert_eq!(unknown(AppError::internal("unreadable response")), 2);
        let r = map_response(&orders, Err(AppError::forbidden("no")));
        assert_eq!(r.rejected.len(), 2);
        assert_eq!(
            r.rejected[0].message,
            "This key isn't allowed to place orders."
        );
        // 409 or anything unexpected: unknown, never rejected.
        let r = map_response(
            &orders,
            Ok(envelope(
                409,
                json!({ "error": { "code": 409, "message": "conflict" } }),
            )),
        );
        assert_eq!(r.unknown.len(), 2);
    }

    #[test]
    fn submit_result_json_matches_ipc_md() {
        let r = SubmitResult {
            accepted: vec![AcceptedOrder {
                client_order_id: "ip-1".into(),
                order_id: "o-1".into(),
                status: "NEW".into(),
            }],
            rejected: vec![RejectedOrder {
                client_order_id: "ip-2".into(),
                error_type: "BUYING_POWER".into(),
                message: "m".into(),
            }],
            unknown: vec![UnknownOrderRef {
                client_order_id: "ip-3".into(),
            }],
            request_id: Some("rid".into()),
        };
        assert_eq!(
            serde_json::to_value(&r).expect("json"),
            json!({
                "accepted": [{ "clientOrderId": "ip-1", "orderId": "o-1", "status": "NEW" }],
                "rejected": [{ "clientOrderId": "ip-2", "errorType": "BUYING_POWER", "message": "m" }],
                "unknown": [{ "clientOrderId": "ip-3" }],
                "requestId": "rid"
            })
        );
    }

    #[tokio::test]
    async fn dialog_copy_for_one_sell_and_market_orders() {
        let h = Harness::new(
            FakeApi::new().with_positions(vec![crate::testing::fake_api::position(
                "AAPL",
                crate::testing::fake_api::AAPL_ID,
                "10",
                true,
            )]),
            true,
        )
        .await;
        let mut sell = draft("d1", "AAPL", "10", "150");
        sell.side = Side::Sell;
        sell.order_type = OrderType::Market;
        sell.limit_price = None;
        let res = h.preview(&[sell]).await;
        let b = peek(&h, &res.token);
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let copy = submit_dialog_copy(MARGIN, &orders).expect("copy");
        assert_eq!(copy.title, "Send 1 live order?");
        assert_eq!(copy.confirm_label, "Send 1 order");
        assert_eq!(copy.safe_label, "Cancel");
        assert!(
            copy.message.contains("SELL 10 AAPL MKT DAY CLOSE\n"),
            "{}",
            copy.message
        );
        assert!(
            copy.message.contains("Est. proceeds  $1,000.00\n"),
            "{}",
            copy.message
        );
        assert!(copy.message.ends_with("Assumes a full fill at the current price. Not a guarantee of fill or final cost. Real money."));
    }

    /// M1: preview amounts (from ClearStreet) whose sum overflows are a validation error
    /// from the dialog copy, never a panic; `submit_batch` returns it before any dialog
    /// and sends nothing.
    #[tokio::test]
    async fn m1_dialog_estimate_that_overflows_is_an_error_not_a_panic() {
        let h = Harness::new(FakeApi::new(), true).await;
        let res = h
            .preview(&[
                draft("d1", "AAPL", "1", "150"),
                draft("d2", "AAPL", "1", "150"),
            ])
            .await;
        let mut b = peek(&h, &res.token);
        for o in &mut b.orders {
            if let PreviewOutcome::Ready(f) = &mut o.outcome {
                f.net_amount = Decimal::MAX;
                f.buying_power_change = Decimal::MAX;
            }
        }
        let orders: Vec<&StoredOrder> = b.orders.iter().collect();
        let err = submit_dialog_copy(MARGIN, &orders).expect_err("overflow");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, checked::MSG_TOO_LARGE);
        assert!(h.api.submits().is_empty(), "nothing sent");
    }

    // ---- N3-04: the Guided journal --------------------------------------------------

    impl Harness {
        /// A Guided preview linked to a plan (`preview_batch(drafts, guidedPlanId)`).
        async fn preview_seeded(
            &self,
            drafts: &[OrderDraft],
            seed: crate::guided::journal::TradeSeed,
        ) -> Result<PreviewResult, AppError> {
            crate::safety::preview::preview_batch_guided(
                &PreviewDeps {
                    api: &self.api,
                    store: &self.previews,
                    db: None,
                },
                ACCOUNT,
                drafts,
                chrono::Utc::now(),
                Some(seed),
            )
            .await
        }

        fn journal(&self) -> Vec<db::JournalRow> {
            db::list_journal_entries(
                &self.db,
                &db::JournalQuery {
                    limit: 100,
                    ..Default::default()
                },
            )
            .expect("journal")
        }
    }

    fn client_ids(res: &PreviewResult) -> Vec<String> {
        res.entries
            .iter()
            .map(|e| match e {
                crate::safety::preview::PreviewEntry::Ready(r) => r.client_order_id.clone(),
                crate::safety::preview::PreviewEntry::Rejected(r) => r.client_order_id.clone(),
            })
            .collect()
    }

    fn seed_for(d: &OrderDraft) -> crate::guided::journal::TradeSeed {
        crate::guided::journal::test_seed("plan-1", crate::mode::Money::Real, d)
    }

    /// N3-04: a confirmed Guided submit writes exactly one trade entry, linked to the
    /// client order id, carrying the plan's reason, facts and prices, **before** the
    /// request (the request here never answers, and the entry is already there); the
    /// dialog shows UI_SPEC §10.11's extra line.
    #[tokio::test]
    async fn journal_guided_submit_writes_one_entry_before_the_request() {
        let h = guided_harness(FakeApi::new().on_submit(SubmitBehaviour::Hang)).await;
        let d = draft("d1", "AAPL", "1", "150");
        let res = h
            .preview_seeded(std::slice::from_ref(&d), seed_for(&d))
            .await
            .expect("preview");
        let dialog = Arc::new(FakeDialog::answers([true]));
        let hung = tokio::time::timeout(
            std::time::Duration::from_millis(200),
            h.submit(dialog.clone(), &res.token),
        )
        .await;
        assert!(hung.is_err(), "the request never answered");
        assert_eq!(h.api.submits().len(), 1, "the POST went out once");
        let rows = h.journal();
        assert_eq!(rows.len(), 1, "exactly one entry");
        let e = &rows[0];
        assert_eq!(e.kind, db::JournalKind::Trade);
        assert_eq!(e.money, db::JournalMoney::Real);
        assert_eq!(e.account_id, Some(ACCOUNT));
        assert_eq!(e.client_order_ids, client_ids(&res));
        assert_eq!(e.outcome, Some(db::JournalOutcome::Submitted));
        assert_eq!(e.reason.as_deref(), Some("core_plan"));
        assert_eq!(e.reason_note.as_deref(), Some("monthly buy"));
        assert_eq!(e.price_at_time.as_deref(), Some("190.01"));
        assert_eq!(e.quantity.as_deref(), Some("1"));
        assert_eq!(e.estimated_amount.as_deref(), Some("954.85"));
        assert_eq!(e.plan_version, Some(2));
        assert!(e.facts_json.contains("fits_plan"));
        let shown = dialog.shown.lock().expect("lock").clone();
        assert_eq!(shown.len(), 1);
        assert!(
            shown[0]
                .1
                .contains("BP after  $")
                && shown[0].1.contains(
                    "\n\nGuided mode \u{b7} reason: It's part of my core plan\n\nAssumes a full fill"
                ),
            "{}",
            shown[0].1
        );
    }

    /// N3-04: the safe button writes nothing (and sends nothing).
    #[tokio::test]
    async fn journal_declined_dialog_writes_no_entry() {
        let h = guided_harness(FakeApi::new()).await;
        let d = draft("d1", "AAPL", "1", "150");
        let res = h
            .preview_seeded(std::slice::from_ref(&d), seed_for(&d))
            .await
            .expect("preview");
        let err = h
            .submit(Arc::new(FakeDialog::answers([false])), &res.token)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(h.api.submits().is_empty());
        assert!(h.journal().is_empty(), "no entry for a declined dialog");

        // Confirmed later with the same token: one entry, outcome from the result.
        h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("sent");
        let rows = h.journal();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome, Some(db::JournalOutcome::Submitted));
        assert_eq!(
            rows[0].broker_order_ids.len(),
            1,
            "accepted: broker id kept"
        );
    }

    /// N3-04: outcomes follow the submit result. Rejected → `not_sent`; an unknown outcome
    /// → `unknown` (nothing is retried: one POST), and it stays so until reconciliation
    /// finds the order (→ `submitted`).
    #[tokio::test]
    async fn journal_outcome_follows_result_and_unknown_waits_for_reconciliation() {
        let h =
            guided_harness(FakeApi::new().on_submit(SubmitBehaviour::Statuses(vec!["REJECTED"])))
                .await;
        let d = draft("d1", "AAPL", "1", "150");
        let res = h
            .preview_seeded(std::slice::from_ref(&d), seed_for(&d))
            .await
            .expect("preview");
        h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("answered");
        assert_eq!(h.journal()[0].outcome, Some(db::JournalOutcome::NotSent));

        let h = guided_harness(FakeApi::new().on_submit(SubmitBehaviour::Timeout { stored: true }))
            .await;
        let res = h
            .preview_seeded(std::slice::from_ref(&d), seed_for(&d))
            .await
            .expect("preview");
        let result = h
            .submit(Arc::new(FakeDialog::answers([true])), &res.token)
            .await
            .expect("unknown is a result");
        assert_eq!(result.unknown.len(), 1);
        assert_eq!(h.api.submits().len(), 1, "never retried");
        let id = result.unknown[0].client_order_id.clone();
        let entry = &h.journal()[0];
        assert_eq!(entry.outcome, Some(db::JournalOutcome::Unknown));
        assert_eq!(entry.client_order_ids, vec![id.clone()]);

        // Reconciliation finds it.
        assert!(
            db::transition_unknown_order(
                &h.db,
                &id,
                &[UnknownState::Checking],
                UnknownState::Found,
                Some("broker-1"),
                1,
                None,
            )
            .expect("found")
        );
        let entry = &h.journal()[0];
        assert_eq!(entry.outcome, Some(db::JournalOutcome::Submitted));
        assert_eq!(entry.broker_order_ids, vec!["broker-1".to_string()]);
        assert_eq!(h.api.submits().len(), 1, "still one POST");
    }

    /// N3-04: a Pro submit writes nothing, and a Pro preview ignores a plan link.
    #[tokio::test]
    async fn journal_pro_submit_writes_nothing() {
        let h = Harness::new(FakeApi::new(), true).await;
        let d = draft("d1", "AAPL", "1", "150");
        let res = h
            .preview_seeded(std::slice::from_ref(&d), seed_for(&d))
            .await
            .expect("preview");
        assert!(peek(&h, &res.token).journal.is_empty(), "ignored in Pro");
        let dialog = Arc::new(FakeDialog::answers([true]));
        h.submit(dialog.clone(), &res.token).await.expect("sent");
        assert!(h.journal().is_empty());
        assert!(
            !dialog.shown.lock().expect("lock")[0]
                .1
                .contains("Guided mode")
        );
    }

    /// N3-04: the drafts must be exactly the plan's draft (and real money).
    #[tokio::test]
    async fn journal_plan_link_must_match_the_drafts() {
        let h = guided_harness(FakeApi::new()).await;
        let d = draft("d1", "AAPL", "1", "150");
        let other = draft("d1", "AAPL", "2", "150");
        let err = h
            .preview_seeded(&[other], seed_for(&d))
            .await
            .expect_err("changed quantity");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, crate::guided::journal::MSG_PLAN_MISMATCH);
        let practice = crate::guided::journal::test_seed("p", crate::mode::Money::Practice, &d);
        let err = h
            .preview_seeded(&[d], practice)
            .await
            .expect_err("practice plan");
        assert_eq!(err.message, crate::guided::journal::MSG_PLAN_MISMATCH);
        assert!(h.previews.is_empty(), "nothing stored");
    }
}
