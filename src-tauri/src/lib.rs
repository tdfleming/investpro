pub mod clearstreet;
pub mod commands;
pub mod config;
pub mod db;
pub mod error;
pub mod keystore;
pub mod logging;
pub mod safety;
pub mod session;
pub mod settings;
pub mod state;

use std::sync::Arc;

use tauri::{Emitter as _, Manager};
use tauri_plugin_store::StoreExt as _;

use crate::clearstreet::{HttpClient, RateLimiter};
use crate::keystore::KeyBackend;
use crate::safety::dialog::TauriConfirmDialog;
use crate::session::{Emitter, KeyHolder, Session};
use crate::settings::SettingsService;
use crate::state::AppState;

/// Keeps the non-blocking log writer alive; dropping it would lose buffered log lines.
struct LogGuard(#[allow(dead_code)] tracing_appender::non_blocking::WorkerGuard);

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let log_dir = app.path().app_log_dir()?;
    let guard = logging::init(&log_dir)?;
    app.manage(LogGuard(guard));
    tracing::info!(
        version = config::VERSION,
        build = config::BUILD,
        host = %config::host(),
        "InvestPro starting"
    );

    let handle = app.handle().clone();
    let backend = KeyBackend::detect(&app.path().app_data_dir()?);
    let uses_key_file = matches!(backend, KeyBackend::File(_));

    let keys = Arc::new(KeyHolder::default());
    let emit_handle = handle.clone();
    let emit: Emitter = Arc::new(move |state| {
        if let Err(e) = emit_handle.emit("session-changed", state) {
            tracing::warn!(error = %e, "couldn't emit session-changed");
        }
    });
    let session = Arc::new(Session::new(
        backend,
        keys.clone(),
        emit,
        config::host(),
        config::BUILD.to_string(),
    ));
    session.init()?;

    let supplier_keys = keys.clone();
    let api = Arc::new(HttpClient::new(
        config::BASE_URL,
        Arc::new(move || supplier_keys.get()),
        Arc::new(RateLimiter::default()),
    )?);
    let hook_session = session.clone();
    api.set_on_unauthorized(Arc::new(move || hook_session.on_unauthorized()));

    let store = app.store(settings::SETTINGS_FILE)?;
    let settings = Arc::new(SettingsService::load(store));

    app.manage(AppState {
        session,
        api,
        dialog: Arc::new(TauriConfirmDialog(handle)),
        settings,
        uses_key_file,
    });
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // Rust-side only: no store permission is granted to any webview (P0-10); the UI
        // reaches settings through get_settings/update_settings.
        .plugin(tauri_plugin_store::Builder::default().build())
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            commands::app::get_build_info,
            commands::app::get_settings,
            commands::app::update_settings,
            commands::session::get_session_state,
            commands::session::connect_account,
            commands::session::set_key_file_passphrase,
            commands::session::unlock_key_file,
            commands::session::forget_key,
            commands::session::select_account,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
