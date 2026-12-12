//! The user's Anthropic key (SAFETY.md C-1): its own keychain entry, or on Linux without
//! one its own encrypted file (OQ-7). It is held in memory for the request header and never
//! leaves Rust. Nothing here touches the ClearStreet key's entry or file.
//!
//! The functions that save, load or delete block (keychain, Argon2): call them off the
//! async runtime.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Instant;

use secrecy::SecretString;

use super::client::CoachKeySupplier;
use crate::error::AppError;
use crate::keystore::KeyBackend;

pub const MSG_PASSPHRASE_NEEDED: &str = "Enter your passphrase.";

pub struct CoachKey {
    backend: KeyBackend,
    memory: RwLock<Option<SecretString>>,
    /// One save, load or delete at a time, so the store and the memory copy agree.
    changing: Mutex<()>,
    /// The user removed the key but the file couldn't be deleted: don't load it again in this
    /// run.
    removed: AtomicBool,
}

impl CoachKey {
    /// The real store, with a saved key loaded.
    pub fn open(data_dir: &Path) -> Self {
        Self::new(KeyBackend::detect_anthropic(data_dir))
    }

    /// Loads a saved key. A keychain error is only logged: the app must start and trade
    /// without the coach.
    pub fn new(backend: KeyBackend) -> Self {
        let saved = match &backend {
            KeyBackend::Store(store) => store.load().unwrap_or_else(|e| {
                tracing::error!(error = %e.message, "couldn't load the coach's saved sign-in");
                None
            }),
            // Needs the passphrase: see `use_passphrase`.
            KeyBackend::File(_) => None,
        };
        Self {
            backend,
            memory: RwLock::new(saved),
            changing: Mutex::new(()),
            removed: AtomicBool::new(false),
        }
    }

    /// What [`super::AnthropicClient`] reads before every attempt.
    pub fn supplier(self: &Arc<Self>) -> CoachKeySupplier {
        let this = self.clone();
        Arc::new(move || this.get())
    }

