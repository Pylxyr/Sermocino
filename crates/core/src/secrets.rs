//! Where secrets are kept: Windows Credential Manager, behind a small trait so
//! everything that needs one can be tested with [`MemorySecrets`].

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use thiserror::Error;

/// The Credential Manager service every Sermocino entry is filed under.
const SERVICE: &str = "Sermocino";

#[derive(Debug, Error)]
pub enum SecretError {
    /// The store itself failed. The text never holds a secret.
    #[error(
        "Windows Credential Manager failed: {0}; try again, and if it keeps happening, restart Sermocino"
    )]
    Store(String),
    /// An entry exists but isn't what Sermocino wrote.
    #[error("the saved {what} can't be read; {}", damaged_step(what))]
    Damaged { what: &'static str },
}

/// What to do about a damaged entry: sign-ins are done again, the app
/// credentials are entered again.
fn damaged_step(what: &str) -> &'static str {
    if what.ends_with("sign-in") {
        "sign in again"
    } else {
        "enter them again in setup"
    }
}

/// Keeps named secrets as text.
pub trait SecretStore: Send + Sync {
    /// The value for `key`; `None` when nothing is saved under it.
    fn get(&self, key: &str) -> Result<Option<String>, SecretError>;
    /// Saves `value` under `key`, replacing any earlier one.
    fn set(&self, key: &str, value: &str) -> Result<(), SecretError>;
    /// Removes `key`. A key that isn't there is fine.
    fn delete(&self, key: &str) -> Result<(), SecretError>;
}

/// Windows Credential Manager, under the service `Sermocino`.
#[derive(Debug, Clone, Copy, Default)]
pub struct CredentialManager;

impl CredentialManager {
    fn entry(key: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(SERVICE, key).map_err(store_error)
    }
}

fn store_error(err: keyring::Error) -> SecretError {
    SecretError::Store(err.to_string())
}

impl SecretStore for CredentialManager {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        match Self::entry(key)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(store_error(err)),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        Self::entry(key)?.set_password(value).map_err(store_error)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        match Self::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(store_error(err)),
        }
    }
}

/// Secrets held in memory, for tests that must not touch Credential Manager.
#[derive(Default)]
pub struct MemorySecrets {
    values: Mutex<HashMap<String, String>>,
}

impl MemorySecrets {
    fn values(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.values.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Shows how many entries there are, never what they hold.
impl fmt::Debug for MemorySecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemorySecrets")
            .field("entries", &self.values().len())
            .finish()
    }
}

impl SecretStore for MemorySecrets {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self.values().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.values().insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.values().remove(key);
        Ok(())
    }
}
