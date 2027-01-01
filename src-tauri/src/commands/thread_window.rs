//! Detached threads run the bundled UI at a fixed app URL. Registration, not a
//! label prefix or a URL supplied by JS, decides which webviews may use IPC.
use super::{web_links::WebLinks, window::main_window};
use crate::{
    brand::{BRAND_NAME, URL_SCHEME},
    init_script,
    snapshot::{SnapshotState, MAIN_WEBVIEW},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};
use tauri::{AppHandle, Manager, Url, Webview, WebviewUrl, WebviewWindowBuilder};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThreadLocation {
    environment_id: String,
    thread_id: String,
}

impl ThreadLocation {
    fn new(environment_id: String, thread_id: String) -> Result<Self, String> {
        for value in [&environment_id, &thread_id] {
            if value.trim().is_empty()
                || value.len() > 512
                || value == "."
                || value == ".."
                || value.chars().any(char::is_control)
            {
                return Err("Invalid thread location.".to_string());
            }
        }
        Ok(Self {
            environment_id,
            thread_id,
        })
    }

    fn main_link(&self) -> String {
        let mut link = Url::parse(&format!("{URL_SCHEME}://threads/")).expect("app URL");
        link.path_segments_mut()
            .expect("app URL path")
            .push(&self.environment_id)
            .push(&self.thread_id);
        link.to_string()
    }
}

#[derive(Default)]
pub struct ThreadWindows {
    serial: AtomicU64,
    locations: Mutex<HashMap<String, ThreadLocation>>,
}

impl ThreadWindows {
    fn reserve(&self, thread: ThreadLocation) -> (String, bool) {
        let mut windows = self.locations.lock().expect("thread windows");
        if let Some((label, _)) = windows.iter().find(|(_, other)| **other == thread) {
            return (label.clone(), false);
        }
        let label = format!(
            "thread-window-{}",
            self.serial.fetch_add(1, Ordering::Relaxed)
        );
        windows.insert(label.clone(), thread);
        (label, true)
    }

    fn owns(&self, label: &str, thread: &ThreadLocation) -> bool {
        self.locations.lock().expect("thread windows").get(label) == Some(thread)
    }

    pub fn remove(&self, label: &str) -> bool {
        self.locations
            .lock()
            .expect("thread windows")
            .remove(label)
            .is_some()
    }

    fn label_for(&self, thread: &ThreadLocation) -> Option<String> {
        self.locations
            .lock()
            .expect("thread windows")
            .iter()
            .find_map(|(label, other)| (other == thread).then(|| label.clone()))
    }

    pub fn publish(&self, app: &AppHandle) {
        app.state::<SnapshotState>().update(app, |snapshot| {
            snapshot.thread_windows = self
                .locations
                .lock()
                .expect("thread windows")
                .values()
                .cloned()
                .collect();
        });
    }

    pub fn labels(&self) -> Vec<String> {
        self.locations
            .lock()
            .expect("thread windows")
            .keys()
            .cloned()
            .collect()
    }

    pub fn allows(&self, label: &str, command: &str) -> bool {
        self.locations
            .lock()
            .expect("thread windows")
            .contains_key(label)
            && matches!(
                command,
                "get_bridge_snapshot"
                    | "get_local_environment_bearer_token"
                    | "get_client_settings"
                    | "get_connection_catalog"
                    | "get_host_environment_id"
                    | "get_database_migration_progress"
                    | "get_server_exposure_state"
                    | "get_advertised_endpoints"
                    | "get_wsl_state"
                    | "get_update_state"
                    | "show_thread_window"
                    | "show_context_menu"
                    | "open_external"
                    | "write_clipboard_png"
                    | "copy_file"
                    | "read_media"
                    | "probe_remote_editors"
                    | "to_local_backend_path"
                    | "ensure_ssh_environment"
                    | "release_ssh_tunnel_claim"
                    | "fetch_ssh_environment_descriptor"
                    | "bootstrap_ssh_bearer_session"
                    | "fetch_ssh_session_state"
                    | "check_system_permission"
            )
    }

    #[cfg(test)]
    pub fn register_test_thread(&self) -> String {
        self.reserve(ThreadLocation::new("env".into(), "thread".into()).unwrap())
            .0
    }
}

fn app_page(allowed: &[String], url: &Url) -> bool {
    matches!(url.path(), "/" | "/index.html")
        && allowed.iter().any(|origin| {
            url.as_str()
                .strip_prefix(origin)
                .is_some_and(|rest| rest.starts_with('/'))
        })
}

fn thread_capability(label: &str) -> tauri::ipc::CapabilityBuilder {
    tauri::ipc::CapabilityBuilder::new(label)
        .webview(label)
        .permission("core:event:allow-listen")
        .permission("core:event:allow-unlisten")
        .permission("core:window:allow-start-dragging")
        .permission("core:window:allow-toggle-maximize")
}

