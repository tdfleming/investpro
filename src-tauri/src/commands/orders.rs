//! `commands/orders.rs` group (docs/IPC.md). Thin wrappers: everything that decides what
//! is sent lives in `crate::safety` (preview, submit) and `crate::orders` (reconcile).

use chrono::Utc;
use tauri::State;

use crate::error::AppError;
use crate::orders::OrderDraft;
use crate::safety::preview::{self, PreviewDeps, PreviewResult, ValidationResult};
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
