//! `commands/guided.rs` group (docs/IPC.md). N1-05: `guided_broad_funds` only;
//! `guided_plan_order` arrives in N3. Read-only: nothing here touches an order.

use tauri::State;

use crate::error::AppError;
use crate::learn::BroadFundEntry;
use crate::state::AppState;

/// `guided_broad_funds()`: the shipped broad-fund list with instrument ids resolved once
/// per run (`learn::BroadFunds`). Unknown symbols come back with `instrumentId: null`.
#[tauri::command]
pub async fn guided_broad_funds(
    state: State<'_, AppState>,
) -> Result<Vec<BroadFundEntry>, AppError> {
    state.broad_funds.list(state.api.as_ref()).await
}
