//! `commands/session.rs` group (docs/IPC.md). Thin wrappers over `crate::session`.
//! Keys and passphrases arrive as plain strings over IPC and are wrapped in
//! `SecretString` immediately; they are never logged or returned.

use std::sync::Arc;
use std::time::Instant;

use secrecy::SecretString;
use tauri::State;

use crate::error::{AppError, ErrorKind};
use crate::omni::poller::OmniPoller;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::live::LiveTrading;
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
    let result = crate::session::connect_with_new_key(
        &state.session,
        &state.live,
        &state.previews,
        state.api.as_ref(),
        SecretString::from(key),
    )
    .await;
    // The coach's conversations too. After the change, so a question asked while the key
    // was being checked goes as well: the new key may open the same account, which the
    // session emitter doesn't see as a change.
    state.coach_answers.chats.clear();
    result
}

#[tauri::command]
pub async fn set_key_file_passphrase(
    passphrase: String,
    state: State<'_, AppState>,
) -> Result<SessionState, AppError> {
    let session = state.session.clone();
    let passphrase = SecretString::from(passphrase);
    let coach_passphrase = passphrase.clone();
    // Argon2 with 64 MiB is CPU-heavy: keep it off the async runtime.
    let next = tokio::task::spawn_blocking(move || session.set_key_file_passphrase(passphrase))
        .await
        .map_err(AppError::from)??;
    // Both key files keep one passphrase (OQ-7).
    state.coach.use_passphrase(coach_passphrase).await;
    Ok(next)
}

#[tauri::command]
pub async fn unlock_key_file(
    passphrase: String,
    state: State<'_, AppState>,
) -> Result<SessionState, AppError> {
    let passphrase = SecretString::from(passphrase);
    let result = state
        .session
        .unlock(state.api.as_ref(), passphrase.clone(), Instant::now())
        .await;
    // The same passphrase opens the coach's file (OQ-7), also when only loading the
    // accounts failed. Not after a wrong one: that would allow twice as many guesses.
    if !passphrase_refused(&result) {
        state.coach.use_passphrase(passphrase).await;
    }
    result
}

/// Wrong passphrase (`validation`) or locked out (`blocked`).
fn passphrase_refused(result: &Result<SessionState, AppError>) -> bool {
    matches!(result, Err(e) if matches!(e.kind, ErrorKind::Validation | ErrorKind::Blocked))
}

#[tauri::command]
pub async fn forget_key(state: State<'_, AppState>) -> Result<SessionState, AppError> {
    forget_with_confirm(
        state.session.clone(),
        state.dialog.clone(),
        state.uses_key_file,
        &state.live,
        &state.omni,
    )
    .await
}

/// Service function behind `forget_key`, testable with a fake dialog.
///
/// Once the user confirms, live trading is forced off **before** the key is deleted, so a
/// failed delete (keychain or key file error) still leaves live trading off. A cancelled
/// dialog changes nothing. After a successful forget, Omni's polls and stored answers are
/// dropped (as on `connect_account`).
pub async fn forget_with_confirm(
    session: Arc<Session>,
    dialog: Arc<dyn ConfirmDialog>,
    uses_key_file: bool,
    live: &LiveTrading,
    omni: &OmniPoller,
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
            .map_err(AppError::from)?;
    if !confirmed {
        return Err(AppError::cancelled_by_user());
    }
    live.force_off("disconnect");
    let state = session.forget()?;
    omni.clear();
    Ok(state)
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
    use crate::keystore::{KeyBackend, KeyStore};
    use crate::safety::dialog::fake::FakeDialog;
    use crate::safety::live::test_support as live_support;
    use crate::session::{Emitter, KeyHolder};
    use std::sync::Mutex;

    fn omni() -> OmniPoller {
        OmniPoller::new(Arc::new(|_| {}))
    }

    /// A keychain whose delete always fails.
    struct FailingStore;
    impl KeyStore for FailingStore {
        fn load(&self) -> Result<Option<SecretString>, AppError> {
            Ok(None)
        }
        fn save(&self, _: &SecretString) -> Result<(), AppError> {
            Ok(())
        }
        fn delete(&self) -> Result<(), AppError> {
            Err(AppError::internal("keychain refused"))
        }
    }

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
        let (live, _) = live_support::live();
        let omni = omni();
        let err = forget_with_confirm(session(store.clone()), dialog.clone(), false, &live, &omni)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(!*store.0.lock().expect("lock"), "nothing deleted");
        assert_eq!(
            dialog.shown.lock().expect("lock")[0].0,
            "Disconnect ClearStreet?"
        );

        let dialog = Arc::new(FakeDialog::answers([true]));
        let state = forget_with_confirm(session(store.clone()), dialog, false, &live, &omni)
            .await
            .expect("confirmed");
        assert_eq!(state, SessionState::NoKey);
        assert!(*store.0.lock().expect("lock"), "deleted");
    }

    #[tokio::test]
    async fn confirmed_forget_turns_live_off_before_deleting_and_clears_omni() {
        let (live, _) = live_support::live();
        let omni = omni();

        // Cancelled: live trading and Omni untouched.
        live_support::turn_on(&live).await;
        omni.track("resp-1", "thread-1", 19816);
        let dialog = Arc::new(FakeDialog::answers([false]));
        let failing = || {
            let emit: Emitter = Arc::new(|_| {});
            Arc::new(Session::new(
                KeyBackend::Store(Box::new(FailingStore)),
                Arc::new(KeyHolder::default()),
                emit,
                "h".into(),
                "mock".into(),
            ))
        };
        let err = forget_with_confirm(failing(), dialog, false, &live, &omni)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(live.is_on(), "a cancelled dialog changes nothing");
        assert_eq!(omni.tracked_account("resp-1"), Some(19816));

        // Confirmed, but the keychain delete fails: live trading is already off.
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = forget_with_confirm(failing(), dialog, false, &live, &omni)
            .await
            .expect_err("delete failed");
        assert_eq!(err.message, "keychain refused");
        assert!(
            !live.is_on(),
            "live trading off even though the delete failed"
        );

        // Confirmed and deleted: Omni's polls and answers are dropped.
        let store = Arc::new(Store(Mutex::new(false)));
        let dialog = Arc::new(FakeDialog::answers([true]));
        forget_with_confirm(session(store), dialog, false, &live, &omni)
            .await
            .expect("forgotten");
        assert_eq!(omni.tracked_account("resp-1"), None, "Omni cleared");
    }

    #[tokio::test]
    async fn key_file_wording_on_linux_fallback() {
        let store = Arc::new(Store(Mutex::new(false)));
        let dialog = Arc::new(FakeDialog::answers([false]));
        let (live, _) = live_support::live();
        let _ = forget_with_confirm(session(store), dialog.clone(), true, &live, &omni()).await;
        assert_eq!(
            dialog.shown.lock().expect("lock")[0].0,
            "Delete the encrypted key file?"
        );
    }
}
