//! What the main webview reads synchronously through `window.desktopBridge`: the values Electron's
//! preload fetched with `sendSync`. The initialization script carries the snapshot taken when the
//! window is created, and every change after that reaches the webview as a [`SNAPSHOT_EVENT`].

use crate::brand;
use crate::sidecar::SidecarState;
use crate::window_controls::WindowControls;
use serde::Serialize;
use specta::Type;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, EventTarget, Manager};

/// The event that carries the whole new [`BridgeSnapshot`] to the main webview.
pub const SNAPSHOT_EVENT: &str = "snapshot-updated";
pub const MAIN_WEBVIEW: &str = "main";
pub const PRIMARY_ENVIRONMENT_ID: &str = "primary";
pub const WSL_ENVIRONMENT_ID_PREFIX: &str = "wsl:";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppBranding {
    pub base_name: String,
    pub stage_label: String,
    pub display_name: String,
}

impl AppBranding {
    /// Development builds say so; every release is a beta until v1.
    pub fn for_build(development: bool) -> Self {
        let stage_label = if development { "Dev" } else { "Beta" };
        Self {
            base_name: brand::BRAND_NAME.to_string(),
            stage_label: stage_label.to_string(),
            display_name: format!("{} ({stage_label})", brand::BRAND_NAME),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LocalEnvironmentBootstrap {
    pub id: String,
    pub label: String,
    pub running_distro: Option<String>,
    pub http_base_url: Option<String>,
    pub ws_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub bootstrap_token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BridgeSnapshot {
    /// Counts the changes, so the webview can drop a snapshot older than the one it holds.
    pub revision: u32,
    /// Node's names (`darwin`, `win32`, `linux`), which the UI compares against.
    pub client_platform: String,
    pub app_branding: AppBranding,
    pub system_locale: Option<String>,
    pub preferred_system_languages: Vec<String>,
    pub primary_paste_enabled: bool,
    pub window_fullscreen: bool,
    /// The macOS window buttons over the web UI's title bar; `None` elsewhere and in fullscreen.
    pub window_controls: Option<WindowControls>,
    /// The main webview's zoom, which the View menu changes.
    pub window_zoom_factor: f64,
    pub local_environment_enabled: bool,
    /// Not3 sends no relay traces, so this stays false.
    pub relay_telemetry_enabled: bool,
    pub local_environment_bootstraps: Vec<LocalEnvironmentBootstrap>,
    pub local_server: SidecarState,
    /// The UI language saved in client settings (`system` follows the OS), once known.
    pub language: Option<String>,
    /// Set once the OS credential store fails; saved credentials then last only this session.
    pub credential_store_unavailable: bool,
    pub thread_windows: Vec<crate::commands::thread_window::ThreadLocation>,
}

pub fn client_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

impl BridgeSnapshot {
    pub fn new(app_branding: AppBranding) -> Self {
        let preferred_system_languages: Vec<String> = sys_locale::get_locales().collect();
        Self {
            revision: 0,
            client_platform: client_platform().to_string(),
            app_branding,
            system_locale: sys_locale::get_locale(),
            preferred_system_languages,
            primary_paste_enabled: true,
            thread_windows: Vec::new(),
            window_fullscreen: false,
            window_controls: None,
            window_zoom_factor: 1.0,
            local_environment_enabled: true,
            relay_telemetry_enabled: false,
            local_environment_bootstraps: Vec::new(),
            local_server: SidecarState::Preflight,
            language: None,
            credential_store_unavailable: false,
        }
    }

    /// Records the local server's state. The primary environment is listed once it has a port,
    /// and carries the bootstrap token only while the server answers.
    pub fn apply_local_server(&mut self, state: SidecarState, bootstrap_token: &str) {
        self.local_environment_bootstraps
            .retain(|entry| entry.id != PRIMARY_ENVIRONMENT_ID);
        let primary = match &state {
            SidecarState::Starting { port, .. } => Some((*port, None)),
            SidecarState::Ready { port } => Some((*port, Some(bootstrap_token.to_string()))),
            SidecarState::Crashed { .. } => self.last_port().map(|port| (port, None)),
            _ => None,
        };
        if let Some((port, bootstrap_token)) = primary {
            self.local_environment_bootstraps.insert(
                0,
                LocalEnvironmentBootstrap {
                    id: PRIMARY_ENVIRONMENT_ID.to_string(),
                    label: primary_label().to_string(),
                    running_distro: None,
                    http_base_url: Some(format!("http://127.0.0.1:{port}/")),
                    ws_base_url: Some(format!("ws://127.0.0.1:{port}/")),
                    bootstrap_token,
                },
            );
        }
        self.local_server = state;
    }

    /// Lists the WSL backend's server in place of the previous one, or none.
    pub fn set_wsl_bootstrap(&mut self, entry: Option<LocalEnvironmentBootstrap>) {
        self.local_environment_bootstraps
            .retain(|listed| !listed.id.starts_with(WSL_ENVIRONMENT_ID_PREFIX));
        self.local_environment_bootstraps.extend(entry);
    }

    pub fn bootstrap(&self, id: &str) -> Option<&LocalEnvironmentBootstrap> {
        self.local_environment_bootstraps
            .iter()
            .find(|entry| entry.id == id)
    }

    fn last_port(&self) -> Option<u16> {
        match &self.local_server {
            SidecarState::Starting { port, .. } | SidecarState::Ready { port } => Some(*port),
            _ => None,
        }
    }
}

fn primary_label() -> &'static str {
    if cfg!(windows) {
        "Windows"
    } else {
        "Local environment"
    }
}

/// The live snapshot, shared by every command that changes a synchronous value.
pub struct SnapshotState(Mutex<BridgeSnapshot>);

impl SnapshotState {
    pub fn new(snapshot: BridgeSnapshot) -> Self {
        Self(Mutex::new(snapshot))
    }

    pub fn get(&self) -> BridgeSnapshot {
        self.0.lock().expect("snapshot lock").clone()
    }

    /// Reads from the snapshot without cloning it.
    pub fn read<T>(&self, read: impl FnOnce(&BridgeSnapshot) -> T) -> T {
        read(&self.0.lock().expect("snapshot lock"))
    }

    /// Applies `change`; the new snapshot when anything changed.
    pub fn apply(&self, change: impl FnOnce(&mut BridgeSnapshot)) -> Option<BridgeSnapshot> {
        let mut snapshot = self.0.lock().expect("snapshot lock");
        let before = snapshot.clone();
        change(&mut snapshot);
        if *snapshot == before {
            return None;
        }
        snapshot.revision = before.revision.wrapping_add(1);
        Some(snapshot.clone())
    }

    /// Applies `change` and sends the result to the main webview when anything changed.
    pub fn update(&self, app: &AppHandle, change: impl FnOnce(&mut BridgeSnapshot)) {
        if let Some(updated) = self.apply(change) {
            publish(app, updated);
        }
    }
}

/// Send only to registered application webviews. The snapshot contains bootstrap credentials.
pub fn publish(app: &AppHandle, updated: BridgeSnapshot) {
    if let Some(windows) = app.try_state::<crate::commands::thread_window::ThreadWindows>() {
        for label in windows.labels() {
            if let Err(error) = app.emit_to(EventTarget::webview(label), SNAPSHOT_EVENT, &updated) {
                log::warn!("Could not refresh a thread window: {error}");
            }
        }
    }
    if let Err(error) = app.emit_to(EventTarget::webview(MAIN_WEBVIEW), SNAPSHOT_EVENT, updated) {
        log::warn!("Could not send the bridge snapshot to the main webview: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> BridgeSnapshot {
        BridgeSnapshot::new(AppBranding::for_build(true))
    }

    fn primary(snapshot: &BridgeSnapshot) -> Option<&LocalEnvironmentBootstrap> {
        snapshot.bootstrap(PRIMARY_ENVIRONMENT_ID)
    }

    #[test]
    fn the_primary_bootstrap_carries_the_token_only_once_ready() {
        let mut snapshot = snapshot();
        snapshot.apply_local_server(
            SidecarState::Starting {
                port: 3773,
                migration_from: None,
                backup: None,
            },
            "secret",
        );
        let starting = primary(&snapshot).expect("listed while starting");
        assert_eq!(
            starting.http_base_url.as_deref(),
            Some("http://127.0.0.1:3773/")
        );
        assert_eq!(
            starting.ws_base_url.as_deref(),
            Some("ws://127.0.0.1:3773/")
        );
        assert_eq!(starting.bootstrap_token, None);

        snapshot.apply_local_server(SidecarState::Ready { port: 3773 }, "secret");
        assert_eq!(
            primary(&snapshot).unwrap().bootstrap_token.as_deref(),
            Some("secret")
        );
        assert_eq!(snapshot.local_environment_bootstraps.len(), 1);
    }

    #[test]
    fn a_blocked_home_lists_no_primary_and_keeps_the_outcome() {
        let mut snapshot = snapshot();
        let state = SidecarState::Blocked {
            outcome: crate::home::PreflightOutcome::V1Only,
        };
        snapshot.apply_local_server(state.clone(), "secret");
        assert!(primary(&snapshot).is_none());
        assert_eq!(snapshot.local_server, state);
    }

    #[test]
    fn serializes_the_names_the_bridge_reads() {
        let mut snapshot = snapshot();
        snapshot.apply_local_server(SidecarState::Ready { port: 4000 }, "token");
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["appBranding"]["displayName"], "Not3 Code (Dev)");
        assert_eq!(
            json["localServer"],
            serde_json::json!({"state": "ready", "port": 4000})
        );
        assert_eq!(
            json["localEnvironmentBootstraps"][0]["bootstrapToken"],
            "token"
        );
        assert!(json["localEnvironmentBootstraps"][0]["runningDistro"].is_null());
    }

    #[test]
    fn the_wsl_environment_is_listed_after_the_primary_and_replaced_on_change() {
        let wsl = |id: &str| LocalEnvironmentBootstrap {
            id: id.to_string(),
            label: "WSL".to_string(),
            running_distro: Some("Ubuntu".to_string()),
            http_base_url: Some("http://127.0.0.1:4100/".to_string()),
            ws_base_url: Some("ws://127.0.0.1:4100/".to_string()),
            bootstrap_token: Some("wsl-token".to_string()),
        };
        let mut snapshot = snapshot();
        snapshot.set_wsl_bootstrap(Some(wsl("wsl:default")));
        snapshot.apply_local_server(SidecarState::Ready { port: 4000 }, "token");
        snapshot.set_wsl_bootstrap(Some(wsl("wsl:Ubuntu")));
        let ids: Vec<_> = snapshot
            .local_environment_bootstraps
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, [PRIMARY_ENVIRONMENT_ID, "wsl:Ubuntu"]);

        snapshot.set_wsl_bootstrap(None);
        assert_eq!(snapshot.local_environment_bootstraps.len(), 1);
    }
}
