//! One copy of `statev2.sqlite` per migration level, taken before Ferrum first opens it.

use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

/// Copies the database to `userdata/backups/statev2-<YYYYMMDD-HHMMSS>.sqlite` unless this
/// level was already backed up. Returns the new copy's path.
pub(super) fn ensure(
    userdata: &Path,
    database: &Path,
    migration: u32,
) -> Result<Option<PathBuf>, String> {
    let marker = userdata.join(format!("tauri-backup-{migration}.done"));
    if marker.exists() {
        return Ok(None);
    }
    let backups = userdata.join("backups");
    std::fs::create_dir_all(&backups)
        .map_err(|error| format!("could not create {}: {error}", backups.display()))?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let target = backups.join(format!("statev2-{stamp}.sqlite"));
    let copy = || -> rusqlite::Result<()> {
        let conn = Connection::open_with_flags(
            database,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute("VACUUM INTO ?1", [target.to_string_lossy()])?;
        Ok(())
    };
    copy().map_err(|error| {
        format!(
            "could not copy {} to {}: {error}",
            database.display(),
            target.display()
        )
    })?;
    super::write_atomic(&marker, target.to_string_lossy().as_bytes())
        .map_err(|error| format!("could not write {}: {error}", marker.display()))?;
    Ok(Some(target))
}
