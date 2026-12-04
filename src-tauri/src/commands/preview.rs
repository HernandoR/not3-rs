//! The preview group: tabs of the user's own browsing as child webviews of the main window
//! (`crate::preview`). Agent automation runs on Ferrum's headless Chromium, not here.

use crate::preview::webview::AppPreview;
use crate::preview::{next_zoom_level, Bounds, ClearData, ColorScheme, TabDefaults, ZoomDirection};
use crate::snapshot::SnapshotState;
use serde::Deserialize;
use tauri::State;

/// The tab actions that take no argument.
#[derive(Clone, Copy, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum TabAction {
    GoBack,
    GoForward,
    Refresh,
    HardReload,
    StopLoading,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    StopFind,
    OpenDevTools,
    CancelPick,
}

#[tauri::command]
#[specta::specta]
pub async fn preview_create_tab(
    preview: State<'_, AppPreview>,
    tab_id: String,
    zoom_factor: Option<f64>,
    color_scheme: Option<ColorScheme>,
    incognito: bool,
) -> Result<(), String> {
    preview.create_tab(
        &tab_id,
        TabDefaults {
            zoom_factor,
            color_scheme,
            incognito,
        },
    )
}

#[tauri::command]
#[specta::specta]
pub async fn preview_close_tab(
    preview: State<'_, AppPreview>,
    tab_id: String,
) -> Result<(), String> {
    preview.close_tab(&tab_id);
    Ok(())
}

/// Places the tab's webview over the UI's rect, in the main page's CSS pixels; `null` hides it.
#[tauri::command]
#[specta::specta]
pub async fn preview_set_bounds(
    preview: State<'_, AppPreview>,
    snapshot: State<'_, SnapshotState>,
    tab_id: String,
    bounds: Option<Bounds>,
) -> Result<(), String> {
    preview.set_bounds(
        &tab_id,
        bounds,
        snapshot.read(|snapshot| snapshot.window_zoom_factor),
    )
}

#[tauri::command]
#[specta::specta]
pub async fn preview_navigate(
    preview: State<'_, AppPreview>,
    tab_id: String,
    url: String,
) -> Result<(), String> {
    preview.navigate(&tab_id, &url)
}

#[tauri::command]
#[specta::specta]
pub async fn preview_tab_action(
    preview: State<'_, AppPreview>,
    tab_id: String,
    action: TabAction,
) -> Result<(), String> {
    match action {
        TabAction::GoBack => preview.go_back(&tab_id),
        TabAction::GoForward => preview.go_forward(&tab_id),
        TabAction::Refresh | TabAction::HardReload => preview.reload(&tab_id),
        TabAction::StopLoading => preview.stop_loading(&tab_id),
        TabAction::ZoomIn => preview.zoom(&tab_id, |current| {
            next_zoom_level(current, ZoomDirection::In)
        }),
        TabAction::ZoomOut => preview.zoom(&tab_id, |current| {
            next_zoom_level(current, ZoomDirection::Out)
        }),
        TabAction::ResetZoom => preview.zoom(&tab_id, |_| 1.0),
        TabAction::StopFind => preview.stop_find(&tab_id),
        TabAction::OpenDevTools => preview.open_devtools(&tab_id),
        TabAction::CancelPick => {
            preview.cancel_pick(&tab_id);
            Ok(())
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn preview_set_zoom_factor(
    preview: State<'_, AppPreview>,
    tab_id: String,
    zoom_factor: f64,
) -> Result<(), String> {
    preview.zoom(&tab_id, |_| zoom_factor)
}

#[tauri::command]
#[specta::specta]
pub async fn preview_set_color_scheme(
    preview: State<'_, AppPreview>,
    tab_id: String,
    color_scheme: ColorScheme,
) -> Result<(), String> {
    preview.set_color_scheme(&tab_id, color_scheme)
}

#[tauri::command]
#[specta::specta]
pub async fn preview_set_audio_muted(
    preview: State<'_, AppPreview>,
    tab_id: String,
    audio_muted: bool,
) -> Result<(), String> {
    preview.set_audio_muted(&tab_id, audio_muted)
}

#[tauri::command]
#[specta::specta]
pub async fn preview_find_in_page(
    preview: State<'_, AppPreview>,
    tab_id: String,
    text: String,
    forward: bool,
    new_session: bool,
) -> Result<(), String> {
    preview.find_in_page(&tab_id, &text, forward, new_session)
}

/// Preview pages share one store apart from the main UI's, whatever the environment or profile.
#[tauri::command]
#[specta::specta]
pub async fn preview_clear_data(
    preview: State<'_, AppPreview>,
    data: ClearData,
) -> Result<(), String> {
    preview.clear_data(data)
}

/// Resolves with `PreviewAnnotationSubmissionResult`, or null when the pick is cancelled.
#[tauri::command]
#[specta::specta]
pub async fn preview_pick_element(
    preview: State<'_, AppPreview>,
    tab_id: String,
) -> Result<Option<serde_json::Value>, String> {
    preview.pick_element(&tab_id).await
}
