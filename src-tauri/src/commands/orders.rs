//! `commands/orders.rs` group (docs/IPC.md). Thin wrappers: everything that decides what
//! is sent lives in `crate::safety` (preview, submit) and `crate::orders` (reconcile).

use chrono::Utc;
use tauri::State;

use crate::commands::live::selected_account as selected_account_info;
use crate::error::AppError;
use crate::orders::OrderDraft;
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
    let track_unknown = |account_id: i64, ids: Vec<String>| {
        tracing::warn!(
            account_id,
            count = ids.len(),
            "orders with unknown outcome recorded"
        );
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
