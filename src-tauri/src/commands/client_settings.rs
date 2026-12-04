//! The webview's client settings, kept in the shell's own file. The shell reads only the UI
//! language out of them, for the snapshot.

use crate::snapshot::{BridgeSnapshot, SnapshotState};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};

pub const CLIENT_SETTINGS_FILE: &str = "tauri-client-settings.json";

pub struct ClientSettings {
    path: PathBuf,
}

impl ClientSettings {
    pub fn new(userdata: &Path) -> Self {
        Self {
            path: userdata.join(CLIENT_SETTINGS_FILE),
        }
    }

    pub fn get(&self) -> Result<Option<Value>, String> {
        let raw = match std::fs::read_to_string(&self.path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("Could not read the client settings: {error}")),
        };
        serde_json::from_str(&raw)
            .map(Some)
            .map_err(|error| format!("Could not decode the client settings: {error}"))
    }

    pub fn set(&self, settings: &Value) -> Result<(), String> {
        self.write_with(settings, |from, to| std::fs::rename(from, to))
    }

    fn write_with(
        &self,
        settings: &Value,
        rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<(), String> {
        let failed = |error: std::io::Error| format!("Could not save the client settings: {error}");
        let contents = serde_json::to_vec_pretty(settings).map_err(|error| error.to_string())?;
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory).map_err(failed)?;
        }
        crate::home::write_atomic_with(&self.path, &contents, rename).map_err(failed)
    }

    pub fn saved_language(&self) -> Option<String> {
        language(&self.get().ok()??)
    }

    /// Saves `settings` and puts their language in the snapshot; the snapshot to publish if it
    /// changed.
    pub fn apply(
        &self,
        snapshot: &SnapshotState,
        settings: &Value,
    ) -> Result<Option<BridgeSnapshot>, String> {
        self.set(settings)?;
        let language = language(settings);
        Ok(snapshot.apply(|snapshot| snapshot.language = language))
    }
}

fn language(settings: &Value) -> Option<String> {
    settings.get("language")?.as_str().map(str::to_string)
}

#[tauri::command]
#[specta::specta]
pub async fn get_client_settings(
    settings: State<'_, ClientSettings>,
) -> Result<Option<Value>, String> {
    settings.get()
}

#[tauri::command]
#[specta::specta]
pub async fn set_client_settings(
    app: AppHandle,
    store: State<'_, ClientSettings>,
    snapshot: State<'_, SnapshotState>,
    settings: Value,
) -> Result<(), String> {
    if let Some(updated) = store.apply(&snapshot, &settings)? {
        crate::snapshot::publish(&app, updated);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::connection_catalog::CATALOG_FILE;
    use crate::snapshot::AppBranding;

    fn settings(language: &str) -> Value {
        serde_json::json!({
            "language": language,
            "confirmThreadDelete": false,
            "sidebarProjectSortOrder": "manual"
        })
    }

    #[test]
    fn round_trips_through_the_shell_file_and_sets_the_language() {
        let home = tempfile::tempdir().unwrap();
        let snapshot = SnapshotState::new(BridgeSnapshot::new(AppBranding::for_build(true)));
        let store = ClientSettings::new(home.path());
        assert_eq!(store.get().unwrap(), None);

        let updated = store.apply(&snapshot, &settings("de")).unwrap();

        assert_eq!(store.get().unwrap(), Some(settings("de")));
        assert!(home.path().join("tauri-client-settings.json").is_file());
        assert_eq!(
            updated.and_then(|snapshot| snapshot.language),
            Some("de".to_string())
        );
    }

    #[test]
    fn an_interrupted_write_leaves_the_previous_file() {
        let home = tempfile::tempdir().unwrap();
        let store = ClientSettings::new(home.path());
        store.set(&settings("fr")).unwrap();

        let interrupted = store.write_with(&settings("ja"), |_, _| {
            Err(std::io::Error::other("power cut before the rename"))
        });

        assert!(interrupted.is_err());
        assert_eq!(store.get().unwrap(), Some(settings("fr")));
    }

    #[test]
    fn never_names_a_file_electron_writes() {
        let electron = [
            "client-settings.json",
            "saved-environments.json",
            "connection-catalog.json",
        ];
        for shell in [CLIENT_SETTINGS_FILE, CATALOG_FILE] {
            assert!(!electron.contains(&shell), "{shell} is Electron's file");
        }
    }
}
