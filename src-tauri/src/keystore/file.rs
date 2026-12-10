//! Linux fallback: the API key in a passphrase-encrypted file (PLAN.md §4.1).
//!
//! File `<app_data_dir>/key.enc`, JSON `{ v: 1, salt, nonce, ciphertext }` (base64).
//! Key derivation Argon2id (m = 64 MiB, t = 3, p = 1) → 32-byte key; encryption
//! XChaCha20-Poly1305 with a random 24-byte nonce. Permissions 0600. The passphrase is
//! never stored. Five wrong passphrases in a row → 30-second wait.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::AppError;

pub const MIN_PASSPHRASE_LEN: usize = 10;
pub const MAX_TRIES: u32 = 5;
pub const LOCKOUT: Duration = Duration::from_secs(30);

/// Argon2id cost parameters. Production values are [`KdfParams::PRODUCTION`]; tests use
/// cheap ones so they run fast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    pub const PRODUCTION: Self = Self {
        m_cost_kib: 64 * 1024,
        t_cost: 3,
        p_cost: 1,
    };
}

#[derive(Serialize, Deserialize)]
struct FileFormat {
    v: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Debug, Default)]
struct Lockout {
    failures: u32,
    locked_until: Option<Instant>,
}

pub struct EncryptedFile {
    path: PathBuf,
    params: KdfParams,
    lockout: Mutex<Lockout>,
}

impl EncryptedFile {
    pub fn new(path: PathBuf) -> Self {
        Self::with_params(path, KdfParams::PRODUCTION)
    }

    pub fn with_params(path: PathBuf, params: KdfParams) -> Self {
        Self {
            path,
            params,
            lockout: Mutex::new(Lockout::default()),
        }
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    fn derive(&self, passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, AppError> {
        let params = Params::new(
            self.params.m_cost_kib,
            self.params.t_cost,
            self.params.p_cost,
            Some(32),
        )
        .map_err(|e| AppError::bug(format_args!("bad key-derivation settings: {e}")))?;
        let mut out = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.as_bytes(), salt, out.as_mut())
            .map_err(|e| AppError::bug(format_args!("key derivation failed: {e}")))?;
        Ok(out)
    }

    /// Encrypts `key` with `passphrase` and writes the file (replacing any old one).
    pub fn save(&self, key: &SecretString, passphrase: &SecretString) -> Result<(), AppError> {
        if passphrase.expose_secret().chars().count() < MIN_PASSPHRASE_LEN {
            let mut details = BTreeMap::new();
            details.insert(
                "passphrase".to_string(),
                format!("Use at least {MIN_PASSPHRASE_LEN} characters."),
            );
            return Err(AppError::validation(details));
        }
        let mut salt = [0u8; 16];
        let mut nonce = [0u8; 24];
        rand::fill(&mut salt);
        rand::fill(&mut nonce);
        let derived = self.derive(passphrase.expose_secret(), &salt)?;
        let cipher = XChaCha20Poly1305::new(&Key::from(*derived));
        let ciphertext = cipher
            .encrypt(&XNonce::from(nonce), key.expose_secret().as_bytes())
            .map_err(|_| AppError::internal("Couldn't encrypt the key."))?;
        let json = serde_json::to_vec(&FileFormat {
            v: 1,
            salt: B64.encode(salt),
            nonce: B64.encode(nonce),
            ciphertext: B64.encode(ciphertext),
        })?;
        write_private(&self.path, &json)?;
        Ok(())
    }

    /// Decrypts the key. Wrong passphrase → `validation` with `details.triesLeft`; while
    /// locked out → `blocked` with `details.retryInSeconds`. `now` is injectable for tests.
    pub fn unlock(
        &self,
        passphrase: &SecretString,
        now: Instant,
    ) -> Result<SecretString, AppError> {
        {
            let mut lock = self.lock()?;
            if let Some(until) = lock.locked_until {
                if until > now {
                    let secs = (until - now).as_secs_f64().ceil() as u64;
                    let mut details = BTreeMap::new();
                    details.insert("retryInSeconds".to_string(), secs.to_string());
                    return Err(AppError::blocked(format!(
                        "Too many tries. Try again in {secs} s."
                    ))
                    .with_details(details));
                }
                lock.locked_until = None;
                lock.failures = 0;
            }
        }

        let bytes = std::fs::read(&self.path)
            .map_err(|e| AppError::internal_with_cause("Couldn't read the key file. Restart the app; if it persists, forget the key and paste it again.", e))?;
        let file: FileFormat = serde_json::from_slice(&bytes).map_err(|e| {
            AppError::internal_with_cause(
                "The key file is damaged. Forget the key and paste it again.",
                e,
            )
        })?;
        if file.v != 1 {
            return Err(AppError::internal_with_cause(
                "This key file was made by a different version of InvestPro. Forget the key and paste it again.",
                format_args!("unsupported key file version {}", file.v),
            ));
        }
        let decode = |s: &str| {
            B64.decode(s).map_err(|_| {
                AppError::internal("The key file is damaged. Forget the key and paste it again.")
            })
        };
        let salt = decode(&file.salt)?;
        let nonce: [u8; 24] = decode(&file.nonce)?.try_into().map_err(|_| {
            AppError::internal("The key file is damaged. Forget the key and paste it again.")
        })?;
        let ciphertext = decode(&file.ciphertext)?;

        let derived = self.derive(passphrase.expose_secret(), &salt)?;
        let cipher = XChaCha20Poly1305::new(&Key::from(*derived));
        match cipher.decrypt(&XNonce::from(nonce), ciphertext.as_slice()) {
            Ok(plain) => {
                let plain = Zeroizing::new(plain);
                *self.lock()? = Lockout::default();
                let key = String::from_utf8(plain.to_vec()).map_err(|_| {
                    AppError::internal(
                        "The key file is damaged. Forget the key and paste it again.",
                    )
                })?;
                Ok(SecretString::from(key))
            }
            Err(_) => {
                let mut lock = self.lock()?;
                lock.failures += 1;
                let tries_left = MAX_TRIES.saturating_sub(lock.failures);
                if tries_left == 0 {
                    lock.locked_until = Some(now + LOCKOUT);
                }
                let mut details = BTreeMap::new();
                details.insert("passphrase".to_string(), "Wrong passphrase.".to_string());
                details.insert("triesLeft".to_string(), tries_left.to_string());
                let message = if tries_left == 0 {
                    format!(
                        "Wrong passphrase. Too many tries; wait {} seconds.",
                        LOCKOUT.as_secs()
                    )
                } else {
                    format!(
                        "Wrong passphrase. {tries_left} tries left before a {}-second wait.",
                        LOCKOUT.as_secs()
                    )
                };
                Err(AppError::new(crate::error::ErrorKind::Validation, message)
                    .with_details(details))
            }
        }
    }

    /// "Forgot passphrase": removes the file.
    pub fn delete(&self) -> Result<(), AppError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AppError::internal_with_cause(
                "Couldn't delete the key file. Check you have permission to change the app's data folder.",
                e,
            )),
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Lockout>, AppError> {
        self.lockout
            .lock()
            .map_err(|_| AppError::internal("Key file lock was poisoned."))
    }
}

