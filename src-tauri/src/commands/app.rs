//! `commands/app.rs` group (docs/IPC.md).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _, State};
use tauri_plugin_opener::OpenerExt as _;

use crate::chart::{self, ChartTarget};
use crate::clearstreet::ClearStreetApi;
use crate::commands::market::fetch_instrument;
use crate::config;
use crate::error::AppError;
use crate::pollers::intervals::{self, PollInterval};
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
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Settings, AppError> {
    let settings = state.settings.clone();
    // Saving writes settings.json: keep the file IO off the async runtime.
    let updated = tokio::task::spawn_blocking(move || settings.update(&patch))
        .await
        .map_err(AppError::from)??;
    state.pollers.set_tray_mode(updated.tray_mode);
    // Tray icon on/off (P5-04). Building it waits for the main thread: keep that off the
    // async runtime. A failure leaves the setting saved and is only logged.
    let tray_mode = updated.tray_mode;
    let synced = tokio::task::spawn_blocking(move || crate::tray::sync(&app, tray_mode)).await;
    match synced {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "couldn't update the tray icon"),
        Err(e) => tracing::warn!(error = %e, "tray icon task failed"),
    }
    Ok(updated)
}

/// `get_poll_intervals` (task P8-03): the poll intervals for Settings → Polling, read-only,
/// from the constants the pollers run on.
#[tauri::command]
pub fn get_poll_intervals() -> Vec<PollInterval> {
    intervals::poll_intervals()
}

/// `internal` when the logs folder can't be created or opened.
pub const MSG_LOGS_FOLDER: &str = "Couldn't open the logs folder.";

/// Makes sure the logs folder exists and returns it as a string the opener accepts.
/// The folder is always the app's own log dir (chosen by Rust, never by the UI).
pub fn prepare_logs_dir(dir: &Path) -> Result<String, AppError> {
    std::fs::create_dir_all(dir).map_err(|e| AppError::internal_with_cause(MSG_LOGS_FOLDER, e))?;
    dir.to_str()
        .map(str::to_string)
        .ok_or_else(|| AppError::internal(MSG_LOGS_FOLDER))
}

/// `open_logs_folder` (task P8-03): opens the app log directory (`app_log_dir`, where
/// `logging.rs` writes) in the system file manager. Takes no input: the path is chosen
/// here, and the webview has no opener permission.
#[tauri::command]
pub async fn open_logs_folder(app: AppHandle) -> Result<(), AppError> {
    let dir = app
        .path()
        .app_log_dir()
        .map_err(|e| AppError::internal_with_cause(MSG_LOGS_FOLDER, e))?;
    // Creating the folder and starting the file manager are blocking calls.
    tokio::task::spawn_blocking(move || {
        let path = prepare_logs_dir(&dir)?;
        app.opener().open_path(path, None::<&str>).map_err(|e| {
            tracing::warn!(error = %e, "couldn't open the logs folder");
            AppError::internal(MSG_LOGS_FOLDER)
        })
    })
    .await
    .map_err(AppError::from)?
}

// ---------------------------------------------------------------------------------------
// Chart window (task P2-06, PLAN.md §4.5 and §6.2)
// ---------------------------------------------------------------------------------------

/// Longest symbol we accept (OSI symbols are 21 characters).
const MAX_SYMBOL_LEN: usize = 64;
/// Longest exchange we accept (MICs are 4 characters; names like "NYSE Arca" are short).
const MAX_EXCHANGE_LEN: usize = 32;

fn invalid(field: &str, message: &str) -> AppError {
    let mut details = BTreeMap::new();
    details.insert(field.to_string(), message.to_string());
    AppError::validation(details)
}

