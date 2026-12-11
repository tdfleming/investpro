//! `commands/orders.rs` group (docs/IPC.md). Thin wrappers: everything that decides what
//! is sent lives in `crate::safety` (preview, submit) and `crate::orders` (reconcile).
//! `list_orders` only reads: one ClearStreet page (`pollers::orders`, shared with the
//! orders poller) plus, on the first `open`/`all` page, the local UNKNOWN rows
//! (`orders::reconcile::list_orders_page`).

use chrono::Utc;
use serde::Deserialize;
use tauri::State;

use crate::clearstreet::models::Order;
use crate::commands::coach::tag_reasons_later;
use crate::commands::guided::PlanDeps;
use crate::commands::live::selected_account as selected_account_info;
use crate::commands::rebalance::{plan_deps, preview_seeds};
use crate::error::AppError;
use crate::mode::{Mode, Money};
use crate::orders::OrderDraft;
use crate::orders::reconcile::{CheckResult, list_orders_page};
use crate::pollers::orders::{OrderListStatus, OrderPage};
use crate::safety::cancel::{self, CancelAllResult, CancelDeps};
use crate::safety::preview::{self, PreviewDeps, PreviewResult, ValidationResult};
use crate::safety::replace::{self, ReplaceChanges, ReplaceDeps, ReplacePreview};
use crate::safety::submit::{self, SubmitDeps, SubmitResult};
use crate::state::AppState;

/// Order changes are refused up front (before any dialog) while a pasted key is being
/// validated ("Checking your new API key…") or the session isn't connected: the same
/// check the HTTP client runs again right before every guarded request
/// (`Session::guarded_precheck`, tested in `session.rs`).
fn refuse_while_validating(state: &AppState) -> Result<(), AppError> {
    state.session.guarded_precheck()
}

/// The selected account "now", for the re-check after a dialog closes. `None` while a
/// pasted key is being validated, so nothing is sent then either.
fn current_account_fn(state: &AppState) -> impl Fn() -> Option<i64> + Send + Sync + use<> {
    let session = state.session.clone();
    move || {
        if session.is_validating() {
            None
        } else {
            session.selected_account_id()
        }
    }
}

fn selected_account(state: &AppState) -> Result<i64, AppError> {
    state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)
}

/// `filter` argument of `list_orders` (IPC.md).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderListFilter {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub page_token: Option<String>,
}

/// One page of the selected account's orders (read-only). The first `open`/`all` page
/// starts with local UNKNOWN rows (status `UNKNOWN`).
#[tauri::command]
pub async fn list_orders(
    filter: Option<OrderListFilter>,
    state: State<'_, AppState>,
) -> Result<OrderPage, AppError> {
    let filter = filter.unwrap_or_default();
    let status = OrderListStatus::parse(filter.status.as_deref())?;
    let account_id = selected_account(&state)?;
    list_orders_page(
        state.api.as_ref(),
        &state.db,
        account_id,
        status,
        filter.page_token,
        Utc::now(),
    )
    .await
}

/// Field rules, short analysis and planned legs for one draft (cached data). Bad input
/// returns `ok:false`, never an error.
#[tauri::command]
pub async fn validate_order(
    draft: OrderDraft,
    state: State<'_, AppState>,
) -> Result<ValidationResult, AppError> {
    let account_id = selected_account(&state)?;
    preview::validate_order(
        state.api.as_ref(),
        &state.order_context,
        account_id,
        &draft,
        Utc::now(),
    )
    .await
}

