//! `commands/session.rs` group (docs/IPC.md). Thin wrappers over `crate::session`.
//! Keys and passphrases arrive as plain strings over IPC and are wrapped in
//! `SecretString` immediately; they are never logged or returned.

use std::sync::Arc;
use std::time::Instant;

use secrecy::SecretString;
use tauri::State;

use crate::error::AppError;
use crate::safety::dialog::ConfirmDialog;
use crate::session::{Session, SessionState};
use crate::settings::{SettingsPatch, SettingsService};
use crate::state::AppState;

#[tauri::command]
pub async fn get_session_state(state: State<'_, AppState>) -> Result<SessionState, AppError> {
    state.session.state(state.api.as_ref()).await
}

#[tauri::command]
pub async fn connect_account(
    key: String,
    state: State<'_, AppState>,
) -> Result<SessionState, AppError> {
    // A pasted key is a new session for Omni too: drop its polls and stored answers.
    state.omni.clear();
    crate::session::connect_with_new_key(
        &state.session,
        &state.live,
        &state.previews,
        state.api.as_ref(),
        SecretString::from(key),
    )
    .await
}

#[tauri::command]
pub async fn set_key_file_passphrase(
    passphrase: String,
    state: State<'_, AppState>,
) -> Result<SessionState, AppError> {
    let session = state.session.clone();
    let passphrase = SecretString::from(passphrase);
    // Argon2 with 64 MiB is CPU-heavy: keep it off the async runtime.
    tokio::task::spawn_blocking(move || session.set_key_file_passphrase(passphrase))
        .await
        .map_err(|e| AppError::internal(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn unlock_key_file(
    passphrase: String,
    state: State<'_, AppState>,
) -> Result<SessionState, AppError> {
    state
        .session
        .unlock(
            state.api.as_ref(),
            SecretString::from(passphrase),
            Instant::now(),
        )
        .await
}

#[tauri::command]
pub async fn forget_key(state: State<'_, AppState>) -> Result<SessionState, AppError> {
    forget_with_confirm(
        state.session.clone(),
        state.dialog.clone(),
        state.uses_key_file,
    )
    .await
}

/// Service function behind `forget_key`, testable with a fake dialog.
pub async fn forget_with_confirm(
    session: Arc<Session>,
    dialog: Arc<dyn ConfirmDialog>,
    uses_key_file: bool,
) -> Result<SessionState, AppError> {
    let (title, message, safe, confirm) = if uses_key_file {
        (
            "Delete the encrypted key file?",
            "You'll need to paste your API key again.",
            "Keep file",
            "Delete file",
        )
    } else {
        (
            "Disconnect ClearStreet?",
            "This deletes the saved API key from this computer. You'll need to paste it again to reconnect.",
            "Keep key",
            "Disconnect",
        )
    };
    let confirmed =
        tokio::task::spawn_blocking(move || dialog.confirm(title, message, safe, confirm))
            .await
            .map_err(|e| AppError::internal(format!("Background task failed: {e}")))?;
    if !confirmed {
        return Err(AppError::cancelled_by_user());
    }
    session.forget()
}

#[tauri::command]
pub async fn select_account(
    account_id: i64,
    state: State<'_, AppState>,
) -> Result<SessionState, AppError> {
    let next = state.session.select_account(account_id)?;
    // IPC.md: restart account pollers so the new account is polled at once.
    state.pollers.trigger_all();
    // Saving writes settings.json: keep the file IO off the async runtime.
    let settings = state.settings.clone();
    match tokio::task::spawn_blocking(move || remember_account(&settings, account_id)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(error = %e.message, "couldn't save selected account"),
        Err(e) => tracing::warn!(error = %e, "couldn't save selected account"),
    }
    Ok(next)
}

/// Saves the chosen account as `selectedAccountId` so the next launch opens on it. A
/// failed save doesn't undo the switch; the caller only logs it.
pub fn remember_account(settings: &SettingsService, account_id: i64) -> Result<(), AppError> {
    settings
        .update(&SettingsPatch {
            selected_account_id: Some(account_id),
            ..SettingsPatch::default()
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::keystore::{KeyBackend, KeyStore};
    use crate::safety::dialog::fake::FakeDialog;
    use crate::session::{Emitter, KeyHolder};
    use std::sync::Mutex;

    struct Store(Mutex<bool>);
    impl KeyStore for Arc<Store> {
        fn load(&self) -> Result<Option<SecretString>, AppError> {
            Ok(None)
        }
        fn save(&self, _: &SecretString) -> Result<(), AppError> {
            Ok(())
        }
        fn delete(&self) -> Result<(), AppError> {
            *self.0.lock().expect("lock") = true;
            Ok(())
        }
    }

    fn session(store: Arc<Store>) -> Arc<Session> {
        let emit: Emitter = Arc::new(|_| {});
        Arc::new(Session::new(
            KeyBackend::Store(Box::new(store)),
            Arc::new(KeyHolder::default()),
            emit,
            "h".into(),
            "mock".into(),
        ))
    }

    #[test]
    fn remember_account_saves_selected_account_id() {
        use crate::settings::tests::MemBackend;
        let backend = Arc::new(MemBackend::default());
        let settings = SettingsService::load(backend.clone());
        remember_account(&settings, 22070).expect("saved");
        assert_eq!(settings.get().selected_account_id, Some(22070));
        assert_eq!(backend.saved()["selectedAccountId"], 22070);
    }

    #[tokio::test]
    async fn forget_needs_the_confirm_button() {
        let store = Arc::new(Store(Mutex::new(false)));
        let dialog = Arc::new(FakeDialog::answers([false]));
        let err = forget_with_confirm(session(store.clone()), dialog.clone(), false)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(!*store.0.lock().expect("lock"), "nothing deleted");
        assert_eq!(
            dialog.shown.lock().expect("lock")[0].0,
            "Disconnect ClearStreet?"
        );

        let dialog = Arc::new(FakeDialog::answers([true]));
        let state = forget_with_confirm(session(store.clone()), dialog, false)
            .await
            .expect("confirmed");
        assert_eq!(state, SessionState::NoKey);
        assert!(*store.0.lock().expect("lock"), "deleted");
    }

    #[tokio::test]
    async fn key_file_wording_on_linux_fallback() {
        let store = Arc::new(Store(Mutex::new(false)));
        let dialog = Arc::new(FakeDialog::answers([false]));
        let _ = forget_with_confirm(session(store), dialog.clone(), true).await;
        assert_eq!(
            dialog.shown.lock().expect("lock")[0].0,
            "Delete the encrypted key file?"
        );
    }
}
