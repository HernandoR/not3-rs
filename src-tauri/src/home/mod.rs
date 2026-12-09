//! The home pre-flight: before the shell starts Ferrum on `~/.not3`, it checks that no other
//! server owns the home, that the database is at exactly the pinned migration ledger, and that
//! a backup of this migration level exists. It never writes `statev2.sqlite`.

mod backup;
mod ledger;
mod ledger_pin;
mod ownership;
mod release_map;
#[cfg(test)]
mod tests;

pub(crate) use ledger_pin::PINNED_MIGRATION;
use ledger_pin::{PINNED_LATER_MIGRATIONS, PINNED_LEDGER};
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
    /// Another server holds the home. `pid` and `version` come from its runtime record.
    OwnedByOther {
        pid: Option<u32>,
        version: Option<String>,
    },
    /// The database ledger is not the pinned one. `electron_release` is the Electron Not3
    /// release whose ledger matches the pin.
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
}

impl Preflight {
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            release_grace: RELEASE_GRACE,
        }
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
            return if userdata.join("state.sqlite").exists() {
                PreflightOutcome::V1Only
            } else {
                PreflightOutcome::Ready { backup: None }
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
            // An older ledger is upgraded by the release at the pin; a newer one is opened only
            // by the release that wrote it.
            let opener = found.max(PINNED_MIGRATION);
            return PreflightOutcome::MigrationMismatch {
                found,
                pinned: PINNED_MIGRATION,
                electron_release: release_map::electron_release_for(opener),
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
