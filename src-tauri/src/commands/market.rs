//! `commands/market.rs` group (docs/IPC.md). `get_market_status` lands in P1-02;
//! instrument search, snapshots, borrow rates, and option chains arrive in Phase 2.

use tauri::State;

use crate::clearstreet::models::MarketHoursDetail;
use crate::error::AppError;
use crate::pollers::clock::fetch_market_hours;
use crate::state::AppState;

#[tauri::command]
pub async fn get_market_status(state: State<'_, AppState>) -> Result<MarketHoursDetail, AppError> {
    let detail = fetch_market_hours(state.api.as_ref()).await?;
    state.pollers.set_market_open(detail.status.is_open);
    Ok(detail)
}

/// `get_snapshots` (docs/IPC.md): one-off snapshots, chunked at 100 ids per API call.
#[tauri::command]
pub async fn get_snapshots(
    state: State<'_, AppState>,
    instrument_ids: Vec<String>,
) -> Result<Vec<crate::clearstreet::models::MarketDataSnapshot>, AppError> {
    crate::pollers::quotes::validate_ids(&instrument_ids)?;
    crate::pollers::quotes::fetch_snapshots(state.api.as_ref(), &instrument_ids).await
}

/// `set_quote_subscriptions` (docs/IPC.md): no API call; tells the quote poller which
/// instruments `owner` has on screen. An empty list removes the owner.
#[tauri::command]
pub fn set_quote_subscriptions(
    state: State<'_, AppState>,
    owner: String,
    instrument_ids: Vec<String>,
) -> Result<(), AppError> {
    crate::pollers::quotes::set_subscriptions(&state.quotes, &state.pollers, &owner, instrument_ids)
}

/// `get_option_expiries` (docs/IPC.md): distinct contract expiries for an underlying.
#[tauri::command]
pub async fn get_option_expiries(
    state: State<'_, AppState>,
    underlying_id: String,
) -> Result<Vec<chrono::NaiveDate>, AppError> {
    crate::option_chain::fetch_option_expiries(state.api.as_ref(), &underlying_id).await
}

/// `get_option_chain` (docs/IPC.md): contracts + snapshots for one underlying and expiry.
#[tauri::command]
pub async fn get_option_chain(
    state: State<'_, AppState>,
    underlying_id: String,
    expiry: String,
) -> Result<crate::option_chain::OptionChain, AppError> {
    crate::option_chain::fetch_option_chain(state.api.as_ref(), &underlying_id, &expiry).await
}
