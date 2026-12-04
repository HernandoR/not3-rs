//! The migration ledger of `statev2.sqlite`, read the way Ferrum reads it: read-only, so
//! nothing in the file changes.

use rusqlite::{Connection, OpenFlags};
use std::path::Path;

pub(super) fn read(database: &Path) -> rusqlite::Result<Vec<(u32, String)>> {
    let conn = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let has_ledger: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'effect_sql_migrations')",
        [],
        |row| row.get(0),
    )?;
    if !has_ledger {
        return Ok(Vec::new());
    }
    let mut statement =
        conn.prepare("SELECT migration_id, name FROM effect_sql_migrations ORDER BY migration_id")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

/// The recorded head when the ledger is not exactly the pinned one. Ferrum refuses any
/// difference (older, newer, or a renamed migration), so the shell does too.
pub(super) fn mismatched_head(recorded: &[(u32, String)], pinned: &[(u32, &str)]) -> Option<u32> {
    let same = recorded.len() == pinned.len()
        && recorded
            .iter()
            .zip(pinned)
            .all(|((id, name), (pinned_id, pinned_name))| id == pinned_id && name == pinned_name);
    (!same).then(|| recorded.iter().map(|(id, _)| *id).max().unwrap_or(0))
}