/// Fresh data, full validation, split, client IDs, `POST …/orders/preview`; stores the
/// batch under a one-time token (SAFETY.md §4).
#[tauri::command]
pub async fn preview_batch(
    drafts: Vec<OrderDraft>,
    guided_plan_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<PreviewResult, AppError> {
    let account_id = selected_account(&state)?;
    let now = Utc::now();
    // N3-04: a Guided plan's journal part, or a coach rebalance's (Guided real money only;
    // Pro never sends an id, and one sent anyway is ignored). The gate re-checks the mode
    // and the drafts.
    let journal = match guided_plan_id {
        Some(id) if state.mode.current() == (Mode::Guided, Money::Real) => {
            let deps = PlanDeps {
                now,
                ..plan_deps(&state)
            };
            if deps.account.map(|a| a.id) != Some(account_id) {
                return Err(AppError::not_connected());
            }
            preview_seeds(&deps, &state.coach_answers.chats, &id, &drafts).await?
        }
        _ => vec![],
    };
    preview::preview_batch_guided(
        &PreviewDeps {
            api: state.api.as_ref(),
            store: &state.previews,
            db: Some(state.db.clone()),
        },
        account_id,
        &drafts,
        now,
        journal,
    )
    .await
}

/// Gate: live trading on → token valid → native dialog → `POST …/orders` with exactly the
/// stored orders (SAFETY.md §4). `cancelled_by_user` if the safe button is pressed.
#[tauri::command]
pub async fn submit_batch(
    token: String,
    state: State<'_, AppState>,
) -> Result<SubmitResult, AppError> {
    let account = selected_account_info(&state.session).ok_or_else(AppError::not_connected)?;
    let session = state.session.clone();
    let current_account = move || session.selected_account_id();
    let reconciler = state.reconciler.clone();
    let track_unknown = move |account_id: i64, ids: Vec<String>| {
        reconciler.track(account_id, ids);
    };
    let result = submit::submit_batch(
        &SubmitDeps {
            api: state.api.as_ref(),
            previews: &state.previews,
            live: &state.live,
            dialog: state.dialog.clone(),
            db: state.db.clone(),
            account,
            current_account: &current_account,
            track_unknown: &track_unknown,
        },
        &token,
    )
    .await?;
    let accepted = result.accepted.iter().map(|o| o.client_order_id.clone());
    let unknown = result.unknown.iter().map(|o| o.client_order_id.clone());
    let sent = accepted.chain(unknown).collect();
    tag_reasons_later(&state, Money::Real, Some(account.id), sent);
    Ok(result)
}

/// Reads the order, validates `changes` against its type and stores the exact PATCH body
/// under a one-time token. Sends nothing.
#[tauri::command]
pub async fn preview_replace(
    order_id: String,
    changes: ReplaceChanges,
    state: State<'_, AppState>,
) -> Result<ReplacePreview, AppError> {
    refuse_while_validating(&state)?;
    let account_id = selected_account(&state)?;
    replace::preview_replace(
        state.api.as_ref(),
        &state.replaces,
        &state.previews,
        account_id,
        &order_id,
        &changes,
    )
    .await
}

/// Gate: live trading on → token valid → native dialog → one `PATCH …/orders/{id}`.
#[tauri::command]
pub async fn submit_replace(token: String, state: State<'_, AppState>) -> Result<Order, AppError> {
    refuse_while_validating(&state)?;
    let account_id = selected_account(&state)?;
    let current_account = current_account_fn(&state);
    replace::submit_replace(
        &ReplaceDeps {
            api: state.api.as_ref(),
            store: &state.replaces,
            previews: &state.previews,
            live: &state.live,
            dialog: state.dialog.clone(),
            db: state.db.clone(),
            account_id,
            current_account: &current_account,
        },
        &token,
    )
    .await
}

/// Native dialog → one `DELETE …/orders/{id}`. Allowed with live trading off (S-2).
#[tauri::command]
pub async fn cancel_order(order_id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    refuse_while_validating(&state)?;
    let account_id = selected_account(&state)?;
    let current_account = current_account_fn(&state);
    cancel::cancel_order(
        &CancelDeps {
            api: state.api.as_ref(),
            dialog: state.dialog.clone(),
            db: state.db.clone(),
            account_id,
            current_account: &current_account,
        },
        &order_id,
    )
    .await
}

/// Native dialog → one `DELETE …/orders`. Allowed with live trading off (S-2).
#[tauri::command]
pub async fn cancel_all_orders(state: State<'_, AppState>) -> Result<CancelAllResult, AppError> {
    refuse_while_validating(&state)?;
    let account_id = selected_account(&state)?;
    let current_account = current_account_fn(&state);
    cancel::cancel_all_orders(&CancelDeps {
        api: state.api.as_ref(),
        dialog: state.dialog.clone(),
        db: state.db.clone(),
        account_id,
        current_account: &current_account,
    })
    .await
}

/// One lookup by client ID now; updates SQLite (SAFETY.md §5).
#[tauri::command]
pub async fn check_unknown_order(
    client_order_id: String,
    state: State<'_, AppState>,
) -> Result<CheckResult, AppError> {
    state.reconciler.check(&client_order_id).await
}

/// Only after a check returned `found:false`; marks the row dismissed.
#[tauri::command]
pub async fn dismiss_unknown_order(
    client_order_id: String,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.reconciler.dismiss(&client_order_id).await
}

/// A **new** preview (new client ID) from the stored draft; the user must submit it
/// normally. Never sends anything.
#[tauri::command]
pub async fn resubmit_unknown_order(
    client_order_id: String,
    state: State<'_, AppState>,
) -> Result<PreviewResult, AppError> {
    state
        .reconciler
        .resubmit(
            &client_order_id,
            &PreviewDeps {
                api: state.api.as_ref(),
                store: &state.previews,
                db: Some(state.db.clone()),
            },
            state.session.selected_account_id(),
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_deserialises_camel_case_and_defaults() {
        let f: OrderListFilter =
            serde_json::from_value(serde_json::json!({"status": "open", "pageToken": "abc"}))
                .expect("filter");
        assert_eq!(f.status.as_deref(), Some("open"));
        assert_eq!(f.page_token.as_deref(), Some("abc"));
        let empty: OrderListFilter = serde_json::from_value(serde_json::json!({})).expect("f");
        assert!(empty.status.is_none() && empty.page_token.is_none());
    }
}
