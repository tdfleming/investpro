//! `commands/coach.rs` group (docs/IPC.md): status, consent, key, settings and usage.
//! Thin wrappers over `crate::coach::CoachGate`. The pasted key is wrapped in
//! `SecretString` at once and never logged or returned (SAFETY.md C-1).

use std::sync::Arc;
use std::time::Instant;

use secrecy::SecretString;
use tauri::State;

use crate::coach::CoachGate;
use crate::coach::consent::{CoachConsent, consent_text};
use crate::coach::gate::CoachStatus;
use crate::coach::settings::{CoachSettings, CoachSettingsPatch};
use crate::coach::spend::CoachUsage;
use crate::db::{AuditAction, Db};
use crate::error::AppError;
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;
use crate::session::Session;
use crate::state::AppState;

/// No network.
#[tauri::command]
pub async fn coach_status(state: State<'_, AppState>) -> Result<CoachStatus, AppError> {
    state.coach.status().await
}

#[tauri::command]
pub async fn coach_consent_text() -> Result<CoachConsent, AppError> {
    Ok(consent_text())
}

#[tauri::command]
pub async fn coach_consent_accept(
    version: u32,
    state: State<'_, AppState>,
) -> Result<CoachStatus, AppError> {
    state.coach.accept_consent(version).await
}

#[tauri::command]
pub async fn coach_opt_out(state: State<'_, AppState>) -> Result<CoachStatus, AppError> {
    state.coach.opt_out().await
}

#[tauri::command]
pub async fn coach_set_key(
    key: String,
    passphrase: Option<String>,
    state: State<'_, AppState>,
) -> Result<CoachStatus, AppError> {
    set_key(
        &state.coach,
        &state.session,
        &state.db,
        SecretString::from(key),
        passphrase.map(SecretString::from),
    )
    .await
}

/// Raises the native "Remove the coach key?" dialog (safe button → `cancelled_by_user`).
#[tauri::command]
pub async fn coach_forget_key(state: State<'_, AppState>) -> Result<CoachStatus, AppError> {
    forget_with_confirm(&state.coach, state.dialog.clone(), &state.db).await
}

#[tauri::command]
pub async fn coach_get_settings(state: State<'_, AppState>) -> Result<CoachSettings, AppError> {
    Ok(state.coach.settings())
}

#[tauri::command]
pub async fn coach_update_settings(
    patch: CoachSettingsPatch,
    state: State<'_, AppState>,
) -> Result<CoachSettings, AppError> {
    state.coach.update_settings(patch).await
}

#[tauri::command]
pub async fn coach_usage(
    month: Option<String>,
    state: State<'_, AppState>,
) -> Result<CoachUsage, AppError> {
    state.coach.usage(month).await
}

/// Service function behind `coach_set_key`.
pub async fn set_key(
    coach: &Arc<CoachGate>,
    session: &Arc<Session>,
    db: &Arc<Db>,
    key: SecretString,
    passphrase: Option<SecretString>,
) -> Result<CoachStatus, AppError> {
    // Linux fallback (OQ-7): one passphrase opens both key files, so it must be the
    // ClearStreet file's. Argon2 is CPU-heavy: off the async runtime.
    if let Some(passphrase) = passphrase.clone() {
        let session = session.clone();
        tokio::task::spawn_blocking(move || {
            session.check_key_file_passphrase(&passphrase, Instant::now())
        })
        .await
        .map_err(AppError::from)??;
    }
    let status = coach.set_key(key, passphrase).await?;
    let entry = audit::entry(
        AuditAction::CoachKeySet,
        None,
        None,
        vec![],
        "coach key set".to_owned(),
    );
    audit::record(db, entry, "ok", None).await;
    Ok(status)
}

/// Service function behind `coach_forget_key`, testable with a fake dialog. A cancelled
/// dialog changes nothing.
pub async fn forget_with_confirm(
    coach: &Arc<CoachGate>,
    dialog: Arc<dyn ConfirmDialog>,
    db: &Arc<Db>,
) -> Result<CoachStatus, AppError> {
    let confirmed = tokio::task::spawn_blocking(move || {
        dialog.confirm(
            "Remove the coach key?",
            "The coach turns off until you add a key again. Your Anthropic account isn't changed.",
            "Keep key",
            "Remove key",
        )
    })
    .await
    .map_err(AppError::from)?;
    if !confirmed {
        return Err(AppError::cancelled_by_user());
    }
    let result = coach.forget_key().await;
    let entry = audit::entry(
        AuditAction::CoachKeyForgotten,
        None,
        None,
        vec![],
        "coach key removed".to_owned(),
    );
    let outcome = if result.is_ok() { "ok" } else { "error" };
    audit::record(db, entry, outcome, None).await;
    result
}

#[cfg(test)]
mod tests;
