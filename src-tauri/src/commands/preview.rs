//! The preview group: tabs of the user's own browsing as child webviews of the main window
//! (`crate::preview`). Agent automation runs on Ferrum's headless Chromium, not here.

use crate::commands::blocking;
use crate::commands::connection_catalog::{is_loopback_url, ConnectionCatalog};
use crate::commands::local_environment::LocalEnvironment;
use crate::preview::webview::AppPreview;
use crate::preview::{next_zoom_level, Bounds, ClearData, ColorScheme, TabDefaults, ZoomDirection};
use crate::remote::port_forwards::{
    DesktopPortForward, PortForwardSink, PortForwards, PORT_FORWARDS_EVENT,
};
use crate::remote::SshEnvironments;
use crate::snapshot::{SnapshotState, MAIN_WEBVIEW};
use serde::Deserialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, EventTarget, Manager, State};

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

#[tauri::command]
#[specta::specta]
pub async fn preview_reveal_artifact(app: AppHandle, path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let dir = crate::preview::artifacts::artifacts_dir(&app)?;
    blocking(move || {
        let canonical = crate::preview::artifacts::resolve_existing_artifact_path(&dir, &path)?;
        app.opener()
            .reveal_item_in_dir(&canonical)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_copy_artifact_to_clipboard(
    app: AppHandle,
    path: String,
) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    let dir = crate::preview::artifacts::artifacts_dir(&app)?;
    blocking(move || {
        let bytes = crate::preview::artifacts::read_artifact_png_bytes(&dir, &path)?;
        let image = tauri::image::Image::from_bytes(&bytes).map_err(|error| error.to_string())?;
        app.clipboard()
            .write_image(&image)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_read_artifact(
    app: AppHandle,
    artifact_id: String,
    max_bytes: f64,
) -> Result<String, String> {
    let dir = crate::preview::artifacts::artifacts_dir(&app)?;
    blocking(move || crate::preview::artifacts::read_artifact(&dir, &artifact_id, max_bytes)).await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_recording_save(
    app: AppHandle,
    tab_id: String,
    mime_type: String,
    data_base64: String,
) -> Result<crate::preview::artifacts::PreviewRecordingArtifact, String> {
    let dir = crate::preview::artifacts::artifacts_dir(&app)?;
    blocking(move || {
        crate::preview::artifacts::save_recording(&dir, &tab_id, &mime_type, &data_base64)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_picture_in_picture_open(
    preview: State<'_, AppPreview>,
    tab_id: String,
) -> Result<(), String> {
    preview.open_pip(&tab_id)
}

#[tauri::command]
#[specta::specta]
pub async fn preview_picture_in_picture_close(
    preview: State<'_, AppPreview>,
    tab_id: String,
) -> Result<(), String> {
    preview.close_pip(&tab_id)
}

pub(crate) struct MainWebviewForwards<'a>(pub &'a AppHandle);

impl PortForwardSink for MainWebviewForwards<'_> {
    fn emit(&self, forwards: Vec<DesktopPortForward>) {
        let target = EventTarget::webview(MAIN_WEBVIEW);
        if let Err(error) = self.0.emit_to(target, PORT_FORWARDS_EVENT, forwards) {
            log::warn!("Could not send {PORT_FORWARDS_EVENT} to the main webview: {error}");
        }
    }
}

async fn fetch_bootstrap_environment_id(http_base_url: &str) -> Option<String> {
    if !is_loopback_url(http_base_url) {
        return None;
    }
    let url = reqwest::Url::parse(http_base_url)
        .ok()?
        .join(".well-known/t3/environment")
        .ok()?;
    let client = crate::commands::window::loopback_http_client().ok()?;
    let mut response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > 64 * 1024 - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    let descriptor: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    descriptor
        .get("environmentId")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

async fn warm_bootstrap_cache(app: &AppHandle, environment_id: &str) {
    let host_id = app.state::<LocalEnvironment>().host_environment_id();
    let bootstraps = app
        .state::<SnapshotState>()
        .read(|snapshot| snapshot.local_environment_bootstraps.clone());
    let forwards = app.state::<PortForwards>();
    if forwards.matches_local_or_cached(environment_id, host_id.as_deref(), &bootstraps) {
        return;
    }
    let uncached = forwards.uncached_bootstrap_urls(&bootstraps, host_id.is_none());
    for url in uncached {
        if let Some(id) = fetch_bootstrap_environment_id(&url).await {
            forwards.cache_bootstrap_environment_id(&url, &id);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn preview_shares_loopback(
    app: AppHandle,
    environment_id: String,
) -> Result<bool, String> {
    warm_bootstrap_cache(&app, &environment_id).await;
    blocking(move || {
        let host_id = app.state::<LocalEnvironment>().host_environment_id();
        let bootstraps = app
            .state::<SnapshotState>()
            .read(|snapshot| snapshot.local_environment_bootstraps.clone());
        let catalog = app.state::<Arc<ConnectionCatalog>>();
        let ssh = app.state::<SshEnvironments>();
        app.state::<PortForwards>().shares_loopback(
            &environment_id,
            crate::remote::port_forwards::ForwardContext {
                host_environment_id: host_id.as_deref(),
                bootstraps: &bootstraps,
                ssh: &ssh,
                catalog: &catalog,
            },
        )
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_forward_port(
    app: AppHandle,
    environment_id: String,
    remote_port: u16,
) -> Result<DesktopPortForward, String> {
    if remote_port == 0 {
        return Err("Remote port must be between 1 and 65535.".to_string());
    }
    warm_bootstrap_cache(&app, &environment_id).await;
    blocking(move || {
        let host_id = app.state::<LocalEnvironment>().host_environment_id();
        let bootstraps = app
            .state::<SnapshotState>()
            .read(|snapshot| snapshot.local_environment_bootstraps.clone());
        let catalog = app.state::<Arc<ConnectionCatalog>>();
        let ssh = app.state::<SshEnvironments>();
        app.state::<PortForwards>().forward_port(
            &environment_id,
            remote_port,
            crate::remote::port_forwards::ForwardContext {
                host_environment_id: host_id.as_deref(),
                bootstraps: &bootstraps,
                ssh: &ssh,
                catalog: &catalog,
            },
            &MainWebviewForwards(&app),
        )
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_stop_port_forward(
    app: AppHandle,
    environment_id: String,
    remote_port: u16,
) -> Result<(), String> {
    blocking(move || {
        app.state::<PortForwards>().stop_port_forward(
            &environment_id,
            remote_port,
            &MainWebviewForwards(&app),
        )
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_list_port_forwards(app: AppHandle) -> Result<Vec<DesktopPortForward>, String> {
    blocking(move || {
        Ok(app
            .state::<PortForwards>()
            .list_port_forwards(Some(&MainWebviewForwards(&app))))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::fetch_bootstrap_environment_id;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    #[test]
    fn bootstrap_identity_stays_on_the_original_loopback_endpoint() {
        let destination = TcpListener::bind("127.0.0.1:0").unwrap();
        destination.set_nonblocking(true).unwrap();
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{}/descriptor\r\nContent-Length: 0\r\n\r\n",
            destination.local_addr().unwrap()
        );
        let bootstrap = TcpListener::bind("127.0.0.1:0").unwrap();
        bootstrap.set_nonblocking(true).unwrap();
        let url = format!("http://{}/", bootstrap.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut stream = loop {
                match bootstrap.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "no bootstrap request");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            // macOS can inherit O_NONBLOCK from the listening socket. Only
            // accept is polled here. Read the request with a bounded wait.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            assert!(request.starts_with("GET /.well-known/t3/environment "));
            loop {
                request.clear();
                if reader.read_line(&mut request).unwrap() == 0 || request == "\r\n" {
                    break;
                }
            }
            stream.write_all(redirect.as_bytes()).unwrap();
        });

        assert_eq!(
            tauri::async_runtime::block_on(fetch_bootstrap_environment_id(&url)),
            None
        );
        server.join().unwrap();
        assert_eq!(
            destination.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}
