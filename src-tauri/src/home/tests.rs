use super::*;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const LOCK_HOLDER_ENV: &str = "NOT3_TEST_LOCK_HOLDER";
const LOCK_HOLDER_TEST: &str = "home::tests::lock_holder_process";

struct Fixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp home");
        let home = dir.path().join(".not3");
        std::fs::create_dir_all(home.join("userdata")).expect("userdata");
        Self { _dir: dir, home }
    }

    fn userdata(&self) -> PathBuf {
        self.home.join("userdata")
    }

    fn database(&self) -> PathBuf {
        self.userdata().join("statev2.sqlite")
    }

    /// A WAL database with the given ledger and a table of rows, as a server leaves it.
    fn write_database(&self, ledger: &[(u32, &str)]) {
        let conn = Connection::open(self.database()).expect("open fixture");
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
            .expect("wal");
        conn.execute_batch(
            "CREATE TABLE effect_sql_migrations (migration_id INTEGER PRIMARY KEY, name TEXT NOT NULL, created_at TEXT);
             CREATE TABLE projection_threads (id TEXT PRIMARY KEY, title TEXT);",
        )
        .expect("schema");
        for (id, name) in ledger {
            conn.execute(
                "INSERT INTO effect_sql_migrations (migration_id, name) VALUES (?1, ?2)",
                rusqlite::params![id, name],
            )
            .expect("ledger row");
        }
        for index in 0..25 {
            conn.execute(
                "INSERT INTO projection_threads (id, title) VALUES (?1, ?2)",
                rusqlite::params![format!("thread-{index}"), "a thread"],
            )
            .expect("thread row");
        }
    }

    fn preflight(&self) -> PreflightOutcome {
        Preflight::new(&self.home)
            .with_release_grace(Duration::from_millis(500))
            .run()
    }

    fn backups(&self) -> Vec<PathBuf> {
        match std::fs::read_dir(self.userdata().join("backups")) {
            Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        }
    }
}

fn ledger_up_to(head: u32) -> Vec<(u32, &'static str)> {
    let mut ledger: Vec<(u32, &'static str)> = PINNED_LEDGER
        .iter()
        .chain(PINNED_LATER_MIGRATIONS)
        .copied()
        .filter(|(id, _)| *id <= head)
        .collect();
    for id in (PINNED_MIGRATION + 1)..=head {
        ledger.push((id, "FutureMigration"));
    }
    ledger
}

fn thread_count(path: &Path) -> i64 {
    Connection::open(path)
        .expect("open copy")
        .query_row("SELECT count(*) FROM projection_threads", [], |row| {
            row.get(0)
        })
        .expect("count")
}

/// Holds `server-owner.sqlite` the way a server does, from a separate process: this test
/// binary re-run in helper mode.
struct LockHolder {
    child: Child,
}

impl LockHolder {
    fn spawn(userdata: &Path) -> Self {
        let ready = userdata.join("lock-holder.ready");
        let child = Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", LOCK_HOLDER_TEST, "--ignored", "--nocapture"])
            .env(LOCK_HOLDER_ENV, userdata)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn lock holder");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !ready.exists() {
            assert!(Instant::now() < deadline, "lock holder never took the lock");
            std::thread::sleep(Duration::from_millis(20));
        }
        Self { child }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn publish_runtime_record(&self, userdata: &Path) {
        let record = serde_json::json!({
            "version": 1,
            "pid": self.pid(),
            "port": 3773,
            "origin": "http://127.0.0.1:3773",
            "startedAt": "2026-12-03T00:00:00.000Z",
            "serverVersion": "0.1.13",
        });
        std::fs::write(userdata.join("server-runtime.json"), record.to_string())
            .expect("runtime record");
    }

    fn has_exited(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if self.child.try_wait().expect("wait").is_some() {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for LockHolder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
#[ignore]
fn lock_holder_process() {
    let Some(userdata) = std::env::var_os(LOCK_HOLDER_ENV) else {
        return;
    };
    let userdata = PathBuf::from(userdata);
    let conn = Connection::open(userdata.join("server-owner.sqlite")).expect("open lock");
    conn.execute_batch("BEGIN EXCLUSIVE;").expect("take lock");
    std::fs::write(userdata.join("lock-holder.ready"), b"").expect("ready");
    std::thread::sleep(Duration::from_secs(120));
}

/// The oldest head the pinned Ferrum opens: the end of its reference ledger.
fn oldest_opened_head() -> u32 {
    PINNED_LEDGER.last().expect("pinned ledger").0
}

#[test]
fn every_head_the_pinned_ferrum_opens_is_ready() {
    for head in oldest_opened_head()..=PINNED_MIGRATION {
        let fixture = Fixture::new();
        fixture.write_database(&ledger_up_to(head));
        assert!(
            matches!(fixture.preflight(), PreflightOutcome::Ready { .. }),
            "a home at migration {head} should open"
        );
    }
}

#[test]
fn a_later_migration_without_the_one_before_it_is_refused() {
    let Some(last) = PINNED_LATER_MIGRATIONS.last().copied() else {
        return;
    };
    if PINNED_LATER_MIGRATIONS.len() < 2 {
        return;
    }
    let fixture = Fixture::new();
    let mut ledger = PINNED_LEDGER.to_vec();
    ledger.push(last);
    fixture.write_database(&ledger);

    assert!(matches!(
        fixture.preflight(),
        PreflightOutcome::MigrationMismatch { found, .. } if found == last.0
    ));
}

#[test]
fn an_older_ledger_is_refused_unchanged() {
    let fixture = Fixture::new();
    let older = oldest_opened_head() - 1;
    fixture.write_database(&ledger_up_to(older));
    let before = std::fs::read(fixture.database()).unwrap();

    let outcome = fixture.preflight();

    assert_eq!(
        outcome,
        PreflightOutcome::MigrationMismatch {
            found: older,
            pinned: PINNED_MIGRATION,
            electron_release: release_map::electron_release_for(PINNED_MIGRATION),
        }
    );
    assert_eq!(std::fs::read(fixture.database()).unwrap(), before);
    assert!(fixture.backups().is_empty());
}

#[test]
fn a_newer_ledger_is_refused() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(PINNED_MIGRATION + 1));

    // The release named is the one that wrote the newer ledger, not the one at the pin: that
    // one cannot open it either.
    assert_eq!(
        fixture.preflight(),
        PreflightOutcome::MigrationMismatch {
            found: PINNED_MIGRATION + 1,
            pinned: PINNED_MIGRATION,
            electron_release: release_map::electron_release_for(PINNED_MIGRATION + 1),
        }
    );
}

#[test]
fn a_ledger_with_a_different_name_is_refused_unchanged() {
    let fixture = Fixture::new();
    let mut ledger = ledger_up_to(PINNED_MIGRATION);
    ledger[59].1 = "SomeOtherMigration";
    fixture.write_database(&ledger);
    let before = std::fs::read(fixture.database()).unwrap();

    assert!(matches!(
        fixture.preflight(),
        PreflightOutcome::MigrationMismatch {
            found: PINNED_MIGRATION,
            pinned: PINNED_MIGRATION,
            ..
        }
    ));
    assert_eq!(std::fs::read(fixture.database()).unwrap(), before);
}

#[test]
fn a_home_owned_by_another_process_is_refused() {
    let fixture = Fixture::new();
    let holder = LockHolder::spawn(&fixture.userdata());
    holder.publish_runtime_record(&fixture.userdata());

    assert_eq!(
        fixture.preflight(),
        PreflightOutcome::OwnedByOther {
            pid: Some(holder.pid()),
            version: Some("0.1.13".into()),
        }
    );
}

#[test]
fn our_orphaned_sidecar_is_killed() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(PINNED_MIGRATION));
    let mut holder = LockHolder::spawn(&fixture.userdata());
    holder.publish_runtime_record(&fixture.userdata());
    SidecarRecord::new(holder.pid())
        .write(&fixture.userdata())
        .expect("sidecar record");

    let outcome = fixture.preflight();

    assert!(holder.has_exited(), "the orphan is still running");
    assert!(
        matches!(outcome, PreflightOutcome::Ready { .. }),
        "{outcome:?}"
    );
}

