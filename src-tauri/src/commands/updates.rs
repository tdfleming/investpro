//! `commands/updates.rs` group (docs/IPC.md, task P7-01). Thin wrappers over
//! `crate::updater`. Mock/dev builds refuse both with "Updates are only available in
//! release builds."

use tauri::{AppHandle, State};

use crate::error::AppError;
use crate::state::AppState;
use crate::updater::{self, UpdateCheck, Updates};

/// Checks `latest.json` on GitHub Releases. Never installs anything.
#[tauri::command]
pub async fn check_for_update(
    app: AppHandle,
    updates: State<'_, Updates>,
) -> Result<UpdateCheck, AppError> {
    updater::require_release_build()?;
    check_release(app, &updates).await
}

#[cfg(feature = "prod")]
async fn check_release(app: AppHandle, updates: &Updates) -> Result<UpdateCheck, AppError> {
    updater::require_pubkey(updater::plugin::configured_pubkey(&app).as_deref())?;
    let source = updater::plugin::PluginSource(app);
    updater::check(&source, updates, crate::config::VERSION).await
}

#[cfg(not(feature = "prod"))]
async fn check_release(_app: AppHandle, _updates: &Updates) -> Result<UpdateCheck, AppError> {
    Err(AppError::blocked(updater::MSG_RELEASE_ONLY))
}

/// `get_available_update` (P8-04): the newer version the last check (the quiet launch
/// check or `check_for_update`) offered, or `null`. No network call; never errors, and is
/// always `null` in mock/dev builds (they never check).
#[tauri::command]
pub fn get_available_update(updates: State<'_, Updates>) -> Option<UpdateCheck> {
    updates.available()
}

/// Installs the update the last check offered (`version` must match), behind the install
/// guard (`updater::install`: nothing being sent, native confirm, live trading off), then
/// restarts the app. On Windows the installer closes and reopens the app itself.
#[tauri::command]
pub async fn install_update(
    version: String,
    app: AppHandle,
    state: State<'_, AppState>,
    updates: State<'_, Updates>,
) -> Result<(), AppError> {
    updater::require_release_build()?;
    let instructions = state.instructions_in_flight.clone();
    let busy = move || crate::safety::order_changes_in_flight() || instructions.any_busy();
    updater::install(
        updater::InstallDeps {
            live: &state.live,
            dialog: state.dialog.clone(),
            trading_busy: &busy,
        },
        &updates,
        &version,
    )
    .await?;
    tracing::info!(version, "update installed; restarting");
    app.request_restart();
    Ok(())
}
