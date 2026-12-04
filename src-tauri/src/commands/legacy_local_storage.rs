//! The legacy local storage group: the webview reports that it merged Electron Not3's web
//! storage, which the initialization script carried, so the shell can record the import.

use crate::import::LegacyImport;
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn complete_legacy_import(import: State<'_, LegacyImport>) -> Result<(), String> {
    import.complete_merge()
}