    fn get(&self) -> Option<SecretString> {
        self.memory
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A key is loaded and usable. False while the Linux key file is still locked.
    pub fn is_set(&self) -> bool {
        self.get().is_some()
    }

    fn set_memory(&self, key: Option<SecretString>) {
        *self.memory.write().unwrap_or_else(PoisonError::into_inner) = key;
    }

    /// Stops the key being used, at once. The saved copy is left for [`CoachKey::delete`].
    pub fn clear_memory(&self) {
        self.set_memory(None);
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Linux fallback: saving needs a passphrase (`validation`, `details.passphrase`).
    pub fn check_passphrase_given(
        &self,
        passphrase: Option<&SecretString>,
    ) -> Result<(), AppError> {
        if matches!(self.backend, KeyBackend::File(_)) && passphrase.is_none() {
            return Err(AppError::validation(BTreeMap::from([(
                "passphrase".to_owned(),
                MSG_PASSPHRASE_NEEDED.to_owned(),
            )])));
        }
        Ok(())
    }

    /// Saves a key that was already validated, then starts using it. `still_wanted` is
    /// checked right before the save, so a removal during the validation wins. If saving
    /// fails, the previous key stays in use.
    pub fn save(
        &self,
        key: SecretString,
        passphrase: Option<&SecretString>,
        still_wanted: impl FnOnce() -> bool,
    ) -> Result<(), AppError> {
        self.check_passphrase_given(passphrase)?;
        let _changing = self.lock();
        if !still_wanted() {
            return Err(AppError::cancelled_by_user());
        }
        match (&self.backend, passphrase) {
            (KeyBackend::Store(store), _) => store.save(&key)?,
            (KeyBackend::File(file), Some(passphrase)) => file.save(&key, passphrase)?,
            // Checked above.
            (KeyBackend::File(_), None) => return Err(AppError::bug("no passphrase")),
        }
        self.set_memory(Some(key));
        self.removed.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// Deletes the saved key. The memory copy is gone even if deleting fails.
    pub fn delete(&self) -> Result<(), AppError> {
        self.clear_memory();
        let _changing = self.lock();
        // Again: a save that was already running may have set it.
        self.clear_memory();
        self.removed.store(true, Ordering::SeqCst);
        match &self.backend {
            KeyBackend::Store(store) => store.delete(),
            KeyBackend::File(file) => file.delete(),
        }
    }

    /// Linux fallback, after the ClearStreet key file was unlocked or saved with
    /// `passphrase`: keeps both files on one passphrase (OQ-7). A key in memory is saved
    /// again under it; a locked file is opened with it. Does nothing with a keychain.
    /// Failures are only logged (the coach stays without a key; trading goes on).
    pub fn use_passphrase(&self, passphrase: &SecretString, now: Instant) {
        let KeyBackend::File(file) = &self.backend else {
            return;
        };
        let _changing = self.lock();
        let result = match self.get() {
            Some(key) => file.save(&key, passphrase),
            None if file.exists() && !self.removed.load(Ordering::SeqCst) => file
                .unlock(passphrase, now)
                .map(|key| self.set_memory(Some(key))),
            None => Ok(()),
        };
        if let Err(e) = result {
            tracing::warn!(error = %e.message, "couldn't open the coach's sign-in file");
        }
    }
}

#[cfg(any(test, feature = "coach-live-eval"))]
pub mod test_support {
    use super::*;
    use crate::keystore::KeyStore;

    /// A keychain in memory; `fail` makes saves and deletes fail.
    #[derive(Default)]
    pub struct MemStore {
        pub saved: Mutex<Option<SecretString>>,
        pub fail: AtomicBool,
    }

    impl MemStore {
        fn set(&self, key: Option<SecretString>) -> Result<(), AppError> {
            if self.fail.load(Ordering::SeqCst) {
                return Err(AppError::internal("keychain refused"));
            }
            *self.saved.lock().expect("lock") = key;
            Ok(())
        }
    }

    impl KeyStore for Arc<MemStore> {
        fn load(&self) -> Result<Option<SecretString>, AppError> {
            Ok(self.saved.lock().expect("lock").clone())
        }
        fn save(&self, key: &SecretString) -> Result<(), AppError> {
            self.set(Some(key.clone()))
        }
        fn delete(&self) -> Result<(), AppError> {
            self.set(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;
    use crate::keystore::EncryptedFile;
    use crate::keystore::file::KdfParams;

    const FAST: KdfParams = KdfParams {
        m_cost_kib: 64,
        t_cost: 1,
        p_cost: 1,
    };

    fn secret(s: &str) -> SecretString {
        SecretString::from(s.to_owned())
    }

    /// OQ-7: the coach's file is separate, shares the passphrase, and the ClearStreet file
    /// keeps its exact bytes through every coach operation.
    #[test]
    fn linux_file_is_separate_and_follows_the_clearstreet_passphrase() {
        let dir = std::env::temp_dir().join(format!("investpro-coach-{}", uuid::Uuid::now_v7()));
        let first = secret("correct horse battery");
        EncryptedFile::with_params(dir.join("key.enc"), FAST)
            .save(&secret("clearstreet-key"), &first)
            .expect("clearstreet");
        let before = std::fs::read(dir.join("key.enc")).expect("read");
        let open = || {
            CoachKey::new(KeyBackend::File(EncryptedFile::with_params(
                dir.join("anthropic-key.enc"),
                FAST,
            )))
        };
        let now = Instant::now();

        let key = open();
        let err = key
            .save(secret("sk-ant-1"), None, || true)
            .expect_err("no passphrase");
        assert_eq!(
            err.details.expect("details")["passphrase"],
            MSG_PASSPHRASE_NEEDED
        );
        key.save(secret("sk-ant-1"), Some(&first), || true)
            .expect("saved");
        assert!(key.is_set());
        let raw = std::fs::read_to_string(dir.join("anthropic-key.enc")).expect("read");
        assert!(!raw.contains("sk-ant"));

        // Restart: locked until the passphrase is given.
        let key = open();
        assert!(!key.is_set());
        key.use_passphrase(&secret("wrong passphrase"), now);
        assert!(!key.is_set());
        key.use_passphrase(&first, now);
        assert_eq!(key.get().expect("key").expose_secret(), "sk-ant-1");

        // A new ClearStreet passphrase re-encrypts the coach's file too.
        let second = secret("another long passphrase");
        key.use_passphrase(&second, now);
        let key = open();
        key.use_passphrase(&second, now);
        assert!(key.is_set());

        key.delete().expect("deleted");
        assert!(!key.is_set());
        assert!(!dir.join("anthropic-key.enc").exists());
        assert_eq!(std::fs::read(dir.join("key.enc")).expect("read"), before);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The key file couldn't be deleted: unlocking ClearStreet must not load it again.
    #[cfg(unix)]
    #[test]
    fn a_key_file_that_cant_be_deleted_stays_unused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("investpro-coach-{}", uuid::Uuid::now_v7()));
        let key = CoachKey::new(KeyBackend::File(EncryptedFile::with_params(
            dir.join("anthropic-key.enc"),
            FAST,
        )));
        let pass = secret("correct horse battery");
        key.save(secret("sk-ant-1"), Some(&pass), || true)
            .expect("saved");
        let allow = |mode| {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).expect("mode")
        };
        allow(0o500);
        let deleted = key.delete();
        allow(0o700);
        deleted.expect_err("not deleted");
        key.use_passphrase(&pass, Instant::now());
        assert!(!key.is_set(), "still off in this run");
        // A key the user saves afterwards works as usual.
        key.save(secret("sk-ant-2"), Some(&pass), || true)
            .expect("saved");
        key.use_passphrase(&pass, Instant::now());
        assert!(key.is_set());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_save_keeps_the_old_key_and_a_failed_delete_still_stops_it() {
        let store = Arc::new(test_support::MemStore::default());
        let key = CoachKey::new(KeyBackend::Store(Box::new(store.clone())));
        key.save(secret("sk-ant-1"), None, || true).expect("save");
        store.fail.store(true, Ordering::SeqCst);
        key.save(secret("sk-ant-2"), None, || true)
            .expect_err("save failed");
        assert_eq!(key.get().expect("key").expose_secret(), "sk-ant-1");
        key.delete().expect_err("delete failed");
        assert!(!key.is_set());
        store.fail.store(false, Ordering::SeqCst);

        // Removed while a new key was being validated: not saved.
        key.delete().expect("deleted");
        key.save(secret("sk-ant-3"), None, || false)
            .expect_err("no longer wanted");
        assert!(!key.is_set());
        assert!(store.saved.lock().expect("lock").is_none());
    }
}
