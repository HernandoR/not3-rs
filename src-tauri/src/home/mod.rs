//! The home pre-flight: before the shell starts Ferrum on `~/.not3`, it checks that no other
//! server owns the home, that the database is at exactly the pinned migration ledger, and that
//! a backup of this migration level exists. A home part of the way to the pinned ledger, from
//! the oldest migration the pinned Ferrum migrates from, is backed up afresh and handed to
//! Ferrum to migrate. The pre-flight itself never writes `statev2.sqlite`.

mod backup;
mod ledger;
mod ledger_pin;
mod ownership;
mod release_map;
#[cfg(test)]
mod tests;

use ledger_pin::PINNED_LATER_MIGRATIONS;
pub(crate) use ledger_pin::{PINNED_LEDGER, PINNED_MIGRATES_FROM, PINNED_MIGRATION};
pub(crate) use ownership::SidecarRecord;
use ownership::{process, OwnerLock};
use serde::Serialize;
use specta::Type;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long a quitting owner may keep the lock: the Electron app's quit stop timeout (7 s)
/// plus 3 s, as Electron Not3 waits after an update relaunch.
const RELEASE_GRACE: Duration = Duration::from_secs(10);
/// How long our own orphaned sidecar gets to stop on SIGTERM before it is killed.
const ORPHAN_TERMINATE_GRACE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct MigrationProgress {
    current: u32,
    total: u32,
}

/// Ferrum commits each ledger entry with its migration. Only count committed
/// steps in the exact prefix accepted by preflight. The current step is one-based.
pub(crate) fn migration_progress(userdata: &Path, from: u32) -> Option<MigrationProgress> {
    let recorded = ledger::read(&userdata.join("statev2.sqlite")).ok()?;
    let head = ledger::migratable_head(&recorded, PINNED_LEDGER, PINNED_MIGRATES_FROM)?;
    if head < from {
        return None;
    }
    let steps = PINNED_LEDGER.iter().filter(|(id, _)| *id > from);
    Some(MigrationProgress {
        current: 1 + steps.clone().take_while(|(id, _)| *id <= head).count() as u32,
        total: steps.count() as u32,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PreflightOutcome {
    /// Ferrum may start. `backup` is the copy taken by this run, if any.
    Ready {
        backup: Option<PathBuf>,
    },
    /// Ferrum may start and must migrate the home from migration `from` to `to` first.
    /// `backup` is the copy of the home taken just now, before any of it.
    Migrate {
        from: u32,
        to: u32,
        backup: PathBuf,
    },
    /// Another server holds the home. `pid` and `version` come from its runtime record.
    OwnedByOther {
        pid: Option<u32>,
        version: Option<String>,
    },
    /// The database ledger is not the pinned one. `electron_release` is the Electron Not3
    /// release that opens the home as it is, when one exists.
    #[serde(rename_all = "camelCase")]
    MigrationMismatch {
        found: u32,
        pinned: u32,
        electron_release: Option<&'static str>,
    },
    /// Only the V1 `state.sqlite` exists, which Ferrum does not import.
    V1Only,
    BackupFailed {
        error: String,
    },
}

pub struct Preflight {
    home: PathBuf,
    release_grace: Duration,
    migrates_from: Option<u32>,
}

impl Preflight {
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            release_grace: RELEASE_GRACE,
            migrates_from: PINNED_MIGRATES_FROM,
        }
    }

    /// The oldest migration the Ferrum to be started migrates from, `None` when it never
    /// migrates; [`PINNED_MIGRATES_FROM`] unless a test says otherwise.
    pub(crate) fn migrating_from(mut self, oldest: Option<u32>) -> Self {
        self.migrates_from = oldest;
        self
    }

    #[cfg(test)]
    fn with_release_grace(mut self, grace: Duration) -> Self {
        self.release_grace = grace;
        self
    }

    pub fn run(&self) -> PreflightOutcome {
        let userdata = self.home.join("userdata");
        if let Some(refusal) = self.claim_ownership(&userdata) {
            return refusal;
        }
        let database = userdata.join("statev2.sqlite");
        if !database.exists() {
            if userdata.join("state.sqlite").exists() {
                return PreflightOutcome::V1Only;
            }
            return match has_previous_database(&userdata) {
                Ok(false) => PreflightOutcome::Ready { backup: None },
                Ok(true) => PreflightOutcome::BackupFailed {
                    error: format!(
                        "The previous statev2.sqlite is missing from {}. Stop all Ferrum servers and back up both folders. Restore a consistent copy of statev2.sqlite and its matching ferrum-private.sqlite (if present) from the previous database folder here, then restart the app.",
                        userdata.display()
                    ),
                },
                Err(error) => PreflightOutcome::BackupFailed {
                    error: format!("Could not inspect {} for a previous database: {error}", userdata.display()),
                },
            };
        }
        let recorded = match ledger::read(&database) {
            Ok(recorded) => recorded,
            // Unreadable means it cannot be backed up either.
            Err(error) => {
                return PreflightOutcome::BackupFailed {
                    error: format!(
                        "could not read the migration ledger of {}: {error}",
                        database.display()
                    ),
                }
            }
        };
        if let Some(found) =
            ledger::mismatched_head(&recorded, PINNED_LEDGER, PINNED_LATER_MIGRATIONS)
        {
            if let Some(from) =
                ledger::migratable_head(&recorded, PINNED_LEDGER, self.migrates_from)
            {
                return match backup::before_migration(&userdata, &database, from, PINNED_MIGRATION)
                {
                    Ok(backup) => PreflightOutcome::Migrate {
                        from,
                        to: PINNED_MIGRATION,
                        backup,
                    },
                    Err(error) => PreflightOutcome::BackupFailed { error },
                };
            }
            // A renamed or missing migration can have the same final number
            // as an Electron release. Never suggest opening a divergent ledger.
            let electron_release = ledger::prefix_head(&recorded, PINNED_LEDGER)
                .and_then(release_map::electron_release_for);
            return PreflightOutcome::MigrationMismatch {
                found,
                pinned: PINNED_MIGRATION,
                electron_release,
            };
        }
        match backup::ensure(&userdata, &database, PINNED_MIGRATION) {
            Ok(backup) => PreflightOutcome::Ready { backup },
            Err(error) => PreflightOutcome::BackupFailed { error },
        }
    }

    /// `None` once the home is free: never held, released by a quitting owner, or freed by
    /// killing a sidecar this app started and then lost.
    fn claim_ownership(&self, userdata: &Path) -> Option<PreflightOutcome> {
        let lock = OwnerLock::new(userdata);
        if !lock.is_held() {
            return None;
        }
        let orphan = lock
            .live_owner()
            .zip(SidecarRecord::read(userdata))
            .filter(|(owner, record)| record.started(owner));
        if let Some((owner, _)) = orphan {
            log::warn!("Stopping orphaned Ferrum sidecar (pid {})", owner.pid);
            process::terminate(owner.pid);
            if lock.await_release(ORPHAN_TERMINATE_GRACE) {
                return None;
            }
            process::kill(owner.pid);
        }
        if lock.await_release(self.release_grace) {
            return None;
        }
        let owner = lock.live_owner();
        Some(PreflightOutcome::OwnedByOther {
            pid: owner.as_ref().map(|owner| owner.pid),
            version: owner.and_then(|owner| owner.server_version),
        })
    }
}

/// A legacy sidecar could inherit a separate database folder. Never select it
/// from the environment, and never silently replace an existing home with an
/// empty database. An old server started directly on another disk left no
/// moved copy, but did create its identity after opening the database.
fn has_previous_database(userdata: &Path) -> std::io::Result<bool> {
    if !userdata.try_exists()? {
        return Ok(false);
    }
    for entry in std::fs::read_dir(userdata)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("statev2.sqlite.moved-")
            || name.starts_with("ferrum-private.sqlite.moved-")
            || matches!(
                name.as_ref(),
                "statev2.sqlite"
                    | "statev2.sqlite-wal"
                    | "statev2.sqlite-shm"
                    | "statev2.sqlite-journal"
                    | "ferrum-private.sqlite"
                    | "ferrum-private.sqlite-wal"
                    | "ferrum-private.sqlite-shm"
                    | "ferrum-private.sqlite-journal"
            )
        {
            return Ok(true);
        }
    }
    let live = userdata.join("backups/live");
    if live.try_exists()? {
        for entry in std::fs::read_dir(live)? {
            if matches!(
                entry?.file_name().to_str(),
                Some("statev2.sqlite" | "ferrum-private.sqlite" | "live.json")
            ) {
                return Ok(true);
            }
        }
    } else if live.is_symlink() {
        return Ok(true);
    }
    Ok(userdata.join("environment-id").is_file()
        && userdata.join("server-owner.sqlite").is_file()
        && SidecarRecord::read(userdata)
            .is_some_and(|record| record.launcher_id == crate::brand::APP_ID))
}

