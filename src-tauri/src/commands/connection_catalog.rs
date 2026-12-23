//! The saved connections. The webview hands over the whole catalog as JSON; the shell writes it
//! to its own file without the secret fields, and puts each credential and token in the OS
//! credential store under the id of the entry it belongs to.

use crate::credentials::{Credentials, KeyringStore};
use crate::remote::ssh::SshTarget;
use crate::snapshot::{BridgeSnapshot, SnapshotState};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, State, Url};

pub const CATALOG_FILE: &str = "tauri-connection-catalog.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogLocality {
    Loopback,
    NonLoopback,
}

pub fn is_loopback_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let normalized = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if normalized == "localhost" || normalized.ends_with(".localhost") {
        return true;
    }
    normalized.parse::<IpAddr>().is_ok_and(|ip| match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    })
}

/// The catalog arrays whose entries hold secrets, and the field that identifies each entry.
const SECRET_FIELDS: [(&str, &str); 2] = [
    ("credentials", "connectionId"),
    ("remoteDpopTokens", "environmentId"),
];

/// What the file holds: the catalog with empty secret arrays, and the store accounts that
/// hold the entries taken out of them.
#[derive(Serialize, Deserialize)]
struct StoredCatalog {
    version: u32,
    catalog: Map<String, Value>,
    secrets: Vec<String>,
}

pub struct ConnectionCatalog {
    path: PathBuf,
    credentials: Credentials,
    file: Mutex<()>,
}

