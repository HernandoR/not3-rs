//! Opening a folder in the app from outside it. The `not3` launcher sends a
//! `not3code://open?path=…` link; the shell queues it as an `open-workspace` request and hands
//! the webview one request at a time once it says it is ready.

use crate::snapshot::{client_platform, MAIN_WEBVIEW};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, EventTarget, Manager, State, Url};

pub const REQUEST_EVENT: &str = "app-activation-request";
const PROTOCOL_VERSION: u32 = 1;
/// How long the webview may take to open a request before the next one goes.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ActivationRequest {
    pub version: u32,
    pub request_id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub workspace_root: String,
    pub platform: String,
}

/// The webview's answer: a project and thread on success, an error code and message otherwise.
#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ActivationResponse {
    pub request_id: String,
    pub ok: bool,
    #[specta(optional)]
    pub project_id: Option<String>,
    #[specta(optional)]
    pub thread_id: Option<String>,
    #[specta(optional)]
    pub code: Option<String>,
    #[specta(optional)]
    pub message: Option<String>,
}

/// The folder an `open` link names. The launcher percent-encodes every byte on macOS and
/// Linux; on Windows `cmd` passes the path as it is, so everything after `path=` is the path.
pub fn workspace_root(url: &Url) -> Option<String> {
    if url.scheme() != crate::brand::URL_SCHEME || url.host_str() != Some("open") {
        return None;
    }
    let (_, raw) = url.as_str().split_once("?path=")?;
    let root = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?
        .trim()
        .to_string();
    (!root.is_empty()).then_some(root)
}

struct Pending {
    request: ActivationRequest,
    dispatched: bool,
}

#[derive(Default)]
pub struct AppActivation {
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Pending>,
    ready: bool,
}

impl Queue {
    /// The next request to hand the webview, when it listens and none is in flight.
    fn next(&mut self) -> Option<ActivationRequest> {
        if !self.ready || self.pending.iter().any(|pending| pending.dispatched) {
            return None;
        }
        let next = self.pending.front_mut()?;
        next.dispatched = true;
        Some(next.request.clone())
    }

    fn settle(&mut self, request_id: &str) -> bool {
        let before = self.pending.len();
        self.pending
            .retain(|pending| pending.request.request_id != request_id);
        self.pending.len() != before
    }
}

impl AppActivation {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().expect("app activation lock")
    }

    /// Queues the folder an `open` link names; `false` when the link is not one.
    pub fn receive(&self, app: &AppHandle, url: &Url) -> bool {
        let Some(workspace_root) = workspace_root(url) else {
            return false;
        };
        let request = ActivationRequest {
            version: PROTOCOL_VERSION,
            request_id: request_id(),
            kind: "open-workspace".to_string(),
            workspace_root,
            platform: client_platform().to_string(),
        };
        self.lock().pending.push_back(Pending {
            request,
            dispatched: false,
        });
        crate::commands::window::reveal_main_window(app);
        self.flush(app);
        true
    }

    fn flush(&self, app: &AppHandle) {
        let Some(request) = self.lock().next() else {
            return;
        };
        let request_id = request.request_id.clone();
        if let Err(error) = app.emit_to(EventTarget::webview(MAIN_WEBVIEW), REQUEST_EVENT, request)
        {
            log::warn!("Could not hand an open request to the main webview: {error}");
        }
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(REQUEST_TIMEOUT);
            let activation = app.state::<AppActivation>();
            if activation.lock().settle(&request_id) {
                log::warn!("The main webview did not open request {request_id} in time");
                activation.flush(&app);
            }
        });
    }

    /// A webview that stops listening (a reload, say) drops the request it was handed.
    pub fn set_ready(&self, app: &AppHandle, ready: bool) {
        {
            let mut queue = self.lock();
            queue.ready = ready;
            if !ready {
                queue.pending.retain(|pending| !pending.dispatched);
            }
        }
        self.flush(app);
    }

    pub fn complete(&self, app: &AppHandle, response: &ActivationResponse) {
        if !self.lock().settle(&response.request_id) {
            return;
        }
        if response.ok {
            log::info!(
                "Opened folder request {} as project {} thread {}",
                response.request_id,
                response.project_id.as_deref().unwrap_or("?"),
                response.thread_id.as_deref().unwrap_or("?")
            );
        } else {
            log::warn!(
                "Could not open folder request {}: {} {}",
                response.request_id,
                response.code.as_deref().unwrap_or("unknown"),
                response.message.as_deref().unwrap_or("")
            );
        }
        self.flush(app);
    }
}

fn request_id() -> String {
    crate::utils::random_hex(16)
}

#[tauri::command]
#[specta::specta]
pub fn app_activation_set_ready(app: AppHandle, activation: State<'_, AppActivation>, ready: bool) {
    activation.set_ready(&app, ready);
}

#[tauri::command]
#[specta::specta]
pub fn app_activation_complete(
    app: AppHandle,
    activation: State<'_, AppActivation>,
    response: ActivationResponse,
) {
    activation.complete(&app, &response);
}
