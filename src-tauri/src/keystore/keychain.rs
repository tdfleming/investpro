//! OS keychain via `keyring` (DB_SCHEMA.md § Where other data lives): service
//! `com.investpro.app`, one entry per key. The two keys never share an entry.

use secrecy::{ExposeSecret, SecretString};

use super::KeyStore;
use crate::error::AppError;

const SERVICE: &str = "com.investpro.app";
/// Renaming either entry would orphan every installed user's saved key.
const CLEARSTREET_USER: &str = "clearstreet-api-key";
const ANTHROPIC_USER: &str = "anthropic-api-key";

/// One entry in the OS keychain.
pub struct Keychain {
    user: &'static str,
}

impl Keychain {
    /// The ClearStreet API key.
    pub const CLEARSTREET: Self = Self {
        user: CLEARSTREET_USER,
    };
    /// The user's Anthropic key, for the coach (SAFETY.md C-1).
    pub const ANTHROPIC: Self = Self {
        user: ANTHROPIC_USER,
    };

    /// Whether the platform credential store initialised. The error text is for logs.
    pub fn available() -> Result<(), String> {
        keyring::Entry::store_status()
            .as_ref()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn entry(&self) -> Result<keyring::Entry, AppError> {
        keyring::Entry::new(SERVICE, self.user).map_err(keychain_error)
    }
}

fn keychain_error(err: keyring::Error) -> AppError {
    // keyring errors never contain the secret itself.
    tracing::error!(error = %err, "keychain error");
    AppError::internal("Couldn't use the system keychain. Check it's unlocked and try again.")
}

impl KeyStore for Keychain {
    fn load(&self) -> Result<Option<SecretString>, AppError> {
        match self.entry()?.get_password() {
            Ok(key) => Ok(Some(SecretString::from(key))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(e)),
        }
    }

    fn save(&self, key: &SecretString) -> Result<(), AppError> {
        self.entry()?
            .set_password(key.expose_secret())
            .map_err(keychain_error)
    }

    fn delete(&self) -> Result<(), AppError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_error(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the names: no test touches the real keychain.
    #[test]
    fn the_two_keys_have_fixed_separate_entries() {
        assert_eq!(SERVICE, "com.investpro.app");
        assert_eq!(Keychain::CLEARSTREET.user, "clearstreet-api-key");
        assert_eq!(Keychain::ANTHROPIC.user, "anthropic-api-key");
    }
}
