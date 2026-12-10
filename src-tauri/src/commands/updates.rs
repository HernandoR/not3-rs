//! The updates group: the app updates itself from this project's GitHub releases through the
//! updater plugin. A check finds the update in the release's `latest.json`, a download fetches
//! and verifies it, and an install stops the local server first, then installs and relaunches.
//!
//! The release feed also names the database migration of the Ferrum the update bundles. An
//! update whose Ferrum is past this build's pinned migration ledger is not offered: installing
//! it would migrate `~/.not3` past what this build and the matching Electron release open.

#[cfg(test)]
mod tests;

use crate::commands::local_environment::{start_sidecar, LocalEnvironment};
use crate::home::PINNED_MIGRATION;
use crate::snapshot::{SnapshotState, MAIN_WEBVIEW};
use crate::utils::now;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, EventTarget, Manager, State};
use tauri_plugin_updater::UpdaterExt;

/// The event that carries each new [`UpdateState`] to the main webview.
pub const UPDATE_STATE_EVENT: &str = "update-state";
/// The `latest.json` field, written by the release workflow, that holds the oldest database
/// migration the update's Ferrum opens a home at: the migration it migrates from
/// (`PINNED_MIGRATES_FROM`), or its own migration when it never migrates. Builds up to v0.1.7 read
/// this field as "the update's migration" and offer the update only when it is not above their
/// own, so an update that migrates their home forward must state the level it migrates from here.
pub const FERRUM_MIGRATION_FIELD: &str = "ferrumMigration";
/// The `latest.json` field, written by the release workflow from `ferrum.pin.toml`, that holds the
/// database migration of the update's Ferrum: the newest home it opens. Absent before v0.1.8.
pub const FERRUM_DATABASE_MIGRATION_FIELD: &str = "ferrumDatabaseMigration";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateStatus {
    Disabled,
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Downloaded,
    Error,
}

