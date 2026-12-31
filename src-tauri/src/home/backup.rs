//! Copies of `statev2.sqlite`: one per migration level, taken before Ferrum first opens it, and
//! a fresh one each time before Ferrum migrates it.

use rusqlite::{Connection, OpenFlags};
use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
/// `userdata/backups/statev2-before-migration-<from>-to-<to>-<YYYYMMDD-HHMMSS>.sqlite`. The copy
/// also stands as the one of level `to`, so the migrated home is not copied again.
///
/// An earlier copy of the same `from` and `to` is reused when it is still a copy of this home:
/// check its ledger, age and saved checksums before handing it to the server. The
/// checksums apply only to migration retries. Regular startup does no hashing.
pub(super) fn before_migration(
    userdata: &Path,
    database: &Path,
    from: u32,
    to: u32,
) -> Result<PathBuf, String> {
    let name = before_migration_name(from, to);
    if let Some(existing) = reusable(userdata, database, &name, from) {
        log::info!("Reusing the copy {} of the home", existing.display());
        return Ok(existing);
    }
    let backup = copy(userdata, database, &name, to)?;
    let checksum = checksum_path(userdata, &backup);
    std::fs::create_dir_all(userdata.join("backup-checksums"))
        .map_err(|error| format!("could not create the checksum directory: {error}"))?;
    let digests = fingerprints(database, &backup)
        .map_err(|error| format!("could not verify {}: {error}", backup.display()))?;
    super::write_atomic(&checksum, digests.as_bytes())
        .map_err(|error| format!("could not write {}: {error}", checksum.display()))?;
    Ok(backup)
}

fn checksum_path(userdata: &Path, backup: &Path) -> PathBuf {
    userdata
        .join("backup-checksums")
        .join(backup.file_name().expect("a named database backup"))
        .with_extension("sha256")
}

/// Bind the copy to the source, including any committed pages still in the WAL.
fn fingerprints(database: &Path, backup: &Path) -> std::io::Result<String> {
    use crate::utils::sha256_of;
    let wal = database.with_extension("sqlite-wal");
    let frames = if wal.try_exists()? && wal.metadata()?.len() > 32 {
        sha256_of(&wal)?
    } else {
        String::new()
    };
    let source = sha256_of(database)?;
    let copy = sha256_of(backup)?;
    Ok(format!("{source}\n{frames}\n{copy}\n"))
}

/// A failed upgrade can leave an intermediate ledger. Recover from the lowest
/// source level, but keep edits made between attempts at that same level.
pub(super) fn recovery_copy(userdata: &Path, to: u32) -> Option<PathBuf> {
    let infix = format!("-to-{to}-");
    let marker = std::fs::read_to_string(marker(userdata, to)).ok();
    let mut found: Vec<_> = backup_files(userdata)
        .into_iter()
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?;
            let rest = stem.strip_prefix("statev2-before-migration-")?;
            let (from, suffix) = rest.split_once(&infix)?;
            let from = from.parse::<u32>().ok()?;
            let (stamp, counter) = suffix.split_at_checked(15)?;
            let time = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S").ok()?;
            let counter = if counter.is_empty() {
                0
            } else {
                counter.strip_prefix('-')?.parse::<u32>().ok()?
            };
            // The last successful copy also disambiguates a clock change.
            let current = marker
                .as_deref()
                .is_some_and(|name| Path::new(name) == path);
            Some((from, Reverse((current, time, counter)), path))
        })
        .collect();
    found.sort();
    // An earlier attempt may have been retried because its copy was damaged.
    // Keep the recovery screen from offering that file.
    found.into_iter().find_map(|(from, _, path)| {
        if has_companion(&path).ok()? {
            return None;
        }
        if !path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let checksum = checksum_path(userdata, &path);
        if occupied(&checksum).ok()? {
            if !checksum.symlink_metadata().ok()?.is_file() {
                return None;
            }
            let saved = std::fs::read_to_string(checksum).ok()?;
            if saved.lines().nth(2)? != crate::utils::sha256_of(&path).ok()? {
                return None;
            }
        }
        let ledger = super::ledger::read(&path).ok()?;
        let head = super::ledger::migratable_head(
            &ledger,
            super::PINNED_LEDGER,
            super::PINNED_MIGRATES_FROM,
        )?;
        (head == from).then_some(path)
    })
}

fn before_migration_name(from: u32, to: u32) -> String {
    format!("statev2-before-migration-{from}-to-{to}")
}

/// Finished copies (`*.sqlite`; a `.partial` is never one).
fn backup_files(userdata: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(userdata.join("backups")) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "sqlite"))
        .collect()
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

fn reusable(userdata: &Path, database: &Path, name: &str, from: u32) -> Option<PathBuf> {
    let wal = database.with_extension("sqlite-wal");
    // A `-wal` counts only when it holds frames (is longer than its 32-byte header): one a
    // server opened and rolled back to leaves it empty.
    let has_frames = std::fs::metadata(&wal).is_ok_and(|meta| meta.len() > 32);
    let last_write = std::iter::once(modified(database))
        .chain(has_frames.then(|| modified(&wal)))
        .flatten()
        .max()?;
    let prefix = format!("{name}-");
    let (copied_at, newest) = backup_files(userdata)
        .into_iter()
        .filter(|path| {
            path.file_name()
                .and_then(|file| file.to_str())
                .is_some_and(|file| file.starts_with(&prefix))
        })
        .filter_map(|path| Some((modified(&path)?, path)))
        .max()?;
    if copied_at <= last_write
        || !newest.symlink_metadata().ok()?.is_file()
        || has_companion(&newest).ok()?
        || std::fs::read_to_string(checksum_path(userdata, &newest)).ok()?
            != fingerprints(database, &newest).ok()?
    {
        return None;
    }
    (super::ledger::read(&newest).ok()?.last()?.0 == from).then_some(newest)
}

