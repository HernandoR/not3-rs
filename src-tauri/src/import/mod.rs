//! The one-time import of Electron Not3's client state on the first launch: its client settings,
//! the non-secret fields of its saved environments, and the web storage of its Chromium profile
//! (composer drafts, prompt stash and the rest). Electron's files are only read.
//!
//! Settings and environments go to the shell's own files, and only when the shell has none yet.
//! Web storage is handed to the webview, which merges it with the fork's rules. The marker is
//! written once every part has succeeded, so a failed part is tried again on the next launch;
//! each part can run again without harm.

mod leveldb;
#[cfg(test)]
mod tests;

use crate::brand;
use crate::commands::client_settings::ClientSettings;
use crate::commands::connection_catalog::ConnectionCatalog;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const IMPORT_MARKER: &str = "tauri-import-v1.done";
const ELECTRON_CLIENT_SETTINGS: &str = "client-settings.json";
const ELECTRON_SAVED_ENVIRONMENTS: &str = "saved-environments.json";
/// Web storage keys that identify one install; two apps must not share them.
const NOT_IMPORTED_KEYS: [&str; 2] = [
    "t3.backgroundActivity.clientId",
    "t3code:snap-shot-setup-resume:v1",
];

/// Where Electron Not3 keeps what is imported.
pub struct ElectronProfile {
    /// Its state folder, which is the shell's too (`~/.not3/userdata`).
    pub userdata: PathBuf,
    pub local_storage: PathBuf,
}

impl ElectronProfile {
    /// `app_config_dir` is the OS folder Electron put its profile in: `~/.config` (or
    /// `$XDG_CONFIG_HOME`), `~/Library/Application Support`, or `%APPDATA%`.
    pub fn new(userdata: &Path, app_config_dir: &Path) -> Self {
        // Electron Not3 named its profile folder after its link scheme.
        Self {
            userdata: userdata.to_path_buf(),
            local_storage: app_config_dir
                .join(brand::URL_SCHEME)
                .join("Local Storage")
                .join("leveldb"),
        }
    }
}

/// The origin Electron Not3 served its UI from, which keys its web storage.
fn electron_origin() -> String {
    format!("{}://app", brand::URL_SCHEME)
}

/// What is left of the import once the window has its web storage: the marker, written when the
/// webview reports its merge, if every other part succeeded.
pub struct LegacyImport {
    marker: Mutex<Option<PathBuf>>,
}

impl LegacyImport {
    /// Imports unless the marker exists. Returns the web storage the webview has to merge.
    pub fn run(
        profile: &ElectronProfile,
        userdata: &Path,
        settings: &ClientSettings,
        catalog: &ConnectionCatalog,
    ) -> (Self, Option<BTreeMap<String, String>>) {
        let marker = userdata.join(IMPORT_MARKER);
        let unmarked = |pending| Self {
            marker: Mutex::new(pending),
        };
        if marker.exists() {
            return (unmarked(None), None);
        }
        let mut complete = import_settings(profile, settings);
        complete &= import_environments(profile, catalog);
        let storage = match read_web_storage(profile) {
            Ok(storage) => storage,
            Err(error) => {
                log::warn!(
                    "Could not read Electron's web storage; will retry next launch: {error}"
                );
                return (unmarked(None), None);
            }
        };
        let complete = complete && storage.complete;
        if storage.items.is_empty() {
            if complete {
                write_marker(&marker);
            }
            return (unmarked(None), None);
        }
        let pending = complete.then_some(marker);
        (unmarked(pending), Some(storage.items))
    }

    /// The webview merged all of the web storage: the import is done if every other part was.
    pub fn complete_merge(&self) -> Result<(), String> {
        let pending = self.marker.lock().expect("import marker lock").take();
        match pending {
            Some(marker) => {
                crate::home::write_atomic(&marker, b"").map_err(|error| error.to_string())
            }
            None => Ok(()),
        }
    }
}

fn write_marker(marker: &Path) {
    if let Err(error) = crate::home::write_atomic(marker, b"") {
        log::warn!("Could not record the Electron import: {error}");
    }
}