/// Only `latest` is published; `nightly` exists in the contract the UI shares with Electron.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Latest,
    Nightly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeArch {
    Arm64,
    X64,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum UpdateErrorContext {
    Check,
    Download,
    Install,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReleaseNote {
    pub version: String,
    pub items: Vec<String>,
    pub total_items: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub enabled: bool,
    pub status: UpdateStatus,
    pub channel: UpdateChannel,
    pub current_version: String,
    pub host_arch: RuntimeArch,
    pub app_arch: RuntimeArch,
    pub running_under_arm64_translation: bool,
    pub available_version: Option<String>,
    pub downloaded_version: Option<String>,
    pub release_notes: Vec<UpdateReleaseNote>,
    pub omitted_release_count: u32,
    pub download_percent: Option<f64>,
    pub checked_at: Option<String>,
    pub message: Option<String>,
    pub error_context: Option<UpdateErrorContext>,
    pub can_retry: bool,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct UpdateCheckResult {
    pub checked: bool,
    pub state: UpdateState,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct UpdateActionResult {
    pub accepted: bool,
    pub completed: bool,
    pub state: UpdateState,
}

/// An update the feed offered: the updater plugin's, or a fake in tests.
pub trait PendingUpdate: Send + Sync + 'static {
    fn version(&self) -> &str;
    /// The oldest database migration the update's Ferrum opens a home at, as the feed states it.
    fn ferrum_migration(&self) -> Option<u32>;
    /// The database migration of the update's Ferrum, the newest it opens, when the feed states it.
    fn ferrum_database_migration(&self) -> Option<u32>;
    /// Installs the downloaded bytes. On Windows the installer takes over and the app exits.
    fn install(&self, bytes: &[u8]) -> Result<(), String>;
}

fn runtime_arch() -> RuntimeArch {
    match std::env::consts::ARCH {
        "aarch64" => RuntimeArch::Arm64,
        "x86_64" => RuntimeArch::X64,
        _ => RuntimeArch::Other,
    }
}

struct Inner<U> {
    state: UpdateState,
    offer: Option<Arc<U>>,
    downloaded: Option<Arc<Vec<u8>>>,
}

pub struct Updates<U> {
    inner: Mutex<Inner<U>>,
}

impl<U: PendingUpdate> Updates<U> {
    /// `availability` is the reason this build cannot update itself, if there is one.
    pub fn new(current_version: &str, availability: Result<(), String>) -> Self {
        let arch = runtime_arch();
        let state = UpdateState {
            enabled: availability.is_ok(),
            status: if availability.is_ok() {
                UpdateStatus::Idle
            } else {
                UpdateStatus::Disabled
            },
            channel: UpdateChannel::Latest,
            current_version: current_version.to_string(),
            host_arch: arch,
            app_arch: arch,
            running_under_arm64_translation: false,
            available_version: None,
            downloaded_version: None,
            release_notes: Vec::new(),
            omitted_release_count: 0,
            download_percent: None,
            checked_at: None,
            message: availability.err(),
            error_context: None,
            can_retry: false,
        };
        Self {
            inner: Mutex::new(Inner {
                state,
                offer: None,
                downloaded: None,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner<U>> {
        self.inner.lock().expect("update state lock")
    }

    pub fn state(&self) -> UpdateState {
        self.lock().state.clone()
    }

    pub fn set_channel(&self, channel: UpdateChannel) -> Result<UpdateState, String> {
        match channel {
            UpdateChannel::Latest => Ok(self.state()),
            UpdateChannel::Nightly => Err(format!(
                "{} publishes no nightly builds.",
                crate::brand::BRAND_NAME
            )),
        }
    }

    /// Marks a check as started; `None` when the updater is off, busy, or holds a download.
    pub fn begin_check(&self) -> Option<UpdateState> {
        let mut inner = self.lock();
        let busy = matches!(
            inner.state.status,
            UpdateStatus::Disabled
                | UpdateStatus::Checking
                | UpdateStatus::Downloading
                | UpdateStatus::Downloaded
        );
        if busy {
            return None;
        }
        inner.state.status = UpdateStatus::Checking;
        inner.state.message = None;
        inner.state.error_context = None;
        Some(inner.state.clone())
    }

    pub fn finish_check(&self, result: Result<Option<U>, String>, now: &str) -> UpdateCheckResult {
        let mut inner = self.lock();
        inner.offer = None;
        inner.state.checked_at = Some(now.to_string());
        inner.state.available_version = None;
        match result {
            Err(error) => fail(&mut inner.state, UpdateErrorContext::Check, error, true),
            Ok(None) => inner.state.status = UpdateStatus::UpToDate,
            Ok(Some(update)) => match refusal(&update) {
                Some(reason) => fail(&mut inner.state, UpdateErrorContext::Check, reason, false),
                None => {
                    inner.state.status = UpdateStatus::Available;
                    inner.state.available_version = Some(update.version().to_string());
                    inner.offer = Some(Arc::new(update));
                }
            },
        }
        UpdateCheckResult {
            checked: true,
            state: inner.state.clone(),
        }
    }

    /// The offered update, now downloading; or the result that refuses the download.
    pub fn begin_download(&self) -> Result<Arc<U>, Box<UpdateActionResult>> {
        let mut inner = self.lock();
        let downloadable = inner.downloaded.is_none()
            && !matches!(
                inner.state.status,
                UpdateStatus::Checking | UpdateStatus::Downloading
            );
        match inner.offer.clone() {
            Some(offer) if downloadable => {
                inner.state.status = UpdateStatus::Downloading;
                inner.state.download_percent = Some(0.0);
                inner.state.message = None;
                inner.state.error_context = None;
                Ok(offer)
            }
            _ => Err(Box::new(refused(&inner.state))),
        }
    }

    /// The new state when the percentage moved by a whole point.
    pub fn download_progress(&self, percent: f64) -> Option<UpdateState> {
        let mut inner = self.lock();
        let previous = inner.state.download_percent.unwrap_or(0.0);
        if inner.state.status != UpdateStatus::Downloading || percent.floor() <= previous.floor() {
            return None;
        }
        inner.state.download_percent = Some(percent);
        Some(inner.state.clone())
    }

    pub fn finish_download(&self, result: Result<Vec<u8>, String>) -> UpdateActionResult {
        let mut inner = self.lock();
        inner.state.download_percent = None;
        let completed = match result {
            Ok(bytes) => {
                inner.state.status = UpdateStatus::Downloaded;
                inner.state.downloaded_version = inner.state.available_version.clone();
                inner.downloaded = Some(Arc::new(bytes));
                true
            }
            Err(error) => {
                fail(&mut inner.state, UpdateErrorContext::Download, error, true);
                false
            }
        };
        UpdateActionResult {
            accepted: true,
            completed,
            state: inner.state.clone(),
        }
    }

    /// Stops the local server, then installs the downloaded update. With `expected_version`,
    /// installs only that build. If the install fails, the server starts again.
    pub fn install(
        &self,
        expected_version: Option<&str>,
        stop_server: impl FnOnce(),
        restart_server: impl FnOnce(),
    ) -> UpdateActionResult {
        let mut inner = self.lock();
        let ready = inner.offer.clone().zip(inner.downloaded.clone());
        let Some((update, bytes)) = ready.filter(|(update, _)| {
            expected_version.is_none_or(|expected| expected == update.version())
        }) else {
            return refused(&inner.state);
        };
        stop_server();
        let completed = match update.install(&bytes) {
            Ok(()) => true,
            Err(error) => {
                restart_server();
                fail(&mut inner.state, UpdateErrorContext::Install, error, true);
                false
            }
        };
        UpdateActionResult {
            accepted: true,
            completed,
            state: inner.state.clone(),
        }
    }
}

fn fail(state: &mut UpdateState, context: UpdateErrorContext, message: String, can_retry: bool) {
    state.status = UpdateStatus::Error;
    state.error_context = Some(context);
    state.message = Some(message);
    state.can_retry = can_retry;
}

fn refused(state: &UpdateState) -> UpdateActionResult {
    UpdateActionResult {
        accepted: false,
        completed: false,
        state: state.clone(),
    }
}

/// Why an update the feed offers is not offered to the user. The update must open a home at this
/// build's migration: it opens (or migrates) homes from `ferrumMigration` up to
/// `ferrumDatabaseMigration`, which an older feed leaves out.
fn refusal(update: &impl PendingUpdate) -> Option<String> {
    let version = update.version();
    let Some(oldest) = update.ferrum_migration() else {
        return Some(format!(
            "Update {version} does not state its database migration, so it is not offered."
        ));
    };
    if oldest > PINNED_MIGRATION {
        return Some(format!(
            "Update {version} needs database migration {oldest}, past the {PINNED_MIGRATION} \
             this build is pinned to, so it is not offered."
        ));
    }
    match update.ferrum_database_migration() {
        Some(newest) if newest < PINNED_MIGRATION => Some(format!(
            "Update {version} opens databases up to migration {newest}, older than the \
             {PINNED_MIGRATION} this build is pinned to, so it is not offered."
        )),
        _ => None,
    }
}

fn migration_field(update: &tauri_plugin_updater::Update, field: &str) -> Option<u32> {
    let migration = update.raw_json.get(field)?.as_u64()?;
    u32::try_from(migration).ok()
}

impl PendingUpdate for tauri_plugin_updater::Update {
    fn version(&self) -> &str {
        &self.version
    }

    fn ferrum_migration(&self) -> Option<u32> {
        migration_field(self, FERRUM_MIGRATION_FIELD)
    }

    fn ferrum_database_migration(&self) -> Option<u32> {
        migration_field(self, FERRUM_DATABASE_MIGRATION_FIELD)
    }

    fn install(&self, bytes: &[u8]) -> Result<(), String> {
        tauri_plugin_updater::Update::install(self, bytes).map_err(|error| error.to_string())
    }
}

pub type AppUpdates = Updates<tauri_plugin_updater::Update>;

/// Why this build cannot update itself: a development build, or one made without the
/// updater's public key (see `docs/developer/releases.md`).
pub fn availability(app: &tauri::App) -> Result<(), String> {
    if tauri::is_dev() {
        return Err("Development builds do not update themselves.".to_string());
    }
    let pubkey = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if pubkey.trim().is_empty() {
        return Err(format!(
            "This build of {} was made without an update signing key, so it cannot update itself.",
            crate::brand::BRAND_NAME
        ));
    }
    Ok(())
}

fn publish(app: &AppHandle, state: &UpdateState) {
    if let Err(error) = app.emit_to(
        EventTarget::webview(MAIN_WEBVIEW),
        UPDATE_STATE_EVENT,
        state,
    ) {
        log::warn!("Could not send the update state to the main webview: {error}");
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_update_state(updates: State<'_, AppUpdates>) -> Result<UpdateState, String> {
    Ok(updates.state())
}

/// `minimum_version` belongs to switching tracks, which needs a second channel.
#[tauri::command]
#[specta::specta]
pub async fn set_update_channel(
    updates: State<'_, AppUpdates>,
    channel: UpdateChannel,
    minimum_version: Option<String>,
) -> Result<UpdateState, String> {
    let _ = minimum_version;
    updates.set_channel(channel)
}

#[tauri::command]
#[specta::specta]
pub async fn check_for_update(app: AppHandle) -> Result<UpdateCheckResult, String> {
    let updates = app.state::<AppUpdates>();
    let Some(checking) = updates.begin_check() else {
        return Ok(UpdateCheckResult {
            checked: false,
            state: updates.state(),
        });
    };
    publish(&app, &checking);
    let found = match app.updater() {
        Ok(updater) => updater.check().await.map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    let checked = updates.finish_check(found, &now());
    publish(&app, &checked.state);
    Ok(checked)
}

#[tauri::command]
#[specta::specta]
pub async fn download_update(app: AppHandle) -> Result<UpdateActionResult, String> {
    let updates = app.state::<AppUpdates>();
    let update = match updates.begin_download() {
        Ok(update) => update,
        Err(refused) => return Ok(*refused),
    };
    publish(&app, &updates.state());
    let mut received: u64 = 0;
    let downloaded = update
        .download(
            |chunk, total| {
                received += chunk as u64;
                let Some(total) = total.filter(|total| *total > 0) else {
                    return;
                };
                let percent = (received as f64 / total as f64 * 100.0).min(100.0);
                if let Some(state) = updates.download_progress(percent) {
                    publish(&app, &state);
                }
            },
            || {},
        )
        .await
        .map_err(|error| error.to_string());
    let result = updates.finish_download(downloaded);
    publish(&app, &result.state);
    Ok(result)
}

/// The UI asks the user before it calls this, since running turns are interrupted.
#[tauri::command]
#[specta::specta]
pub async fn install_update(
    app: AppHandle,
    expected_version: Option<String>,
) -> Result<UpdateActionResult, String> {
    let handle = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let environment = handle.state::<LocalEnvironment>();
        handle.state::<AppUpdates>().install(
            expected_version.as_deref(),
            || environment.stop(),
            || {
                if handle
                    .state::<SnapshotState>()
                    .get()
                    .local_environment_enabled
                {
                    if let Some(server) = start_sidecar(&handle) {
                        environment.running(server);
                    }
                }
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?;
    publish(&app, &result.state);
    if result.completed {
        app.restart();
    }
    Ok(result)
}