#[test]
fn a_matching_ledger_is_backed_up_once_per_level() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(PINNED_MIGRATION));

    let PreflightOutcome::Ready {
        backup: Some(backup),
    } = fixture.preflight()
    else {
        panic!("expected a backup");
    };

    assert_eq!(fixture.backups(), vec![backup.clone()]);
    let name = backup.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with("statev2-") && name.ends_with(".sqlite") && name.len() == 30,
        "{name}"
    );
    assert_eq!(thread_count(&backup), thread_count(&fixture.database()));
    assert!(fixture
        .userdata()
        .join(format!("tauri-backup-{PINNED_MIGRATION}.done"))
        .exists());

    assert_eq!(
        fixture.preflight(),
        PreflightOutcome::Ready { backup: None }
    );
    assert_eq!(fixture.backups().len(), 1);
}

#[test]
fn a_v1_only_home_is_refused() {
    let fixture = Fixture::new();
    Connection::open(fixture.userdata().join("state.sqlite"))
        .unwrap()
        .execute_batch("CREATE TABLE projects (id TEXT);")
        .unwrap();

    assert_eq!(fixture.preflight(), PreflightOutcome::V1Only);
}

/// An unwritable backups folder. A path that is a file stands in for a read-only directory,
/// which would not stop a test running as root.
#[test]
fn a_failed_backup_blocks_the_launch() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(PINNED_MIGRATION));
    std::fs::write(fixture.userdata().join("backups"), b"").unwrap();

    assert!(matches!(
        fixture.preflight(),
        PreflightOutcome::BackupFailed { .. }
    ));
    assert!(!fixture
        .userdata()
        .join(format!("tauri-backup-{PINNED_MIGRATION}.done"))
        .exists());
}

#[test]
fn an_empty_home_is_ready_without_a_backup() {
    let fixture = Fixture::new();

    assert_eq!(
        fixture.preflight(),
        PreflightOutcome::Ready { backup: None }
    );
    assert!(fixture.backups().is_empty());
}
