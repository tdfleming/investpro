//! `commands/orders.rs` group (docs/IPC.md). Thin wrappers: everything that decides what
//! is sent lives in `crate::safety` (preview, submit) and `crate::orders` (reconcile).

use chrono::Utc;
use tauri::State;

use crate::commands::live::selected_account as selected_account_info;
use crate::error::AppError;
use crate::orders::OrderDraft;
use crate::orders::reconcile::CheckResult;
use crate::safety::preview::{self, PreviewDeps, PreviewResult, ValidationResult};
use crate::safety::submit::{self, SubmitDeps, SubmitResult};
use crate::state::AppState;

fn selected_account(state: &AppState) -> Result<i64, AppError> {
    state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)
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
    state: State<'_, AppState>,
) -> Result<PreviewResult, AppError> {
    let account_id = selected_account(&state)?;
    preview::preview_batch(
        &PreviewDeps {
            api: state.api.as_ref(),
            store: &state.previews,
            db: Some(state.db.clone()),
        },
        account_id,
        &drafts,
        Utc::now(),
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
    submit::submit_batch(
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
