//! Where the API key lives (PLAN.md §4.1). The key never leaves Rust.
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
    /// Keychain when the platform store initialises; on Linux without a Secret Service,
    /// the encrypted file in `data_dir`. On macOS/Windows a keychain failure is an error
    /// surfaced later, never a silent downgrade to the file.
    pub fn detect(data_dir: &Path) -> Self {
        match Keychain::available() {
            Ok(()) => KeyBackend::Store(Box::new(Keychain)),
            Err(reason) if cfg!(target_os = "linux") => {
                tracing::warn!(%reason, "no Secret Service; using the encrypted key file");
                KeyBackend::File(EncryptedFile::new(data_dir.join("key.enc")))
            }
            Err(reason) => {
                tracing::error!(%reason, "system keychain unavailable");
                KeyBackend::Store(Box::new(Keychain))
            }
        }
    }
}
