//! `commands/live.rs` group (docs/IPC.md). Thin wrappers over `crate::safety::live`.

use tauri::State;

use crate::error::AppError;
use crate::safety::live::{self, SelectedAccount};
use crate::session::Session;
use crate::state::AppState;

#[tauri::command]
pub async fn get_live_trading(state: State<'_, AppState>) -> Result<bool, AppError> {
    Ok(state.live.is_on())
}

/// `true` raises the native dialog (Rust-side, the webview can't skip it); `false` turns
/// it off without one. The result is also emitted as `live-trading-changed`.
#[tauri::command]
pub async fn set_live_trading(on: bool, state: State<'_, AppState>) -> Result<bool, AppError> {
    let account = selected_account(&state.session);
    live::set_live_trading(&state.live, state.dialog.clone(), account, on).await
}

/// The selected account and its subtype (for the dialog's "Account Margin ••••9816").
pub fn selected_account(session: &Session) -> Option<SelectedAccount> {
    let id = session.selected_account_id()?;
    let subtype = session
        .accounts()
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.subtype);
    Some(SelectedAccount { id, subtype })
}
