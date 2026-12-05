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
        // Plugins are used from Rust only. None of their permissions are granted to a
        // webview (capabilities/main.json): dialogs must come from the core so the UI
        // can't fake or skip a confirm, notifications come from the alerts engine, and
        // settings go through get_settings/update_settings.
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            commands::accounts::get_balances,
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

#[cfg(test)]
mod capability_tests {
    //! The command list lives in three places (generate_handler!, build.rs, main.json).
    //! A command missing from build.rs or main.json fails at runtime with a permission
    //! error, so check they agree.

    use std::collections::BTreeSet;

    fn handler_commands() -> BTreeSet<String> {
        let src = include_str!("lib.rs");
        let start = src
            .find("generate_handler![")
            .expect("generate_handler! in lib.rs");
        let body = &src[start..];
        let end = body.find(']').expect("closing bracket");
        body[..end]
            .split(',')
            .filter_map(|item| item.trim().rsplit("::").next())
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.contains('['))
            .map(String::from)
            .collect()
    }

    fn build_rs_commands() -> BTreeSet<String> {
        let src = include_str!("../build.rs");
        let start = src.find("const COMMANDS").expect("COMMANDS in build.rs");
        let body = &src[start..];
        let end = body.find("];").expect("end of COMMANDS");
        body[..end]
            .lines()
            .filter_map(|l| l.trim().strip_prefix('"'))
            .filter_map(|l| l.split('"').next())
            .map(String::from)
            .collect()
    }

    fn capability(json: &str) -> serde_json::Value {
        serde_json::from_str(json).expect("valid capability JSON")
    }

    fn permissions(cap: &serde_json::Value) -> Vec<String> {
        cap["permissions"]
            .as_array()
            .expect("permissions array")
            .iter()
            .filter_map(|p| p.as_str().map(String::from))
            .collect()
    }

    #[test]
    fn handler_build_rs_and_main_capability_agree() {
        let handlers = handler_commands();
        assert!(handlers.contains("get_settings"), "parser sanity check");
        assert_eq!(handlers, build_rs_commands(), "build.rs COMMANDS");

        let main = capability(include_str!("../capabilities/main.json"));
        let granted: BTreeSet<String> = permissions(&main)
            .iter()
            .filter_map(|p| p.strip_prefix("allow-"))
            .map(|p| p.replace('-', "_"))
            .collect();
        assert_eq!(handlers, granted, "capabilities/main.json allow-* entries");
    }

    #[test]
    fn main_window_gets_no_plugin_permissions() {
        let main = capability(include_str!("../capabilities/main.json"));
        assert_eq!(main["windows"], serde_json::json!(["main"]));
        for p in permissions(&main) {
            assert!(
                p == "core:default" || p.starts_with("allow-"),
                "unexpected permission {p}"
            );
        }
    }

    #[test]
    fn chart_window_gets_nothing() {
        let chart = capability(include_str!("../capabilities/chart.json"));
        assert_eq!(chart["windows"], serde_json::json!(["chart"]));
        assert!(permissions(&chart).is_empty());
        assert!(
            chart.get("remote").is_none(),
            "no remote URLs may reach IPC"
        );
    }

    #[test]
    fn csp_matches_ipc_md_and_has_no_remote_hosts() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid config");
        let csp = conf["app"]["security"]["csp"].as_str().expect("csp set");
        assert_eq!(
            csp,
            "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; \
             font-src 'self'; script-src 'self'; connect-src ipc: http://ipc.localhost"
        );
        // Desktop `tauri dev` loads the page straight from Vite, so Tauri can't apply a
        // CSP there; a devCsp would be inert and only mislead. The CSP is enforced on
        // the built app, which serves assets via tauri://localhost.
        assert!(conf["app"]["security"].get("devCsp").is_none());
        assert!(!csp.contains("https:"));
        assert!(!csp.to_lowercase().contains("tradingview"));
    }
}