/// Input checks for `open_chart_window`. The symbol is never trimmed (OSI symbols keep
/// their padding spaces, CLAUDE.md rule 6).
pub fn validate_chart_input(
    symbol: &str,
    exchange: &str,
    interval: Option<&str>,
) -> Result<(), AppError> {
    if symbol.trim().is_empty() {
        return Err(invalid("symbol", "Choose an instrument."));
    }
    if symbol.len() > MAX_SYMBOL_LEN || symbol.chars().any(char::is_control) {
        return Err(invalid("symbol", "That isn't a valid symbol."));
    }
    if exchange.len() > MAX_EXCHANGE_LEN || exchange.chars().any(char::is_control) {
        return Err(invalid("exchange", "That isn't a valid exchange."));
    }
    if let Some(i) = interval
        && !chart::is_valid_interval(i)
    {
        return Err(invalid("interval", "That isn't a chart interval."));
    }
    Ok(())
}

/// The part of an option contract (`GET /v1/instruments/options/contracts`) we need.
#[derive(Debug, Deserialize)]
struct ContractUnderlying {
    #[serde(default)]
    underlying_instrument_id: Option<String>,
}

/// The id to look the underlying of option `osi` up by: the contract's
/// `underlying_instrument_id`, or, if ClearStreet doesn't give one, the OSI root.
async fn underlying_id(api: &dyn ClearStreetApi, osi: &str) -> Result<String, AppError> {
    // The OSI symbol is sent exactly as given, padding spaces included.
    let env = api
        .get_json(
            "/v1/instruments/options/contracts",
            &[("contract_ids", osi.to_string())],
        )
        .await?;
    let contracts: Vec<ContractUnderlying> = match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => vec![],
    };
    let from_contract = contracts
        .into_iter()
        .find_map(|c| c.underlying_instrument_id)
        .filter(|id| !id.trim().is_empty());
    match from_contract {
        Some(id) => Ok(id),
        None => chart::osi_root(osi)
            .map(str::to_string)
            .ok_or_else(|| AppError::api("Couldn't find the underlying for that option.")),
    }
}

/// Service for `open_chart_window`: validates the input and works out what the chart
/// window shows. Options never get a chart of their own (PLAN.md §6.2): an OSI symbol
/// opens its underlying, looked up from ClearStreet so the exchange is the underlying's.
pub async fn chart_target(
    api: &dyn ClearStreetApi,
    symbol: &str,
    exchange: &str,
    interval: Option<&str>,
) -> Result<ChartTarget, AppError> {
    validate_chart_input(symbol, exchange, interval)?;
    if chart::is_osi_symbol(symbol) {
        let id = underlying_id(api, symbol).await?;
        let underlying = fetch_instrument(api, &id).await?;
        return Ok(ChartTarget::for_listing(
            &underlying.symbol,
            &underlying.venue,
            interval,
        ));
    }
    Ok(ChartTarget::for_listing(symbol, exchange, interval))
}