/// The contents of one of Electron's JSON files. `Ok(None)` when it is absent or unreadable as
/// JSON, which no later launch would change.
fn read_electron_json(path: &Path) -> Result<Option<Value>, ()> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            log::warn!("Could not read {}: {error}", path.display());
            return Err(());
        }
    };
    match serde_json::from_str(&raw) {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            log::warn!("Skipped {}, which is not JSON: {error}", path.display());
            Ok(None)
        }
    }
}

/// `true` once the settings are imported or there is nothing to import.
fn import_settings(profile: &ElectronProfile, settings: &ClientSettings) -> bool {
    let Ok(document) = read_electron_json(&profile.userdata.join(ELECTRON_CLIENT_SETTINGS)) else {
        return false;
    };
    let Some(mut document) = document else {
        return true;
    };
    if !matches!(settings.get(), Ok(None)) {
        return true;
    }
    // Electron accepted the settings bare or wrapped in `settings`.
    let imported = match document.get_mut("settings") {
        Some(inner) => inner.take(),
        None => document,
    };
    match settings.set(&imported) {
        Ok(()) => true,
        Err(error) => {
            log::warn!("Could not import Electron's client settings: {error}");
            false
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedEnvironment {
    environment_id: String,
    label: String,
    http_base_url: String,
    ws_base_url: String,
    desktop_ssh: Option<Value>,
    relay_managed: Option<Value>,
}

#[derive(Deserialize)]
struct SavedEnvironments {
    #[serde(default)]
    records: Vec<SavedEnvironment>,
}

/// The catalog Electron built from its saved environments, without the bearer tokens it
/// encrypted. Relay environments are left out: Not3 has no relay.
fn catalog_from(saved: SavedEnvironments) -> Value {
    let mut targets = Vec::new();
    let mut profiles = Vec::new();
    for record in saved.records {
        if record.relay_managed.is_some() {
            continue;
        }
        let (kind, prefix) = if record.desktop_ssh.is_some() {
            ("Ssh", "ssh")
        } else {
            ("Bearer", "bearer")
        };
        let connection_id = format!("{prefix}:{}", record.environment_id);
        targets.push(json!({
            "_tag": format!("{kind}ConnectionTarget"),
            "environmentId": record.environment_id,
            "label": record.label,
            "connectionId": connection_id,
        }));
        let mut profile = json!({
            "_tag": format!("{kind}ConnectionProfile"),
            "connectionId": connection_id,
            "environmentId": record.environment_id,
            "label": record.label,
        });
        match record.desktop_ssh {
            Some(target) => profile["target"] = target,
            None => {
                profile["httpBaseUrl"] = Value::String(record.http_base_url);
                profile["wsBaseUrl"] = Value::String(record.ws_base_url);
            }
        }
        profiles.push(profile);
    }
    json!({
        "schemaVersion": 1,
        "targets": targets,
        "profiles": profiles,
        "credentials": [],
        "remoteDpopTokens": [],
        "disabledEnvironmentIds": [],
    })
}

/// `true` once the environments are imported or there is nothing to import.
fn import_environments(profile: &ElectronProfile, catalog: &ConnectionCatalog) -> bool {
    let path = profile.userdata.join(ELECTRON_SAVED_ENVIRONMENTS);
    let Ok(document) = read_electron_json(&path) else {
        return false;
    };
    let Some(saved) = document.and_then(|document| {
        serde_json::from_value::<SavedEnvironments>(document)
            .inspect_err(|error| log::warn!("Skipped {}: {error}", path.display()))
            .ok()
    }) else {
        return true;
    };
    if saved.records.is_empty() || catalog.is_saved() {
        return true;
    }
    match catalog.set(&catalog_from(saved).to_string()) {
        Ok(()) => true,
        Err(error) => {
            log::warn!("Could not import Electron's saved environments: {error}");
            false
        }
    }
}

fn read_web_storage(profile: &ElectronProfile) -> Result<leveldb::LocalStorage, String> {
    if !profile.local_storage.join("CURRENT").exists() {
        return Ok(leveldb::LocalStorage {
            items: BTreeMap::new(),
            complete: true,
        });
    }
    let mut storage = leveldb::read_local_storage(&profile.local_storage, &electron_origin())
        .map_err(|error| error.to_string())?;
    storage
        .items
        .retain(|key, _| !NOT_IMPORTED_KEYS.contains(&key.as_str()));
    Ok(storage)
}
