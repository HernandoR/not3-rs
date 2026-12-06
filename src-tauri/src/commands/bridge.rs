//! The bridge runtime's own command: a reloaded page re-reads the snapshot, because the
//! initialization script still carries the one taken when the window was created.

use crate::snapshot::{BridgeSnapshot, SnapshotState, MAIN_WEBVIEW};
use crate::window_controls;
use tauri::State;

#[tauri::command]
#[specta::specta]
pub fn get_bridge_snapshot(snapshot: State<'_, SnapshotState>) -> BridgeSnapshot {
    snapshot.get()
}

/// Measures the macOS window buttons once the page has drawn: the title bar inset is applied on
/// the window's first draw, after the initialization script took its snapshot. Synchronous, so it
/// runs on the main thread, where AppKit can be read.
#[tauri::command]
#[specta::specta]
pub fn refresh_window_controls(window: tauri::Window) {
    if window.label() == MAIN_WEBVIEW {
        window_controls::refresh(&window);
    }
}