fn create(app: &AppHandle, label: &str, thread: &ThreadLocation) -> tauri::Result<()> {
    // Grant the generated label alone, never a window or wildcard: sibling
    // preview webviews must not inherit even the ability to listen for events.
    app.add_capability(thread_capability(label))?;
    let dev_url = tauri::is_dev()
        .then(|| app.config().build.dev_url.as_ref())
        .flatten();
    let allowed = init_script::allowed_origins(dev_url);
    let script =
        init_script::thread_script(&app.state::<SnapshotState>().get(), allowed.clone(), thread);
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::default())
        .title(BRAND_NAME)
        .inner_size(1080.0, 800.0)
        .min_inner_size(420.0, 360.0)
        .on_navigation(move |url| app_page(&allowed, url))
        .initialization_script(script)
        .build()?;
    if !cfg!(target_os = "macos") {
        let _ = window.hide_menu();
    }
    Ok(())
}

/// The main application can open a thread. A detached thread can only return
/// itself to the main window using the normal in-app thread link handler.
#[tauri::command]
#[specta::specta]
pub async fn show_thread_window(
    webview: Webview,
    environment_id: String,
    thread_id: String,
    detached: bool,
) -> Result<(), String> {
    let thread = ThreadLocation::new(environment_id, thread_id)?;
    let app = webview.app_handle();
    let windows = app.state::<ThreadWindows>();
    if !detached {
        if webview.label() != MAIN_WEBVIEW && !windows.owns(webview.label(), &thread) {
            return Err("A thread window can only return its own thread.".into());
        }
        let child = windows
            .label_for(&thread)
            .and_then(|label| app.get_window(&label));
        let Some(child) = child.filter(|_| main_window(app).is_some()) else {
            return Err("This thread cannot return to the main window.".into());
        };
        app.state::<WebLinks>().receive(app, thread.main_link());
        return child.close().map_err(|e| e.to_string());
    }
    if webview.label() != MAIN_WEBVIEW {
        return Err("Only the main window may open a thread window.".into());
    }
    let (label, new) = windows.reserve(thread.clone());
    if !new {
        if let Some(existing) = app.get_window(&label) {
            let _ = existing.show();
            let _ = existing.unminimize();
            existing.set_focus().map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let result = create(app, &label, &thread).map_err(|error| {
        windows.remove(&label);
        error.to_string()
    });
    windows.publish(app);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_unique_per_machine_and_thread_and_authority_ends_on_close() {
        let windows = ThreadWindows::default();
        let first = ThreadLocation::new("local".into(), "shared".into()).unwrap();
        let second = ThreadLocation::new("remote".into(), "shared".into()).unwrap();
        let (label, new) = windows.reserve(first.clone());
        assert!(new);
        assert_eq!(windows.reserve(first.clone()), (label.clone(), false));
        let (other, new) = windows.reserve(second.clone());
        assert!(new);
        assert_ne!(label, other);
        assert!(!windows.owns(&label, &second));
        assert!(windows.allows(&label, "get_bridge_snapshot"));
        assert!(windows.allows(&label, "show_context_menu"));
        for command in [
            "set_client_settings",
            "set_connection_catalog",
            "quit_key",
            "preview_create_tab",
            "send_native_notification",
            "set_server_exposure_mode",
            "web_links_set_ready",
        ] {
            assert!(!windows.allows(&label, command));
        }
        assert!(!windows.allows("thread-window-999", "get_bridge_snapshot"));
        windows.remove(&label);
        assert!(!windows.allows(&label, "get_bridge_snapshot"));
        assert_ne!(windows.reserve(first).0, label);
    }

    #[test]
    fn plugin_permissions_apply_only_to_the_exact_local_webview() {
        use tauri::ipc::RuntimeCapability;
        let label = ThreadWindows::default().register_test_thread();
        let tauri::utils::acl::capability::CapabilityFile::Capability(capability) =
            thread_capability(&label).build()
        else {
            panic!("expected one capability");
        };
        assert_eq!(capability.webviews, [label]);
        assert!(capability.windows.is_empty());
        assert!(capability.local);
        assert!(capability.remote.is_none());
        assert_eq!(capability.permissions.len(), 4);
    }

    #[test]
    fn return_links_are_data_and_windows_cannot_navigate_to_an_untrusted_page() {
        for id in ["", " ", ".", "..", "x\n"] {
            assert!(ThreadLocation::new("env".into(), id.into()).is_err());
        }
        let thread = ThreadLocation::new("machine".into(), "one/?#two".into()).unwrap();
        assert_eq!(
            thread.main_link(),
            "not3code://threads/machine/one%2F%3F%23two"
        );
        let origins = init_script::allowed_origins(None);
        for page in [
            "tauri://localhost/",
            "https://tauri.localhost/index.html#/env/thread",
        ] {
            assert!(app_page(&origins, &Url::parse(page).unwrap()));
        }
        for page in [
            "tauri://localhost.bad/",
            "https://tauri.localhost@bad.example/",
            "https://example.org/",
            "tauri://localhost/other.html",
            "file:///tmp/index.html",
        ] {
            assert!(!app_page(&origins, &Url::parse(page).unwrap()));
        }
    }
}
