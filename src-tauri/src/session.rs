//! Session state machine (docs/IPC.md `SessionState`, `commands/session.rs`).
//!
//! Holds the API key in memory (shared with the HTTP client through [`KeyHolder`]) and the
//! connected account list. Every state change is emitted through the `emit` callback
//! (`session-changed` event in the app).

use std::sync::{Arc, RwLock};
use std::time::Instant;

use chrono::{DateTime, Utc};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::Account;
use crate::error::{AppError, ErrorKind};
use crate::keystore::{KeyBackend, jwt};

/// Payload of `get_session_state` and the `session-changed` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SessionState {
    /// No key stored.
    NoKey,
    /// Linux encrypted key file exists and is waiting for the passphrase.
    Locked,
    /// Linux fallback: a valid key was pasted and must be protected with a passphrase
    /// (`set_key_file_passphrase`) before it is saved.
    NeedsPassphrase,
    Connected {
        host: String,
        build: String,
        account_ids: Vec<i64>,
        selected_account_id: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        key_expires_at: Option<String>,
    },
    /// ClearStreet answered 401.
    Expired,
}

/// The in-memory key, shared with the HTTP client's key supplier.
#[derive(Default)]
pub struct KeyHolder(RwLock<Option<SecretString>>);

impl KeyHolder {
    pub fn get(&self) -> Option<SecretString> {
        self.0.read().ok().and_then(|k| {
            k.as_ref()
                .map(|k| SecretString::from(k.expose_secret().to_owned()))
        })
    }

    fn set(&self, key: Option<SecretString>) {
        if let Ok(mut slot) = self.0.write() {
            *slot = key;
        }
    }
}

pub type Emitter = Arc<dyn Fn(&SessionState) + Send + Sync>;

struct Inner {
    state: SessionState,
    accounts: Vec<Account>,
    selected: Option<i64>,
    key_expires_at: Option<DateTime<Utc>>,
    /// Linux: validated key waiting for a passphrase.
    pending: Option<SecretString>,
}

pub struct Session {
    backend: KeyBackend,
    keys: Arc<KeyHolder>,
    emit: Emitter,
    host: String,
    build: String,
    inner: RwLock<Inner>,
}

const REJECTED: &str = "That key was rejected. Check it hasn't expired or been revoked.";

impl Session {
    pub fn new(
        backend: KeyBackend,
        keys: Arc<KeyHolder>,
        emit: Emitter,
        host: String,
        build: String,
    ) -> Self {
        Self {
            backend,
            keys,
            emit,
            host,
            build,
            inner: RwLock::new(Inner {
                state: SessionState::NoKey,
                accounts: vec![],
                selected: None,
                key_expires_at: None,
                pending: None,
            }),
        }
    }

