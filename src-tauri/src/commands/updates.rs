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
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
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
/// The fixed release whose `latest.json` the Beta channel reads: `releases/latest` skips
/// prereleases. The release workflow publishes each prerelease's feed there (`BETA_FEED_TAG`).
pub const BETA_FEED_TAG: &str = "updater-beta";
/// The file in the data folder that keeps the chosen update channel.
pub const UPDATE_CHANNEL_FILE: &str = "update-channel";

/// The Beta channel's feed, beside the stable one that `tauri.conf.json` names.
pub fn beta_feed_url() -> String {
    format!(
        "{}/releases/download/{BETA_FEED_TAG}/latest.json",
        crate::brand::REPOSITORY_URL
    )
}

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

/// `latest` is Stable. `nightly` is the wire name, kept from the UI's contract, of the Beta channel:
/// prerelease builds as well as stable ones, whichever is newer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    Latest,
    Nightly,
}

impl UpdateChannel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Latest => "latest",
            Self::Nightly => "nightly",
        }
    }

    /// The saved channel; Stable when nothing, or nothing readable, is saved.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) if raw.trim() == Self::Nightly.as_str() => Self::Nightly,
            _ => Self::Latest,
        }
    }

    fn save(self, path: &Path) -> Result<(), String> {
        let failed = |error: std::io::Error| format!("Could not save the update channel: {error}");
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory).map_err(failed)?;
        }
        std::fs::write(path, self.as_str()).map_err(failed)
    }
}

