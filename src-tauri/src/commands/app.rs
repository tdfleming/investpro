//! `commands/app.rs` group (docs/IPC.md). More commands (chart window, logs) arrive in
//! later tasks.

use serde::Serialize;
use tauri::State;

use crate::config;
use crate::error::AppError;
use crate::settings::{Settings, SettingsPatch};
use crate::state::AppState;

/// Payload of `get_build_info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    pub version: String,
    /// `"mock"` or `"prod"`.
    pub build: String,
    /// ClearStreet host the build talks to, e.g. `localhost:4011`.
    pub host: String,
}

/// Service function, callable from tests without a Tauri runtime.
pub fn build_info() -> BuildInfo {
    BuildInfo {
        version: config::VERSION.to_string(),
        build: config::BUILD.to_string(),
        host: config::host(),
    }
}

#[tauri::command]
pub fn get_build_info() -> BuildInfo {
    build_info()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.get()
}

#[tauri::command]
pub async fn update_settings(
    patch: SettingsPatch,
    state: State<'_, AppState>,
) -> Result<Settings, AppError> {
    let settings = state.settings.clone();
    // Saving writes settings.json: keep the file IO off the async runtime.
    let updated = tokio::task::spawn_blocking(move || settings.update(&patch))
        .await
        .map_err(|e| AppError::internal(format!("Background task failed: {e}")))??;
    state.pollers.set_tray_mode(updated.tray_mode);
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialises_camel_case_with_build_and_host() {
        let json = serde_json::to_value(build_info()).expect("serialisable");
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(json["build"], config::BUILD);
        assert_eq!(json["host"], config::host());
        assert_eq!(json.as_object().map(|o| o.len()), Some(3));
    }
}