    fn inner(&self) -> Result<std::sync::RwLockWriteGuard<'_, Inner>, AppError> {
        self.inner
            .write()
            .map_err(|_| AppError::internal("Session lock was poisoned."))
    }

    fn set_state(&self, state: SessionState) -> Result<SessionState, AppError> {
        self.inner()?.state = state.clone();
        (self.emit)(&state);
        Ok(state)
    }

    fn connected_state(&self, inner: &Inner) -> SessionState {
        let account_ids: Vec<i64> = inner.accounts.iter().map(|a| a.id).collect();
        SessionState::Connected {
            host: self.host.clone(),
            build: self.build.clone(),
            selected_account_id: inner
                .selected
                .filter(|s| account_ids.contains(s))
                .or_else(|| account_ids.first().copied())
                .unwrap_or_default(),
            account_ids,
            key_expires_at: inner.key_expires_at.map(|t| t.to_rfc3339()),
        }
    }

    /// Called once at startup: loads a stored key into memory (no network yet).
    pub fn init(&self) -> Result<SessionState, AppError> {
        match &self.backend {
            KeyBackend::Store(store) => match store.load()? {
                Some(key) => {
                    self.inner()?.key_expires_at = jwt::expires_at(key.expose_secret());
                    self.keys.set(Some(key));
                    // Stays NoKey until accounts are fetched by `state()`.
                    Ok(SessionState::NoKey)
                }
                None => self.set_state(SessionState::NoKey),
            },
            KeyBackend::File(file) if file.exists() => self.set_state(SessionState::Locked),
            KeyBackend::File(_) => self.set_state(SessionState::NoKey),
        }
    }

    /// Current state. If a key is loaded but accounts aren't known yet, fetches them.
    pub async fn state(&self, api: &dyn ClearStreetApi) -> Result<SessionState, AppError> {
        let needs_fetch = {
            let inner = self.inner()?;
            inner.accounts.is_empty() && matches!(inner.state, SessionState::NoKey)
        } && self.keys.get().is_some();
        if needs_fetch {
            return self.load_accounts(api).await;
        }
        Ok(self.inner()?.state.clone())
    }

    async fn fetch_accounts(api: &dyn ClearStreetApi) -> Result<Vec<Account>, AppError> {
        let env = api.get_json("/v1/accounts", &[]).await?;
        let accounts: Vec<Account> = serde_json::from_value(env.data.unwrap_or_default())?;
        Ok(accounts)
    }

    async fn load_accounts(&self, api: &dyn ClearStreetApi) -> Result<SessionState, AppError> {
        match Self::fetch_accounts(api).await {
            Ok(accounts) => {
                let state = {
                    let mut inner = self.inner()?;
                    inner.accounts = accounts;
                    self.connected_state(&inner)
                };
                self.set_state(state)
            }
            Err(e) if e.kind == ErrorKind::Unauthorized => self.set_state(SessionState::Expired),
            Err(e) => Err(e),
        }
    }

    /// Validates `key` with `GET /v1/accounts`, then stores it (keychain) or asks for a
    /// passphrase (Linux file). The key is never echoed back.
    pub async fn connect(
        &self,
        api: &dyn ClearStreetApi,
        key: SecretString,
    ) -> Result<SessionState, AppError> {
        let key = SecretString::from(key.expose_secret().trim().to_owned());
        if key.expose_secret().is_empty() {
            let mut details = std::collections::BTreeMap::new();
            details.insert("key".to_string(), "Paste your API key.".to_string());
            return Err(AppError::validation(details));
        }
        let previous = self.keys.get();
        self.keys
            .set(Some(SecretString::from(key.expose_secret().to_owned())));
        let accounts = match Self::fetch_accounts(api).await {
            Ok(a) => a,
            Err(e) => {
                self.keys.set(previous);
                return Err(match e.kind {
                    ErrorKind::Unauthorized | ErrorKind::Forbidden => {
                        AppError::new(ErrorKind::Validation, REJECTED)
                    }
                    _ => e,
                });
            }
        };
        let expires = jwt::expires_at(key.expose_secret());
        {
            let mut inner = self.inner()?;
            inner.accounts = accounts;
            inner.key_expires_at = expires;
        }
        match &self.backend {
            KeyBackend::Store(store) => {
                store.save(&key)?;
                let state = self.connected_state(&*self.inner()?);
                self.set_state(state)
            }
            KeyBackend::File(_) => {
                self.inner()?.pending = Some(key);
                self.set_state(SessionState::NeedsPassphrase)
            }
        }
    }

    /// Linux fallback: encrypts the pending key with `passphrase` and saves the file.
    pub fn set_key_file_passphrase(
        &self,
        passphrase: SecretString,
    ) -> Result<SessionState, AppError> {
        let KeyBackend::File(file) = &self.backend else {
            return Err(AppError::internal(
                "No passphrase is needed with the system keychain.",
            ));
        };
        let pending = self
            .inner()?
            .pending
            .as_ref()
            .map(|k| SecretString::from(k.expose_secret().to_owned()))
            .ok_or_else(|| AppError::internal("Paste your API key first."))?;
        file.save(&pending, &passphrase)?;
        let state = {
            let mut inner = self.inner()?;
            inner.pending = None;
            self.connected_state(&inner)
        };
        self.set_state(state)
    }

    /// Linux fallback: decrypts the key file, then fetches accounts.
    pub async fn unlock(
        &self,
        api: &dyn ClearStreetApi,
        passphrase: SecretString,
        now: Instant,
    ) -> Result<SessionState, AppError> {
        let KeyBackend::File(file) = &self.backend else {
            return Err(AppError::internal(
                "The key is in the system keychain; nothing to unlock.",
            ));
        };
        let key = file.unlock(&passphrase, now)?;
        self.inner()?.key_expires_at = jwt::expires_at(key.expose_secret());
        self.keys.set(Some(key));
        self.load_accounts(api).await
    }

    /// Deletes the stored key and forgets everything (the command asks for confirmation).
    pub fn forget(&self) -> Result<SessionState, AppError> {
        match &self.backend {
            KeyBackend::Store(store) => store.delete()?,
            KeyBackend::File(file) => file.delete()?,
        }
        self.keys.set(None);
        {
            let mut inner = self.inner()?;
            inner.accounts.clear();
            inner.selected = None;
            inner.key_expires_at = None;
            inner.pending = None;
        }
        self.set_state(SessionState::NoKey)
    }

    pub fn select_account(&self, account_id: i64) -> Result<SessionState, AppError> {
        let state = {
            let mut inner = self.inner()?;
            if !inner.accounts.iter().any(|a| a.id == account_id) {
                return Err(AppError::internal(format!("Unknown account {account_id}")));
            }
            inner.selected = Some(account_id);
            self.connected_state(&inner)
        };
        self.set_state(state)
    }

    pub fn accounts(&self) -> Vec<Account> {
        self.inner
            .read()
            .map(|i| i.accounts.clone())
            .unwrap_or_default()
    }

    pub fn selected_account_id(&self) -> Option<i64> {
        match self.inner.read().ok()?.state {
            SessionState::Connected {
                selected_account_id,
                ..
            } => Some(selected_account_id),
            _ => None,
        }
    }

    /// The HTTP client's 401 hook: a connected session becomes `Expired`.
    pub fn on_unauthorized(&self) {
        let was_connected = matches!(
            self.inner.read().map(|i| i.state.clone()),
            Ok(SessionState::Connected { .. })
        );
        if was_connected {
            let _ = self.set_state(SessionState::Expired);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::keystore::KeyStore;
    use crate::keystore::file::{EncryptedFile, KdfParams};
    use crate::safety::TradingGuard;
    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::{Value, json};
    use std::sync::Mutex;
    use std::time::Duration;

    /// Accepts exactly one key; answers `/v1/accounts` with two accounts.
    struct FakeApi {
        keys: Arc<KeyHolder>,
        valid: &'static str,
        down: bool,
    }

    #[async_trait]
    impl ClearStreetApi for FakeApi {
        async fn get_json(
            &self,
            path: &str,
            _: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            assert_eq!(path, "/v1/accounts");
            if self.down {
                return Err(AppError::network("down"));
            }
            match self.keys.get() {
                Some(k) if k.expose_secret() == self.valid => Ok(Envelope {
                    data: Some(json!([account(19816), account(22070)])),
                    error: None,
                    metadata: ResponseMetadata::default(),
                    http_status: 200,
                }),
                _ => Err(AppError::unauthorized()),
            }
        }

        async fn send_json(
            &self,
            _: Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!()
        }
    }

    fn account(id: i64) -> Value {
        json!({ "id": id, "account_holder_entity_id": 1, "account_holder_entity_kind": "NATURAL_PERSON",
                "full_name": "Test", "short_name": "T", "open_date": "2025-01-02", "options_level": 2,
                "status": "ACTIVE", "subtype": "MARGIN", "type": "CUSTOMER" })
    }

    #[derive(Default)]
    struct MemStore(Mutex<Option<String>>);

    impl KeyStore for Arc<MemStore> {
        fn load(&self) -> Result<Option<SecretString>, AppError> {
            Ok(self.0.lock().expect("lock").clone().map(SecretString::from))
        }
        fn save(&self, key: &SecretString) -> Result<(), AppError> {
            *self.0.lock().expect("lock") = Some(key.expose_secret().to_owned());
            Ok(())
        }
        fn delete(&self) -> Result<(), AppError> {
            *self.0.lock().expect("lock") = None;
            Ok(())
        }
    }

    struct Harness {
        session: Session,
        keys: Arc<KeyHolder>,
        events: Arc<Mutex<Vec<SessionState>>>,
    }

    fn harness(backend: KeyBackend) -> Harness {
        let keys = Arc::new(KeyHolder::default());
        let events = Arc::new(Mutex::new(vec![]));
        let seen = events.clone();
        let emit: Emitter = Arc::new(move |s| seen.lock().expect("lock").push(s.clone()));
        let session = Session::new(
            backend,
            keys.clone(),
            emit,
            "localhost:4011".into(),
            "mock".into(),
        );
        Harness {
            session,
            keys,
            events,
        }
    }

    fn api(h: &Harness) -> FakeApi {
        FakeApi {
            keys: h.keys.clone(),
            valid: "good-key",
            down: false,
        }
    }

    fn secret(s: &str) -> SecretString {
        SecretString::from(s.to_string())
    }

    fn file_backend() -> (std::path::PathBuf, KeyBackend) {
        let dir = std::env::temp_dir().join(format!("investpro-session-{}", uuid::Uuid::now_v7()));
        let file = EncryptedFile::with_params(
            dir.join("key.enc"),
            KdfParams {
                m_cost_kib: 64,
                t_cost: 1,
                p_cost: 1,
            },
        );
        (dir, KeyBackend::File(file))
    }

    #[tokio::test]
    async fn connect_with_keychain_saves_and_connects() {
        let store = Arc::new(MemStore::default());
        let h = harness(KeyBackend::Store(Box::new(store.clone())));
        assert_eq!(h.session.init().expect("init"), SessionState::NoKey);
        let state = h
            .session
            .connect(&api(&h), secret("  good-key \n"))
            .await
            .expect("connect");
        let SessionState::Connected {
            account_ids,
            selected_account_id,
            host,
            build,
            ..
        } = state
        else {
            panic!("connected")
        };
        assert_eq!(account_ids, vec![19816, 22070]);
        assert_eq!(selected_account_id, 19816);
        assert_eq!((host.as_str(), build.as_str()), ("localhost:4011", "mock"));
        assert_eq!(
            store.0.lock().expect("lock").as_deref(),
            Some("good-key"),
            "trimmed and saved"
        );
        assert!(matches!(
            h.events.lock().expect("lock").last(),
            Some(SessionState::Connected { .. })
        ));
    }

    #[tokio::test]
    async fn rejected_key_is_not_saved_and_previous_key_is_restored() {
        let store = Arc::new(MemStore::default());
        let h = harness(KeyBackend::Store(Box::new(store.clone())));
        let err = h
            .session
            .connect(&api(&h), secret("bad-key"))
            .await
            .expect_err("rejected");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, REJECTED);
        assert!(store.0.lock().expect("lock").is_none());
        assert!(h.keys.get().is_none());
    }

    #[tokio::test]
    async fn empty_key_is_a_validation_error() {
        let h = harness(KeyBackend::Store(Box::new(Arc::new(MemStore::default()))));
        let err = h
            .session
            .connect(&api(&h), secret("   "))
            .await
            .expect_err("empty");
        assert_eq!(err.kind, ErrorKind::Validation);
    }

    #[tokio::test]
    async fn stored_key_reconnects_on_startup() {
        let store = Arc::new(MemStore::default());
        store.save(&secret("good-key")).expect("seed");
        let h = harness(KeyBackend::Store(Box::new(store)));
        h.session.init().expect("init");
        let state = h.session.state(&api(&h)).await.expect("state");
        assert!(matches!(state, SessionState::Connected { .. }));
    }

    #[tokio::test]
    async fn stored_but_revoked_key_becomes_expired() {
        let store = Arc::new(MemStore::default());
        store.save(&secret("old-key")).expect("seed");
        let h = harness(KeyBackend::Store(Box::new(store)));
        h.session.init().expect("init");
        assert_eq!(
            h.session.state(&api(&h)).await.expect("state"),
            SessionState::Expired
        );
    }

    #[tokio::test]
    async fn network_failure_on_connect_is_reported_as_network() {
        let h = harness(KeyBackend::Store(Box::new(Arc::new(MemStore::default()))));
        let down = FakeApi {
            keys: h.keys.clone(),
            valid: "good-key",
            down: true,
        };
        let err = h
            .session
            .connect(&down, secret("good-key"))
            .await
            .expect_err("down");
        assert_eq!(err.kind, ErrorKind::Network);
    }

    #[tokio::test]
    async fn unauthorized_hook_expires_a_connected_session_only() {
        let h = harness(KeyBackend::Store(Box::new(Arc::new(MemStore::default()))));
        h.session.on_unauthorized();
        assert!(
            h.events.lock().expect("lock").is_empty(),
            "no-op when not connected"
        );
        h.session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("connect");
        h.session.on_unauthorized();
        assert_eq!(
            h.events.lock().expect("lock").last(),
            Some(&SessionState::Expired)
        );
    }

    #[tokio::test]
    async fn select_account_and_forget() {
        let store = Arc::new(MemStore::default());
        let h = harness(KeyBackend::Store(Box::new(store.clone())));
        h.session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("connect");
        let state = h.session.select_account(22070).expect("select");
        assert!(matches!(
            state,
            SessionState::Connected {
                selected_account_id: 22070,
                ..
            }
        ));
        assert_eq!(h.session.selected_account_id(), Some(22070));
        assert!(h.session.select_account(1).is_err());
        assert_eq!(h.session.forget().expect("forget"), SessionState::NoKey);
        assert!(store.0.lock().expect("lock").is_none());
        assert!(h.keys.get().is_none());
    }

    #[tokio::test]
    async fn linux_file_flow_needs_passphrase_then_unlocks_after_restart() {
        let (dir, backend) = file_backend();
        let h = harness(backend);
        assert_eq!(h.session.init().expect("init"), SessionState::NoKey);
        assert_eq!(
            h.session
                .connect(&api(&h), secret("good-key"))
                .await
                .expect("connect"),
            SessionState::NeedsPassphrase
        );
        assert!(h.session.set_key_file_passphrase(secret("short")).is_err());
        let state = h
            .session
            .set_key_file_passphrase(secret("correct horse battery"))
            .expect("save");
        assert!(matches!(state, SessionState::Connected { .. }));

        // "Restart": a new session over the same file starts Locked.
        let (_, _) = (dir.clone(), ());
        let file = EncryptedFile::with_params(
            dir.join("key.enc"),
            KdfParams {
                m_cost_kib: 64,
                t_cost: 1,
                p_cost: 1,
            },
        );
        let h2 = harness(KeyBackend::File(file));
        assert_eq!(h2.session.init().expect("init"), SessionState::Locked);
        let err = h2
            .session
            .unlock(&api(&h2), secret("wrong passphrase"), Instant::now())
            .await
            .expect_err("wrong");
        assert_eq!(err.kind, ErrorKind::Validation);
        let state = h2
            .session
            .unlock(&api(&h2), secret("correct horse battery"), Instant::now())
            .await
            .expect("unlock");
        assert!(matches!(state, SessionState::Connected { .. }));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn state_serialises_like_ipc_md() {
        let v = serde_json::to_value(SessionState::Connected {
            host: "localhost:4011".into(),
            build: "mock".into(),
            account_ids: vec![19816],
            selected_account_id: 19816,
            key_expires_at: Some("2027-01-03T00:00:00+00:00".into()),
        })
        .expect("ser");
        assert_eq!(
            v,
            json!({ "state": "connected", "host": "localhost:4011", "build": "mock",
                    "accountIds": [19816], "selectedAccountId": 19816,
                    "keyExpiresAt": "2027-01-03T00:00:00+00:00" })
        );
        assert_eq!(
            serde_json::to_value(SessionState::NoKey).ok(),
            Some(json!({ "state": "no_key" }))
        );
        assert_eq!(
            serde_json::to_value(SessionState::NeedsPassphrase).ok(),
            Some(json!({ "state": "needs_passphrase" }))
        );
    }
}
