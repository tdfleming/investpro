pub mod clearstreet;
pub mod commands;
pub mod config;
pub mod db;
pub mod error;
pub mod logging;
pub mod safety;

use tauri::Manager;

/// Keeps the non-blocking log writer alive; dropping it would lose buffered log lines.
struct LogGuard(#[allow(dead_code)] tracing_appender::non_blocking::WorkerGuard);

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let log_dir = app.path().app_log_dir()?;
            let guard = logging::init(&log_dir)?;
            app.manage(LogGuard(guard));
            tracing::info!(
                version = config::VERSION,
                build = config::BUILD,
                host = %config::host(),
                "InvestPro starting"
            );
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![commands::app::get_build_info])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
