//! Session state machine (docs/IPC.md `SessionState`, `commands/session.rs`).
//!
//! Holds the API key in memory (shared with the HTTP client through [`KeyHolder`]) and the
//! connected account list. Every state change is emitted through the `emit` callback
//! (`session-changed` event in the app).
//!
//! Also holds the session error policy (task P1-05, PLAN.md §4.6, §11): what a 401 does
//! ([`handle_unauthorized`], [`apply_state_effects`]), when the key-expiry warning shows
//! ([`expiry_warning_days`]) and the `rate-limited` payload ([`rate_limited_event`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::Account;
use crate::error::{AppError, ErrorKind};
use crate::keystore::{KeyBackend, jwt};
use crate::pollers::PollerHub;
use crate::safety::live::{KEY_CHECK_MESSAGE, LiveTrading};
use crate::safety::preview::PreviewStore;

/// Warn this many days (or fewer) before the key's JWT `exp` (PLAN.md §4.6, UI_SPEC §6.2).
pub const KEY_EXPIRY_WARNING_DAYS: i64 = 7;

/// Whole days left until `expires_at`, rounded up, never negative. Matches `daysUntil`
/// in `src/lib/format.ts`, which the UI uses on `keyExpiresAt`.
pub fn days_until(expires_at: DateTime<Utc>, now: DateTime<Utc>) -> i64 {
    let secs = (expires_at - now).num_seconds();
    if secs <= 0 {
        return 0;
    }
    (secs + 86_399) / 86_400
}

/// Days left when the key expires within [`KEY_EXPIRY_WARNING_DAYS`], else `None`
/// (also `None` when the key has no readable `exp`).
pub fn expiry_warning_days(expires_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<i64> {
    let days = days_until(expires_at?, now);
    (days <= KEY_EXPIRY_WARNING_DAYS).then_some(days)
}

/// Payload of the `rate-limited` event (docs/IPC.md § Events).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RateLimited {
    /// ISO UTC time when requests resume.
    pub until: String,
}

/// Builds the `rate-limited` payload for a 429 that paused all requests for `pause`.
pub fn rate_limited_event(now: DateTime<Utc>, pause: Duration) -> RateLimited {
    let pause = chrono::Duration::from_std(pause).unwrap_or(chrono::Duration::MAX);
    let until = now
        .checked_add_signed(pause)
        .unwrap_or(DateTime::<Utc>::MAX_UTC);
    RateLimited {
        until: until.to_rfc3339(),
    }
}

/// Side effects of every session state change (run before `session-changed` is emitted):
/// live trading is forced off on any non-connected state or account switch (SAFETY.md §7,
/// [`LiveTrading::observe_session`]), and pollers run only while connected.
pub fn apply_state_effects(state: &SessionState, pollers: &PollerHub, live: &LiveTrading) {
    live.observe_session(state);
    match state {
        SessionState::Connected { .. } => pollers.resume_all(),
        SessionState::NoKey
        | SessionState::Locked
        | SessionState::NeedsPassphrase
        | SessionState::Expired => pollers.pause_all(),
    }
}

/// The HTTP client's 401 hook (PLAN.md §4.6): turn live trading off (SAFETY.md §7), stop
/// every poller and move a connected session to `Expired` (which emits
/// `session-changed {state:'expired'}`). Nothing is retried. A 401 while a pasted key is
/// being validated is that key's rejection, not the session's, and is ignored (see
/// [`Session::connect`]).
pub fn handle_unauthorized(session: &Session, pollers: &PollerHub, live: &LiveTrading) {
    if session.is_validating() {
        return;
    }
    live.force_off("ClearStreet answered 401");
    pollers.pause_all();
    session.on_unauthorized();
}

