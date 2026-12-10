//! `commands/history.rs` (docs/IPC.md, TASKS.md N1-06): the local daily closes recorded by
//! `history.rs`. Local only; no API call.

use tauri::State;

use crate::error::AppError;
use crate::history::{self, DailyCloseRow};
use crate::state::AppState;

/// `get_daily_closes(instrumentId, days?)`: the last `days` New York calendar days (today
/// included; 1–400, default 30) of recorded closes, oldest first.
#[tauri::command]
pub async fn get_daily_closes(
    instrument_id: String,
    days: Option<i64>,
    state: State<'_, AppState>,
) -> Result<Vec<DailyCloseRow>, AppError> {
    history::validate_args(&instrument_id, days)?;
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        history::daily_closes(&db, &instrument_id, days, chrono::Utc::now())
    })
    .await
    .map_err(|e| AppError::internal_with_cause("A local database task stopped.", e))?
}
