//! The preview browser for the user's own browsing. Each tab is a child webview of the main
//! window, labelled `preview-<n>`. Agent automation never runs here: it drives Ferrum's
//! headless Chromium.
//!
//! Preview pages are untrusted. No capability names a `preview-` label, app commands answer
//! only registered application webviews, the bridge's initialization script is never
//! attached, and navigation stays on http(s). The element-pick message on `not3-preview://`
//! (`scheme`) is a page's one way back to the app.

pub mod artifacts;
pub mod scheme;
#[cfg(test)]
mod tests;
pub mod webview;

use crate::snapshot::MAIN_WEBVIEW;
use crate::utils::now;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::Url;
use tokio::sync::oneshot;

pub const LABEL_PREFIX: &str = "preview-";
pub const STATE_EVENT: &str = "preview-state-change";
pub const POINTER_EVENT: &str = "preview-pointer-event";
pub const OPEN_LINK_EVENT: &str = "preview-open-link";
pub const FIND_RESULT_EVENT: &str = "preview-find-result";

pub fn pip_label(label: &str) -> String {
    format!("{label}-pip")
}

/// On Windows the app's own protocols are `http://<scheme>.localhost`; a page never loads them.
const APP_PROTOCOL_HOSTS: [&str; 4] = [
    "tauri.localhost",
    "ipc.localhost",
    "asset.localhost",
    "not3-preview.localhost",
];

/// Electron's zoom levels, as the fork's preview manager steps through them.
const ZOOM_LEVELS: [f64; 17] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
];
const ZOOM_EPSILON: f64 = 0.001;

/// A rect in the main page's CSS pixels.
#[derive(Clone, Debug, PartialEq, Deserialize, specta::Type)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Bounds {
    fn scaled(&self, factor: f64) -> Self {
        Self {
            x: self.x * factor,
            y: self.y * factor,
            width: self.width * factor,
            height: self.height * factor,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum ColorScheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default)]
