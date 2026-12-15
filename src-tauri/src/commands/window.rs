//! The window group: dialogs, links, media reads and the main window itself.

pub mod backend_path;
pub mod editors;
pub mod external_url;
pub mod local_auth;

use crate::commands::local_environment::LocalEnvironment;
use crate::snapshot::{SnapshotState, MAIN_WEBVIEW, PRIMARY_ENVIRONMENT_ID};
use backend_path::LocalBackend;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use tauri::{AppHandle, Manager, State, Url, Webview, Window};
use tauri_plugin_dialog::DialogExt;

/// Theme files are small JSON; a larger file comes back with empty text.
const PICKED_THEME_FILE_MAX_BYTES: u64 = 256 * 1024;
/// The whole body crosses IPC, so a huge file stops early.
const READ_MEDIA_MAX_BYTES: usize = 256 * 1024 * 1024;

/// The main window. Preview tabs are child webviews in it, so it is not a `WebviewWindow` while
/// one is open; window calls go here and page calls to `main_webview`.
pub fn main_window(app: &AppHandle) -> Option<Window> {
    app.get_window(MAIN_WEBVIEW)
}

/// The main UI's own webview.
pub fn main_webview(app: &AppHandle) -> Option<Webview> {
    app.get_webview(MAIN_WEBVIEW)
}

/// Shows, restores and focuses the main window.
pub fn reveal_main_window(app: &AppHandle) {
    let Some(window) = main_window(app) else {
        return;
    };
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// One HTTP client for the shell; TLS uses the ring provider, as the updater does.
pub fn http_client() -> Result<reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    cached_http_client(&CLIENT, false)
}

/// Requests to local bootstraps and SSH forwards must not leave the loopback endpoint.
pub(super) fn loopback_http_client() -> Result<reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    cached_http_client(&CLIENT, true)
}

fn cached_http_client(
    client: &OnceLock<Result<reqwest::Client, String>>,
    loopback_only: bool,
) -> Result<reqwest::Client, String> {
    client
        .get_or_init(|| {
            if rustls::crypto::CryptoProvider::get_default().is_none() {
                let _ = rustls::crypto::ring::default_provider().install_default();
            }
            let builder = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(Duration::from_secs(60))
                .user_agent(format!(
                    "{}/{}",
                    crate::brand::URL_SCHEME,
                    env!("CARGO_PKG_VERSION")
                ));
            let builder = if loopback_only {
                builder
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
            } else {
                builder
            };
            builder.build().map_err(|error| error.to_string())
        })
        .clone()
}

#[tauri::command]
#[specta::specta]
pub async fn get_local_environment_bearer_token(
    snapshot: State<'_, SnapshotState>,
    environment: State<'_, LocalEnvironment>,
) -> Result<String, String> {
    let current = snapshot.get();
    let primary = current.bootstrap(PRIMARY_ENVIRONMENT_ID);
    let (Some(base), Some(token)) = (
        primary.and_then(|primary| primary.http_base_url.clone()),
        primary.and_then(|primary| primary.bootstrap_token.clone()),
    ) else {
        return Err("The local server is not ready.".to_string());
    };
    environment.auth.bearer_token(&base, &token).await
}

#[tauri::command]
#[specta::specta]
pub fn reveal_window(app: AppHandle) {
    reveal_main_window(&app);
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PickFolderOptions {
    #[specta(optional)]
    pub initial_path: Option<String>,
    #[specta(optional)]
    pub target_environment_id: Option<String>,
}

/// `wsl.exe` converts a Windows path inside the distro; elsewhere there is no WSL.
fn windows_to_wsl(distro: &str, windows_path: &str) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let output = std::process::Command::new("wsl.exe")
        .args(["-d", distro, "-e", "wslpath", "-a", windows_path])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let converted = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && converted.starts_with('/')).then_some(converted)
}

fn running_distro(snapshot: &SnapshotState, backend_id: &str) -> Option<String> {
    snapshot.read(|snapshot| {
        snapshot
            .bootstrap(backend_id)
            .and_then(|backend| backend.running_distro.clone())
    })
}

fn home_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().home_dir().ok()
}

#[tauri::command]
#[specta::specta]
pub async fn pick_folder(
    app: AppHandle,
    snapshot: State<'_, SnapshotState>,
    options: Option<PickFolderOptions>,
) -> Result<Option<String>, String> {
    // A picked path only means something to a backend on this machine.
    if !snapshot.read(|snapshot| snapshot.local_environment_enabled) {
        return Ok(None);
    }
    let options = options.unwrap_or(PickFolderOptions {
        initial_path: None,
        target_environment_id: None,
    });
    let distro = options
        .target_environment_id
        .as_deref()
        .filter(|id| *id != PRIMARY_ENVIRONMENT_ID)
        .and_then(|id| running_distro(&snapshot, id));
    let directory = options
        .initial_path
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| home_dir(&app));
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file();
        if let Some(window) = main_window(&app) {
            dialog = dialog.set_parent(&window);
        }
        if let Some(directory) = directory {
            dialog = dialog.set_directory(directory);
        }
        let picked = dialog.blocking_pick_folder()?.into_path().ok()?;
        let picked = picked.display().to_string();
        Some(match distro {
            Some(distro) => windows_to_wsl(&distro, &picked).unwrap_or(picked),
            None => picked,
        })
    })
    .await
    .map_err(|error| error.to_string())?;
    Ok(picked)
}