impl ConnectionCatalog {
    pub fn new(userdata: &Path, credentials: Credentials) -> Self {
        Self {
            path: userdata.join(CATALOG_FILE),
            credentials,
            file: Mutex::new(()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.file.lock().expect("connection catalog lock")
    }

    fn read(&self) -> Result<Option<StoredCatalog>, String> {
        let raw = match std::fs::read_to_string(&self.path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(format!("Could not read the connection catalog: {error}"));
            }
        };
        serde_json::from_str(&raw)
            .map(Some)
            .map_err(|error| format!("Could not decode the connection catalog: {error}"))
    }

    /// Whether the shell has saved a catalog, without asking the OS store for its secrets.
    pub fn is_saved(&self) -> bool {
        self.path.exists()
    }

    /// Whether saved direct routes for `environment_id` target loopback (`127.0.0.1` / `localhost`
    /// / `::1`) or another host. Reads only `tauri-connection-catalog.json`, never the OS store.
    pub fn environment_locality(
        &self,
        environment_id: &str,
    ) -> Result<Option<CatalogLocality>, String> {
        let _file = self.lock();
        let Some(StoredCatalog { catalog, .. }) = self.read()? else {
            return Ok(None);
        };
        let Some(profiles) = catalog.get("profiles").and_then(Value::as_array) else {
            return Ok(None);
        };
        let mut has_loopback = false;
        let mut has_non_loopback = false;
        for profile in profiles {
            if profile.get("_tag").and_then(Value::as_str) != Some("BearerConnectionProfile") {
                continue;
            }
            if profile.get("environmentId").and_then(Value::as_str) != Some(environment_id) {
                continue;
            }
            let Some(url) = profile
                .get("httpBaseUrl")
                .or_else(|| profile.get("wsBaseUrl"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if is_loopback_url(url) {
                has_loopback = true;
            } else {
                has_non_loopback = true;
            }
        }
        if has_loopback {
            Ok(Some(CatalogLocality::Loopback))
        } else if has_non_loopback {
            Ok(Some(CatalogLocality::NonLoopback))
        } else {
            Ok(None)
        }
    }

    /// Saved `SshConnectionProfile` targets for `environment_id`, without reading the OS store.
    pub fn ssh_targets_for_environment(
        &self,
        environment_id: &str,
    ) -> Result<Vec<SshTarget>, String> {
        let _file = self.lock();
        let Some(StoredCatalog { catalog, .. }) = self.read()? else {
            return Ok(Vec::new());
        };
        let Some(profiles) = catalog.get("profiles").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        let mut targets = Vec::new();
        for profile in profiles {
            if profile.get("_tag").and_then(Value::as_str) != Some("SshConnectionProfile") {
                continue;
            }
            if profile.get("environmentId").and_then(Value::as_str) != Some(environment_id) {
                continue;
            }
            let Some(raw_target) = profile.get("target") else {
                continue;
            };
            if let Ok(target) = serde_json::from_value::<SshTarget>(raw_target.clone()) {
                targets.push(target);
            }
        }
        Ok(targets)
    }

    /// The catalog with its secrets put back, from the OS store or this session's memory.
    pub fn get(&self) -> Result<Option<String>, String> {
        let _file = self.lock();
        let Some(StoredCatalog {
            mut catalog,
            secrets,
            ..
        }) = self.read()?
        else {
            return Ok(None);
        };
        for account in secrets {
            let Some((field, _)) = account.split_once('/') else {
                continue;
            };
            let entry = self
                .credentials
                .get(&account)
                .and_then(|secret| serde_json::from_str::<Value>(&secret).ok());
            if let (Some(entry), Some(Value::Array(entries))) = (entry, catalog.get_mut(field)) {
                entries.push(entry);
            }
        }
        serde_json::to_string(&catalog)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// Stores each secret entry under `<array>/<entry id>`, writes the rest to the file, and
    /// drops the entries the catalog no longer has.
    pub fn set(&self, catalog: &str) -> Result<(), String> {
        let Value::Object(mut catalog) = serde_json::from_str(catalog)
            .map_err(|error| format!("The connection catalog is not JSON: {error}"))?
        else {
            return Err("The connection catalog is not a JSON object".to_string());
        };
        let _file = self.lock();
        let mut secrets = Vec::new();
        for (field, id_field) in SECRET_FIELDS {
            let Some(Value::Array(entries)) = catalog.get_mut(field) else {
                continue;
            };
            for entry in std::mem::take(entries) {
                let Some(id) = entry.get(id_field).and_then(Value::as_str) else {
                    return Err(format!("A {field} entry has no {id_field}"));
                };
                let account = format!("{field}/{id}");
                self.credentials.put(&account, &entry.to_string());
                secrets.push(account);
            }
        }
        let previous = self
            .read()
            .ok()
            .flatten()
            .map(|stored| stored.secrets)
            .unwrap_or_default();
        let stored = StoredCatalog {
            version: 1,
            catalog,
            secrets,
        };
        let contents = serde_json::to_vec_pretty(&stored).map_err(|error| error.to_string())?;
        let failed =
            |error: std::io::Error| format!("Could not save the connection catalog: {error}");
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory).map_err(failed)?;
        }
        crate::home::write_atomic(&self.path, &contents).map_err(failed)?;
        for account in previous {
            if !stored.secrets.contains(&account) {
                self.credentials.delete(&account);
            }
        }
        Ok(())
    }

    /// Raises the banner the first time the OS store fails; the snapshot to publish if it did.
    pub fn report_store_failure(&self, snapshot: &SnapshotState) -> Option<BridgeSnapshot> {
        if !self.credentials.store_failed() {
            return None;
        }
        snapshot.apply(|snapshot| snapshot.credential_store_unavailable = true)
    }

    pub fn open(userdata: &Path) -> Arc<Self> {
        Arc::new(Self::new(
            userdata,
            Credentials::new(Box::new(KeyringStore::new())),
        ))
    }
}

/// Runs `operation` off the main thread, as keyring calls block, and raises the banner if the
/// OS store failed.
async fn with_catalog<T: Send + 'static>(
    app: AppHandle,
    catalog: Arc<ConnectionCatalog>,
    operation: impl FnOnce(&ConnectionCatalog) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let result = operation(&catalog);
        if let Some(updated) = catalog.report_store_failure(&app.state::<SnapshotState>()) {
            crate::snapshot::publish(&app, updated);
        }
        result
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn get_connection_catalog(
    app: AppHandle,
    store: State<'_, Arc<ConnectionCatalog>>,
) -> Result<Option<String>, String> {
    with_catalog(app, Arc::clone(&store), ConnectionCatalog::get).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_connection_catalog(
    app: AppHandle,
    store: State<'_, Arc<ConnectionCatalog>>,
    catalog: String,
    ssh_tunnel_claim: Option<String>,
) -> Result<bool, String> {
    with_catalog(app.clone(), Arc::clone(&store), move |store| {
        let save = || store.set(&catalog);
        match ssh_tunnel_claim {
            Some(claim) => app
                .state::<crate::remote::SshEnvironments>()
                .retain_claim(&claim, save)?,
            None => save()?,
        }
        Ok(true)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::testing::{FailingStore, MemoryStore};
    use crate::snapshot::AppBranding;

    const SSH_CATALOG: &str = r#"{
        "schemaVersion": 1,
        "targets": [{"_tag": "SshConnectionTarget", "environmentId": "env-1", "label": "Devbox", "connectionId": "ssh:env-1"}],
        "profiles": [{"_tag": "SshConnectionProfile", "connectionId": "ssh:env-1", "environmentId": "env-1", "label": "Devbox",
                      "target": {"alias": "devbox", "hostname": "devbox.lan", "username": "me", "port": null}}],
        "credentials": [{"connectionId": "ssh:env-1", "credential": {"_tag": "BearerConnectionCredential", "token": "ssh-secret-token"}}],
        "remoteDpopTokens": [{"environmentId": "env-2", "label": "Relay", "endpoint": {"httpBaseUrl": "https://relay.example/"},
                              "accessToken": "dpop-secret-token", "expiresAtEpochMs": 1, "dpopThumbprint": "thumb"}],
        "disabledEnvironmentIds": []
    }"#;

    fn json(raw: &str) -> Value {
        serde_json::from_str(raw).unwrap()
    }

    #[test]
    fn keeps_secrets_out_of_the_file_and_in_the_store_under_the_entry_id() {
        let home = tempfile::tempdir().unwrap();
        let store = Arc::new(MemoryStore::default());
        let catalog =
            ConnectionCatalog::new(home.path(), Credentials::new(Box::new(Arc::clone(&store))));

        catalog.set(SSH_CATALOG).unwrap();

        let file = std::fs::read_to_string(home.path().join(CATALOG_FILE)).unwrap();
        assert!(!file.contains("secret-token"), "{file}");
        let accounts: Vec<String> = store.0.lock().unwrap().keys().cloned().collect();
        assert_eq!(accounts.len(), 2);
        assert!(accounts.contains(&"credentials/ssh:env-1".to_string()));
        assert!(accounts.contains(&"remoteDpopTokens/env-2".to_string()));

        let reopened =
            ConnectionCatalog::new(home.path(), Credentials::new(Box::new(Arc::clone(&store))));
        assert_eq!(json(&reopened.get().unwrap().unwrap()), json(SSH_CATALOG));
    }

    #[test]
    fn keeps_credentials_in_session_memory_when_the_store_fails() {
        let home = tempfile::tempdir().unwrap();
        let snapshot = SnapshotState::new(BridgeSnapshot::new(AppBranding::for_build(true)));
        let catalog = ConnectionCatalog::new(home.path(), Credentials::new(Box::new(FailingStore)));

        catalog.set(SSH_CATALOG).unwrap();
        let raised = catalog.report_store_failure(&snapshot);
        catalog.set(SSH_CATALOG).unwrap();
        let raised_again = catalog.report_store_failure(&snapshot);

        assert_eq!(json(&catalog.get().unwrap().unwrap()), json(SSH_CATALOG));
        let file = std::fs::read_to_string(home.path().join(CATALOG_FILE)).unwrap();
        assert!(!file.contains("secret-token"), "{file}");
        assert!(raised.is_some_and(|snapshot| snapshot.credential_store_unavailable));
        assert!(raised_again.is_none());
        assert!(snapshot.get().credential_store_unavailable);

        let next_session =
            ConnectionCatalog::new(home.path(), Credentials::new(Box::new(FailingStore)));
        let restored = json(&next_session.get().unwrap().unwrap());
        assert_eq!(restored["credentials"], json("[]"));
        assert_eq!(restored["profiles"], json(SSH_CATALOG)["profiles"]);
    }

    #[test]
    fn classifies_loopback_and_non_loopback_urls() {
        for url in [
            "http://127.0.0.1:3773/",
            "http://127.0.1.1:8080/",
            "http://localhost:3773/",
            "http://LOCALHOST./",
            "http://app.localhost:5173/",
            "http://[::1]:3773/",
            "http://[::ffff:127.0.0.1]:3773/",
        ] {
            assert!(is_loopback_url(url), "{url} should be loopback");
        }
        for url in [
            "http://192.168.1.10:3773/",
            "https://pod.tailnet.ts.net/",
            "http://0.0.0.0:3773/",
            "not-a-url",
        ] {
            assert!(!is_loopback_url(url), "{url} should not be loopback");
        }
    }

    #[test]
    fn reads_saved_profile_locality_and_ssh_targets_without_keyring() {
        let home = tempfile::tempdir().unwrap();
        let catalog = ConnectionCatalog::new(home.path(), Credentials::new(Box::new(FailingStore)));
        let raw = r#"{
            "schemaVersion": 1,
            "targets": [],
            "profiles": [
                {
                    "_tag": "BearerConnectionProfile",
                    "connectionId": "bearer:local-copy",
                    "environmentId": "env-loopback",
                    "label": "Local Copy",
                    "httpBaseUrl": "http://localhost:4100/",
                    "wsBaseUrl": "ws://localhost:4100/"
                },
                {
                    "_tag": "BearerConnectionProfile",
                    "connectionId": "bearer:ipv6-local",
                    "environmentId": "env-v6",
                    "label": "IPv6 Local",
                    "httpBaseUrl": "http://[::1]:4100/",
                    "wsBaseUrl": "ws://[::1]:4100/"
                },
                {
                    "_tag": "BearerConnectionProfile",
                    "connectionId": "bearer:lan",
                    "environmentId": "env-remote",
                    "label": "LAN",
                    "httpBaseUrl": "http://192.168.1.50:3773/",
                    "wsBaseUrl": "ws://192.168.1.50:3773/"
                },
                {
                    "_tag": "SshConnectionProfile",
                    "connectionId": "ssh:env-ssh",
                    "environmentId": "env-ssh",
                    "label": "Devbox",
                    "target": {"alias": "devbox", "hostname": "devbox.lan", "username": "me", "port": 2222}
                }
            ],
            "credentials": [],
            "remoteDpopTokens": [],
            "disabledEnvironmentIds": []
        }"#;
        catalog.set(raw).unwrap();

        assert_eq!(
            catalog.environment_locality("env-loopback").unwrap(),
            Some(CatalogLocality::Loopback)
        );
        assert_eq!(
            catalog.environment_locality("env-v6").unwrap(),
            Some(CatalogLocality::Loopback)
        );
        assert_eq!(
            catalog.environment_locality("env-remote").unwrap(),
            Some(CatalogLocality::NonLoopback)
        );
        assert_eq!(catalog.environment_locality("env-ssh").unwrap(), None);
        assert_eq!(catalog.environment_locality("unknown").unwrap(), None);

        let ssh_targets = catalog.ssh_targets_for_environment("env-ssh").unwrap();
        assert_eq!(ssh_targets.len(), 1);
        assert_eq!(ssh_targets[0].alias, "devbox");
        assert_eq!(ssh_targets[0].port, Some(2222));
    }
}