/// `open_chart_window` (docs/IPC.md): opens the isolated chart window, or points the open
/// one at the new symbol. Async so the window is never built from a sync command (which
/// deadlocks on Windows).
#[tauri::command]
pub async fn open_chart_window(
    app: AppHandle,
    state: State<'_, AppState>,
    symbol: String,
    exchange: String,
    interval: Option<String>,
) -> Result<(), AppError> {
    let target = chart_target(state.api.as_ref(), &symbol, &exchange, interval.as_deref()).await?;
    chart::show(&app, target).map_err(|e| {
        tracing::warn!(error = %e, "couldn't open the chart window");
        AppError::internal("Couldn't open the chart window.")
    })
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

    #[test]
    fn logs_dir_is_created_and_returned() {
        let root = std::env::temp_dir().join(format!("investpro-logs-{}", uuid::Uuid::now_v7()));
        let dir = root.join("logs");
        let path = prepare_logs_dir(&dir).expect("created");
        assert!(dir.is_dir());
        assert_eq!(path, dir.to_str().expect("utf-8"));
        // Already there: still fine.
        assert!(prepare_logs_dir(&dir).is_ok());
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    mod chart_window {
        use serde_json::json;

        use super::super::*;
        use crate::commands::accounts::tests::{RoutedApi, fixture};
        use crate::error::ErrorKind;

        const OSI: &str = "AAPL  260320C00180000";
        const UNDERLYING_ID: &str = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";

        fn calls(api: &RoutedApi) -> Vec<(String, Vec<(String, String)>)> {
            api.calls.lock().expect("lock").clone()
        }

        fn field_error(e: &AppError) -> Option<&String> {
            e.details.as_ref().and_then(|d| d.keys().next())
        }

        #[tokio::test]
        async fn equity_maps_exchange_without_api_calls() {
            let api = RoutedApi::new(vec![]);
            let t = chart_target(&api, "AAPL", "XNAS", None)
                .await
                .expect("target");
            assert_eq!(t, ChartTarget::for_listing("AAPL", "XNAS", None));
            assert_eq!(t.url, chart::page_url("NASDAQ:AAPL", None));
            assert_eq!(t.title, "Chart: AAPL");
            assert!(calls(&api).is_empty());
        }

        #[tokio::test]
        async fn unknown_exchange_opens_the_no_chart_page() {
            let api = RoutedApi::new(vec![]);
            let t = chart_target(&api, "VOD", "XLON", Some("W"))
                .await
                .expect("target");
            assert!(chart::render_page(&t.url).contains("No chart available for VOD."));
        }

        #[tokio::test]
        async fn option_opens_its_underlying_via_the_contract() {
            let contract = json!({
                "symbol": OSI,
                "exchange": "BATO",
                "underlying_instrument_id": UNDERLYING_ID,
            });
            let api = RoutedApi::new(vec![
                ("/v1/instruments/options/contracts", json!([contract])),
                (
                    &format!("/v1/instruments/{UNDERLYING_ID}"),
                    fixture("instrument", "EasyToBorrowInstrument"),
                ),
            ]);
            // The option's own venue (an options exchange) is ignored.
            let t = chart_target(&api, OSI, "BATO", None).await.expect("target");
            assert_eq!(t.url, chart::page_url("NASDAQ:AAPL", None));
            assert_eq!(t.title, "Chart: AAPL");

            let calls = calls(&api);
            assert_eq!(calls[0].0, "/v1/instruments/options/contracts");
            // Sent exactly, both padding spaces kept.
            assert_eq!(
                calls[0].1,
                vec![("contract_ids".to_string(), OSI.to_string())]
            );
            assert_eq!(calls[1].0, format!("/v1/instruments/{UNDERLYING_ID}"));
        }

        #[tokio::test]
        async fn option_without_underlying_id_falls_back_to_the_osi_root() {
            let api = RoutedApi::new(vec![
                ("/v1/instruments/options/contracts", json!([])),
                (
                    "/v1/instruments/AAPL",
                    fixture("instrument", "EasyToBorrowInstrument"),
                ),
            ]);
            let t = chart_target(&api, OSI, "", None).await.expect("target");
            assert_eq!(t.url, chart::page_url("NASDAQ:AAPL", None));
            assert_eq!(calls(&api)[1].0, "/v1/instruments/AAPL");
        }

        #[tokio::test]
        async fn rejects_bad_input_before_any_call() {
            let api = RoutedApi::new(vec![]);
            for (symbol, exchange, interval, field) in [
                ("", "XNAS", None, "symbol"),
                ("   ", "XNAS", None, "symbol"),
                ("AAPL\n", "XNAS", None, "symbol"),
                (&"A".repeat(65)[..], "XNAS", None, "symbol"),
                ("AAPL", &"X".repeat(33)[..], None, "exchange"),
                ("AAPL", "XNAS", Some("2"), "interval"),
                ("AAPL", "XNAS", Some("\"};alert(1)//"), "interval"),
            ] {
                let e = chart_target(&api, symbol, exchange, interval)
                    .await
                    .expect_err("invalid");
                assert_eq!(e.kind, ErrorKind::Validation, "{symbol:?}");
                assert_eq!(field_error(&e).map(String::as_str), Some(field));
            }
            assert!(calls(&api).is_empty());
            assert!(validate_chart_input("AAPL", "XNAS", Some("D")).is_ok());
            assert!(validate_chart_input(OSI, "", None).is_ok());
        }
    }
}