/// Service behind `connect_account`: pasting an API key (a new one, or the same one, even
/// if it connects to the same account) is a key replacement. Live trading is forced off
/// and every preview token dropped **before** the pasted key is validated, because the
/// pasted key is what the HTTP client uses from that moment (user decision, Phase 3). A
/// rejected paste leaves live trading off too.
///
/// While the pasted key is validated (the session still shows the old account), live
/// trading can't be turned on, nothing can be previewed or submitted, and every guarded
/// request is refused by the client ([`Session::guarded_precheck`]), all with `blocked`
/// "Checking your new API key…".
pub async fn connect_with_new_key(
    session: &Session,
    live: &LiveTrading,
    previews: &PreviewStore,
    api: &dyn ClearStreetApi,
    key: SecretString,
) -> Result<SessionState, AppError> {
    let _live_check = live.begin_key_check();
    let _preview_check = previews.begin_key_check();
    session.connect(api, key).await
}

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
    /// Account saved in settings (`selectedAccountId`). Survives `forget`, so a
    /// reconnect with the same key lands on the same account; ignored when the key's
    /// accounts don't include it.
    preferred: Option<i64>,
    key_expires_at: Option<DateTime<Utc>>,
    /// Linux: validated key waiting for a passphrase.
    pending: Option<SecretString>,
}

/// [`Session::known_accounts`].
pub struct KnownAccounts {
    pub accounts: Vec<Account>,
    /// The account saved in settings; may belong to an earlier key.
    pub saved: Option<i64>,
}

pub struct Session {
    backend: KeyBackend,
    keys: Arc<KeyHolder>,
    emit: Emitter,
    host: String,
    build: String,
    inner: RwLock<Inner>,
    /// True while `connect` validates a pasted key (its 401 must not expire the session).
    validating: AtomicBool,
}

/// Clears `Session::validating` however `connect` returns.
struct ValidatingGuard<'a>(&'a AtomicBool);

impl<'a> ValidatingGuard<'a> {
    fn set(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self(flag)
    }
}

