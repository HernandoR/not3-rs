//! The unread-thread badge on the dock or taskbar icon. Focusing the app clears it, and the
//! webview hears about the clear so it can reset its own count.

use crate::snapshot::MAIN_WEBVIEW;
use tauri::{AppHandle, Emitter, EventTarget, State};

pub const CLEAR_EVENT: &str = "notification-badge-clear";
/// The webview draws the Windows overlay icon as a small PNG data URL.
const IMAGE_MAX_CHARS: usize = 16_384;
const IMAGE_PREFIX: &str = "data:image/png;base64,";

/// Where the badge shows. The real one is the main window; tests use a recording fake.
pub trait BadgeSurface {
    fn focused(&self) -> bool;
    fn show(&self, count: u32, image: Option<&[u8]>);
    /// Tells the webview the badge was cleared.
    fn cleared(&self);
}

#[derive(Default)]
pub struct NotificationBadge {
    count: std::sync::Mutex<u32>,
}

impl NotificationBadge {
    #[cfg(test)]
    pub fn count(&self) -> u32 {
        *self.count.lock().expect("badge lock")
    }

    /// A focused app has nothing unread to show, so the badge is cleared instead.
    pub fn set(&self, surface: &impl BadgeSurface, count: u32, image: Option<&[u8]>) {
        if count > 0 && surface.focused() {
            return self.clear(surface);
        }
        *self.count.lock().expect("badge lock") = count;
        surface.show(count, image.filter(|_| count > 0));
    }

    pub fn clear(&self, surface: &impl BadgeSurface) {
        *self.count.lock().expect("badge lock") = 0;
        surface.show(0, None);
        surface.cleared();
    }
}

/// The main window: a dock badge count on macOS and Linux, an overlay icon on Windows.
pub struct MainWindowBadge<'a>(pub &'a AppHandle);

impl BadgeSurface for MainWindowBadge<'_> {
    fn focused(&self) -> bool {
        crate::commands::window::main_window(self.0)
            .and_then(|window| window.is_focused().ok())
            .unwrap_or(false)
    }

    fn show(&self, count: u32, image: Option<&[u8]>) {
        let Some(window) = crate::commands::window::main_window(self.0) else {
            return;
        };
        #[cfg(windows)]
        let shown = window.set_overlay_icon(
            image
                .filter(|_| count > 0)
                .and_then(|png| tauri::image::Image::from_bytes(png).ok()),
        );
        #[cfg(not(windows))]
        let shown = {
            let _ = image;
            window.set_badge_count((count > 0).then_some(i64::from(count)))
        };
        if let Err(error) = shown {
            log::warn!("Could not update the notification badge: {error}");
        }
    }

    fn cleared(&self) {
        if let Err(error) = self
            .0
            .emit_to(EventTarget::webview(MAIN_WEBVIEW), CLEAR_EVENT, ())
        {
            log::warn!("Could not tell the main webview the badge cleared: {error}");
        }
    }
}

fn decode_image(image: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    let invalid = || "The badge image must be a PNG data URL.".to_string();
    if image.len() > IMAGE_MAX_CHARS || !image.is_char_boundary(IMAGE_PREFIX.len()) {
        return Err(invalid());
    }
    let (prefix, data) = image.split_at(IMAGE_PREFIX.len());
    if !prefix.eq_ignore_ascii_case(IMAGE_PREFIX) {
        return Err(invalid());
    }
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| invalid())
}

#[tauri::command]
#[specta::specta]
pub fn set_notification_badge(
    app: AppHandle,
    badge: State<'_, NotificationBadge>,
    count: u32,
    image: Option<String>,
) -> Result<(), String> {
    if count > i32::MAX as u32 {
        return Err("The badge count is too large.".to_string());
    }
    let image = image.as_deref().map(decode_image).transpose()?;
    badge.set(&MainWindowBadge(&app), count, image.as_deref());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Recorder {
        focused: Cell<bool>,
        shown: RefCell<Vec<u32>>,
        cleared: Cell<u32>,
    }

    impl BadgeSurface for Recorder {
        fn focused(&self) -> bool {
            self.focused.get()
        }
        fn show(&self, count: u32, _image: Option<&[u8]>) {
            self.shown.borrow_mut().push(count);
        }
        fn cleared(&self) {
            self.cleared.set(self.cleared.get() + 1);
        }
    }

    #[test]
    fn focusing_the_app_clears_a_set_badge_and_tells_the_webview() {
        let badge = NotificationBadge::default();
        let window = Recorder::default();
        badge.set(&window, 3, None);
        assert_eq!(badge.count(), 3);
        assert_eq!(*window.shown.borrow(), [3]);

        window.focused.set(true);
        badge.clear(&window);
        assert_eq!(badge.count(), 0);
        assert_eq!(window.shown.borrow().last(), Some(&0));
        assert_eq!(window.cleared.get(), 1);
    }

    #[test]
    fn a_badge_set_while_focused_is_cleared_at_once() {
        let badge = NotificationBadge::default();
        let window = Recorder::default();
        window.focused.set(true);
        badge.set(&window, 2, None);
        assert_eq!(badge.count(), 0);
        assert_eq!(window.cleared.get(), 1);
    }
}
