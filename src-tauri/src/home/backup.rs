//! Copies of `statev2.sqlite`: one per migration level, taken before Ferrum first opens it, and
//! a fresh one each time before Ferrum migrates it.

use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

/// Copies the database to `userdata/backups/statev2-<YYYYMMDD-HHMMSS>.sqlite` unless this
/// level was already backed up. Returns the new copy's path.
pub(super) fn ensure(
    userdata: &Path,
    database: &Path,
    migration: u32,
) -> Result<Option<PathBuf>, String> {
    if marker(userdata, migration).exists() {
        return Ok(None);
    }
    copy(userdata, database, "statev2", migration).map(Some)
}

/// Copies the database to
/// `userdata/backups/statev2-before-migration-<from>-to-<to>-<YYYYMMDD-HHMMSS>.sqlite`, even
/// when an earlier copy exists: the home may have changed since. The copy also stands as the
/// one of level `to`, so the migrated home is not copied again.
pub(super) fn before_migration(
    userdata: &Path,
    database: &Path,
    from: u32,
    to: u32,
) -> Result<PathBuf, String> {
    copy(
        userdata,
        database,
        &format!("statev2-before-migration-{from}-to-{to}"),
        to,
    )
}

fn marker(userdata: &Path, migration: u32) -> PathBuf {
    userdata.join(format!("tauri-backup-{migration}.done"))
}

fn copy(userdata: &Path, database: &Path, name: &str, migration: u32) -> Result<PathBuf, String> {
    let backups = userdata.join("backups");
    std::fs::create_dir_all(&backups)
        .map_err(|error| format!("could not create {}: {error}", backups.display()))?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    // Two copies in the same second, as two quick migration attempts take, get a counter.
    let target = std::iter::once(format!("{name}-{stamp}.sqlite"))
        .chain((1..).map(|n| format!("{name}-{stamp}-{n}.sqlite")))
        .map(|file| backups.join(file))
        .find(|target| !target.exists())
        .expect("an unused backup name");
    let vacuum = || -> rusqlite::Result<()> {
        let conn = Connection::open_with_flags(
            database,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute("VACUUM INTO ?1", [target.to_string_lossy()])?;
        Ok(())
    };
    vacuum().map_err(|error| {
        format!(
            "could not copy {} to {}: {error}",
            database.display(),
            target.display()
        )
    })?;
    let marker = marker(userdata, migration);
    super::write_atomic(&marker, target.to_string_lossy().as_bytes())
        .map_err(|error| format!("could not write {}: {error}", marker.display()))?;
    Ok(target)
}
