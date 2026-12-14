//! Preview tabs as child webviews of the main window.

use super::{
    allows_navigation, pip_label, scheme, Bounds, ClearData, Host, PipOptions, Preview,
    LABEL_PREFIX, PAGE_API, ZOOM_EPSILON,
};
use crate::snapshot::MAIN_WEBVIEW;
use tauri::webview::{NewWindowResponse, PageLoadEvent, WebviewBuilder};
use tauri::{
    AppHandle, Emitter, EventTarget, LogicalPosition, LogicalSize, Manager, Url, Webview,
    WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

pub type AppPreview = Preview<TauriHost>;

/// Preview pages keep their cookies and storage apart from the main UI's, so clearing them
/// never touches the app's own state. WKWebView takes an identifier instead of a folder.
#[cfg(target_os = "macos")]
const PREVIEW_DATA_STORE: [u8; 16] = *b"not3code-preview";
#[cfg(not(target_os = "macos"))]
const PREVIEW_DATA_DIR: &str = "preview-browser";
/// The hidden webview that clears preview data when no tab is open.
const CLEAR_LABEL: &str = "preview-clear-data";

const PIP_DEFAULT_WIDTH: f64 = 480.0;
const PIP_DEFAULT_HEIGHT: f64 = 360.0;
const PIP_MIN_WIDTH: f64 = 240.0;
const PIP_MIN_HEIGHT: f64 = 160.0;

fn pip_window_title(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        "Browser preview".to_string()
    } else {
        format!("Preview · {trimmed}")
    }
}

pub struct TauriHost {
    app: AppHandle,
}

impl TauriHost {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }

    fn webview(&self, label: &str) -> Result<Webview, String> {
        self.app
            .get_webview(label)
            .ok_or_else(|| format!("The preview webview {label} is gone."))
    }

    fn builder(&self, label: &str, incognito: bool) -> Result<WebviewBuilder<tauri::Wry>, String> {
        let blank = WebviewUrl::External("about:blank".parse().expect("about:blank parses"));
        let (app, opener) = (self.app.clone(), label.to_string());
        let builder = WebviewBuilder::new(label, blank)
            .initialization_script(scheme::page_script())
            .on_navigation(allows_navigation)
            // A web URL becomes a new preview tab; the page never gets a window of its own.
            .on_new_window(move |url, _features| {
                preview_of(&app).window_opened(&opener, url);
                NewWindowResponse::Deny
            })
            .on_page_load(|webview, payload| {
                let started = payload.event() == PageLoadEvent::Started;
                preview_of(webview.app_handle()).page_load(webview.label(), payload.url(), started);
            })
            .on_document_title_changed(|webview, title| {
                preview_of(webview.app_handle()).title_changed(webview.label(), title);
            })
            .focused(false)
            .incognito(incognito);
        #[cfg(target_os = "macos")]
        let builder = builder.data_store_identifier(PREVIEW_DATA_STORE);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.data_directory(
            self.app
                .path()
                .app_local_data_dir()
                .map_err(|error| error.to_string())?
                .join(PREVIEW_DATA_DIR),
        );
        Ok(builder)
    }

    fn add_hidden(&self, builder: WebviewBuilder<tauri::Wry>) -> Result<Webview, String> {
        let window = self
            .app
            .get_window(MAIN_WEBVIEW)
            .ok_or("The main window is gone.")?;
        let webview = window
            .add_child(
                builder,
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(1.0, 1.0),
            )
            .map_err(|error| error.to_string())?;
        webview.hide().map_err(|error| error.to_string())?;
        Ok(webview)
    }

    /// Runs `clear` in a preview webview: an open tab, or a hidden one made for it.
    fn with_preview_webview(
        &self,
        clear: impl FnOnce(&Webview) -> tauri::Result<()>,
    ) -> Result<(), String> {
        let open = self
            .app
            .webviews()
            .into_iter()
            .find(|(label, _)| label.starts_with(LABEL_PREFIX))
            .map(|(_, webview)| webview);
        if let Some(webview) = open {
            return clear(&webview).map_err(|error| error.to_string());
        }
        let webview = self.add_hidden(self.builder(CLEAR_LABEL, false)?)?;
        let cleared = clear(&webview).map_err(|error| error.to_string());
        let _ = webview.close();
        cleared
    }
}

fn preview_of(app: &AppHandle) -> tauri::State<'_, AppPreview> {
    app.state::<AppPreview>()
}

impl Host for TauriHost {
    fn create(&self, label: &str, incognito: bool) -> Result<(), String> {
        self.add_hidden(self.builder(label, incognito)?).map(|_| ())
    }

    fn close(&self, label: &str) {
        if let Ok(webview) = self.webview(label) {
            if let Err(error) = webview.close() {
                log::warn!("Could not close the preview webview {label}: {error}");
            }
        }
    }

    fn set_bounds(&self, label: &str, bounds: Option<Bounds>) -> Result<(), String> {
        let webview = self.webview(label)?;
        let shown = match bounds {
            Some(Bounds {
                x,
                y,
                width,
                height,
            }) => webview
                .set_bounds(tauri::Rect {
                    position: LogicalPosition::new(x, y).into(),
                    size: LogicalSize::new(width.max(1.0), height.max(1.0)).into(),
                })
                .and_then(|()| webview.show()),
            None => webview.hide(),
        };
        shown.map_err(|error| error.to_string())
    }

