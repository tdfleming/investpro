//! Where the API keys live (PLAN.md §4.1): the ClearStreet key and, separately, the user's
//! Anthropic key (SAFETY.md C-1). Neither ever leaves Rust.
//!
//! - macOS / Windows / Linux with a Secret Service: the OS keychain ([`Keychain`]).
//! - Linux without one: a passphrase-encrypted file ([`EncryptedFile`]).

pub mod file;
pub mod jwt;
pub mod keychain;

use std::path::Path;

use secrecy::SecretString;

use crate::error::AppError;

pub use file::EncryptedFile;
pub use keychain::Keychain;

/// A store that can hold the key without asking the user for anything.
pub trait KeyStore: Send + Sync {
    fn load(&self) -> Result<Option<SecretString>, AppError>;
    fn save(&self, key: &SecretString) -> Result<(), AppError>;
    fn delete(&self) -> Result<(), AppError>;
}

/// The backend chosen at startup.
pub enum KeyBackend {
    /// OS keychain (or a fake in tests).
    Store(Box<dyn KeyStore>),
    /// Linux fallback: needs a passphrase to save and to load.
    File(EncryptedFile),
}

impl KeyBackend {
    /// Where the ClearStreet key lives. Keychain when the platform store initialises; on
    /// Linux without a Secret Service, the encrypted file `key.enc` in `data_dir`. On
    /// macOS/Windows a keychain failure is an error surfaced later, never a silent
    /// downgrade to the file.
    pub fn detect(data_dir: &Path) -> Self {
        Self::detect_entry(data_dir, Keychain::CLEARSTREET, "key.enc")
    }

    /// Where the Anthropic key lives: its own keychain entry, or its own encrypted file
    /// `anthropic-key.enc` (OQ-7), chosen like [`KeyBackend::detect`].
    pub fn detect_anthropic(data_dir: &Path) -> Self {
        Self::detect_entry(data_dir, Keychain::ANTHROPIC, "anthropic-key.enc")
    }

    fn detect_entry(data_dir: &Path, entry: Keychain, file: &str) -> Self {
        match Keychain::available() {
            Ok(()) => KeyBackend::Store(Box::new(entry)),
            Err(reason) if cfg!(target_os = "linux") => {
                tracing::warn!(%reason, "no Secret Service; using the encrypted key file");
                KeyBackend::File(EncryptedFile::new(data_dir.join(file)))
            }
            Err(reason) => {
                tracing::error!(%reason, "system keychain unavailable");
                KeyBackend::Store(Box::new(entry))
            }
        }
    }
}
