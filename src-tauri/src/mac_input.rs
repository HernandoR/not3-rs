//! AppKit sees menu accelerators before WebKit, and exposes the scroll phases
//! that DOM wheel events omit.

use crate::quit_shortcut::{self, QuitKey};
use crate::snapshot::MAIN_WEBVIEW;
use block2::RcBlock;
use objc2_app_kit::{
    NSEvent, NSEventMask, NSEventModifierFlags as Flags, NSEventPhase as Phase, NSEventType,
};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, EventTarget, Manager, WebviewWindow};

// Finger lift and momentum begin are separate events. Give AppKit a short
// interval to deliver the latter before reporting a non-fling's end.
const MOMENTUM_WAIT: Duration = Duration::from_millis(80);

#[derive(Default)]
struct Scroll {
    active: bool,
    generation: u64,
}

impl Scroll {
    fn update(&mut self, phase: Phase, momentum: Phase, mut emit: impl FnMut(&str)) -> Option<u64> {
        if phase.contains(Phase::Began) {
            self.generation += 1;
            if self.active {
                emit("trackpad-scroll-end");
            }
            self.active = true;
            emit("trackpad-scroll-begin");
        } else if self.active {
            if phase.contains(Phase::Cancelled)
                || momentum.intersects(Phase::Ended | Phase::Cancelled)
            {
                self.active = false;
                emit("trackpad-scroll-end");
            } else if momentum.intersects(Phase::Began | Phase::Changed) {
                self.generation += 1;
            } else if phase.contains(Phase::Ended) {
                return Some(self.generation);
            }
        }
        None
    }

    fn finish(&mut self, generation: u64) -> bool {
        if self.active && self.generation == generation {
            self.active = false;
            return true;
        }
        false
    }
}

fn signal(app: &AppHandle, event: &str) {
    if let Err(error) = app.emit_to(EventTarget::webview(MAIN_WEBVIEW), event, ()) {
        log::warn!("Could not send {event}: {error}");
    }
}

fn scroll(app: &AppHandle, state: &Arc<Mutex<Scroll>>, event: &NSEvent) {
    let pending =
        state
            .lock()
            .expect("scroll lock")
            .update(event.phase(), event.momentumPhase(), |name| {
                signal(app, name)
            });
    if let Some(generation) = pending {
        let app = app.clone();
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(MOMENTUM_WAIT).await;
            // Check and emit on the same thread as the next gesture's begin.
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                if state.lock().expect("scroll lock").finish(generation) {
                    signal(&handle, "trackpad-scroll-end");
                }
            });
        });
    }
}

fn keyboard(app: &AppHandle, event: &NSEvent) -> bool {
    let flags = event.modifierFlags();
    let command = flags.contains(Flags::Command);
    if event.r#type() == NSEventType::FlagsChanged {
        if !command {
            quit_shortcut::handle(app, QuitKey::Release);
        }
        return false;
    }
    let q = command
        && event
            .charactersIgnoringModifiers()
            .is_some_and(|key| key.to_string().eq_ignore_ascii_case("q"));
    if event.r#type() == NSEventType::KeyUp {
        if q {
            quit_shortcut::handle(app, QuitKey::Release);
        }
        return false;
    }
    if q && !flags.intersects(Flags::Option | Flags::Shift | Flags::Control) {
        let key = if event.isARepeat() {
            QuitKey::Repeat
        } else {
            QuitKey::Press
        };
        quit_shortcut::handle(app, key);
        return true;
    }
    quit_shortcut::cancel(app);
    false
}

pub fn install(window: &WebviewWindow) -> tauri::Result<()> {
    let mtm = objc2::MainThreadMarker::new().expect("window setup runs on the main thread");
    let main = window.ns_window()?;
    let app = window.app_handle().clone();
    let state = Arc::new(Mutex::new(Scroll::default()));
    let mask = NSEventMask::ScrollWheel
        | NSEventMask::KeyDown
        | NSEventMask::KeyUp
        | NSEventMask::FlagsChanged;
    let handler = RcBlock::new(move |pointer: NonNull<NSEvent>| {
        // SAFETY: AppKit supplies a live event for this callback on the main thread.
        let event = unsafe { pointer.as_ref() };
        if event
            .window(mtm)
            .is_some_and(|w| std::ptr::from_ref(&*w).cast_mut().cast() == main)
        {
            if event.r#type() == NSEventType::ScrollWheel {
                scroll(&app, &state, event);
            } else if keyboard(&app, event) {
                return std::ptr::null_mut();
            }
        }
        pointer.as_ptr()
    });
    // SAFETY: The block returns only the original event or null. AppKit owns the
    // monitor for the main window's lifetime (the window is hidden, never destroyed).
    unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fling_includes_momentum_and_ignores_unphased_wheels() {
        let mut state = Scroll::default();
        let mut events = Vec::new();
        let mut emit = |name: &str| events.push(name.to_owned());
        state.update(Phase::None, Phase::None, &mut emit);
        state.update(Phase::Began, Phase::None, &mut emit);
        let lift = state.update(Phase::Ended, Phase::None, &mut emit).unwrap();
        state.update(Phase::None, Phase::Began, &mut emit);
        assert!(!state.finish(lift));
        state.update(Phase::None, Phase::Ended, &mut emit);
        assert_eq!(events, ["trackpad-scroll-begin", "trackpad-scroll-end"]);
    }

    #[test]
    fn a_late_end_cannot_finish_the_next_gesture() {
        let mut state = Scroll::default();
        let mut events = Vec::new();
        let mut emit = |name: &str| events.push(name.to_owned());
        state.update(Phase::Began, Phase::None, &mut emit);
        let lift = state.update(Phase::Ended, Phase::None, &mut emit).unwrap();
        state.update(Phase::Began, Phase::None, &mut emit);
        assert!(!state.finish(lift));
        state.update(Phase::Cancelled, Phase::None, &mut emit);
        assert_eq!(
            events,
            [
                "trackpad-scroll-begin",
                "trackpad-scroll-end",
                "trackpad-scroll-begin",
                "trackpad-scroll-end"
            ]
        );
        state.update(Phase::Began, Phase::None, |_| {});
        let lift = state.update(Phase::Ended, Phase::None, |_| {}).unwrap();
        assert!(state.finish(lift));
        assert!(!state.finish(lift));
    }
}
