//! The bridge runtime's own command: a reloaded page re-reads the snapshot, because the
//! initialization script still carries the one taken when the window was created.

use crate::snapshot::{BridgeSnapshot, SnapshotState};
use tauri::State;

#[tauri::command]
#[specta::specta]
pub fn get_bridge_snapshot(snapshot: State<'_, SnapshotState>) -> BridgeSnapshot {
    snapshot.get()
}