    fn open_pip(&self, label: &str, options: PipOptions) -> Result<(), String> {
        let _ = self.set_bounds(label, None);
        let pip_label = pip_label(label);
        if let Some(existing) = self.app.get_webview_window(&pip_label) {
            let _ = existing.unminimize();
            let _ = existing.show();
            let _ = existing.set_focus();
            return Ok(());
        }

        let initial_url = match options.url {
            Some(url) => WebviewUrl::External(url),
            None => WebviewUrl::External("about:blank".parse().expect("about:blank parses")),
        };
        let app_open = self.app.clone();
        let opener = pip_label.clone();
        let tab_id_load = options.tab_id.clone();

        let builder = WebviewWindowBuilder::new(&self.app, &pip_label, initial_url)
            .title(pip_window_title(&options.title))
            .inner_size(PIP_DEFAULT_WIDTH, PIP_DEFAULT_HEIGHT)
            .min_inner_size(PIP_MIN_WIDTH, PIP_MIN_HEIGHT)
            .always_on_top(true)
            .resizable(true)
            .skip_taskbar(true)
            .initialization_script(scheme::page_script())
            .on_navigation(allows_navigation)
            .on_new_window(move |url, _features| {
                preview_of(&app_open).window_opened(&opener, url);
                NewWindowResponse::Deny
            })
            .on_page_load(move |webview, payload| {
                let started = payload.event() == PageLoadEvent::Started;
                let app = webview.app_handle();
                preview_of(app).page_load(webview.label(), payload.url(), started);
                if !started && preview_of(app).is_audio_muted(&tab_id_load) {
                    let _ = webview.eval(format!("window.{PAGE_API}?.setMuted(true)"));
                }
            })
            .on_document_title_changed(|webview, title| {
                let _ = webview.set_title(&pip_window_title(&title));
                preview_of(webview.app_handle()).title_changed(webview.label(), title);
            })
            .incognito(options.incognito);

        #[cfg(target_os = "macos")]
        let builder = builder.data_store_identifier(PREVIEW_DATA_STORE);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.data_directory(
            self.app
                .path()
                .app_local_data_dir()
                .map_err(|error| error.to_string())?
                .join(PREVIEW_DATA_DIR),
        );

        let window = builder.build().map_err(|error| error.to_string())?;
        if !cfg!(target_os = "macos") {
            let _ = window.hide_menu();
        }
        if (options.zoom_factor - 1.0).abs() > ZOOM_EPSILON {
            let _ = window.set_zoom(options.zoom_factor);
        }

        let app_destroyed = self.app.clone();
        let tab_id_destroyed = options.tab_id;
        window.on_window_event(move |event| {
            if matches!(event, WindowEvent::Destroyed) {
                preview_of(&app_destroyed).on_pip_closed(&tab_id_destroyed);
            }
        });

        Ok(())
    }

    fn close_pip(&self, label: &str) {
        let pip_label = pip_label(label);
        if let Some(window) = self.app.get_webview_window(&pip_label) {
            if let Err(error) = window.close() {
                log::warn!("Could not close the preview pip window {pip_label}: {error}");
            }
        }
    }

    fn navigate(&self, label: &str, url: Url) -> Result<(), String> {
        self.webview(label)?
            .navigate(url)
            .map_err(|error| error.to_string())
    }

    fn reload(&self, label: &str) -> Result<(), String> {
        self.webview(label)?
            .reload()
            .map_err(|error| error.to_string())
    }

    fn eval(&self, label: &str, script: &str) -> Result<(), String> {
        self.webview(label)?
            .eval(script)
            .map_err(|error| error.to_string())
    }

    fn eval_with_result(
        &self,
        label: &str,
        script: &str,
        done: Box<dyn FnOnce(String) + Send>,
    ) -> Result<(), String> {
        let done = std::sync::Mutex::new(Some(done));
        self.webview(label)?
            .eval_with_callback(script, move |answer| {
                if let Some(done) = done.lock().expect("eval callback lock").take() {
                    done(answer);
                }
            })
            .map_err(|error| error.to_string())
    }

    fn set_zoom(&self, label: &str, factor: f64) -> Result<(), String> {
        self.webview(label)?
            .set_zoom(factor)
            .map_err(|error| error.to_string())
    }

    /// Release builds leave the web inspector out, as Tauri does without its `devtools` feature.
    fn open_devtools(&self, label: &str) {
        #[cfg(debug_assertions)]
        if let Ok(webview) = self.webview(label) {
            webview.open_devtools();
        }
        #[cfg(not(debug_assertions))]
        log::info!("The web inspector is not part of release builds; {label} keeps it closed");
    }

    /// The system webview has no cache-only clear: clearing the cache clears all browsing data
    /// of preview pages. The main UI keeps its own store either way.
    fn clear_data(&self, data: ClearData) -> Result<(), String> {
        match data {
            ClearData::Cookies => self.with_preview_webview(|webview| {
                for cookie in webview.cookies()? {
                    webview.delete_cookie(cookie)?;
                }
                Ok(())
            }),
            ClearData::Cache => self.with_preview_webview(Webview::clear_all_browsing_data),
        }
    }

    fn emit(&self, event: &str, payload: serde_json::Value) {
        if let Err(error) = self
            .app
            .emit_to(EventTarget::webview(MAIN_WEBVIEW), event, payload)
        {
            log::warn!("Could not send {event} to the main webview: {error}");
        }
    }
}
