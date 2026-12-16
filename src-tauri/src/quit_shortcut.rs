//! Cmd/Ctrl+Q confirmation. A timer alone cannot prove a hold: AppKit can drop
//! Q-up while Command is down. Only a repeating Q can confirm a hold.

use crate::snapshot::MAIN_WEBVIEW;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, EventTarget, Manager};

const DOUBLE_PRESS: Duration = Duration::from_millis(500);
const HOLD: Duration = Duration::from_millis(1200);
const RELEASE_GRACE: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Mode {
    Direct,
    Hold,
    DoubleClick,
}

fn mode(settings: &Value) -> Mode {
    match settings.get("confirmQuit") {
        Some(Value::Bool(false)) => Mode::Direct,
        Some(Value::String(s)) if s == "direct" => Mode::Direct,
        Some(Value::String(s)) if s == "double-click" => Mode::DoubleClick,
        _ => Mode::Hold,
    }
}

#[derive(Clone, Copy, PartialEq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum QuitKey {
    Press,
    Repeat,
    Release,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
enum Hint {
    Down { mode: Mode },
    Up,
}

#[derive(Debug, PartialEq)]
enum Action {
    Hint(Hint),
    Quit,
    None,
}

pub struct Shortcut {
    mode: Mutex<Mode>,
    state: Mutex<Confirmation>,
}

impl Shortcut {
    // Keep file I/O out of AppKit's synchronous input monitor.
    pub fn new(settings: Option<&Value>) -> Self {
        Self {
            mode: Mutex::new(mode(settings.unwrap_or(&Value::Null))),
            state: Mutex::default(),
        }
    }

    pub fn settings_changed(&self, settings: &Value) {
        *self.mode.lock().expect("quit mode lock") = mode(settings);
    }
}

#[derive(Default)]
struct Confirmation {
    last_press: Option<Instant>,
    hint: Option<Mode>,
    last_repeat: Option<Instant>,
    deadline: Option<Instant>,
    confirmed: bool,
}

impl Confirmation {
    fn clear(&mut self) -> Action {
        let visible = self.hint.is_some();
        *self = Self::default();
        if visible {
            Action::Hint(Hint::Up)
        } else {
            Action::None
        }
    }

    fn input(&mut self, key: QuitKey, now: Instant, read_mode: impl FnOnce() -> Mode) -> Action {
        if self.confirmed && key != QuitKey::Repeat {
            return Action::Quit;
        }
        match key {
            QuitKey::Press => {
                let mode = read_mode();
                if mode == Mode::Direct
                    || self
                        .last_press
                        .is_some_and(|at| now.duration_since(at) <= DOUBLE_PRESS)
                {
                    return Action::Quit;
                }
                let timeout = if mode == Mode::Hold {
                    HOLD + RELEASE_GRACE
                } else {
                    DOUBLE_PRESS
                };
                *self = Self {
                    last_press: Some(now),
                    hint: Some(mode),
                    deadline: Some(now + timeout),
                    ..Self::default()
                };
                Action::Hint(Hint::Down { mode })
            }
            QuitKey::Repeat => {
                if let (Some(start), Some(Mode::Hold)) = (self.last_press, self.hint) {
                    let previous = self.last_repeat.replace(now);
                    if now.duration_since(start) >= HOLD {
                        // Let trailing repeats drain before another app gets focus.
                        self.confirmed = true;
                        let cadence = previous.map_or(Duration::ZERO, |at| now.duration_since(at));
                        self.deadline = Some(now + RELEASE_GRACE.max(cadence * 2));
                    }
                }
                Action::None
            }
            QuitKey::Release => {
                if self.hint == Some(Mode::Hold) {
                    self.hint = None;
                    self.deadline = None;
                    return Action::Hint(Hint::Up);
                }
                // Double-click keeps its hint until the second press or timeout.
                Action::None
            }
            QuitKey::Cancel => self.clear(),
        }
    }

    fn expire(&mut self, deadline: Instant) -> Action {
        if self.deadline != Some(deadline) {
            return Action::None;
        }
        if self.confirmed {
            Action::Quit
        } else {
            self.clear()
        }
    }
}

fn dispatch(app: &AppHandle, action: Action) {
    match action {
        Action::Hint(hint) => {
            if let Err(error) =
                app.emit_to(EventTarget::webview(MAIN_WEBVIEW), "quit-shortcut", hint)
            {
                log::warn!("Could not send quit hint: {error}");
            }
        }
        Action::Quit => app.exit(0),
        Action::None => {}
    }
}

