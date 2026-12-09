//! `commands/omni.rs` group (docs/IPC.md, tasks P4-01…P4-03). Thin wrappers: pick the
//! selected account, call the service in `crate::omni`, map errors.
//!
//! Omni only reads and fills in forms (SAFETY.md S-13): none of these commands can send,
//! change or cancel an order.

use tauri::State;

use crate::clearstreet::models::{EntitlementAgreementResource, Message, Thread};
use crate::error::{AppError, ErrorKind};
use crate::omni::actions::{ActionResult, OTHER_ACCOUNT_MESSAGE, action_to_drafts};
use crate::omni::{self, EntitlementStatus, SendResult, ShownAgreement};
use crate::pollers::PollerKind;
use crate::state::AppState;

fn selected_account(state: &AppState) -> Result<i64, AppError> {
    state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)
}

#[tauri::command]
pub async fn omni_entitlement_status(
    state: State<'_, AppState>,
) -> Result<EntitlementStatus, AppError> {
    let account_id = selected_account(&state)?;
    omni::entitlement_status(state.api.as_ref(), account_id).await
}

#[tauri::command]
pub async fn omni_agreements(
    state: State<'_, AppState>,
) -> Result<Vec<EntitlementAgreementResource>, AppError> {
    selected_account(&state)?;
    omni::agreements(state.api.as_ref()).await
}

#[tauri::command]
pub async fn omni_enable(
    agreements: Vec<ShownAgreement>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let account_id = selected_account(&state)?;
    omni::enable(state.api.as_ref(), account_id, &agreements).await
}

#[tauri::command]
pub async fn omni_opt_out(state: State<'_, AppState>) -> Result<(), AppError> {
    let account_id = selected_account(&state)?;
    omni::opt_out(state.api.as_ref(), account_id).await
}

#[tauri::command]
pub async fn omni_list_threads(state: State<'_, AppState>) -> Result<Vec<Thread>, AppError> {
    let account_id = selected_account(&state)?;
    omni::list_threads(state.api.as_ref(), account_id).await
}

#[tauri::command]
pub async fn omni_get_messages(
    thread_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<Message>, AppError> {
    let account_id = selected_account(&state)?;
    omni::get_messages(state.api.as_ref(), account_id, &thread_id).await
}

/// Sends the turn, then starts polling its response (`omni-response` events follow).
#[tauri::command]
pub async fn omni_send(
    thread_id: Option<String>,
    text: String,
    state: State<'_, AppState>,
) -> Result<SendResult, AppError> {
    let account_id = selected_account(&state)?;
    let sent = omni::send(state.api.as_ref(), account_id, thread_id.as_deref(), &text).await?;
    // The account changed while sending: don't poll the answer under the new account (the
    // UI drops this result too).
    if state.session.selected_account_id() == Some(account_id) {
        state
            .omni
            .track(&sent.response_id, &sent.thread_id, account_id);
        state.pollers.trigger(PollerKind::Omni);
    }
    Ok(sent)
}

#[tauri::command]
pub async fn omni_cancel(response_id: String, state: State<'_, AppState>) -> Result<(), AppError> {
    let account_id = selected_account(&state)?;
    // A response polled for another account can't be stopped from this one.
    if state
        .omni
        .tracked_account(&response_id)
        .is_some_and(|a| a != account_id)
    {
        return Err(AppError::new(
            ErrorKind::Validation,
            "That answer is for another account. Switch back to stop it.",
        ));
    }
    omni::cancel(state.api.as_ref(), &response_id).await?;
    // Pick up the `canceled` status promptly.
    state.pollers.trigger(PollerKind::Omni);
    Ok(())
}

#[tauri::command]
pub async fn omni_feedback(
    message_id: String,
    rating: String,
    comment: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let account_id = selected_account(&state)?;
    omni::feedback(
        state.api.as_ref(),
        account_id,
        &message_id,
        &rating,
        comment.as_deref(),
    )
    .await
}

/// Converts a stored structured action into drafts / order ids. Reads only.
#[tauri::command]
pub async fn omni_action_to_drafts(
    response_id: String,
    action_id: String,
    state: State<'_, AppState>,
) -> Result<ActionResult, AppError> {
    let account_id = selected_account(&state)?;
    let result = action_to_drafts(
        state.api.as_ref(),
        state.omni.store(),
        account_id,
        &response_id,
        &action_id,
    )
    .await?;
    // The account changed while converting: the result belongs to the old account.
    if state.session.selected_account_id() != Some(account_id) {
        return Err(AppError::new(ErrorKind::Validation, OTHER_ACCOUNT_MESSAGE));
    }
    Ok(result)
}