/// The update to offer on the Beta channel: the newer of the stable and the Beta feed's. A feed
/// that fails is passed over while the other answers; with both failing, the Beta error is kept.
pub fn newer_update<U: PendingUpdate>(
    stable: Result<Option<U>, String>,
    beta: Result<Option<U>, String>,
) -> Result<Option<U>, String> {
    match (stable, beta) {
        (Ok(Some(stable)), Ok(Some(beta))) => {
            let newer = match (
                semver::Version::parse(stable.version()),
                semver::Version::parse(beta.version()),
            ) {
                (Ok(stable_version), Ok(beta_version)) if stable_version > beta_version => stable,
                _ => beta,
            };
            Ok(Some(newer))
        }
        (Ok(found), Ok(None)) | (Ok(None), Ok(found)) => Ok(found),
        (Ok(found), Err(_)) | (Err(_), Ok(found)) => Ok(found),
        (Err(_), Err(error)) => Err(error),
    }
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
    fn release_summary(&self) -> Option<&serde_json::Value>;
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

/// The feed contains a summary for this release only. Older feeds used
/// `notes` for installation instructions, which do not belong in this list.
fn release_note(update: &impl PendingUpdate) -> Option<UpdateReleaseNote> {
    let summary = update.release_summary()?;
    let version = summary.get("version")?.as_str()?;
    if version != update.version() {
        return None;
    }
    let items: Vec<_> = summary
        .get("items")?
        .as_array()?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(12)
        .map(|s| s.chars().take(240).collect::<String>())
        .collect();
    if items.is_empty() {
        return None;
    }
    let total_items = summary
        .get("totalItems")
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or_default()
        .max(items.len() as u32);
    Some(UpdateReleaseNote {
        version: version.to_owned(),
        items,
        total_items,
    })
}

struct Inner<U> {
    generation: u64,
    state: UpdateState,
    offer: Option<Arc<U>>,
    downloaded: Option<Arc<Vec<u8>>>,
}

pub struct Updates<U> {
    inner: Mutex<Inner<U>>,
    /// Where the chosen channel is saved; none in tests that do not save it.
    channel_file: Option<PathBuf>,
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
                generation: 0,
                state,
                offer: None,
                downloaded: None,
            }),
            channel_file: None,
        }
    }

    /// Reads the saved channel from `path`, and saves each new choice there.
    pub fn saved_at(mut self, path: PathBuf) -> Self {
        self.lock().state.channel = UpdateChannel::load(&path);
        self.channel_file = Some(path);
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner<U>> {
        self.inner.lock().expect("update state lock")
    }

    pub fn state(&self) -> UpdateState {
        self.lock().state.clone()
    }

    pub fn channel(&self) -> UpdateChannel {
        self.lock().state.channel
    }

    /// Saves the channel. An update found on the old channel is dropped, so the next check reads
    /// the new feed; a download already under way or finished is kept.
    pub fn set_channel(&self, channel: UpdateChannel) -> Result<UpdateState, String> {
        let mut inner = self.lock();
        if inner.state.channel == channel {
            return Ok(inner.state.clone());
        }
        if let Some(path) = &self.channel_file {
            channel.save(path)?;
        }
        inner.generation += 1;
        inner.state.channel = channel;
        if inner.downloaded.is_none()
            && matches!(
                inner.state.status,
                UpdateStatus::Available
                    | UpdateStatus::UpToDate
                    | UpdateStatus::Error
                    | UpdateStatus::Checking
            )
        {
            inner.offer = None;
            inner.state.release_notes.clear();
            inner.state.available_version = None;
            inner.state.status = UpdateStatus::Idle;
            inner.state.message = None;
            inner.state.error_context = None;
        }
        Ok(inner.state.clone())
    }

    /// Marks a check as started; `None` when the updater is off, busy, or holds a download.
    pub fn begin_check(&self) -> Option<(u64, UpdateState)> {
        let mut inner = self.lock();
        let busy = matches!(
            inner.state.status,
            UpdateStatus::Disabled
                | UpdateStatus::Checking
                | UpdateStatus::Downloading
                | UpdateStatus::Downloaded
        );
        if busy || inner.downloaded.is_some() {
            return None;
        }
        inner.state.status = UpdateStatus::Checking;
        inner.state.message = None;
        inner.state.error_context = None;
        Some((inner.generation, inner.state.clone()))
    }

    pub fn finish_check(
        &self,
        generation: u64,
        result: Result<Option<U>, String>,
        now: &str,
    ) -> UpdateCheckResult {
        let mut inner = self.lock();
        if generation != inner.generation {
            return UpdateCheckResult {
                checked: false,
                state: inner.state.clone(),
            };
        }
        inner.offer = None;
        inner.state.release_notes.clear();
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
                    inner.state.release_notes.extend(release_note(&update));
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
                inner.state.can_retry = false;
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

    fn release_summary(&self) -> Option<&serde_json::Value> {
        self.raw_json.get("releaseSummary")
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

/// `minimum_version` belongs to Electron's guarded track switch, which Not3 does not do: Beta and
/// Stable share one database track, and the feed's migration fields guard each update.
#[tauri::command]
#[specta::specta]
pub async fn set_update_channel(
    app: AppHandle,
    updates: State<'_, AppUpdates>,
    channel: UpdateChannel,
    minimum_version: Option<String>,
) -> Result<UpdateState, String> {
    let _ = minimum_version;
    let changed = updates.channel() != channel;
    let state = updates.set_channel(channel)?;
    publish(&app, &state);
    if changed && state.enabled {
        return check_for_update(app).await.map(|result| result.state);
    }
    Ok(state)
}

const STARTUP_DELAY: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Some desktop platforms never emit a resume event. A missed timer tick
/// detects suspend there as well, even when the monotonic clock was paused.
struct DiscoverySchedule {
    last_tick: SystemTime,
    next_check: SystemTime,
}

impl DiscoverySchedule {
    fn new(now: SystemTime) -> Self {
        Self {
            last_tick: now,
            next_check: now + STARTUP_DELAY,
        }
    }

    fn tick(&mut self, now: SystemTime) -> bool {
        let gap = now.duration_since(self.last_tick);
        self.last_tick = now;
        if now < self.next_check && gap.is_ok_and(|elapsed| elapsed < STARTUP_DELAY * 2) {
            return false;
        }
        self.next_check = now + POLL_INTERVAL;
        true
    }
}

pub(crate) fn start_discovery(app: &AppHandle) {
    if !app.state::<AppUpdates>().state().enabled {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut schedule = DiscoverySchedule::new(SystemTime::now());
        loop {
            tokio::time::sleep(STARTUP_DELAY).await;
            if schedule.tick(SystemTime::now()) {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = check_for_update(app).await;
                });
            }
        }
    });
}

/// Checks one feed: `tauri.conf.json`'s stable endpoint, or `endpoint`.
async fn check_feed(
    app: &AppHandle,
    endpoint: Option<String>,
) -> Result<Option<tauri_plugin_updater::Update>, String> {
    let mut builder = app.updater_builder();
    if let Some(endpoint) = endpoint {
        let url = endpoint
            .parse::<tauri::Url>()
            .map_err(|error| format!("Invalid update feed {endpoint}: {error}"))?;
        builder = builder
            .endpoints(vec![url])
            .map_err(|error| error.to_string())?;
    }
    let updater = builder.build().map_err(|error| error.to_string())?;
    updater.check().await.map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn check_for_update(app: AppHandle) -> Result<UpdateCheckResult, String> {
    let updates = app.state::<AppUpdates>();
    let Some((generation, checking)) = updates.begin_check() else {
        return Ok(UpdateCheckResult {
            checked: false,
            state: updates.state(),
        });
    };
    publish(&app, &checking);
    let stable = check_feed(&app, None).await;
    let found = match checking.channel {
        UpdateChannel::Latest => stable,
        UpdateChannel::Nightly => {
            newer_update(stable, check_feed(&app, Some(beta_feed_url())).await)
        }
    };
    let checked = updates.finish_check(generation, found, &now());
    if checked.checked {
        publish(&app, &checked.state);
    }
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
