//! The native application menu and the context menus the webview asks for. Menu items the
//! webview handles reach it as a `menu-action` event carrying Electron's action id.

use crate::commands::window::{main_webview, main_window};
use crate::snapshot::{SnapshotState, MAIN_WEBVIEW};
use serde::Deserialize;
use specta::Type;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{
    CheckMenuItemBuilder, IconMenuItemBuilder, Menu, MenuBuilder, MenuEvent, MenuItemBuilder,
    PredefinedMenuItem, Submenu, SubmenuBuilder,
};
use tauri::{AppHandle, Emitter, EventTarget, LogicalPosition, Manager, State, Wry};

pub const MENU_ACTION_EVENT: &str = "menu-action";
const OPEN_SETTINGS: &str = "open-settings";
const OPEN_FEEDBACK: &str = "open-feedback";
const PASTE_AS_TEXT: &str = "paste-as-text";
const RELOAD: &str = "reload";
const FORCE_RELOAD: &str = "force-reload";
const TOGGLE_DEVTOOLS: &str = "toggle-devtools";
const ZOOM_RESET: &str = "zoom-reset";
const ZOOM_IN: &str = "zoom-in";
const ZOOM_OUT: &str = "zoom-out";
const TOGGLE_FULLSCREEN: &str = "toggle-fullscreen";
const CLOSE_WINDOW: &str = "close-window";
const QUIT: &str = "quit";
const CONTEXT_PREFIX: &str = "context:";

/// Chromium's zoom steps: half a level each, a level being a factor of 1.2.
const ZOOM_STEP_LEVELS: f64 = 0.5;
const ZOOM_LEVEL_FACTOR: f64 = 1.2;
const ZOOM_RANGE: (f64, f64) = (0.25, 5.0);

type MenuResult<T> = tauri::Result<T>;

pub fn application_menu(app: &AppHandle) -> MenuResult<Menu<Wry>> {
    let macos = cfg!(target_os = "macos");
    let settings = MenuItemBuilder::with_id(OPEN_SETTINGS, "Settings...")
        .accelerator("CmdOrCtrl+,")
        .build(app)?;
    let mut menu = MenuBuilder::new(app);

    if macos {
        let name = crate::brand::BRAND_NAME;
        let app_menu = SubmenuBuilder::new(app, name)
            .about(None)
            .separator()
            .item(&settings)
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .quit()
            .build()?;
        menu = menu.item(&app_menu);
    }

    let mut file = SubmenuBuilder::new(app, "File");
    if !macos {
        file = file.item(&settings).separator();
    }
    // Cmd/Ctrl+W belongs to the webview's tab close; it never closes the window.
    file = if macos {
        file.item(&MenuItemBuilder::with_id(CLOSE_WINDOW, "Close Window").build(app)?)
    } else {
        let quit = if cfg!(windows) { "Exit" } else { "Quit" };
        // The predefined accelerator would quit before the webview sees Ctrl+Q.
        file.item(&MenuItemBuilder::with_id(QUIT, quit).build(app)?)
    };

    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        // On Linux these predefined items send a synthetic key press through libxdo, which the
        // "linux-libxdo" feature enables. Wayland has no such path, so they do nothing there.
        .cut()
        .copy()
        .paste()
        .item(
            &MenuItemBuilder::with_id(PASTE_AS_TEXT, "Paste as Text")
                .accelerator("CmdOrCtrl+Shift+V")
                .build(app)?,
        )
        .separator()
        .select_all()
        .build()?;

    let mut view = SubmenuBuilder::new(app, "View")
        .item(
            &MenuItemBuilder::with_id(RELOAD, "Reload")
                .accelerator("CmdOrCtrl+R")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id(FORCE_RELOAD, "Force Reload")
                .accelerator("Shift+CmdOrCtrl+R")
                .build(app)?,
        );
    if cfg!(debug_assertions) {
        let accelerator = if macos {
            "Alt+Command+I"
        } else {
            "Ctrl+Shift+I"
        };
        view = view.item(
            &MenuItemBuilder::with_id(TOGGLE_DEVTOOLS, "Toggle Developer Tools")
                .accelerator(accelerator)
                .build(app)?,
        );
    }
    let view = view
        .separator()
        .item(
            &MenuItemBuilder::with_id(ZOOM_RESET, "Actual Size")
                .accelerator("CmdOrCtrl+0")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id(ZOOM_IN, "Zoom In")
                .accelerator("CmdOrCtrl+=")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id(ZOOM_OUT, "Zoom Out")
                .accelerator("CmdOrCtrl+-")
                .build(app)?,
        )
        .separator()
        .item(&MenuItemBuilder::with_id(TOGGLE_FULLSCREEN, "Toggle Full Screen").build(app)?)
        .build()?;

    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .maximize()
        .build()?;
    let help = SubmenuBuilder::new(app, "Help")
        .item(&MenuItemBuilder::with_id(OPEN_FEEDBACK, "Feedback...").build(app)?)
        .build()?;

    menu.item(&file.build()?)
        .item(&edit)
        .item(&view)
        .item(&window)
        .item(&help)
        .build()
}

