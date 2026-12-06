//! Where the macOS window buttons (the traffic lights) are, measured from AppKit.
//!
//! The web UI draws its own title bar on macOS and lines its header up with these buttons, so the
//! shell reports their real position instead of each side assuming a number. AppKit's layout of
//! the buttons differs across macOS versions, and Tauri's `traffic_light_position` does not put
//! them exactly at the requested `y`, so only a measurement is reliable.

use crate::snapshot::SnapshotState;
use serde::Serialize;
use specta::Type;
use tauri::Manager;

/// The window buttons, in the web view's coordinates: logical pixels from the window's top-left.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WindowControls {
    /// From the window's top edge to the buttons' vertical center.
    pub center_y: f64,
    /// From the window's left edge to the zoom button's right edge.
    pub right: f64,
}

/// A rectangle in AppKit window coordinates: the origin is the window's bottom-left corner and
/// `y` grows upward.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct AppKitRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowControls {
    /// Flips the close and zoom buttons' frames into top-left coordinates. The overlay title bar
    /// gives the web view the whole window, so the window's top-left is the web view's.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn from_appkit(close: AppKitRect, zoom: AppKitRect, window_height: f64) -> Self {
        Self {
            center_y: window_height - (close.y + close.height / 2.0),
            right: zoom.x + zoom.width,
        }
    }
}

/// The buttons' position, or `None` when they are not drawn over the web view: off macOS, and in
/// fullscreen, where macOS moves them into the menu bar.
#[cfg(target_os = "macos")]
pub fn measure(window: &tauri::Window) -> Option<WindowControls> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSWindow, NSWindowButton};

    // AppKit views may only be read on the main thread.
    MainThreadMarker::new()?;
    if window.is_fullscreen().unwrap_or(false) {
        return None;
    }
    let pointer = window.ns_window().ok()?;
    // SAFETY: Tauri returns the live `NSWindow` of a window it still owns, and this runs on the
    // main thread, so the window cannot be released while it is read here.
    let ns_window: &NSWindow = unsafe { &*pointer.cast::<NSWindow>() };
    let frame_of = |kind: NSWindowButton| {
        let button = ns_window.standardWindowButton(kind)?;
        if button.isHidden() {
            return None;
        }
        let rect = button.convertRect_toView(button.bounds(), None);
        Some(AppKitRect {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        })
    };
    let close = frame_of(NSWindowButton::CloseButton)?;
    let zoom = frame_of(NSWindowButton::ZoomButton)?;
    Some(WindowControls::from_appkit(
        close,
        zoom,
        ns_window.frame().size.height,
    ))
}

#[cfg(not(target_os = "macos"))]
pub fn measure(_window: &tauri::Window) -> Option<WindowControls> {
    None
}

/// Measures the buttons again and sends the snapshot to the web view when they moved.
pub fn refresh(window: &tauri::Window) {
    let controls = measure(window);
    let app = window.app_handle();
    app.state::<SnapshotState>()
        .update(app, |snapshot| snapshot.window_controls = controls);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64) -> AppKitRect {
        AppKitRect {
            x,
            y,
            width: 14.0,
            height: 16.0,
        }
    }

    #[test]
    fn flips_the_buttons_from_bottom_left_to_top_left() {
        // A 600pt window whose 16pt buttons start 34pt below its top edge.
        let controls = WindowControls::from_appkit(rect(16.0, 550.0), rect(56.0, 550.0), 600.0);
        assert_eq!(
            controls,
            WindowControls {
                center_y: 42.0,
                right: 70.0,
            }
        );
    }

    #[test]
    fn the_center_does_not_depend_on_the_window_height() {
        let short = WindowControls::from_appkit(rect(16.0, 300.0), rect(56.0, 300.0), 350.0);
        let tall = WindowControls::from_appkit(rect(16.0, 850.0), rect(56.0, 850.0), 900.0);
        assert_eq!(short, tall);
    }

    #[test]
    fn serializes_the_names_the_bridge_reads() {
        let json = serde_json::to_value(WindowControls {
            center_y: 26.0,
            right: 70.0,
        })
        .unwrap();
        assert_eq!(json, serde_json::json!({"centerY": 26.0, "right": 70.0}));
    }
}
