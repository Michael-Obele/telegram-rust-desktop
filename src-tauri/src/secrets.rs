#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::sync::Mutex;

/// Storage for secrets (api_id / api_hash). Production implementation is
/// the OS keychain via the keyring crate. There is deliberately no
/// plaintext-file implementation (D9): when this trait errors the caller
/// surfaces keychain_unavailable and writes nothing.
pub trait SecretStore: Send + Sync {
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

pub const KEYRING_SERVICE: &str = "telegram-rust-desktop";
pub const SECRET_API_ID: &str = "api_id";
pub const SECRET_API_HASH: &str = "api_hash";

/// Production secret store backed by the OS keychain (Secret Service on
/// Linux, Credential Manager on Windows, Keychain on macOS) through the
/// keyring crate. Service is "telegram-rust-desktop"; the account name is
/// the secret key (api_id / api_hash).
pub struct KeyringSecretStore {
    service: String,
}

impl KeyringSecretStore {
    pub fn new() -> Self {
        Self {
            service: KEYRING_SERVICE.to_string(),
        }
    }

    fn entry(&self, key: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&self.service, key)
            .map_err(|err| format!("keychain unavailable for {key}: {err}"))
    }
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for KeyringSecretStore {
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.entry(key)?
            .set_password(value)
            .map_err(|err| format!("failed to store {key} in keychain: {err}"))
    }

    fn get(&self, key: &str) -> Result<Option<String>, String> {
        match self.entry(key)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(format!("failed to read {key} from keychain: {err}")),
        }
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        // Deleting a missing entry is success: logout is idempotent.
        match self.entry(key)?.delete_credential() {
            Ok(()) => Ok(()),
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(format!("failed to delete {key} from keychain: {err}")),
        }
    }
}

/// Test-only in-memory store. Never compiled into production builds.
#[cfg(test)]
pub struct InMemorySecretStore {
    values: Mutex<HashMap<String, String>>,
}

#[cfg(test)]
impl InMemorySecretStore {
    pub fn new() -> Self {
        Self {
            values: Mutex::new(HashMap::new()),
        }
    }
}

#[cfg(test)]
impl Default for InMemorySecretStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl SecretStore for InMemorySecretStore {
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.values
            .lock()
            .map_err(|_| "in-memory secret store poisoned".to_string())?
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let guard = self
            .values
            .lock()
            .map_err(|_| "in-memory secret store poisoned".to_string())?;
        Ok(guard.get(key).cloned())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.values
            .lock()
            .map_err(|_| "in-memory secret store poisoned".to_string())?
            .remove(key);
        Ok(())
    }
}

/// Test-only store whose writes always fail, used to prove the
/// keychain_unavailable path writes no plaintext fallback.
#[cfg(test)]
pub struct FailingSecretStore;

#[cfg(test)]
impl SecretStore for FailingSecretStore {
    fn set(&self, _key: &str, _value: &str) -> Result<(), String> {
        Err("simulated keychain failure".to_string())
    }
    fn get(&self, _key: &str) -> Result<Option<String>, String> {
        Err("simulated keychain failure".to_string())
    }
    fn delete(&self, _key: &str) -> Result<(), String> {
        Err("simulated keychain failure".to_string())
    }
}
