//! Secrets for NEM Docker Kit.
//!
//! Passwords and key passphrases live only in the OS keychain
//! (Windows Credential Manager, macOS Keychain) via [`KeychainStore`].
//! [`MemorySecretStore`] stands in for tests and the demo.

use std::collections::HashMap;
use std::sync::Mutex;

use nem_core::ServerId;

/// Keychain service name for every entry the app writes.
pub const SERVICE: &str = "lab.nem.dockerkit";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SecretKey {
    SshPassword(ServerId),
    KeyPassphrase(ServerId),
}

impl SecretKey {
    /// Account name used in the keychain entry.
    pub fn account(&self) -> String {
        match self {
            Self::SshPassword(id) => format!("{id}/password"),
            Self::KeyPassphrase(id) => format!("{id}/key-passphrase"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("keychain is unavailable: {0}")]
    Unavailable(String),
}

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &SecretKey) -> Result<Option<String>, SecretError>;
    fn set(&self, key: &SecretKey, value: &str) -> Result<(), SecretError>;
    fn delete(&self, key: &SecretKey) -> Result<(), SecretError>;
}

/// The OS keychain. Only available on macOS and Windows.
#[derive(Debug, Default)]
pub struct KeychainStore;

impl KeychainStore {
    /// `None` on platforms without a native backend wired in.
    pub fn new() -> Option<Self> {
        cfg!(any(target_os = "macos", windows)).then_some(Self)
    }

    fn entry(key: &SecretKey) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(SERVICE, &key.account())
            .map_err(|e| SecretError::Unavailable(e.to_string()))
    }
}

impl SecretStore for KeychainStore {
    fn get(&self, key: &SecretKey) -> Result<Option<String>, SecretError> {
        match Self::entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(SecretError::Unavailable(e.to_string())),
        }
    }

    fn set(&self, key: &SecretKey, value: &str) -> Result<(), SecretError> {
        Self::entry(key)?
            .set_password(value)
            .map_err(|e| SecretError::Unavailable(e.to_string()))
    }

    fn delete(&self, key: &SecretKey) -> Result<(), SecretError> {
        match Self::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecretError::Unavailable(e.to_string())),
        }
    }
}

#[derive(Debug, Default)]
pub struct MemorySecretStore {
    values: Mutex<HashMap<SecretKey, String>>,
}

impl SecretStore for MemorySecretStore {
    fn get(&self, key: &SecretKey) -> Result<Option<String>, SecretError> {
        Ok(self.lock()?.get(key).cloned())
    }

    fn set(&self, key: &SecretKey, value: &str) -> Result<(), SecretError> {
        self.lock()?.insert(key.clone(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &SecretKey) -> Result<(), SecretError> {
        self.lock()?.remove(key);
        Ok(())
    }
}

impl MemorySecretStore {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<SecretKey, String>>, SecretError> {
        self.values
            .lock()
            .map_err(|_| SecretError::Unavailable("lock poisoned".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_delete() {
        let store = MemorySecretStore::default();
        let key = SecretKey::SshPassword(ServerId::new("prod-api-01"));
        assert_eq!(key.account(), "prod-api-01/password");
        assert_eq!(store.get(&key).unwrap(), None);
        store.set(&key, "s3cret").unwrap();
        assert_eq!(store.get(&key).unwrap().as_deref(), Some("s3cret"));
        store.delete(&key).unwrap();
        assert_eq!(store.get(&key).unwrap(), None);
    }
}