pub fn handle(app: &AppHandle, key: QuitKey) {
    let shortcut = app.state::<Shortcut>();
    let mut state = shortcut.state.lock().expect("quit shortcut lock");
    let previous = state.deadline;
    let action = state.input(key, Instant::now(), || {
        *shortcut.mode.lock().expect("quit mode lock")
    });
    let next = state.deadline.filter(|_| previous != state.deadline);
    drop(state);
    dispatch(app, action);
    if let Some(deadline) = next {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep_until(deadline.into()).await;
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let shortcut = handle.state::<Shortcut>();
                let action = shortcut
                    .state
                    .lock()
                    .expect("quit shortcut lock")
                    .expire(deadline);
                dispatch(&handle, action);
            });
        });
    }
}

pub fn cancel(app: &AppHandle) {
    handle(app, QuitKey::Cancel);
}

#[tauri::command]
#[specta::specta]
pub fn quit_key(app: AppHandle, key: QuitKey) {
    handle(&app, key);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_and_hints_match_the_client_contract() {
        for (value, expected) in [
            (json!(false), Mode::Direct),
            (json!("direct"), Mode::Direct),
            (json!(true), Mode::Hold),
            (json!("hold"), Mode::Hold),
            (json!("double-click"), Mode::DoubleClick),
            (Value::Null, Mode::Hold),
        ] {
            assert_eq!(mode(&json!({"confirmQuit": value})), expected);
        }
        assert_eq!(
            json!(Hint::Down {
                mode: Mode::DoubleClick
            }),
            json!({"state":"down","mode":"double-click"})
        );
        assert_eq!(json!(Hint::Up), json!({"state":"up"}));
        assert_eq!(
            Confirmation::default().input(QuitKey::Press, Instant::now(), || Mode::Direct),
            Action::Quit
        );
    }

    #[test]
    fn both_confirmation_modes_allow_two_distinct_presses() {
        for mode in [Mode::Hold, Mode::DoubleClick] {
            let mut state = Confirmation::default();
            let now = Instant::now();
            assert_eq!(
                state.input(QuitKey::Press, now, || mode),
                Action::Hint(Hint::Down { mode })
            );
            assert_eq!(
                state.input(QuitKey::Repeat, now, || unreachable!()),
                Action::None
            );
            let release = state.input(QuitKey::Release, now, || unreachable!());
            assert_eq!(
                release,
                if mode == Mode::Hold {
                    Action::Hint(Hint::Up)
                } else {
                    Action::None
                }
            );
            assert_eq!(
                state.input(QuitKey::Press, now + DOUBLE_PRESS, || mode),
                Action::Quit
            );
        }
    }

    #[test]
    fn timeout_or_cancel_disarms_the_press_even_without_key_up() {
        let mut state = Confirmation::default();
        let now = Instant::now();
        for mode in [Mode::Hold, Mode::DoubleClick] {
            state.input(QuitKey::Press, now, || mode);
            assert_eq!(
                state.expire(state.deadline.unwrap()),
                Action::Hint(Hint::Up)
            );
            assert_eq!(
                state.input(QuitKey::Repeat, now + HOLD, || unreachable!()),
                Action::None
            );
            state.input(QuitKey::Press, now, || mode);
            assert_eq!(
                state.input(QuitKey::Cancel, now, || unreachable!()),
                Action::Hint(Hint::Up)
            );
            assert!(!state.confirmed);
        }
    }

    #[test]
    fn only_a_sustained_hold_quits_after_release_or_quiet() {
        let mut state = Confirmation::default();
        let now = Instant::now();
        state.input(QuitKey::Press, now, || Mode::Hold);
        state.input(QuitKey::Repeat, now + HOLD, || unreachable!());
        let old = state.deadline.unwrap();
        state.input(
            QuitKey::Repeat,
            now + HOLD + Duration::from_millis(50),
            || unreachable!(),
        );
        assert_eq!(state.expire(old), Action::None);
        assert_eq!(state.expire(state.deadline.unwrap()), Action::Quit);
        assert_eq!(
            state.input(QuitKey::Release, now + HOLD, || unreachable!()),
            Action::Quit
        );
    }
}