fn write_private(path: &std::path::Path, data: &[u8]) -> Result<(), AppError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| {
            AppError::internal_with_cause(
                "Couldn't create the app's data folder. Check the disk isn't full or read-only.",
                e,
            )
        })?;
    }
    let tmp = path.with_extension("enc.tmp");
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(|e| {
            AppError::internal_with_cause(
                "Couldn't save the key file. Check the disk isn't full or read-only.",
                e,
            )
        })?;
        f.write_all(data).and_then(|_| f.sync_all()).map_err(|e| {
            AppError::internal_with_cause(
                "Couldn't save the key file. Check the disk isn't full or read-only.",
                e,
            )
        })?;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        AppError::internal_with_cause(
            "Couldn't save the key file. Check the disk isn't full or read-only.",
            e,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;

    const FAST: KdfParams = KdfParams {
        m_cost_kib: 64,
        t_cost: 1,
        p_cost: 1,
    };

    fn temp_file() -> (PathBuf, EncryptedFile) {
        let dir = std::env::temp_dir().join(format!("investpro-key-{}", uuid::Uuid::now_v7()));
        let path = dir.join("key.enc");
        (dir, EncryptedFile::with_params(path, FAST))
    }

    fn secret(s: &str) -> SecretString {
        SecretString::from(s.to_string())
    }

    #[test]
    fn production_params_match_the_plan() {
        assert_eq!(
            KdfParams::PRODUCTION,
            KdfParams {
                m_cost_kib: 65536,
                t_cost: 3,
                p_cost: 1
            }
        );
    }

    #[test]
    fn round_trip_and_file_never_contains_the_key() {
        let (dir, f) = temp_file();
        assert!(!f.exists());
        f.save(
            &secret("eyJ.secret-key.sig"),
            &secret("correct horse battery"),
        )
        .expect("save");
        assert!(f.exists());
        let raw = std::fs::read_to_string(dir.join("key.enc")).expect("read");
        assert!(!raw.contains("secret-key"));
        let key = f
            .unlock(&secret("correct horse battery"), Instant::now())
            .expect("unlock");
        assert_eq!(key.expose_secret(), "eyJ.secret-key.sig");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("key.enc"))
                .expect("meta")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn short_passphrase_is_rejected() {
        let (dir, f) = temp_file();
        let err = f
            .save(&secret("k"), &secret("short"))
            .expect_err("too short");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(!f.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn wrong_passphrase_counts_down_then_locks_out_for_30s() {
        let (dir, f) = temp_file();
        f.save(&secret("the-key"), &secret("correct horse battery"))
            .expect("save");
        let t0 = Instant::now();
        for expected_left in (0..MAX_TRIES).rev() {
            let err = f
                .unlock(&secret("wrong passphrase!"), t0)
                .expect_err("wrong");
            assert_eq!(err.kind, ErrorKind::Validation);
            let left = err
                .details
                .as_ref()
                .and_then(|d| d.get("triesLeft"))
                .cloned();
            assert_eq!(left, Some(expected_left.to_string()));
        }
        // Even the right passphrase is refused during the lockout.
        let err = f
            .unlock(
                &secret("correct horse battery"),
                t0 + Duration::from_secs(3),
            )
            .expect_err("locked");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.details
                .as_ref()
                .and_then(|d| d.get("retryInSeconds"))
                .map(String::as_str),
            Some("27")
        );
        // After 30 s it works again and the counter resets.
        let key = f
            .unlock(&secret("correct horse battery"), t0 + LOCKOUT)
            .expect("unlocks");
        assert_eq!(key.expose_secret(), "the-key");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn delete_removes_the_file_and_is_idempotent() {
        let (dir, f) = temp_file();
        f.save(&secret("the-key"), &secret("correct horse battery"))
            .expect("save");
        f.delete().expect("delete");
        assert!(!f.exists());
        f.delete().expect("again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn secrets_are_redacted_in_debug_output() {
        let s = secret("eyJ.super-secret");
        assert!(!format!("{s:?}").contains("super-secret"));
    }
}
