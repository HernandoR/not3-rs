//! Optional background operation on Windows and Linux. Closing the main window
//! may hide it only while the user can get back to it through a real tray.
use crate::{brand::BRAND_NAME, commands::window::reveal_main_window};
use serde_json::Value;
use tauri::{
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle,
};

const ICON: &str = "not3-background";
pub const OPEN: &str = "tray-show-main";
pub const QUIT: &str = "tray-quit";

fn enabled(settings: &Value) -> bool {
    settings["keepRunningInTray"] == true
}

fn labels(language: &str) -> (&'static str, &'static str) {
    match language.split('-').next().unwrap_or("") {
        "zh" => ("打开", "退出"),
        "ja" => ("開く", "終了"),
        "ko" => ("열기", "종료"),
        "de" => ("Öffnen", "Beenden"),
        "es" => ("Abrir", "Salir"),
        "fr" => ("Ouvrir", "Quitter"),
        "pl" => ("Otwórz", "Zakończ"),
        "pt" => ("Abrir", "Sair"),
        "ru" => ("Открыть", "Выйти"),
        "sv" => ("Öppna", "Avsluta"),
        _ => ("Open", "Quit"),
    }
}

fn install(app: &AppHandle, language: &str) -> tauri::Result<()> {
    let Some(icon) = app.default_window_icon() else {
        log::warn!("Cannot run in background without an application icon");
        return Ok(());
    };
    let (open, quit) = labels(language);
    let menu = MenuBuilder::new(app)
        .item(&MenuItemBuilder::with_id(OPEN, open).build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id(QUIT, quit).build(app)?)
        .build()?;
    TrayIconBuilder::with_id(ICON)
        .icon(icon.clone())
        .tooltip(BRAND_NAME)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .build(app)?;
    Ok(())
}

/// Called once at launch and after each successful preference write. Creation
/// can fail on minimal desktops. In that case closing must still exit.
pub fn configure(app: &AppHandle, settings: &Value) {
    if cfg!(target_os = "macos") {
        return;
    }
    if enabled(settings) {
        if app.tray_by_id(ICON).is_none() {
            let language = settings["language"].as_str().unwrap_or_default();
            if let Err(error) = install(app, language) {
                log::warn!("Could not create the system tray icon: {error}");
            }
        }
    } else if app.remove_tray_by_id(ICON).is_some() {
        reveal_main_window(app);
    }
}

pub fn clicked(app: &AppHandle, event: TrayIconEvent) {
    if matches!(event, TrayIconEvent::Click {
        id, button: MouseButton::Left, button_state: MouseButtonState::Up, ..
    } if id.as_ref() == ICON)
    {
        reveal_main_window(app);
    }
}

// On Linux a successfully constructed AppIndicator does not mean a desktop
// panel is displaying it. A vanished or unresponsive host is not a way back.
#[cfg(target_os = "linux")]
fn host_available() -> bool {
    use gio::glib::variant::ToVariant;
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>) else {
        return false;
    };
    let parameters = (WATCHER, "IsStatusNotifierHostRegistered").to_variant();
    bus.call_sync(
        Some(WATCHER),
        "/StatusNotifierWatcher",
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(&parameters),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        200,
        None::<&gio::Cancellable>,
    )
    .ok()
    .and_then(|reply| reply.get::<(gio::glib::Variant,)>())
    .and_then(|(value,)| value.get::<bool>())
    .unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn host_available() -> bool {
    cfg!(windows)
}

fn can_hide(icon_installed: bool, available: impl FnOnce() -> bool) -> bool {
    icon_installed && available()
}

pub fn close_to_tray(app: &AppHandle) -> bool {
    can_hide(app.tray_by_id(ICON).is_some(), host_available)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_explicit_true_enables_the_tray() {
        assert!(!enabled(&json!({})));
        assert!(!enabled(&json!({"keepRunningInTray": "true"})));
        assert!(!enabled(&json!({"keepRunningInTray": false})));
        assert!(enabled(&json!({"keepRunningInTray": true})));
    }

    #[test]
    fn a_failed_install_or_missing_desktop_host_must_not_hide_the_window() {
        assert!(!can_hide(false, || panic!("no icon, no probe")));
        assert!(!can_hide(true, || false));
        assert!(can_hide(true, || true));
        assert_eq!(labels("pt-BR"), ("Abrir", "Sair"));
    }
}