impl Drop for ValidatingGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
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
                preferred: None,
                key_expires_at: None,
                pending: None,
            }),
            validating: AtomicBool::new(false),
        }
    }

    /// True while a pasted key is being validated by `connect`.
    pub fn is_validating(&self) -> bool {
        self.validating.load(Ordering::SeqCst)
    }

    /// The HTTP client's app-wide check before any guarded (order-changing) request
    /// (`HttpClient::set_guarded_precheck`): refused while a pasted key is being validated
    /// or when the session isn't connected. Nothing is sent when this fails.
    pub fn guarded_precheck(&self) -> Result<(), AppError> {
        if self.is_validating() {
            return Err(AppError::blocked(KEY_CHECK_MESSAGE));
        }
        if self.selected_account_id().is_none() {
            return Err(AppError::not_connected());
        }
        Ok(())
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
                .or_else(|| inner.preferred.filter(|p| account_ids.contains(p)))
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
        // Held until `connect` returns: the previous key is restored (or the new state
        // set) before the flag clears, so no request sees the new key outside validation.
        let _validating = ValidatingGuard::set(&self.validating);
        self.keys
            .set(Some(SecretString::from(key.expose_secret().to_owned())));
        let fetched = Self::fetch_accounts(api).await;
        let accounts = match fetched {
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

    /// Linux fallback (OQ-7): checks that `passphrase` opens the ClearStreet key file, so
    /// one passphrase unlocks both key files. `Ok` when there is no file (or a keychain).
    /// Only reads; a wrong one counts towards the same 5-try lockout as `unlock`.
    pub fn check_key_file_passphrase(
        &self,
        passphrase: &SecretString,
        now: Instant,
    ) -> Result<(), AppError> {
        match &self.backend {
            KeyBackend::File(file) if file.exists() => file.unlock(passphrase, now).map(|_| ()),
            _ => Ok(()),
        }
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
                tracing::warn!(account_id, "select_account: not one of this key's accounts");
                return Err(AppError::internal(
                    "That account isn't available with this key. Pick another account.",
                ));
            }
            inner.selected = Some(account_id);
            inner.preferred = Some(account_id);
            self.connected_state(&inner)
        };
        self.set_state(state)
    }

    /// Startup: the account saved in settings, used when the session connects.
    pub fn set_preferred_account(&self, account_id: Option<i64>) -> Result<(), AppError> {
        self.inner()?.preferred = account_id;
        Ok(())
    }

    pub fn accounts(&self) -> Vec<Account> {
        self.inner
            .read()
            .map(|i| i.accounts.clone())
            .unwrap_or_default()
    }

    /// Every account of the connected key plus the one saved in settings, for the coach
    /// (SAFETY.md C-6: their names and numbers are never sent). Unlike [`Self::accounts`],
    /// not knowing them is an error.
    pub fn known_accounts(&self) -> Result<KnownAccounts, AppError> {
        let inner = self.inner()?;
        if !matches!(inner.state, SessionState::Connected { .. }) || inner.accounts.is_empty() {
            return Err(AppError::not_connected());
        }
        Ok(KnownAccounts {
            accounts: inner.accounts.clone(),
            saved: inner.preferred,
        })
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

    /// The key's JWT `exp` while connected (plan health's `key_expiring`, N1-04).
    pub fn key_expires_at(&self) -> Option<DateTime<Utc>> {
        let inner = self.inner.read().ok()?;
        match inner.state {
            SessionState::Connected { .. } => inner.key_expires_at,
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
        valid: String,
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
                Some(k) if k.expose_secret() == self.valid.as_str() => Ok(Envelope {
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
            _: Option<&TradingGuard<'_>>,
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
            valid: "good-key".into(),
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
    async fn key_replacement_forces_live_trading_off_even_for_the_same_account() {
        use crate::safety::live::test_support::{live, turn_on};
        use crate::safety::preview::test_support::store;
        let store_ = Arc::new(MemStore::default());
        let h = harness(KeyBackend::Store(Box::new(store_)));
        h.session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("first connect");
        let (live, rec) = live();
        turn_on(&live).await; // on for 19816, the account the session selects
        let (previews, invalidated) = store();
        previews.insert(19816, vec![]);

        // The same key again, landing on the same account 19816.
        let state =
            connect_with_new_key(&h.session, &live, &previews, &api(&h), secret("good-key"))
                .await
                .expect("reconnect");
        assert!(matches!(
            state,
            SessionState::Connected {
                selected_account_id: 19816,
                ..
            }
        ));
        assert!(!live.is_on(), "a pasted key always turns live trading off");
        assert_eq!(rec.emitted(), vec![true, false]);
        assert!(previews.is_empty(), "preview tokens dropped");
        assert_eq!(invalidated.lock().expect("lock").len(), 1);

        // A rejected paste: still off (it was turned off before validation).
        turn_on(&live).await;
        let err = connect_with_new_key(&h.session, &live, &previews, &api(&h), secret("bad-key"))
            .await
            .expect_err("rejected");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(!live.is_on());
    }

    /// Runs `probe` while the pasted key is being validated, then answers like `inner`.
    struct ProbeApi<'a> {
        inner: FakeApi,
        probe: &'a (dyn Fn() + Send + Sync),
    }

    #[async_trait]
    impl ClearStreetApi for ProbeApi<'_> {
        async fn get_json(
            &self,
            path: &str,
            q: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            (self.probe)();
            self.inner.get_json(path, q).await
        }

        async fn send_json(
            &self,
            _: Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn s2_nothing_gated_while_a_pasted_key_is_validated() {
        use crate::safety::live::test_support::{live, turn_on};
        use crate::safety::preview::test_support::store;
        let h = harness(KeyBackend::Store(Box::new(Arc::new(MemStore::default()))));
        h.session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("first connect");
        assert!(h.session.guarded_precheck().is_ok(), "connected");
        let (live, _) = live();
        turn_on(&live).await;
        let (previews, _) = store();

        let probes = Mutex::new(vec![]);
        let probe = || {
            probes.lock().expect("lock").push((
                h.session.is_validating(),
                live.key_check_in_progress(),
                previews.require_no_key_check().map_err(|e| e.message),
                h.session.guarded_precheck().map_err(|e| e.message),
            ));
        };
        let client = ProbeApi {
            inner: api(&h),
            probe: &probe,
        };
        // Same key, same account: still a replacement.
        connect_with_new_key(&h.session, &live, &previews, &client, secret("good-key"))
            .await
            .expect("reconnect");
        let msg = Err(KEY_CHECK_MESSAGE.to_string());
        assert_eq!(
            probes.lock().expect("lock").clone(),
            vec![(true, true, msg.clone(), msg)]
        );
        // Afterwards: preview and guarded requests work again; live trading stays off.
        assert!(!h.session.is_validating());
        assert!(!live.key_check_in_progress());
        assert!(previews.require_no_key_check().is_ok());
        assert!(h.session.guarded_precheck().is_ok());
        assert!(!live.is_on());

        // A rejected key ends the check too.
        let err = connect_with_new_key(&h.session, &live, &previews, &client, secret("typo"))
            .await
            .expect_err("rejected");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(!h.session.is_validating() && !live.key_check_in_progress());
        assert!(previews.require_no_key_check().is_ok());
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
            valid: "good-key".into(),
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

        // Reconnecting lands on the account chosen before `forget`.
        h.session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("reconnect");
        assert_eq!(h.session.selected_account_id(), Some(22070));
    }

    #[tokio::test]
    async fn saved_account_is_used_on_connect_when_the_key_has_it() {
        let store = Arc::new(MemStore::default());
        let h = harness(KeyBackend::Store(Box::new(store.clone())));
        h.session
            .set_preferred_account(Some(22070))
            .expect("preferred");
        h.session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("connect");
        assert_eq!(h.session.selected_account_id(), Some(22070));

        // A saved id the key doesn't have falls back to the first account.
        let h = harness(KeyBackend::Store(Box::new(Arc::new(MemStore::default()))));
        h.session.set_preferred_account(Some(1)).expect("preferred");
        h.session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("connect");
        assert_eq!(h.session.selected_account_id(), Some(19816));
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

    /// N4-02: the coach's key file must open with the same passphrase; checking reads only.
    #[tokio::test]
    async fn check_key_file_passphrase_only_accepts_the_files_own() {
        let (dir, backend) = file_backend();
        let h = harness(backend);
        let check = |p: &str| {
            h.session
                .check_key_file_passphrase(&secret(p), Instant::now())
        };
        check("anything").expect("no file yet");
        h.session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("connect");
        h.session
            .set_key_file_passphrase(secret("correct horse battery"))
            .expect("save");
        let before = std::fs::read(dir.join("key.enc")).expect("read");
        check("correct horse battery").expect("right");
        assert_eq!(
            check("wrong passphrase").expect_err("wrong").kind,
            ErrorKind::Validation
        );
        assert_eq!(std::fs::read(dir.join("key.enc")).expect("read"), before);
        let _ = std::fs::remove_dir_all(dir);
    }

    // ---- P1-05: session errors ----

    use crate::pollers::{HealthEmitter, Intervals, PollFn, PollerKind};
    use crate::safety::live::test_support as live_support;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use std::sync::atomic::AtomicUsize;

    /// Like the HTTP client: calls the 401 hook before returning `Unauthorized`.
    struct HookApi<'a> {
        inner: FakeApi,
        on_401: &'a (dyn Fn() + Sync),
    }

    #[async_trait]
    impl ClearStreetApi for HookApi<'_> {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            let res = self.inner.get_json(path, query).await;
            if matches!(&res, Err(e) if e.kind == ErrorKind::Unauthorized) {
                (self.on_401)();
            }
            res
        }

        async fn send_json(
            &self,
            _: Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!()
        }
    }

    fn counting_hub() -> (PollerHub, Arc<AtomicUsize>) {
        let emit: HealthEmitter = Arc::new(|_| {});
        let hub = PollerHub::new_paused(emit);
        let runs = Arc::new(AtomicUsize::new(0));
        let n = runs.clone();
        let run: PollFn = Arc::new(move || {
            let n = n.clone();
            Box::pin(async move {
                n.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        });
        hub.register(
            PollerKind::Portfolio,
            Intervals::fixed(Duration::from_secs(5)),
            run,
        );
        (hub, runs)
    }

    fn fake_jwt(exp: i64) -> String {
        format!(
            "{}.{}.sig",
            URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","typ":"JWT"}"#),
            URL_SAFE_NO_PAD.encode(format!(r#"{{"sub":"t","exp":{exp}}}"#))
        )
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s)
            .expect("rfc3339")
            .with_timezone(&Utc)
    }

    #[test]
    fn s3_state_effects_force_live_off_and_run_pollers_only_while_connected() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let (hub, _) = counting_hub();
            let (live, rec) = live_support::live();
            let connected = live_support::connected(live_support::MARGIN.id);
            apply_state_effects(&connected, &hub, &live);
            assert_eq!(hub.is_paused(PollerKind::Portfolio), Some(false));
            for state in [
                SessionState::Expired,
                SessionState::NoKey,
                SessionState::Locked,
                SessionState::NeedsPassphrase,
            ] {
                apply_state_effects(&connected, &hub, &live);
                live_support::turn_on(&live).await;
                assert!(live.is_on());
                apply_state_effects(&state, &hub, &live);
                assert!(!live.is_on(), "live trading forced off on {state:?}");
                assert_eq!(rec.emitted().last(), Some(&false), "{state:?}");
                assert_eq!(
                    hub.is_paused(PollerKind::Portfolio),
                    Some(true),
                    "{state:?}"
                );
            }

            // Account switch while connected: pollers keep running, live trading goes off.
            apply_state_effects(&connected, &hub, &live);
            live_support::turn_on(&live).await;
            apply_state_effects(&live_support::connected(22070), &hub, &live);
            assert!(!live.is_on(), "live trading forced off on account switch");
            assert_eq!(hub.is_paused(PollerKind::Portfolio), Some(false));
        });
    }

    /// Wired like `lib.rs`: the session's emitter runs `apply_state_effects`.
    fn wired_harness() -> (Session, Arc<KeyHolder>, Arc<LiveTrading>, Arc<PollerHub>) {
        let keys = Arc::new(KeyHolder::default());
        let (live, _) = live_support::live();
        let hub = Arc::new(counting_hub().0);
        let emit_live = live.clone();
        let emit_hub = hub.clone();
        let emit: Emitter = Arc::new(move |s| apply_state_effects(s, &emit_hub, &emit_live));
        let session = Session::new(
            KeyBackend::Store(Box::new(Arc::new(MemStore::default()))),
            keys.clone(),
            emit,
            "localhost:4011".into(),
            "mock".into(),
        );
        (session, keys, live, hub)
    }

    #[tokio::test(start_paused = true)]
    async fn s3_account_switch_and_forget_key_turn_live_off() {
        let (session, keys, live, _) = wired_harness();
        let fake = FakeApi {
            keys,
            valid: "good-key".into(),
            down: false,
        };
        session
            .connect(&fake, secret("good-key"))
            .await
            .expect("connect");
        assert_eq!(session.selected_account_id(), Some(19816));

        live_support::turn_on(&live).await;
        session.select_account(19816).expect("same account");
        assert!(live.is_on(), "re-selecting the same account keeps it on");
        session.select_account(22070).expect("switch");
        assert!(!live.is_on(), "account switch turns it off");

        session.select_account(19816).expect("back");
        live_support::turn_on(&live).await;
        session.forget().expect("forget");
        assert!(!live.is_on(), "forget_key turns it off");
    }

    #[tokio::test(start_paused = true)]
    async fn s3_unauthorized_expires_session_stops_pollers_and_turns_live_off() {
        let h = harness(KeyBackend::Store(Box::new(Arc::new(MemStore::default()))));
        let (hub, runs) = counting_hub();
        let (live, _) = live_support::live();
        let state = h
            .session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("connect");
        apply_state_effects(&state, &hub, &live);
        live_support::turn_on(&live).await;
        tokio::task::yield_now().await;
        assert_eq!(hub.is_paused(PollerKind::Portfolio), Some(false));
        let before = runs.load(Ordering::SeqCst);
        assert!(before >= 1, "poller ran while connected");

        // The key is revoked server-side: the next request gets 401.
        h.keys.set(Some(secret("revoked")));
        let on_401 = || handle_unauthorized(&h.session, &hub, &live);
        let client = HookApi {
            inner: api(&h),
            on_401: &on_401,
        };
        let err = client.get_json("/v1/accounts", &[]).await.expect_err("401");
        assert_eq!(err.kind, ErrorKind::Unauthorized);

        assert!(!live.is_on(), "401 turns live trading off");
        assert_eq!(hub.is_paused(PollerKind::Portfolio), Some(true));
        assert_eq!(
            h.events.lock().expect("lock").last(),
            Some(&SessionState::Expired)
        );
        assert_eq!(
            h.session.state(&api(&h)).await.expect("state"),
            SessionState::Expired
        );
        tokio::time::advance(Duration::from_secs(120)).await;
        tokio::task::yield_now().await;
        assert_eq!(runs.load(Ordering::SeqCst), before, "no polling after 401");

        // "Paste new key" → connect → pollers resume.
        let state = h
            .session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("reconnect");
        assert!(matches!(state, SessionState::Connected { .. }));
        apply_state_effects(&state, &hub, &live);
        assert_eq!(hub.is_paused(PollerKind::Portfolio), Some(false));
        assert!(
            !live.is_on(),
            "reconnecting doesn't turn live trading back on"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn rejected_replacement_key_does_not_expire_the_session() {
        let h = harness(KeyBackend::Store(Box::new(Arc::new(MemStore::default()))));
        let (hub, _) = counting_hub();
        let (live, _) = live_support::live();
        let state = h
            .session
            .connect(&api(&h), secret("good-key"))
            .await
            .expect("connect");
        apply_state_effects(&state, &hub, &live);

        let on_401 = || handle_unauthorized(&h.session, &hub, &live);
        let client = HookApi {
            inner: api(&h),
            on_401: &on_401,
        };
        let err = h
            .session
            .connect(&client, secret("typo-key"))
            .await
            .expect_err("rejected");
        assert_eq!(err.message, REJECTED);
        assert!(!h.session.is_validating());
        assert!(matches!(
            h.events.lock().expect("lock").last(),
            Some(SessionState::Connected { .. })
        ));
        assert_eq!(hub.is_paused(PollerKind::Portfolio), Some(false));
        assert_eq!(
            h.keys.get().map(|k| k.expose_secret().to_owned()),
            Some("good-key".to_owned()),
            "previous key restored"
        );
    }

    #[test]
    fn days_until_rounds_up_and_never_goes_negative() {
        let now = at("2026-12-05T12:00:00Z");
        assert_eq!(days_until(at("2026-12-05T12:00:01Z"), now), 1);
        assert_eq!(days_until(at("2026-12-06T12:00:00Z"), now), 1);
        assert_eq!(days_until(at("2026-12-06T12:00:01Z"), now), 2);
        assert_eq!(days_until(at("2026-12-04T00:00:00Z"), now), 0);
    }

    #[test]
    fn expiry_warning_from_fake_jwt_at_seven_days_or_less() {
        let now = at("2026-12-05T12:00:00Z");
        let warn = |exp: DateTime<Utc>| {
            expiry_warning_days(jwt::expires_at(&fake_jwt(exp.timestamp())), now)
        };
        assert_eq!(warn(now + chrono::Duration::days(3)), Some(3));
        assert_eq!(warn(now + chrono::Duration::days(7)), Some(7));
        assert_eq!(
            warn(now + chrono::Duration::days(7) + chrono::Duration::hours(1)),
            None,
            "rounds up to 8 days"
        );
        assert_eq!(warn(now + chrono::Duration::days(30)), None);
        assert_eq!(warn(now - chrono::Duration::days(1)), Some(0));
        assert_eq!(
            expiry_warning_days(jwt::expires_at("opaque-key"), now),
            None
        );
    }

    #[tokio::test]
    async fn connected_state_carries_jwt_expiry_but_never_the_key() {
        let exp = Utc::now() + chrono::Duration::days(5);
        let key = fake_jwt(exp.timestamp());
        let h = harness(KeyBackend::Store(Box::new(Arc::new(MemStore::default()))));
        let fake = FakeApi {
            keys: h.keys.clone(),
            valid: key.clone(),
            down: false,
        };
        let state = h
            .session
            .connect(&fake, secret(&key))
            .await
            .expect("connect");
        let SessionState::Connected { key_expires_at, .. } = &state else {
            panic!("connected")
        };
        let expires = key_expires_at.as_deref().map(at);
        assert_eq!(expiry_warning_days(expires, Utc::now()), Some(5));
        let json = serde_json::to_string(&state).expect("ser");
        assert!(!json.contains(&key), "the JWT never leaves Rust");
    }

    #[test]
    fn rate_limited_payload_matches_ipc_md() {
        let now = at("2026-12-05T14:30:00Z");
        let event = rate_limited_event(now, Duration::from_secs(5));
        assert_eq!(
            serde_json::to_value(&event).expect("ser"),
            json!({ "until": "2026-12-05T14:30:05+00:00" })
        );
        // An absurd Retry-After saturates instead of panicking.
        let far = rate_limited_event(now, Duration::from_secs(u64::MAX));
        assert!(!far.until.is_empty());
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
