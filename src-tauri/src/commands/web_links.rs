//! App links (`not3code://new?…`, `not3code://threads/…`, `not3code://pair?…`) that the OS
//! hands the app. They wait until the webview says it listens, then go to it in order.

use crate::snapshot::MAIN_WEBVIEW;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, EventTarget, State};

pub const OPEN_EVENT: &str = "web-link-open";

#[derive(Default)]
pub struct WebLinks {
    queue: Mutex<(Vec<String>, bool)>,
}

impl WebLinks {
    pub fn receive(&self, app: &AppHandle, url: String) {
        self.queue.lock().expect("web links lock").0.push(url);
        crate::commands::window::reveal_main_window(app);
        self.flush(app);
    }

    pub fn set_ready(&self, app: &AppHandle, ready: bool) {
        self.queue.lock().expect("web links lock").1 = ready;
        self.flush(app);
    }

    fn flush(&self, app: &AppHandle) {
        let urls = {
            let mut queue = self.queue.lock().expect("web links lock");
            if !queue.1 {
                return;
            }
            std::mem::take(&mut queue.0)
        };
        for url in urls {
            if let Err(error) = app.emit_to(EventTarget::webview(MAIN_WEBVIEW), OPEN_EVENT, url) {
                log::warn!("Could not hand a link to the main webview: {error}");
            }
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn web_links_set_ready(app: AppHandle, web_links: State<'_, WebLinks>, ready: bool) {
    web_links.set_ready(&app, ready);
}