fn marker(userdata: &Path, migration: u32) -> PathBuf {
    userdata.join(format!("tauri-backup-{migration}.done"))
}

/// Even a dangling symlink reserves a name. Propagate other failures instead
/// of skipping names forever when the directory itself cannot be read.
fn occupied(path: &Path) -> std::io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn has_companion(path: &Path) -> std::io::Result<bool> {
    for ext in ["sqlite-wal", "sqlite-shm", "sqlite-journal"] {
        if occupied(&path.with_extension(ext))? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn unused_target(userdata: &Path, name: &str, stamp: &str) -> std::io::Result<PathBuf> {
    let backups = userdata.join("backups");
    for n in 0_u32.. {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        let target = backups.join(format!("{name}-{stamp}{suffix}.sqlite"));
        if !occupied(&target)?
            && !has_companion(&target)?
            && !occupied(&checksum_path(userdata, &target))?
        {
            return Ok(target);
        }
    }
    Err(std::io::Error::other("no unused backup name"))
}

fn copy(userdata: &Path, database: &Path, name: &str, migration: u32) -> Result<PathBuf, String> {
    let backups = userdata.join("backups");
    std::fs::create_dir_all(&backups)
        .map_err(|error| format!("could not create {}: {error}", backups.display()))?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let target = unused_target(userdata, name, &stamp).map_err(|error| {
        format!(
            "could not choose a backup name in {}: {error}",
            backups.display()
        )
    })?;
    write_durably(database, &target).map_err(|error| {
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

/// Publish a complete, flushed SQLite snapshot without replacing another
/// launch's copy. A crash can leave side files, so every attempt uses a new
/// private temporary name in the same directory.
fn write_durably(database: &Path, target: &Path) -> Result<(), String> {
    let parent = target.parent().ok_or("backup has no parent directory")?;
    let partial = tempfile::Builder::new()
        .prefix("copy-")
        .suffix(".partial")
        .tempfile_in(parent)
        .map_err(|error| error.to_string())?
        .into_temp_path();
    let conn = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| error.to_string())?;
    // The SQLite backup API keeps implicit rowids and includes committed WAL pages.
    conn.backup(rusqlite::MAIN_DB, &partial, None)
        .map_err(|error| error.to_string())?;
    drop(conn);
    let snapshot = Connection::open(&partial).map_err(|error| error.to_string())?;
    snapshot
        .pragma_update(None, "journal_mode", "DELETE")
        .map_err(|error| error.to_string())?;
    drop(snapshot);
    std::fs::File::open(&partial)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("could not flush {}: {error}", partial.display()))?;
    if has_companion(target).map_err(|error| error.to_string())? {
        return Err("a SQLite companion file appeared at the backup destination".into());
    }
    partial
        .persist_noclobber(target)
        .map_err(|error| format!("could not publish {}: {error}", target.display()))?;
    // Best effort: not every platform can open a directory to flush it.
    if let Ok(directory) = std::fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database(dir: &Path) -> PathBuf {
        let path = dir.join("statev2.sqlite");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (1);")
            .unwrap();
        path
    }

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("copy"))
            .collect()
    }

    #[test]
    fn a_racing_backup_is_not_overwritten_and_the_partial_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let source = database(dir.path());
        let target = dir.path().join("copy.sqlite");

        std::fs::write(&target, b"another backup").unwrap();
        assert!(write_durably(&source, &target).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"another backup");
        assert_eq!(names(dir.path()), ["copy.sqlite"]);
    }

    #[test]
    fn a_copy_that_fails_leaves_no_file_under_the_final_name_or_partial() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("statev2.sqlite");
        std::fs::write(&source, b"this is not a database").unwrap();
        let target = dir.path().join("copy.sqlite");

        assert!(write_durably(&source, &target).is_err());
        assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
    }

    #[test]
    fn a_copy_includes_committed_wal_pages_and_preserves_message_rowids() {
        let dir = tempfile::tempdir().unwrap();
        let source = database(dir.path());
        let writer = Connection::open(&source).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
             INSERT INTO t VALUES (2), (3); DELETE FROM t WHERE id=2;",
            )
            .unwrap();
        assert!(
            source
                .with_extension("sqlite-wal")
                .metadata()
                .unwrap()
                .len()
                > 32
        );
        let target = dir.path().join("copy.sqlite");
        write_durably(&source, &target).unwrap();
        let copy = Connection::open_with_flags(&target, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let rowid: i64 = copy
            .query_row("SELECT rowid FROM t WHERE id=3", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rowid, 3);
        assert_eq!(names(dir.path()), ["copy.sqlite"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(target.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn orphaned_sqlite_side_files_reserve_their_backup_names() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        std::fs::create_dir(&backups).unwrap();
        for name in [
            "copy-now.sqlite-wal",
            "copy-now-1.sqlite-shm",
            "copy-now-2.sqlite-journal",
        ] {
            std::fs::write(backups.join(name), b"orphan").unwrap();
        }
        let next = unused_target(dir.path(), "copy", "now").unwrap();
        assert_eq!(next, backups.join("copy-now-3.sqlite"));
        std::fs::write(next.with_extension("sqlite-journal"), b"late").unwrap();
        assert!(write_durably(&database(dir.path()), &next).is_err());
        assert!(!next.exists());
    }

    #[test]
    fn a_finished_copy_is_the_only_file_left() {
        let dir = tempfile::tempdir().unwrap();
        let source = database(dir.path());
        let target = dir.path().join("copy.sqlite");

        write_durably(&source, &target).unwrap();

        assert_eq!(names(dir.path()), ["copy.sqlite"]);
    }
}
