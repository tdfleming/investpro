//! OS keychain via `keyring` (service `com.investpro.app`, user `clearstreet-api-key`;
//! DB_SCHEMA.md § Where other data lives).

use secrecy::{ExposeSecret, SecretString};

use super::KeyStore;
use crate::error::AppError;

const SERVICE: &str = "com.investpro.app";
const USER: &str = "clearstreet-api-key";

pub struct Keychain;

impl Keychain {
    /// Whether the platform credential store initialised. The error text is for logs.
    pub fn available() -> Result<(), String> {
        keyring::Entry::store_status()
            .as_ref()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn entry() -> Result<keyring::Entry, AppError> {
        keyring::Entry::new(SERVICE, USER).map_err(keychain_error)
    }
}

fn keychain_error(err: keyring::Error) -> AppError {
    // keyring errors never contain the secret itself.
    tracing::error!(error = %err, "keychain error");
    AppError::internal("Couldn't use the system keychain. Check it's unlocked and try again.")
}

impl KeyStore for Keychain {
    fn load(&self) -> Result<Option<SecretString>, AppError> {
        match Self::entry()?.get_password() {
            Ok(key) => Ok(Some(SecretString::from(key))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(e)),
        }
    }

    fn save(&self, key: &SecretString) -> Result<(), AppError> {
        Self::entry()?
            .set_password(key.expose_secret())
            .map_err(keychain_error)
    }

    fn delete(&self) -> Result<(), AppError> {
        match Self::entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_error(e)),
        }
    }
}