fn emit_menu_action(app: &AppHandle, action: &str) {
    if action != PASTE_AS_TEXT {
        crate::commands::window::reveal_main_window(app);
    }
    if let Err(error) = app.emit_to(
        EventTarget::webview(MAIN_WEBVIEW),
        MENU_ACTION_EVENT,
        action,
    ) {
        log::warn!("Could not send menu action {action}: {error}");
    }
}

fn zoom(app: &AppHandle, action: &str) {
    let Some(webview) = main_webview(app) else {
        return;
    };
    let snapshot = app.state::<SnapshotState>();
    let current = snapshot.read(|snapshot| snapshot.window_zoom_factor);
    let factor = match action {
        ZOOM_RESET => 1.0,
        _ => {
            let step = if action == ZOOM_IN {
                ZOOM_STEP_LEVELS
            } else {
                -ZOOM_STEP_LEVELS
            };
            let level = current.ln() / ZOOM_LEVEL_FACTOR.ln() + step;
            ZOOM_LEVEL_FACTOR
                .powf(level)
                .clamp(ZOOM_RANGE.0, ZOOM_RANGE.1)
        }
    };
    if let Err(error) = webview.set_zoom(factor) {
        log::warn!("Could not zoom the main window: {error}");
        return;
    }
    snapshot.update(app, |snapshot| snapshot.window_zoom_factor = factor);
}

pub fn handle_menu_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();
    if let Some(selection) = id.strip_prefix(CONTEXT_PREFIX) {
        app.state::<ContextMenus>().select(selection);
        return;
    }
    let window = main_window(app);
    match id {
        QUIT => app.exit(0),
        #[cfg(desktop)]
        crate::tray::OPEN => crate::commands::window::reveal_main_window(app),
        #[cfg(desktop)]
        crate::tray::QUIT => app.exit(0),
        OPEN_SETTINGS | OPEN_FEEDBACK | PASTE_AS_TEXT => emit_menu_action(app, id),
        RELOAD | FORCE_RELOAD => {
            if let Some(webview) = main_webview(app) {
                let _ = webview.reload();
            }
        }
        ZOOM_RESET | ZOOM_IN | ZOOM_OUT => zoom(app, id),
        TOGGLE_FULLSCREEN => {
            if let Some(window) = window {
                let fullscreen = window.is_fullscreen().unwrap_or(false);
                let _ = window.set_fullscreen(!fullscreen);
            }
        }
        CLOSE_WINDOW => {
            if let Some(window) = window {
                let _ = window.close();
            }
        }
        #[cfg(debug_assertions)]
        TOGGLE_DEVTOOLS => {
            if let Some(webview) = main_webview(app) {
                if webview.is_devtools_open() {
                    webview.close_devtools();
                } else {
                    webview.open_devtools();
                }
            }
        }
        _ => {}
    }
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ContextMenuItem {
    pub id: String,
    pub label: String,
    #[specta(optional)]
    pub detail: Option<String>,
    #[specta(optional)]
    pub disabled: Option<bool>,
    #[specta(optional)]
    pub header: Option<bool>,
    #[specta(optional)]
    pub icon_image: Option<String>,
    #[specta(optional)]
    pub separator_before: Option<bool>,
    #[specta(optional)]
    pub checked: Option<bool>,
    #[specta(optional)]
    pub children: Option<Vec<ContextMenuItem>>,
}

#[derive(Deserialize, Type)]
pub struct MenuPosition {
    pub x: f64,
    pub y: f64,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum ContextMenuSource {
    Mouse,
    Keyboard,
}

/// The context menu on screen: the webview's item ids by native item id, and its answer.
struct OpenContextMenu {
    serial: u64,
    ids: Vec<String>,
    answer: tokio::sync::oneshot::Sender<Option<String>>,
}

#[derive(Default)]
pub struct ContextMenus {
    serial: AtomicU64,
    open: Mutex<Option<OpenContextMenu>>,
}

impl ContextMenus {
    fn next_serial(&self) -> u64 {
        self.serial.fetch_add(1, Ordering::SeqCst)
    }

    /// A new menu answers the previous one with nothing selected.
    fn open(
        &self,
        serial: u64,
        ids: Vec<String>,
    ) -> tokio::sync::oneshot::Receiver<Option<String>> {
        let (answer, receiver) = tokio::sync::oneshot::channel();
        let previous = self
            .open
            .lock()
            .expect("context menu lock")
            .replace(OpenContextMenu {
                serial,
                ids,
                answer,
            });
        if let Some(previous) = previous {
            let _ = previous.answer.send(None);
        }
        receiver
    }