#[tauri::command]
#[specta::specta]
pub async fn to_local_backend_path(
    snapshot: State<'_, SnapshotState>,
    backend_id: String,
    windows_path: String,
) -> Result<Option<String>, String> {
    let current = snapshot.get();
    tauri::async_runtime::spawn_blocking(move || {
        let backends: Vec<LocalBackend<'_>> = current
            .local_environment_bootstraps
            .iter()
            .map(|entry| LocalBackend {
                id: &entry.id,
                running_distro: entry.running_distro.as_deref(),
            })
            .collect();
        backend_path::to_local_backend_path(&backends, &backend_id, &windows_path, windows_to_wsl)
    })
    .await
    .map_err(|error| error.to_string())
}

/// `extensions` are the UI's favicon extensions, such as `.png`.
#[tauri::command]
#[specta::specta]
pub async fn pick_project_favicon(
    app: AppHandle,
    snapshot: State<'_, SnapshotState>,
    initial_path: Option<String>,
    extensions: Vec<String>,
) -> Result<Option<String>, String> {
    if !snapshot.read(|snapshot| snapshot.local_environment_enabled) {
        return Ok(None);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let extensions: Vec<&str> = extensions
            .iter()
            .map(|extension| extension.trim_start_matches('.'))
            .collect();
        let mut dialog = app.dialog().file().add_filter("Images", &extensions);
        if let Some(window) = main_window(&app) {
            dialog = dialog.set_parent(&window);
        }
        if let Some(initial) = initial_path.filter(|path| !path.is_empty()) {
            dialog = dialog.set_directory(initial);
        }
        let picked = dialog.blocking_pick_file()?.into_path().ok()?;
        Some(picked.display().to_string())
    })
    .await
    .map_err(|error| error.to_string())
}

#[derive(Serialize, Type)]
pub struct PickedThemeFile {
    pub name: String,
    pub size: f64,
    pub text: String,
}

fn read_theme_file(path: &std::path::Path) -> PickedThemeFile {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Ok(metadata) = std::fs::metadata(path) else {
        return PickedThemeFile {
            name,
            size: 0.0,
            text: String::new(),
        };
    };
    let size = metadata.len();
    let text = if size > PICKED_THEME_FILE_MAX_BYTES {
        String::new()
    } else {
        std::fs::read_to_string(path).unwrap_or_default()
    };
    PickedThemeFile {
        name,
        size: size as f64,
        text,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn pick_theme_files(app: AppHandle) -> Result<Option<Vec<PickedThemeFile>>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file().add_filter("JSON", &["json"]);
        if let Some(window) = main_window(&app) {
            dialog = dialog.set_parent(&window);
        }
        if let Some(extensions) = home_dir(&app)
            .map(|home| home.join(".vscode/extensions"))
            .filter(|path| path.is_dir())
        {
            dialog = dialog.set_directory(extensions);
        }
        let picked = dialog.blocking_pick_files()?;
        let files: Vec<PickedThemeFile> = picked
            .into_iter()
            .filter_map(|file| file.into_path().ok())
            .map(|path| read_theme_file(&path))
            .collect();
        (!files.is_empty()).then_some(files)
    })
    .await
    .map_err(|error| error.to_string())
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum DesktopTheme {
    Light,
    Dark,
    System,
}

#[tauri::command]
#[specta::specta]
pub fn set_theme(app: AppHandle, theme: DesktopTheme) {
    app.set_theme(match theme {
        DesktopTheme::Light => Some(tauri::Theme::Light),
        DesktopTheme::Dark => Some(tauri::Theme::Dark),
        DesktopTheme::System => None,
    });
}

