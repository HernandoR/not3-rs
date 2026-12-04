//! Remote credentials live only in the OS credential store (Keychain, Windows Credential Manager,
//! the Secret Service). When the store cannot be used, a credential stays in memory for this
//! session and is never written anywhere.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Why the OS store could not answer.
#[derive(Debug)]
pub struct StoreError(pub String);

/// One service's entries in an OS credential store, keyed by account name.
pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, StoreError>;
    fn set(&self, account: &str, secret: &str) -> Result<(), StoreError>;
    fn delete(&self, account: &str) -> Result<(), StoreError>;
}

/// The store's service name: the app id with a suffix, so no entry is ever Electron's.
pub fn service_name() -> String {
    format!("{}.tauri", crate::brand::APP_ID)
}

#[cfg(desktop)]
pub struct KeyringStore {
    service: String,
}

#[cfg(desktop)]
impl KeyringStore {
    pub fn new() -> Self {
        Self {
            service: service_name(),
        }
    }

    fn entry(&self, account: &str) -> Result<keyring::Entry, StoreError> {
        keyring::Entry::new(&self.service, account).map_err(failure)
    }
}

#[cfg(desktop)]
fn failure(error: keyring::Error) -> StoreError {
    StoreError(error.to_string())
}

#[cfg(desktop)]
impl SecretStore for KeyringStore {
    fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
        match self.entry(account)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(failure(error)),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), StoreError> {
        self.entry(account)?.set_password(secret).map_err(failure)
    }

    fn delete(&self, account: &str) -> Result<(), StoreError> {
        match self.entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(failure(error)),
        }
    }
}

/// Phones have no store the shell uses, so nothing is persisted there.
#[cfg(mobile)]
pub struct KeyringStore;

#[cfg(mobile)]
impl KeyringStore {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(mobile)]
impl SecretStore for KeyringStore {
    fn get(&self, _account: &str) -> Result<Option<String>, StoreError> {
        Ok(None)
    }

    fn set(&self, _account: &str, _secret: &str) -> Result<(), StoreError> {
        Err(StoreError("no OS credential store".to_string()))
    }

    fn delete(&self, _account: &str) -> Result<(), StoreError> {
        Ok(())
    }
}

/// The OS store, with this session's memory standing in for it when it fails.
pub struct Credentials {
    store: Box<dyn SecretStore>,
    session: Mutex<HashMap<String, String>>,
    store_failed: AtomicBool,
}

impl Credentials {
    pub fn new(store: Box<dyn SecretStore>) -> Self {
        Self {
            store,
            session: Mutex::new(HashMap::new()),
            store_failed: AtomicBool::new(false),
        }
    }

    fn session(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.session.lock().expect("session credentials lock")
    }

    fn note_failure(&self, action: &str, account: &str, error: &StoreError) {
        log::warn!(
            "The OS credential store could not {action} {account}: {}",
            error.0
        );
        self.store_failed.store(true, Ordering::Relaxed);
    }

    pub fn put(&self, account: &str, secret: &str) {
        match self.store.set(account, secret) {
            Ok(()) => {
                self.session().remove(account);
            }
            Err(error) => {
                self.note_failure("save", account, &error);
                self.session()
                    .insert(account.to_string(), secret.to_string());
            }
        }
    }

    pub fn get(&self, account: &str) -> Option<String> {
        if let Some(secret) = self.session().get(account) {
            return Some(secret.clone());
        }
        self.store.get(account).unwrap_or_else(|error| {
            self.note_failure("read", account, &error);
            None
        })
    }

    pub fn delete(&self, account: &str) {
        self.session().remove(account);
        if let Err(error) = self.store.delete(account) {
            self.note_failure("delete", account, &error);
        }
    }

    /// Whether the store has failed at least once this session.
    pub fn store_failed(&self) -> bool {
        self.store_failed.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;

    /// A store that fails every call, as keyring does with `PlatformFailure` when no Secret
    /// Service runs.
    pub struct FailingStore;

    impl SecretStore for FailingStore {
        fn get(&self, _account: &str) -> Result<Option<String>, StoreError> {
            Err(StoreError("Platform secure storage failure".to_string()))
        }

        fn set(&self, _account: &str, _secret: &str) -> Result<(), StoreError> {
            Err(StoreError("Platform secure storage failure".to_string()))
        }

        fn delete(&self, _account: &str) -> Result<(), StoreError> {
            Err(StoreError("Platform secure storage failure".to_string()))
        }
    }

    impl<T: SecretStore> SecretStore for std::sync::Arc<T> {
        fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
            (**self).get(account)
        }

        fn set(&self, account: &str, secret: &str) -> Result<(), StoreError> {
            (**self).set(account, secret)
        }

        fn delete(&self, account: &str) -> Result<(), StoreError> {
            (**self).delete(account)
        }
    }

    /// An OS store held in memory.
    #[derive(Default)]
    pub struct MemoryStore(pub Mutex<HashMap<String, String>>);

    impl SecretStore for MemoryStore {
        fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
            Ok(self.0.lock().unwrap().get(account).cloned())
        }

        fn set(&self, account: &str, secret: &str) -> Result<(), StoreError> {
            self.0
                .lock()
                .unwrap()
                .insert(account.to_string(), secret.to_string());
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<(), StoreError> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }
}
