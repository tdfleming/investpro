//! `commands/alerts.rs` group (docs/IPC.md, task P5-03). Thin wrappers over
//! [`crate::alerts::AlertService`]; SQLite work runs on a blocking thread. Alerts only
//! notify: none of these commands touches an order.

use std::sync::Arc;

use tauri::State;

use crate::alerts::{AlertRuleDto, AlertRuleInput, AlertService};
use crate::error::AppError;
use crate::state::AppState;

async fn blocking<T, F>(service: &Arc<AlertService>, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&AlertService) -> Result<T, AppError> + Send + 'static,
{
    let service = service.clone();
    tokio::task::spawn_blocking(move || f(&service))
        .await
        .map_err(|e| AppError::internal(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn list_alerts(state: State<'_, AppState>) -> Result<Vec<AlertRuleDto>, AppError> {
    blocking(&state.alerts, |s| s.list()).await
}

#[tauri::command]
pub async fn save_alert(
    rule: AlertRuleInput,
    state: State<'_, AppState>,
) -> Result<AlertRuleDto, AppError> {
    blocking(&state.alerts, move |s| s.save(&rule, chrono::Utc::now())).await
}

/// Raises the native confirm "Delete alert “…”?" from Rust (safe button →
/// `cancelled_by_user`), then deletes.
#[tauri::command]
pub async fn delete_alert(id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    let dialog = state.dialog.clone();
    blocking(&state.alerts, move |s| s.delete(&id, dialog.as_ref())).await
}
