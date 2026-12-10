//! Copies of `statev2.sqlite`: one per migration level, taken before Ferrum first opens it, and
//! a fresh one each time before Ferrum migrates it.

use rusqlite::{Connection, OpenFlags};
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
/// its ledger head is `from` and it is newer than the last write to the database and its
/// `-wal` frames (a write moves their modification time, and no cheaper check is persistent: `data_version`
/// is per connection). A failed migration that is tried again at every start therefore leaves
/// one copy, not one per start.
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
    copy(userdata, database, &name, to)
}

/// The oldest copy taken before migrating to `to`: the one with the lowest `from` level, which
/// holds the home as it was before the upgrade started, not the part-way homes later attempts
/// copied.
pub(super) fn oldest_before_migration(userdata: &Path, to: u32) -> Option<PathBuf> {
    let infix = format!("-to-{to}-");
    let mut found: Vec<(u32, String, PathBuf)> = backup_files(userdata)
        .into_iter()
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?.to_owned();
            let rest = stem.strip_prefix("statev2-before-migration-")?;
            let (from, stamp) = rest.split_once(&infix)?;
            Some((from.parse().ok()?, stamp.to_owned(), path))
        })
        .collect();
    found.sort();
    found.into_iter().next().map(|(_, _, path)| path)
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
    let mut wal = database.as_os_str().to_owned();
    wal.push("-wal");
    let wal = Path::new(&wal);
    // A `-wal` counts only when it holds frames (is longer than its 32-byte header): one a
    // server opened and rolled back to leaves it empty.
    let has_frames = std::fs::metadata(wal).is_ok_and(|meta| meta.len() > 32);
    let last_write = std::iter::once(modified(database))
        .chain(has_frames.then(|| modified(wal)))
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
    let head = super::ledger::read(&newest).ok()?.last()?.0;
    (copied_at > last_write && head == from).then_some(newest)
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
    write_durably(database, &target, |from, to| std::fs::rename(from, to)).map_err(|error| {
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

/// Copies the database to `<target>.partial`, flushes it, and renames it to `target`, so a
/// crash or a failure leaves no file under the final name that is not a whole copy. The
/// partial file is removed on failure. `rename` is given so a test can fail it.
fn write_durably(
    database: &Path,
    target: &Path,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let mut partial = target.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let _ = std::fs::remove_file(&partial);
    let written = (|| -> Result<(), String> {
        let conn = Connection::open_with_flags(
            database,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|error| error.to_string())?;
        conn.execute("VACUUM INTO ?1", [partial.to_string_lossy()])
            .map_err(|error| error.to_string())?;
        drop(conn);
        std::fs::File::open(&partial)
            .and_then(|file| file.sync_all())
            .map_err(|error| format!("could not flush {}: {error}", partial.display()))?;
        rename(&partial, target)
            .map_err(|error| format!("could not rename {}: {error}", partial.display()))?;
        // Best effort: not every platform can open a directory to flush it.
        if let Some(directory) = target.parent() {
            let _ = std::fs::File::open(directory).and_then(|directory| directory.sync_all());
        }
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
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
    fn a_failed_rename_leaves_no_file_under_the_final_name_or_partial() {
        let dir = tempfile::tempdir().unwrap();
        let source = database(dir.path());
        let target = dir.path().join("copy.sqlite");

        let result = write_durably(&source, &target, |_, _| Err(std::io::Error::other("no")));

        assert!(result.is_err());
        assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
    }

    #[test]
    fn a_copy_that_fails_leaves_no_file_under_the_final_name_or_partial() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("statev2.sqlite");
        std::fs::write(&source, b"this is not a database").unwrap();
        let target = dir.path().join("copy.sqlite");

        assert!(write_durably(&source, &target, |from, to| std::fs::rename(from, to)).is_err());
        assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
    }

    #[test]
    fn a_finished_copy_is_the_only_file_left() {
        let dir = tempfile::tempdir().unwrap();
        let source = database(dir.path());
        let target = dir.path().join("copy.sqlite");

        write_durably(&source, &target, |from, to| std::fs::rename(from, to)).unwrap();

        assert_eq!(names(dir.path()), ["copy.sqlite"]);
    }
}
