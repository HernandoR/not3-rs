//! A session-only diagnostic log for the GitHub feedback link. Only timestamps,
//! levels and fixed categories enter this buffer. Never copy paths, log messages,
//! command arguments, URLs, thread contents or arbitrary log targets into a URL.
use chrono::Utc;
use log::{Level, Record};
use std::collections::VecDeque;
use std::sync::Mutex;
use tauri_plugin_log::{fern, Target, TargetKind};

const LIMIT: usize = 32;
static EVENTS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

fn category(target: &str, level: Level, message: &str) -> Option<&'static str> {
    if target == "ferrum" {
        if level > Level::Warn {
            return None;
        }
        return Some(match () {
            _ if message.contains("SQLITE_BUSY") || message.contains("database is locked") => {
                "database busy"
            }
            _ if message.contains("migration") => "database migration",
            _ if message.contains("timed out") || message.contains("timeout") => "server timeout",
            _ if message.contains("connection refused") => "connection refused",
            _ if message.contains("permission denied") => "permission denied",
            _ if message.contains("panicked at") => "server panic",
            _ if message.contains("MCP") => "MCP",
            _ if message.contains("provider") => "provider",
            _ => "server",
        });
    }
    if target.ends_with("::commands::local_environment") {
        for (needle, label) in [
            (
                "sidecar: Failed { reason: MigrationFailed",
                "database migration",
            ),
            (
                "sidecar: Blocked { outcome: BackupFailed",
                "database preflight",
            ),
            (
                "sidecar: Blocked { outcome: MigrationMismatch",
                "database preflight",
            ),
            ("sidecar: Starting", "server starting"),
            ("sidecar: Ready", "server ready"),
            ("sidecar: Blocked", "server blocked"),
            ("sidecar: Crashed", "server crashed"),
            ("sidecar: Failed", "server failed"),
            ("sidecar: Stopping", "server stopping"),
            ("sidecar: Stopped", "server stopped"),
        ] {
            if message.contains(needle) {
                return Some(label);
            }
        }
    }
    if level > Level::Warn {
        return None;
    }
    Some(
        if target.contains("::remote") || target.contains("::ssh_environment") {
            "remote connection"
        } else if target.contains("::updates") {
            "updates"
        } else if target.contains("::home") {
            "database preflight"
        } else if target.contains("::preview") {
            "preview"
        } else if target.contains("::sidecar") || target.ends_with("::local_environment") {
            "server startup"
        } else {
            "desktop"
        },
    )
}

fn append(events: &mut VecDeque<String>, record: &Record<'_>) {
    let message = record.args().to_string();
    let level = record.level();
    let Some(label) = category(record.target(), level, &message) else {
        return;
    };
    if events.len() == LIMIT {
        events.pop_front();
    }
    let time = Utc::now().format("%H:%M:%SZ").to_string();
    events.push_back(format!("{time} {level} {label}"));
}

pub(crate) fn log_target() -> Target {
    let logger = fern::Dispatch::new()
        .filter(|meta| {
            meta.level() <= Level::Warn || meta.target().ends_with("::commands::local_environment")
        })
        .chain(fern::Output::call(|record| {
            if let Ok(mut events) = EVENTS.try_lock() {
                append(&mut events, record);
            }
        }));
    Target::new(TargetKind::Dispatch(logger))
}

#[tauri::command]
#[specta::specta]
pub fn feedback_log() -> Vec<String> {
    EVENTS
        .lock()
        .map(|events| events.iter().cloned().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::ferrum_level;

    #[test]
    fn only_fixed_categories_reach_the_report() {
        let mut events = VecDeque::new();
        for (target, level, text, expected) in [
            (
                "ferrum",
                Level::Info,
                "2026-12-30T18:30:04.000Z ERROR provider: private",
                "ERROR provider",
            ),
            (
                "ferrum",
                Level::Info,
                "2026-12-30T18:30:04.000Z  WARN MCP private",
                "WARN MCP",
            ),
            (
                "ferrum",
                Level::Warn,
                "database is locked /Users/private/db",
                "WARN database busy",
            ),
            (
                "app::commands::local_environment",
                Level::Info,
                "Ferrum sidecar: Ready { port: 2222 }",
                "INFO server ready",
            ),
            (
                "app::commands::local_environment",
                Level::Error,
                "Ferrum sidecar: Failed { reason: MigrationFailed { backup: /private/db } }",
                "ERROR database migration",
            ),
            (
                "app::commands::local_environment",
                Level::Error,
                "Ferrum sidecar: Blocked { outcome: BackupFailed { error: private } }",
                "ERROR database preflight",
            ),
            (
                "app::commands::local_environment",
                Level::Error,
                "Ferrum sidecar: Blocked { outcome: MigrationMismatch { found: 9000 } }",
                "ERROR database preflight",
            ),
            (
                "app::remote::ssh",
                Level::Error,
                "ssh private@machine --password=private",
                "ERROR remote connection",
            ),
            (
                "private",
                Level::Warn,
                "Authorization: Bearer private",
                "WARN desktop",
            ),
        ] {
            let level = if target == "ferrum" {
                ferrum_level(level, text)
            } else {
                level
            };
            // This is the format tauri-plugin-log hands its nested dispatch.
            let text = format!("[2026-12-30][18:30:04][{target}][{level}] {text}");
            append(
                &mut events,
                &Record::builder()
                    .target(target)
                    .level(level)
                    .args(format_args!("{text}"))
                    .build(),
            );
            let row = events.back().unwrap();
            assert_eq!(&row[10..], expected);
            assert!(!row.contains("private"));
        }
        assert_eq!(category("ferrum", Level::Info, "user text"), None);
        assert_eq!(
            ferrum_level(Level::Warn, "2026-12-30T18:30:04Z INFO user: ERROR"),
            Level::Info
        );
        assert_eq!(
            ferrum_level(
                Level::Info,
                "2026-12-30T18:30:04Z \x1b[31mERROR\x1b[0m provider"
            ),
            Level::Error
        );
        assert_eq!(
            ferrum_level(Level::Warn, "2026-12-30T18:30:04Z DEBUG provider"),
            Level::Debug
        );
        assert_eq!(category("app", Level::Debug, "unknown"), None);
        assert_eq!(
            ferrum_level(Level::Info, "2026-12-30T18:30:04Z INFO user: ERROR"),
            Level::Info
        );
    }

    #[test]
    fn discards_oldest_records() {
        let mut events = VecDeque::from(["old".to_owned()]);
        for _ in 0..LIMIT {
            append(&mut events, &Record::builder().level(Level::Warn).build());
        }
        assert_eq!(events.len(), LIMIT);
        assert!(!events.iter().any(|row| row == "old"));
    }
}
