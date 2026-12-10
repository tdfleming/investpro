//! `commands/mode.rs` group (docs/IPC.md § Novice redesign). Thin wrappers over
//! `crate::mode` (SAFETY.md §9.1, N-8). Dialogs are raised from Rust; the webview can't
//! skip them.

use std::collections::HashMap;

use tauri::State;

use crate::commands::live::selected_account;
use crate::error::AppError;
use crate::mode::{self, ModeState, Money, ProCheckQuestions, ProCheckResult};
use crate::state::AppState;

#[tauri::command]
pub async fn mode_get(state: State<'_, AppState>) -> Result<ModeState, AppError> {
    state.mode.state().await
}

/// Needs an accepted plan and a passed Pro check, then the native "Turn on Pro mode?"
/// dialog (safe button → `cancelled_by_user`).
#[tauri::command]
pub async fn mode_set_pro(state: State<'_, AppState>) -> Result<ModeState, AppError> {
    let account_id = state.session.selected_account_id();
    state.mode.set_pro(state.dialog.clone(), account_id).await
}

#[tauri::command]
pub async fn mode_set_guided(state: State<'_, AppState>) -> Result<ModeState, AppError> {
    let account_id = state.session.selected_account_id();
    state.mode.set_guided(account_id).await
}

/// Guided only. `real` raises the native "Use real money?" dialog naming the selected
/// account.
#[tauri::command]
pub async fn mode_set_money(
    money: Money,
    state: State<'_, AppState>,
) -> Result<ModeState, AppError> {
    let account = selected_account(&state.session);
    state
        .mode
        .set_money(money, state.dialog.clone(), account)
        .await
}

#[tauri::command]
pub async fn mode_pro_check_questions() -> Result<ProCheckQuestions, AppError> {
    mode::pro_check_questions()
}

#[tauri::command]
pub async fn mode_pro_check_submit(
    answers: HashMap<String, String>,
    state: State<'_, AppState>,
) -> Result<ProCheckResult, AppError> {
    mode::pro_check_submit(&state.db, answers, chrono::Utc::now()).await
}
