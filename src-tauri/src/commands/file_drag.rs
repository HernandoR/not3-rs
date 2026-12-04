//! Dragging a file from the app into another app. Only macOS and Windows
//! support it, and only for a file of this machine's own environment.

use crate::commands::local_environment::LocalEnvironment;
use crate::snapshot::MAIN_WEBVIEW;
use std::path::PathBuf;
use tauri::{State, Webview, Window};

/// Runs on the main thread, as a native drag must start there.
#[tauri::command]
#[specta::specta]
pub fn start_file_drag(
    webview: Webview,
    environment: State<'_, LocalEnvironment>,
    environment_id: String,
    path: String,
) -> bool {
    let path = PathBuf::from(path);
    if !cfg!(any(target_os = "macos", windows))
        || !path.is_absolute()
        || webview.label() != MAIN_WEBVIEW
        || environment.host_environment_id().as_deref() != Some(environment_id.as_str())
        || !path.exists()
    {
        return false;
    }
    start_native_drag(&webview.window(), path)
}

#[cfg(any(target_os = "macos", windows))]
fn start_native_drag(window: &Window, path: PathBuf) -> bool {
    let icon = drag::Image::Raw(include_bytes!("../../icons/32x32.png").to_vec());
    drag::start_drag(
        window,
        drag::DragItem::Files(vec![path]),
        icon,
        |_result, _position| {},
        drag::Options::default(),
    )
    .inspect_err(|error| log::warn!("Could not start a file drag: {error}"))
    .is_ok()
}

#[cfg(not(any(target_os = "macos", windows)))]
fn start_native_drag(_window: &Window, _path: PathBuf) -> bool {
    false
}