/// The most recent usable copy at the original ledger level, before any partial migration.
pub(crate) fn original_backup_before_migration(home: &Path, to: u32) -> Option<PathBuf> {
    backup::recovery_copy(&home.join("userdata"), to)
}

/// Writes through a temporary file and a rename, so readers never see a partial file.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, contents, |from, to| std::fs::rename(from, to))
}

/// [`write_atomic`] with the final step given, so a test can fail it.
pub(crate) fn write_atomic_with(
    path: &Path,
    contents: &[u8],
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let file_name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other(format!("{} has no file name", path.display())))?;
    let mut temporary = file_name.to_os_string();
    temporary.push(".tmp");
    let temporary = path.with_file_name(temporary);
    std::fs::write(&temporary, contents)?;
    rename(&temporary, path)
}

/// Both real-binary upgrade fixtures must preserve every migration, including its name.
#[cfg(all(test, unix))]
pub(crate) fn assert_migration(database: &Path, expected: u32) {
    let db =
        rusqlite::Connection::open_with_flags(database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let check: String = db
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(check, "ok", "{}", database.display());
    let rows = ledger::read(database).unwrap();
    assert_eq!(rows.len(), expected as usize);
    let entries = rows.iter().map(|(id, name)| (*id, name.as_str()));
    assert!(
        entries.eq(PINNED_LEDGER
            .iter()
            .chain(PINNED_LATER_MIGRATIONS)
            .copied()
            .take(expected as usize)),
        "unexpected migration ledger in {}",
        database.display()
    );
}