#[tauri::command]
#[specta::specta]
pub fn open_external(app: AppHandle, url: String) -> bool {
    use tauri_plugin_opener::OpenerExt;
    let Some(url) = external_url::safe_external_url(&url) else {
        return false;
    };
    app.opener().open_url(url.as_str(), None::<&str>).is_ok()
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MediaRead {
    pub status: u16,
    pub mime_type: String,
    /// The body, base64-encoded: JSON would carry raw bytes as a number per byte.
    pub data_base64: String,
}

/// Reads http(s) media outside the webview's CORS and CSP, with the webview's cookies as an
/// `<img>` would send them; `None` on a network failure.
#[tauri::command]
#[specta::specta]
pub async fn read_media(app: AppHandle, url: String) -> Result<Option<MediaRead>, String> {
    use base64::Engine;
    let Some(url) = Url::parse(&url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
    else {
        return Ok(None);
    };
    let Some(webview) = main_webview(&app) else {
        return Ok(None);
    };
    let cookies = webview
        .cookies_for_url(url.clone())
        .unwrap_or_default()
        .iter()
        .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
        .collect::<Vec<_>>()
        .join("; ");
    let mut request = http_client()?.get(url);
    if !cookies.is_empty() {
        request = request.header(reqwest::header::COOKIE, cookies);
    }
    let Ok(mut response) = request.send().await else {
        return Ok(None);
    };
    let status = response.status();
    let mime_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let empty = |status: u16| MediaRead {
        status,
        mime_type: mime_type.clone(),
        data_base64: String::new(),
    };
    if !status.is_success() {
        return Ok(Some(empty(status.as_u16())));
    }
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                body.extend_from_slice(&chunk);
                if body.len() > READ_MEDIA_MAX_BYTES {
                    return Ok(Some(empty(413)));
                }
            }
            Ok(None) => break,
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(MediaRead {
        status: status.as_u16(),
        mime_type,
        data_base64: base64::engine::general_purpose::STANDARD.encode(body),
    }))
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum SystemSettingsPane {
    FullDiskAccess,
}

/// macOS only: the browser-cookie import needs Full Disk Access to read Safari's cookies.
#[tauri::command]
#[specta::specta]
pub fn open_system_settings(app: AppHandle, pane: SystemSettingsPane) -> bool {
    use tauri_plugin_opener::OpenerExt;
    if !cfg!(target_os = "macos") {
        return false;
    }
    let url = match pane {
        SystemSettingsPane::FullDiskAccess => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
        }
    };
    app.opener().open_url(url, None::<&str>).is_ok()
}

/// Granted when Safari's cookie file can be opened, which only Full Disk Access allows.
#[tauri::command]
#[specta::specta]
pub fn check_system_permission(app: AppHandle, pane: SystemSettingsPane) -> bool {
    let SystemSettingsPane::FullDiskAccess = pane;
    if !cfg!(target_os = "macos") {
        return false;
    }
    let Some(home) = home_dir(&app) else {
        return false;
    };
    [
        "Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies",
        "Library/Cookies/Cookies.binarycookies",
    ]
    .iter()
    .any(|jar| std::fs::File::open(home.join(jar)).is_ok())
}

#[tauri::command]
#[specta::specta]
pub async fn probe_remote_editors() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        editors::probe_remote_editors(&editors::ProbeEnvironment::current())
    })
    .await
    .map_err(|error| error.to_string())
}

/// Pastes the clipboard's text into the focused element as a `paste` event that carries plain
/// text only; an element that does not handle the event gets the text inserted.
#[tauri::command]
#[specta::specta]
pub fn paste_as_text(app: AppHandle) {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    let (Some(webview), Ok(text)) = (main_webview(&app), app.clipboard().read_text()) else {
        return;
    };
    let text = serde_json::to_string(&text).expect("a string serializes");
    let script = format!(
        "(() => {{\n  const text = {text};\n  const target = document.activeElement ?? document.body;\n  const data = new DataTransfer();\n  data.setData('text/plain', text);\n  const event = new ClipboardEvent('paste', {{ clipboardData: data, bubbles: true, cancelable: true }});\n  if (target.dispatchEvent(event)) document.execCommand('insertText', false, text);\n}})();"
    );
    if let Err(error) = webview.eval(script) {
        log::warn!("Could not paste as text: {error}");
    }
}

/// Writes a base64 PNG to the system clipboard from the shell, which works while the window is
/// unfocused, unlike the webview's clipboard.
#[tauri::command]
#[specta::specta]
pub fn write_clipboard_png(app: AppHandle, png_base64: String) -> Result<(), String> {
    use base64::Engine;
    use tauri_plugin_clipboard_manager::ClipboardExt;
    let png = base64::engine::general_purpose::STANDARD
        .decode(png_base64)
        .map_err(|_| "The clipboard image must be base64.".to_string())?;
    let image = tauri::image::Image::from_bytes(&png).map_err(|error| error.to_string())?;
    app.clipboard()
        .write_image(&image)
        .map_err(|error| error.to_string())
}

/// Linux desktops can turn off middle-click paste; GNOME keeps the setting in gsettings, other
/// desktops that follow it in dconf.
pub fn primary_paste_enabled() -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| {
        desktop
            .split(':')
            .any(|name| name.eq_ignore_ascii_case("GNOME"))
    });
    let gsettings = || {
        read_setting(
            "gsettings",
            &[
                "get",
                "org.gnome.desktop.interface",
                "gtk-enable-primary-paste",
            ],
        )
    };
    let value = if gnome {
        gsettings()
    } else {
        read_setting(
            "dconf",
            &[
                "read",
                "/org/gnome/desktop/interface/gtk-enable-primary-paste",
            ],
        )
        .or_else(gsettings)
    };
    value.as_deref() != Some("false")
}

/// A setting tool's trimmed output, or `None` when it fails or takes over two seconds.
fn read_setting(program: &str, args: &[&str]) -> Option<String> {
    use std::time::{Duration, Instant};
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut output = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut output).ok()?;
    let value = output.trim().to_string();
    (!value.is_empty()).then_some(value)
}