    fn select(&self, selection: &str) {
        let Some((serial, index)) = selection.split_once(':') else {
            return;
        };
        let mut open = self.open.lock().expect("context menu lock");
        if open.as_ref().map(|menu| menu.serial.to_string()) != Some(serial.to_string()) {
            return;
        }
        let menu = open.take().expect("checked above");
        let id = index
            .parse::<usize>()
            .ok()
            .and_then(|index| menu.ids.get(index).cloned());
        let _ = menu.answer.send(id);
    }

    fn dismiss(&self, serial: u64) {
        let mut open = self.open.lock().expect("context menu lock");
        if open.as_ref().is_some_and(|menu| menu.serial == serial) {
            let _ = open.take().expect("checked above").answer.send(None);
        }
    }
}

fn png_from_data_url(data_url: &str) -> Option<tauri::image::Image<'static>> {
    use base64::Engine;
    let (_, data) = data_url.split_once(";base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    tauri::image::Image::from_bytes(&bytes).ok()
}

/// Appends `items` to `submenu` (or, at the top, to `menu`); native ids index into `ids`.
fn add_context_items(
    app: &AppHandle,
    serial: u64,
    items: &[ContextMenuItem],
    ids: &mut Vec<String>,
    add: &dyn Fn(&dyn tauri::menu::IsMenuItem<Wry>) -> MenuResult<()>,
) -> MenuResult<usize> {
    let mut added = 0;
    for item in items {
        // Native menus cannot show the web menu's decorative headers.
        if item.header == Some(true) {
            continue;
        }
        let label = match item.detail.as_deref().filter(|detail| !detail.is_empty()) {
            Some(detail) => format!("{} ({detail})", item.label),
            None => item.label.clone(),
        };
        let enabled = item.disabled != Some(true);
        if item.separator_before == Some(true) && added > 0 {
            add(&PredefinedMenuItem::separator(app)?)?;
        }
        if let Some(children) = &item.children {
            let submenu = Submenu::new(app, &label, enabled)?;
            let count =
                add_context_items(app, serial, children, ids, &|child| submenu.append(child))?;
            if count == 0 {
                continue;
            }
            add(&submenu)?;
            added += 1;
            continue;
        }
        let native_id = format!("{CONTEXT_PREFIX}{serial}:{}", ids.len());
        ids.push(item.id.clone());
        match (
            item.checked,
            item.icon_image.as_deref().and_then(png_from_data_url),
        ) {
            (Some(checked), _) => add(&CheckMenuItemBuilder::with_id(native_id, label)
                .checked(checked)
                .enabled(enabled)
                .build(app)?)?,
            (None, Some(icon)) => add(&IconMenuItemBuilder::with_id(native_id, label)
                .icon(icon)
                .enabled(enabled)
                .build(app)?)?,
            (None, None) => add(&MenuItemBuilder::with_id(native_id, label)
                .enabled(enabled)
                .build(app)?)?,
        }
        added += 1;
    }
    Ok(added)
}

/// The id of the item picked, or `None` when the menu closed without a pick. macOS and Windows
/// report the close; Linux does not, so there the answer waits for a pick or the next menu.
#[tauri::command]
#[specta::specta]
pub async fn show_context_menu(
    app: AppHandle,
    webview: tauri::Webview,
    menus: State<'_, ContextMenus>,
    snapshot: State<'_, SnapshotState>,
    items: Vec<ContextMenuItem>,
    position: Option<MenuPosition>,
    source: Option<ContextMenuSource>,
) -> Result<Option<String>, String> {
    let _ = source;
    let window = webview.window();
    let serial = menus.next_serial();
    let menu = Menu::new(&app).map_err(|error| error.to_string())?;
    let mut ids = Vec::new();
    let added = add_context_items(&app, serial, &items, &mut ids, &|item| menu.append(item))
        .map_err(|error| error.to_string())?;
    if added == 0 {
        return Ok(None);
    }
    let answer = menus.open(serial, ids);
    // Positions are CSS pixels; the window's points differ by the page zoom.
    let zoom = snapshot.read(|snapshot| snapshot.window_zoom_factor);
    let position = position
        .filter(|at| at.x.is_finite() && at.y.is_finite() && at.x >= 0.0 && at.y >= 0.0)
        .map(|at| LogicalPosition::new((at.x * zoom).floor(), (at.y * zoom).floor()));
    let shown = tauri::async_runtime::spawn_blocking(move || match position {
        Some(position) => window.popup_menu_at(&menu, position),
        None => window.popup_menu(&menu),
    })
    .await
    .map_err(|error| error.to_string())?;
    if let Err(error) = shown {
        menus.dismiss(serial);
        return Err(error.to_string());
    }
    if !cfg!(target_os = "linux") {
        // The popup returned because the menu closed; a pick, if any, arrives just after.
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            app.state::<ContextMenus>().dismiss(serial);
        });
    }
    Ok(answer.await.unwrap_or(None))
}
