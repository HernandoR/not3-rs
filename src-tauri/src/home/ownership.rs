//! Who owns a home. Ferrum, like the TypeScript server, holds an exclusive SQLite transaction
//! on `userdata/server-owner.sqlite` while it runs and publishes itself in
//! `server-runtime.json`. The OS drops the lock when the owner exits, even on SIGKILL.

use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::brand::APP_ID;

const POLL_INTERVAL: Duration = Duration::from_millis(250);
const SIDECAR_RECORD_FILE: &str = "tauri-sidecar.json";

/// The fields of `server-runtime.json` that name the owner.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RuntimeOwner {
    pub(super) pid: u32,
    pub(super) server_version: Option<String>,
}

pub(super) struct OwnerLock {
    userdata: PathBuf,
}

impl OwnerLock {
    pub(super) fn new(userdata: &Path) -> Self {
        Self {
            userdata: userdata.to_path_buf(),
        }
    }

    /// A read-only read is refused with SQLITE_BUSY only while a server holds the lock. Any
    /// other failure, a missing file included, leaves the decision to the server.
    pub(super) fn is_held(&self) -> bool {
        let probe = || -> rusqlite::Result<()> {
            let conn = Connection::open_with_flags(
                self.userdata.join("server-owner.sqlite"),
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            conn.busy_timeout(Duration::ZERO)?;
            conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        };
        matches!(probe(), Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy))
    }

    /// Whether the lock is free, or frees within `grace`.
    pub(super) fn await_release(&self, grace: Duration) -> bool {
        let deadline = Instant::now() + grace;
        while self.is_held() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        true
    }

    /// The live process recorded as the owner. Only meaningful while the lock is held: a live
    /// pid alone may have been reused.
    pub(super) fn live_owner(&self) -> Option<RuntimeOwner> {
        let raw = std::fs::read_to_string(self.userdata.join("server-runtime.json")).ok()?;
        let owner: RuntimeOwner = serde_json::from_str(&raw).ok()?;
        process::is_alive(owner.pid).then_some(owner)
    }
}

/// The sidecar this app last started on the home, written at spawn in
/// `userdata/tauri-sidecar.json`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SidecarRecord {
    pub(crate) pid: u32,
    pub(crate) launcher_id: String,
}

impl SidecarRecord {
    pub(crate) fn new(pid: u32) -> Self {
        Self {
            pid,
            launcher_id: APP_ID.to_string(),
        }
    }

    pub(crate) fn read(userdata: &Path) -> Option<Self> {
        let raw = std::fs::read_to_string(userdata.join(SIDECAR_RECORD_FILE)).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub(crate) fn write(&self, userdata: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        super::write_atomic(&userdata.join(SIDECAR_RECORD_FILE), &json)
    }

    pub(super) fn started(&self, owner: &RuntimeOwner) -> bool {
        self.launcher_id == APP_ID && self.pid == owner.pid
    }
}

/// Signals to a process the shell did not necessarily spawn itself.
pub(super) mod process {
    #[cfg(unix)]
    pub(in crate::home) fn is_alive(pid: u32) -> bool {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        if pid <= 0 {
            return false;
        }
        // SAFETY: signal 0 only probes the process.
        let probed = unsafe { libc::kill(pid, 0) };
        // EPERM still means the process exists.
        probed == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    /// A process that still owns the lock is alive; Windows needs no finer probe.
    #[cfg(windows)]
    pub(in crate::home) fn is_alive(pid: u32) -> bool {
        pid != 0
    }

    /// Asks the process to stop (SIGTERM). On Windows there is no such request for a
    /// process outside this one's console, so it is killed.
    pub(in crate::home) fn terminate(pid: u32) {
        #[cfg(unix)]
        signal(pid, libc::SIGTERM);
        #[cfg(windows)]
        kill(pid);
    }

    pub(in crate::home) fn kill(pid: u32) {
        #[cfg(unix)]
        signal(pid, libc::SIGKILL);
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("taskkill")
                .args(["/F", "/PID", &pid.to_string()])
                .status();
        }
    }

    #[cfg(unix)]
    fn signal(pid: u32, signal: libc::c_int) {
        if let Ok(pid) = libc::pid_t::try_from(pid) {
            if pid > 0 {
                // SAFETY: sends a signal to one positive pid; never a process group.
                unsafe { libc::kill(pid, signal) };
            }
        }
    }
}
