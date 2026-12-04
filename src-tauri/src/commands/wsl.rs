//! The WSL group: whether the pinned Ferrum also runs in a WSL2 distro, and which one. A change
//! is saved in `tauri-wsl-settings.json`, then the server is started, replaced or stopped, and
//! the environment list in the bridge snapshot follows.

use crate::commands::blocking;
use crate::commands::ssh_environment::{confirm_stop_electron, tell_backup};
use crate::remote::artifacts::http_download;
use crate::remote::wsl::{WslBackend, WslHooks, WslState};
use crate::snapshot::SnapshotState;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

/// One reconcile at a time, each publishing its own result, so an older one never wins.
static RECONCILING: Mutex<()> = Mutex::new(());

/// Matches the WSL server to the settings and lists it. This can take minutes on a first
/// install, so callers run it off the main thread.
pub fn reconcile_and_publish(app: &AppHandle) {
    let _turn = RECONCILING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let local_enabled = app
        .state::<SnapshotState>()
        .read(|snapshot| snapshot.local_environment_enabled);
    let confirm = |host: &str| confirm_stop_electron(app, host);
    let backup = |host: &str, path: &str| tell_backup(app, host, path);
    let entry = app.state::<WslBackend>().reconcile(
        local_enabled,
        &WslHooks {
            confirm_stop_electron: &confirm,
            download: &http_download,
            backup_taken: &backup,
        },
    );
    app.state::<SnapshotState>()
        .update(app, |snapshot| snapshot.set_wsl_bootstrap(entry));
}

pub fn reconcile_in_background(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || reconcile_and_publish(&app));
}

#[tauri::command]
#[specta::specta]
pub async fn get_wsl_state(app: AppHandle) -> Result<WslState, String> {
    blocking(move || Ok(app.state::<WslBackend>().state())).await
}

/// Answers once the server has started or failed, so the state carries the outcome.
#[tauri::command]
#[specta::specta]
pub async fn set_wsl_backend_enabled(app: AppHandle, enabled: bool) -> Result<WslState, String> {
    blocking(move || {
        let app = &app;
        app.state::<WslBackend>().set_enabled(enabled)?;
        reconcile_and_publish(app);
        Ok(app.state::<WslBackend>().state())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_wsl_distro(app: AppHandle, distro: Option<String>) -> Result<WslState, String> {
    blocking(move || {
        let app = &app;
        app.state::<WslBackend>().set_distro(distro)?;
        reconcile_and_publish(app);
        Ok(app.state::<WslBackend>().state())
    })
    .await
}

/// The WSL backend runs only alongside the Windows one in this version.
#[tauri::command]
#[specta::specta]
pub async fn set_wsl_only(app: AppHandle, enabled: bool) -> Result<WslState, String> {
    blocking(move || {
        let app = &app;
        if enabled {
            return Err(format!(
                "{} runs the WSL backend only alongside the Windows one. Turn on the WSL \
                 backend without \"WSL only\".",
                crate::brand::BRAND_NAME
            ));
        }
        Ok(app.state::<WslBackend>().state())
    })
    .await
}
