//! `commands/instructions.rs` group (docs/IPC.md). Thin wrappers: the gate, the request
//! and the outcome handling live in `crate::safety::instruction` (SAFETY.md §5).
//! `get_option_positions` (read-only, Options screen) wraps `crate::expiry::option_positions`.

use chrono::Utc;
use tauri::State;

use crate::commands::live::selected_account as selected_account_info;
use crate::error::AppError;
use crate::expiry::{self, OptionPositions};
use crate::safety::instruction::{
    self, InstructionDeps, InstructionList, InstructionRequest, InstructionResult,
};
use crate::state::AppState;

/// ClearStreet's instructions for the selected account plus the local `REJECTED` /
/// `UNKNOWN` rows it never lists. Read-only.
#[tauri::command]
pub async fn list_option_instructions(
    state: State<'_, AppState>,
) -> Result<InstructionList, AppError> {
    let account_id = state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)?;
    instruction::list_option_instructions(state.api.as_ref(), &state.db, account_id).await
}

/// The selected account's option positions with expiry, call/put and strike read from the
/// OSI symbol, and ITM / near-the-money flags for contracts expiring within 7 days (the
/// expiry-reminder rule). Read-only (TASKS.md P8-02).
#[tauri::command]
pub async fn get_option_positions(state: State<'_, AppState>) -> Result<OptionPositions, AppError> {
    let account_id = state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)?;
    expiry::option_positions(state.api.as_ref(), account_id, Utc::now()).await
}

/// Gate: live trading on → validation against fresh positions → native dialog → one
/// `POST …/positions/instructions` (never retried). `cancelled_by_user` if the safe button
/// is pressed.
#[tauri::command]
pub async fn submit_option_instruction(
    req: InstructionRequest,
    state: State<'_, AppState>,
) -> Result<InstructionResult, AppError> {
    // Refused up front while a pasted key is being validated or the session isn't
    // connected (checked again by the client right before sending).
    state.session.guarded_precheck()?;
    let account = selected_account_info(&state.session).ok_or_else(AppError::not_connected)?;
    let session = state.session.clone();
    // `None` while a pasted key is being validated, so nothing is sent then either.
    let current_account = move || {
        if session.is_validating() {
            None
        } else {
            session.selected_account_id()
        }
    };
    instruction::submit_option_instruction(
        &InstructionDeps {
            api: state.api.as_ref(),
            live: &state.live,
            dialog: state.dialog.clone(),
            db: state.db.clone(),
            account,
            current_account: &current_account,
            in_flight: &state.instructions_in_flight,
        },
        &req,
    )
    .await
}