pub struct TabDefaults {
    pub zoom_factor: Option<f64>,
    pub color_scheme: Option<ColorScheme>,
    pub incognito: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PipOptions {
    pub tab_id: String,
    pub url: Option<Url>,
    pub title: String,
    pub zoom_factor: f64,
    pub incognito: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ClearData {
    Cookies,
    Cache,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomDirection {
    In,
    Out,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WindowOpen {
    NewTab(Url),
    Drop,
}

/// What the preview needs from its webviews; `webview::TauriHost` drives real ones.
pub trait Host: Send + Sync {
    fn create(&self, label: &str, incognito: bool) -> Result<(), String>;
    fn close(&self, label: &str);
    /// `None` hides the webview.
    fn set_bounds(&self, label: &str, bounds: Option<Bounds>) -> Result<(), String>;
    fn open_pip(&self, label: &str, options: PipOptions) -> Result<(), String>;
    fn close_pip(&self, label: &str);
    fn navigate(&self, label: &str, url: Url) -> Result<(), String>;
    fn reload(&self, label: &str) -> Result<(), String>;
    fn eval(&self, label: &str, script: &str) -> Result<(), String>;
    fn eval_with_result(
        &self,
        label: &str,
        script: &str,
        done: Box<dyn FnOnce(String) + Send>,
    ) -> Result<(), String>;
    fn set_zoom(&self, label: &str, factor: f64) -> Result<(), String>;
    fn open_devtools(&self, label: &str);
    fn clear_data(&self, data: ClearData) -> Result<(), String>;
    /// Sends an event to the main webview only.
    fn emit(&self, event: &str, payload: serde_json::Value);
}

/// Where a preview page may go: http(s) pages, and the blank documents frames start from.
pub fn allows_navigation(url: &Url) -> bool {
    match url.scheme() {
        "http" | "https" => !url
            .host_str()
            .is_some_and(|host| APP_PROTOCOL_HOSTS.contains(&host)),
        "about" => matches!(url.path(), "blank" | "srcdoc"),
        _ => false,
    }
}

/// `window.open` and `target=_blank` open a web page as a new preview tab, as the fork's
/// `previewWindowOpenAction` does; any other scheme is dropped, so no OS handler ever runs.
pub fn window_open(url: &Url) -> WindowOpen {
    if matches!(url.scheme(), "http" | "https") && allows_navigation(url) {
        WindowOpen::NewTab(url.clone())
    } else {
        WindowOpen::Drop
    }
}

pub fn next_zoom_level(current: f64, direction: ZoomDirection) -> f64 {
    let step = ZOOM_LEVELS
        .iter()
        .position(|level| (level - current).abs() < ZOOM_EPSILON || *level > current)
        .map_or(ZOOM_LEVELS.len() - 1, |index| {
            if (ZOOM_LEVELS[index] - current).abs() < ZOOM_EPSILON {
                index
            } else {
                index.saturating_sub(1)
            }
        });
    match direction {
        ZoomDirection::In => ZOOM_LEVELS[(step + 1).min(ZOOM_LEVELS.len() - 1)],
        ZoomDirection::Out => ZOOM_LEVELS[step.saturating_sub(1)],
    }
}

/// Back and forward from the pages a tab loaded; the system webview does not report them.
/// One history serves both the inline and picture-in-picture surfaces: stepping navigates the
/// active surface to the stored URL, so neither surface's independent webview history matters.
/// In-page `pushState` changes load no page, so they are not counted.
#[derive(Debug, Default)]
pub struct History {
    entries: Vec<String>,
    index: usize,
}

impl History {
    pub fn committed(&mut self, url: &str) {
        if self.entries.get(self.index).is_some_and(|page| page == url) {
            return;
        }
        self.entries.truncate(self.index + 1);
        self.entries.push(url.to_string());
        self.index = self.entries.len() - 1;
    }

    pub fn back_target(&mut self) -> Option<String> {
        if !self.can_go_back() {
            return None;
        }
        self.index -= 1;
        self.entries.get(self.index).cloned()
    }

    pub fn forward_target(&mut self) -> Option<String> {
        if !self.can_go_forward() {
            return None;
        }
        self.index += 1;
        self.entries.get(self.index).cloned()
    }

    fn restore_index(&mut self, index: usize) {
        self.index = index.min(self.entries.len().saturating_sub(1));
    }

    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind")]
enum NavStatus {
    Idle,
    Loading { url: String, title: String },
    Success { url: String, title: String },
}

/// `DesktopPreviewTabState` in `packages/contracts/src/ipc.ts`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TabState {
    tab_id: String,
    web_contents_id: Option<u64>,
    nav_status: NavStatus,
    can_go_back: bool,
    can_go_forward: bool,
    zoom_factor: f64,
    picture_in_picture: bool,
    color_scheme: ColorScheme,
    audio_muted: bool,
    audible: bool,
    controller: &'static str,
    capturing: bool,
    updated_at: String,
}

#[derive(Debug, Default)]
struct Find {
    text: String,
    ordinal: u64,
}

/// A per-surface token bucket for page-reported pointer messages. The page script's own throttle
/// is only courtesy; this is the native bound on traffic reaching the main UI. Coordinates remain
/// display-only page reports, never trusted input.
const POINTER_BURST: u32 = 4;
const POINTER_REFILL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Debug)]
struct PointerGate {
    surface: Option<String>,
    tokens: u32,
    last_refill: Option<Instant>,
}

impl Default for PointerGate {
    fn default() -> Self {
        Self {
            surface: None,
            tokens: POINTER_BURST,
            last_refill: None,
        }
    }
}

impl PointerGate {
    fn allow(&mut self, surface: &str, now: Instant) -> bool {
        if self.surface.as_deref() != Some(surface) {
            self.surface = Some(surface.to_string());
            self.tokens = POINTER_BURST;
            self.last_refill = Some(now);
        } else if let Some(last) = self.last_refill {
            let refills = (now.saturating_duration_since(last).as_millis()
                / POINTER_REFILL_INTERVAL.as_millis())
            .min(POINTER_BURST as u128) as u32;
            if refills > 0 {
                self.tokens = (self.tokens + refills).min(POINTER_BURST);
                self.last_refill = Some(now);
            }
        } else {
            self.last_refill = Some(now);
        }
        if self.tokens == 0 {
            return false;
        }
        self.tokens -= 1;
        true
    }
}

struct Tab {
    label: String,
    id: u64,
    incognito: bool,
    bounds: Option<Bounds>,
    picture_in_picture: bool,
    inline_url: Option<String>,
    history: History,
    url: Option<String>,
    title: String,
    loading: bool,
    zoom_factor: f64,
    color_scheme: ColorScheme,
    audio_muted: bool,
    find: Find,
    pick: Option<oneshot::Sender<Option<serde_json::Value>>>,
    pointer_gate: PointerGate,
}

impl Tab {
    fn state(&self, tab_id: &str) -> TabState {
        let nav_status = match &self.url {
            None => NavStatus::Idle,
            Some(url) => {
                let (url, title) = (url.clone(), self.title.clone());
                if self.loading {
                    NavStatus::Loading { url, title }
                } else {
                    NavStatus::Success { url, title }
                }
            }
        };
        TabState {
            tab_id: tab_id.to_string(),
            web_contents_id: Some(self.id),
            nav_status,
            can_go_back: self.history.can_go_back(),
            can_go_forward: self.history.can_go_forward(),
            zoom_factor: self.zoom_factor,
            picture_in_picture: self.picture_in_picture,
            color_scheme: self.color_scheme,
            audio_muted: self.audio_muted,
            audible: false,
            controller: "human",
            capturing: false,
            updated_at: now(),
        }
    }

    fn active_label(&self) -> String {
        if self.picture_in_picture {
            pip_label(&self.label)
        } else {
            self.label.clone()
        }
    }
}

fn unknown_tab(tab_id: &str) -> String {
    format!("Preview tab {tab_id} does not exist.")
}

#[derive(Default)]
struct Tabs {
    next_id: u64,
    pointer_sequence: u64,
    by_id: BTreeMap<String, Tab>,
}

impl Tabs {
    fn by_surface_label(&mut self, label: &str) -> Option<(&String, &mut Tab, bool)> {
        self.by_id.iter_mut().find_map(|(id, tab)| {
            if tab.label == label {
                Some((id, tab, false))
            } else if tab.picture_in_picture && pip_label(&tab.label) == label {
                Some((id, tab, true))
            } else {
                None
            }
        })
    }
}

/// Builds the annotation the UI attaches to the composer, from the page's pick and the URL
/// the shell itself loaded.
fn annotation(tab: &Tab, picked: scheme::Picked) -> serde_json::Value {
    let page_url = tab.url.clone().unwrap_or_default();
    let page_title = (!tab.title.is_empty()).then(|| tab.title.clone());
    let created_at = now();
    let id = format!(
        "annotation-{}-{}",
        tab.id,
        chrono::Utc::now().timestamp_millis()
    );
    let scheme::Picked { element, rect } = picked;
    json!({
        "submission": "attach",
        "annotation": {
            "id": id,
            "pageUrl": page_url,
            "pageTitle": page_title,
            "comment": "",
            "elements": [{
                "id": format!("{id}-element"),
                "element": {
                    "pageUrl": page_url,
                    "pageTitle": page_title,
                    "tagName": element.tag_name,
                    "selector": element.selector,
                    "htmlPreview": element.html_preview,
                    "componentName": element.component_name,
                    "source": null,
                    "stack": [],
                    "styles": element.styles,
                    "pickedAt": created_at,
                },
                "rect": rect,
            }],
            "regions": [],
            "strokes": [],
            "styleChanges": [],
            "screenshot": null,
            "createdAt": created_at,
        },
    })
}

/// The 1-based match a find step lands on; 0 when nothing matches.
fn next_match(matches: u64, current: u64, forward: bool) -> u64 {
    match (matches, current) {
        (0, _) => 0,
        (_, 0) => 1,
        (count, current) if forward => current % count + 1,
        (count, current) => (current + count - 2) % count + 1,
    }
}

/// Every preview tab of the main window.
pub struct Preview<H: Host> {
    host: Arc<H>,
    tabs: Arc<Mutex<Tabs>>,
}

impl<H: Host + 'static> Preview<H> {
    pub fn new(host: H) -> Self {
        Self {
            host: Arc::new(host),
            tabs: Arc::default(),
        }
    }

    #[cfg(test)]
    pub fn host(&self) -> &H {
        &self.host
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Tabs> {
        self.tabs.lock().expect("preview tabs lock")
    }

    #[cfg(test)]
    pub fn label_of(&self, tab_id: &str) -> Option<String> {
        self.lock().by_id.get(tab_id).map(|tab| tab.label.clone())
    }

    fn target_label(&self, tab_id: &str) -> Result<String, String> {
        self.lock()
            .by_id
            .get(tab_id)
            .map(Tab::active_label)
            .ok_or_else(|| unknown_tab(tab_id))
    }

    pub fn is_audio_muted(&self, tab_id: &str) -> bool {
        self.lock()
            .by_id
            .get(tab_id)
            .is_some_and(|tab| tab.audio_muted)
    }

    fn publish(&self, tab_id: &str, state: TabState) {
        self.host
            .emit(STATE_EVENT, json!({ "tabId": tab_id, "state": state }));
    }

    /// Changes a tab and reports its new state; `None` when the tab is gone.
    fn update<T>(&self, tab_id: &str, change: impl FnOnce(&mut Tab) -> T) -> Option<T> {
        let (result, state) = {
            let mut tabs = self.lock();
            let tab = tabs.by_id.get_mut(tab_id)?;
            let result = change(tab);
            (result, tab.state(tab_id))
        };
        self.publish(tab_id, state);
        Some(result)
    }

    /// Creating a tab that exists keeps it.
    pub fn create_tab(&self, tab_id: &str, defaults: TabDefaults) -> Result<(), String> {
        let (label, id) = {
            let mut tabs = self.lock();
            if tabs.by_id.contains_key(tab_id) {
                return Ok(());
            }
            tabs.next_id += 1;
            (format!("{LABEL_PREFIX}{}", tabs.next_id), tabs.next_id)
        };
        self.host.create(&label, defaults.incognito)?;
        let zoom_factor = defaults.zoom_factor.unwrap_or(1.0);
        if (zoom_factor - 1.0).abs() > ZOOM_EPSILON {
            self.host.set_zoom(&label, zoom_factor)?;
        }
        let tab = Tab {
            label,
            id,
            incognito: defaults.incognito,
            bounds: None,
            picture_in_picture: false,
            inline_url: None,
            history: History::default(),
            url: None,
            title: String::new(),
            loading: false,
            zoom_factor,
            color_scheme: defaults.color_scheme.unwrap_or_default(),
            audio_muted: false,
            find: Find::default(),
            pick: None,
            pointer_gate: PointerGate::default(),
        };
        let state = tab.state(tab_id);
        self.lock().by_id.insert(tab_id.to_string(), tab);
        self.publish(tab_id, state);
        Ok(())
    }

    pub fn close_tab(&self, tab_id: &str) {
        let Some(tab) = self.lock().by_id.remove(tab_id) else {
            return;
        };
        if let Some(pick) = tab.pick {
            let _ = pick.send(None);
        }
        self.host.close_pip(&tab.label);
        self.host.close(&tab.label);
    }

    /// `zoom` is the main page's zoom factor: the rect is in its CSS pixels.
    pub fn set_bounds(
        &self,
        tab_id: &str,
        bounds: Option<Bounds>,
        zoom: f64,
    ) -> Result<(), String> {
        let scaled = bounds.map(|bounds| bounds.scaled(zoom));
        let (label, picture_in_picture) = {
            let mut tabs = self.lock();
            let tab = tabs
                .by_id
                .get_mut(tab_id)
                .ok_or_else(|| unknown_tab(tab_id))?;
            tab.bounds = scaled.clone();
            (tab.label.clone(), tab.picture_in_picture)
        };
        if picture_in_picture {
            return self.host.set_bounds(&label, None);
        }
        self.host.set_bounds(&label, scaled)
    }

    pub fn open_pip(&self, tab_id: &str) -> Result<(), String> {
        let (label, options, already_pip, bounds, cancelled_pick) = {
            let mut tabs = self.lock();
            let tab = tabs
                .by_id
                .get_mut(tab_id)
                .ok_or_else(|| unknown_tab(tab_id))?;
            let already_pip = tab.picture_in_picture;
            let cancelled_pick = if already_pip {
                false
            } else if let Some(pick) = tab.pick.take() {
                let _ = pick.send(None);
                true
            } else {
                false
            };
            tab.picture_in_picture = true;
            let url = tab
                .url
                .as_deref()
                .and_then(|raw| Url::parse(raw).ok())
                .filter(allows_navigation);
            let options = PipOptions {
                tab_id: tab_id.to_string(),
                url,
                title: tab.title.clone(),
                zoom_factor: tab.zoom_factor,
                incognito: tab.incognito,
            };
            (
                tab.label.clone(),
                options,
                already_pip,
                tab.bounds.clone(),
                cancelled_pick,
            )
        };

        let rollback = || {
            let (restore_bounds, restore_muted) = {
                let mut tabs = self.lock();
                if let Some(tab) = tabs.by_id.get_mut(tab_id) {
                    tab.picture_in_picture = already_pip;
                    (tab.bounds.clone(), tab.audio_muted)
                } else {
                    (bounds.clone(), false)
                }
            };
            if !already_pip {
                let _ = self.host.eval(
                    &label,
                    &format!("window.{PAGE_API}?.setMuted({restore_muted})"),
                );
                if let Some(bounds) = restore_bounds {
                    let _ = self.host.set_bounds(&label, Some(bounds));
                }
            }
        };

        if cancelled_pick {
            let _ = self
                .host
                .eval(&label, &format!("window.{PAGE_API}?.cancelPick()"));
        }
        if let Err(error) = self.host.set_bounds(&label, None) {
            rollback();
            return Err(error);
        }
        if !already_pip {
            let _ = self
                .host
                .eval(&label, &format!("window.{PAGE_API}?.setMuted(true)"));
        }
        if let Err(error) = self.host.open_pip(&label, options) {
            rollback();
            return Err(error);
        }

        let post = {
            let tabs = self.lock();
            tabs.by_id
                .get(tab_id)
                .map(|tab| (tab.audio_muted, tab.state(tab_id)))
        };
        let Some((audio_muted, state)) = post else {
            self.host.close_pip(&label);
            return Err(unknown_tab(tab_id));
        };
        if audio_muted {
            let _ = self.host.eval(
                &pip_label(&label),
                &format!("window.{PAGE_API}?.setMuted(true)"),
            );
        }
        if !already_pip {
            self.publish(tab_id, state);
        }
        Ok(())
    }

    pub fn close_pip(&self, tab_id: &str) -> Result<(), String> {
        self.restore_from_pip(tab_id, true)
    }

    pub fn on_pip_closed(&self, tab_id: &str) {
        let _ = self.restore_from_pip(tab_id, false);
    }

    fn restore_from_pip(&self, tab_id: &str, close_window: bool) -> Result<(), String> {
        let (label, was_pip, bounds, audio_muted, sync_url, state, cancelled_pick) = {
            let mut tabs = self.lock();
            let Some(tab) = tabs.by_id.get_mut(tab_id) else {
                return Ok(());
            };
            let was_pip = tab.picture_in_picture;
            let cancelled_pick = if was_pip {
                if let Some(pick) = tab.pick.take() {
                    let _ = pick.send(None);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            let sync_url = (was_pip && tab.url != tab.inline_url)
                .then(|| {
                    tab.url
                        .as_deref()
                        .and_then(|raw| Url::parse(raw).ok())
                        .filter(allows_navigation)
                })
                .flatten();
            tab.picture_in_picture = false;
            (
                tab.label.clone(),
                was_pip,
                tab.bounds.clone(),
                tab.audio_muted,
                sync_url,
                was_pip.then(|| tab.state(tab_id)),
                cancelled_pick,
            )
        };
        if cancelled_pick {
            let _ = self.host.eval(
                &pip_label(&label),
                &format!("window.{PAGE_API}?.cancelPick()"),
            );
        }
        if close_window {
            self.host.close_pip(&label);
        }
        if !was_pip {
            return Ok(());
        }
        if let Some(url) = sync_url {
            let _ = self.host.navigate(&label, url);
        }
        let _ = self.host.eval(
            &label,
            &format!("window.{PAGE_API}?.setMuted({audio_muted})"),
        );
        let bounds_result = match bounds {
            Some(bounds) => self.host.set_bounds(&label, Some(bounds)),
            None => Ok(()),
        };
        if let Some(state) = state {
            self.publish(tab_id, state);
        }
        bounds_result
    }

    pub fn navigate(&self, tab_id: &str, url: &str) -> Result<(), String> {
        let label = self.target_label(tab_id)?;
        let url = Url::parse(url)
            .ok()
            .filter(allows_navigation)
            .ok_or_else(|| "Preview tabs open only http and https pages.".to_string())?;
        self.host.navigate(&label, url)
    }

    pub fn go_back(&self, tab_id: &str) -> Result<(), String> {
        self.step(tab_id, History::back_target)
    }

    pub fn go_forward(&self, tab_id: &str) -> Result<(), String> {
        self.step(tab_id, History::forward_target)
    }

    fn step(&self, tab_id: &str, step: fn(&mut History) -> Option<String>) -> Result<(), String> {
        let (label, target, previous_index) = {
            let mut tabs = self.lock();
            let tab = tabs
                .by_id
                .get_mut(tab_id)
                .ok_or_else(|| unknown_tab(tab_id))?;
            let previous_index = tab.history.index;
            let Some(target) = step(&mut tab.history) else {
                return Ok(());
            };
            (tab.active_label(), target, previous_index)
        };
        let url = match Url::parse(&target).ok().filter(allows_navigation) {
            Some(url) => url,
            None => {
                self.restore_history_index(tab_id, previous_index);
                return Err(format!(
                    "Preview history entry is not an allowed URL: {target}"
                ));
            }
        };
        if let Err(error) = self.host.navigate(&label, url) {
            self.restore_history_index(tab_id, previous_index);
            return Err(error);
        }
        self.update(tab_id, |_| ());
        Ok(())
    }

    fn restore_history_index(&self, tab_id: &str, index: usize) {
        let mut tabs = self.lock();
        if let Some(tab) = tabs.by_id.get_mut(tab_id) {
            tab.history.restore_index(index);
        }
    }

    pub fn reload(&self, tab_id: &str) -> Result<(), String> {
        self.host.reload(&self.target_label(tab_id)?)
    }

    pub fn stop_loading(&self, tab_id: &str) -> Result<(), String> {
        self.host.eval(&self.target_label(tab_id)?, "window.stop()")
    }

    pub fn zoom(&self, tab_id: &str, factor: impl FnOnce(f64) -> f64) -> Result<(), String> {
        let (label, is_pip, current) = {
            let tabs = self.lock();
            let tab = tabs.by_id.get(tab_id).ok_or_else(|| unknown_tab(tab_id))?;
            (tab.label.clone(), tab.picture_in_picture, tab.zoom_factor)
        };
        let next = factor(current);
        if !next.is_finite() || next <= 0.0 {
            return Err(format!("Zoom factor {next} is out of range."));
        }
        self.host.set_zoom(&label, next)?;
        if is_pip {
            let _ = self.host.set_zoom(&pip_label(&label), next);
        }
        self.update(tab_id, |tab| tab.zoom_factor = next);
        Ok(())
    }

    /// The system webview cannot emulate `prefers-color-scheme` per page; the tab only records
    /// the choice so the UI shows it.
    pub fn set_color_scheme(&self, tab_id: &str, color_scheme: ColorScheme) -> Result<(), String> {
        self.update(tab_id, |tab| tab.color_scheme = color_scheme)
            .ok_or_else(|| unknown_tab(tab_id))
    }

    pub fn set_audio_muted(&self, tab_id: &str, muted: bool) -> Result<(), String> {
        let label = self.target_label(tab_id)?;
        self.host
            .eval(&label, &format!("window.{PAGE_API}?.setMuted({muted})"))?;
        self.update(tab_id, |tab| tab.audio_muted = muted);
        Ok(())
    }

    pub fn find_in_page(
        &self,
        tab_id: &str,
        text: &str,
        forward: bool,
        new_session: bool,
    ) -> Result<(), String> {
        let label = {
            let mut tabs = self.lock();
            let tab = tabs
                .by_id
                .get_mut(tab_id)
                .ok_or_else(|| unknown_tab(tab_id))?;
            if new_session || tab.find.text != text {
                tab.find = Find {
                    text: text.to_string(),
                    ordinal: 0,
                };
            }
            tab.active_label()
        };
        let quoted = serde_json::to_string(text).expect("a string serializes");
        let script = format!("window.{PAGE_API}?.find({quoted}, {forward}) ?? 0");
        let (tabs, host) = (Arc::clone(&self.tabs), Arc::clone(&self.host));
        let (tab_id, text) = (tab_id.to_string(), text.to_string());
        self.host.eval_with_result(
            &label,
            &script,
            Box::new(move |answer| {
                let matches = serde_json::from_str::<f64>(&answer).unwrap_or(0.0).max(0.0) as u64;
                let ordinal = {
                    let mut tabs = tabs.lock().expect("preview tabs lock");
                    let Some(tab) = tabs.by_id.get_mut(&tab_id) else {
                        return;
                    };
                    if tab.find.text != text {
                        return;
                    }
                    tab.find.ordinal = next_match(matches, tab.find.ordinal, forward);
                    tab.find.ordinal
                };
                host.emit(
                    FIND_RESULT_EVENT,
                    json!({ "tabId": tab_id, "activeMatchOrdinal": ordinal, "matches": matches }),
                );
            }),
        )
    }

    pub fn stop_find(&self, tab_id: &str) -> Result<(), String> {
        let label = {
            let mut tabs = self.lock();
            let tab = tabs
                .by_id
                .get_mut(tab_id)
                .ok_or_else(|| unknown_tab(tab_id))?;
            tab.find = Find::default();
            tab.active_label()
        };
        self.host
            .eval(&label, "window.getSelection()?.removeAllRanges()")
    }

    pub fn open_devtools(&self, tab_id: &str) -> Result<(), String> {
        self.host.open_devtools(&self.target_label(tab_id)?);
        Ok(())
    }

    pub fn clear_data(&self, data: ClearData) -> Result<(), String> {
        self.host.clear_data(data)
    }

    /// Asks the page for one element; `None` when the user cancels or the tab closes.
    pub async fn pick_element(&self, tab_id: &str) -> Result<Option<serde_json::Value>, String> {
        let (sender, receiver) = oneshot::channel();
        let label = {
            let mut tabs = self.lock();
            let tab = tabs
                .by_id
                .get_mut(tab_id)
                .ok_or_else(|| unknown_tab(tab_id))?;
            if let Some(earlier) = tab.pick.replace(sender) {
                let _ = earlier.send(None);
            }
            tab.active_label()
        };
        if let Err(error) = self
            .host
            .eval(&label, &format!("window.{PAGE_API}?.pick()"))
        {
            self.cancel_pick(tab_id);
            return Err(error);
        }
        Ok(receiver.await.unwrap_or(None))
    }

    #[cfg(test)]
    pub fn is_picking(&self, tab_id: &str) -> bool {
        self.lock()
            .by_id
            .get(tab_id)
            .is_some_and(|tab| tab.pick.is_some())
    }

    pub fn cancel_pick(&self, tab_id: &str) {
        let label = {
            let mut tabs = self.lock();
            let Some(tab) = tabs.by_id.get_mut(tab_id) else {
                return;
            };
            if let Some(pick) = tab.pick.take() {
                let _ = pick.send(None);
            }
            tab.active_label()
        };
        let _ = self
            .host
            .eval(&label, &format!("window.{PAGE_API}?.cancelPick()"));
    }

    /// A pick message from the page with this label; refused unless the active surface of a tab
    /// is picking.
    fn deliver_pick(&self, label: &str, message: scheme::PickMessage) -> scheme::PickStatus {
        let mut tabs = self.lock();
        let Some((_, tab, is_pip)) = tabs.by_surface_label(label) else {
            return scheme::PickStatus::Forbidden;
        };
        if is_pip != tab.picture_in_picture {
            return scheme::PickStatus::Forbidden;
        }
        let Some(pick) = tab.pick.take() else {
            return scheme::PickStatus::NotPicking;
        };
        let answer = match message {
            scheme::PickMessage::Picked(picked) => Some(annotation(tab, picked)),
            scheme::PickMessage::Cancelled => None,
            scheme::PickMessage::Pointer(_) => unreachable!("pointer messages use deliver_pointer"),
        };
        let _ = pick.send(answer);
        scheme::PickStatus::Accepted
    }

    fn deliver_pointer(&self, label: &str, pointer: scheme::Pointer) -> scheme::PickStatus {
        self.deliver_pointer_at(label, pointer, Instant::now())
    }

    fn deliver_pointer_at(
        &self,
        label: &str,
        pointer: scheme::Pointer,
        at: Instant,
    ) -> scheme::PickStatus {
        let (tab_id, sequence) = {
            let mut tabs = self.lock();
            let Some(tab_id) = tabs
                .by_surface_label(label)
                .filter(|(_, tab, is_pip)| *is_pip == tab.picture_in_picture)
                .map(|(tab_id, _, _)| tab_id.clone())
            else {
                return scheme::PickStatus::Forbidden;
            };
            let Some(tab) = tabs.by_id.get_mut(&tab_id) else {
                return scheme::PickStatus::Forbidden;
            };
            if !tab.pointer_gate.allow(label, at) {
                return scheme::PickStatus::RateLimited;
            }
            tabs.pointer_sequence += 1;
            (tab_id, tabs.pointer_sequence)
        };
        self.host.emit(
            POINTER_EVENT,
            json!({
                "tabId": tab_id,
                "phase": pointer.phase,
                "x": pointer.x,
                "y": pointer.y,
                "sequence": sequence,
                "createdAt": now(),
            }),
        );
        scheme::PickStatus::Accepted
    }

    pub fn window_opened(&self, label: &str, url: Url) {
        let WindowOpen::NewTab(url) = window_open(&url) else {
            log::info!("A preview page asked to open a non-web URL; dropped");
            return;
        };
        let tab_id = self
            .lock()
            .by_surface_label(label)
            .map(|(tab_id, _, _)| tab_id.clone());
        if let Some(tab_id) = tab_id {
            self.host.emit(
                OPEN_LINK_EVENT,
                json!({ "tabId": tab_id, "url": url.as_str(), "background": false }),
            );
        }
    }

    pub fn page_load(&self, label: &str, url: &Url, started: bool) {
        if url.scheme() == "about" {
            return;
        }
        let published = {
            let mut tabs = self.lock();
            tabs.by_surface_label(label)
                .and_then(|(tab_id, tab, is_pip)| {
                    // Only the active surface commits shared history; a hidden surface's load
                    // records its own URL for docking but cannot append or duplicate entries.
                    if !is_pip && started {
                        tab.inline_url = Some(url.to_string());
                    }
                    if is_pip != tab.picture_in_picture {
                        return None;
                    }
                    if started {
                        tab.history.committed(url.as_str());
                        if tab.url.as_deref() != Some(url.as_str()) {
                            tab.title.clear();
                        }
                        tab.find = Find::default();
                    }
                    tab.url = Some(url.to_string());
                    tab.loading = started;
                    Some((tab_id.clone(), tab.state(tab_id)))
                })
        };
        if let Some((tab_id, state)) = published {
            self.publish(&tab_id, state);
        }
    }

    pub fn title_changed(&self, label: &str, title: String) {
        let published = {
            let mut tabs = self.lock();
            tabs.by_surface_label(label)
                .and_then(|(tab_id, tab, is_pip)| {
                    if is_pip != tab.picture_in_picture {
                        return None;
                    }
                    tab.title = title;
                    Some((tab_id.clone(), tab.state(tab_id)))
                })
        };
        if let Some((tab_id, state)) = published {
            self.publish(&tab_id, state);
        }
    }
}

/// The object the preview page script defines; the shell calls it with `eval`.
pub const PAGE_API: &str = "__not3Preview";

/// Only application windows may call app commands. Tauri checks an app command against the
/// capabilities only when the page is remote, and a preview page can sit on an origin it counts
/// as local (the dev server's, or `http://<scheme>.localhost` on Windows). Plugin commands are
/// checked separately. Thread windows have a small capability and command allowlist.
pub fn only_application_webviews<R: tauri::Runtime>(
    handler: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        use tauri::Manager;
        let view = invoke.message.webview_ref();
        if view.label() != MAIN_WEBVIEW
            && !view
                .try_state::<crate::commands::thread_window::ThreadWindows>()
                .is_some_and(|windows| windows.allows(view.label(), invoke.message.command()))
        {
            let command = invoke.message.command().to_string();
            invoke.resolver.reject(format!(
                "Command {command} is not allowed from this webview."
            ));
            return true;
        }
        handler(invoke)
    }
}
