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
