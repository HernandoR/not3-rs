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
    let older = PINNED_MIGRATES_FROM.unwrap_or(oldest_opened_head()) - 1;
    fixture.write_database(&ledger_up_to(older));
    let before = std::fs::read(fixture.database()).unwrap();

    let outcome = fixture.preflight();

    assert_eq!(
        outcome,
        PreflightOutcome::MigrationMismatch {
            found: older,
            pinned: PINNED_MIGRATION,
            electron_release: release_map::electron_release_for(older),
        }
    );
    assert_eq!(std::fs::read(fixture.database()).unwrap(), before);
    assert!(fixture.backups().is_empty());
}

#[test]
fn a_newer_ledger_is_refused() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(PINNED_MIGRATION + 1));

    // The release named is the one that opens the newer ledger, not the one at the pin: that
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

/// The oldest migration these tests let the pre-flight migrate from, whatever the pin says.
const MIGRATES_FROM: u32 = 119;

impl Fixture {
    fn migrating_preflight(&self) -> PreflightOutcome {
        Preflight::new(&self.home)
            .with_release_grace(Duration::from_millis(500))
            .migrating_from(Some(MIGRATES_FROM))
            .run()
    }
}

#[test]
fn a_home_part_of_the_way_to_the_pin_is_copied_and_handed_over_to_migrate() {
    for head in MIGRATES_FROM..oldest_opened_head() {
        let fixture = Fixture::new();
        fixture.write_database(&ledger_up_to(head));
        let before = std::fs::read(fixture.database()).unwrap();

        let PreflightOutcome::Migrate { from, to, backup } = fixture.migrating_preflight() else {
            panic!("a home at migration {head} should be migrated");
        };

        assert_eq!((from, to), (head, PINNED_MIGRATION));
        assert_eq!(fixture.backups(), vec![backup.clone()]);
        let name = backup.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with(&format!(
                "statev2-before-migration-{head}-to-{PINNED_MIGRATION}-"
            )),
            "{name}"
        );
        assert_eq!(thread_count(&backup), thread_count(&fixture.database()));
        assert_eq!(std::fs::read(fixture.database()).unwrap(), before);
    }
}

/// A copy is told from the database it copies by modification time; let a tick pass.
fn tick() {
    std::thread::sleep(Duration::from_millis(50));
}

#[test]
fn a_0_1_15_home_migrates_with_the_default_pin_and_reuses_its_verified_copy() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(133));
    tick();

    // No migrates_from override here. Check the generated production policy.
    let first = fixture.preflight();
    let PreflightOutcome::Migrate {
        from: 133,
        to: PINNED_MIGRATION,
        backup,
    } = &first
    else {
        panic!("expected automatic migration of a 0.1.15 home: {first:?}");
    };
    assert_eq!(fixture.preflight(), first);
    assert_eq!(fixture.backups(), vec![backup.clone()]);
    assert_eq!(thread_count(backup), 25);
    assert_eq!(thread_count(&fixture.database()), 25);
    assert_eq!(ledger::read(backup).unwrap().last().unwrap().0, 133);
}

fn migrate_backup(fixture: &Fixture) -> PathBuf {
    let PreflightOutcome::Migrate { backup, .. } = fixture.migrating_preflight() else {
        panic!("expected a migration");
    };
    backup
}

#[test]
fn a_repeated_attempt_on_an_unchanged_home_reuses_the_copy_which_also_serves_the_migrated_home() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(MIGRATES_FROM));
    tick();

    let first = migrate_backup(&fixture);
    let second = migrate_backup(&fixture);

    assert_eq!(first, second);
    assert_eq!(fixture.backups(), vec![first]);
    // Once Ferrum has migrated the home, the copy is the one of the pinned level.
    std::fs::remove_file(fixture.database()).unwrap();
    fixture.write_database(&ledger_up_to(PINNED_MIGRATION));
    assert_eq!(
        fixture.migrating_preflight(),
        PreflightOutcome::Ready { backup: None }
    );
    assert_eq!(fixture.backups().len(), 1);
}

#[test]
fn a_modified_backup_with_the_right_ledger_is_replaced_on_retry() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(MIGRATES_FROM));
    tick();
    let first = migrate_backup(&fixture);
    Connection::open(&first)
        .unwrap()
        .execute("DELETE FROM projection_threads", [])
        .unwrap();
    assert_eq!(thread_count(&first), 0);
    let second = migrate_backup(&fixture);
    assert_ne!(first, second);
    assert_eq!(thread_count(&second), 25);
    assert_eq!(thread_count(&fixture.database()), 25);
    assert_eq!(fixture.backups().len(), 2);
    assert_eq!(
        backup::recovery_copy(&fixture.userdata(), PINNED_MIGRATION),
        Some(second)
    );
}

#[test]
fn a_home_changed_since_the_copy_gets_a_fresh_one() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(MIGRATES_FROM));
    tick();
    let first = migrate_backup(&fixture);
    tick();
    Connection::open(fixture.database())
        .unwrap()
        .execute(
            "INSERT INTO projection_threads (id, title) VALUES ('new', 'new')",
            [],
        )
        .unwrap();

    let second = migrate_backup(&fixture);

    assert_ne!(first, second);
    assert_eq!(fixture.backups().len(), 2);
    assert_eq!(thread_count(&second), thread_count(&fixture.database()));
    assert_eq!(
        backup::recovery_copy(&fixture.userdata(), PINNED_MIGRATION),
        Some(second)
    );
}

#[test]
fn recovery_orders_same_second_retries_by_numeric_counter() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(MIGRATES_FROM));
    let backups = fixture.userdata().join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    let stem =
        format!("statev2-before-migration-{MIGRATES_FROM}-to-{PINNED_MIGRATION}-20260101-120000");
    let earlier = backups.join(format!("{stem}-9.sqlite"));
    let later = backups.join(format!("{stem}-10.sqlite"));
    for path in [&earlier, &later] {
        std::fs::copy(fixture.database(), path).unwrap();
    }
    assert_eq!(
        backup::recovery_copy(&fixture.userdata(), PINNED_MIGRATION),
        Some(later.clone())
    );
    std::fs::write(later.with_extension("sqlite-wal"), b"stale").unwrap();
    assert_eq!(
        backup::recovery_copy(&fixture.userdata(), PINNED_MIGRATION),
        Some(earlier)
    );
}

#[test]
fn a_copy_of_another_level_is_not_reused() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(MIGRATES_FROM));
    tick();
    let first = migrate_backup(&fixture);
    tick();
    std::fs::remove_file(fixture.database()).unwrap();
    fixture.write_database(&ledger_up_to(MIGRATES_FROM + 1));
    tick();

    let second = migrate_backup(&fixture);

    assert_ne!(first, second);
    assert_eq!(fixture.backups().len(), 2);
    // The copy of the home from before the upgrade, not the part-way one.
    assert_eq!(
        backup::recovery_copy(&fixture.userdata(), PINNED_MIGRATION),
        Some(first)
    );
}

#[test]
fn a_home_older_than_the_oldest_migratable_is_refused_unchanged() {
    let fixture = Fixture::new();
    let older = MIGRATES_FROM - 1;
    fixture.write_database(&ledger_up_to(older));
    let before = std::fs::read(fixture.database()).unwrap();

    assert_eq!(
        fixture.migrating_preflight(),
        PreflightOutcome::MigrationMismatch {
            found: older,
            pinned: PINNED_MIGRATION,
            electron_release: release_map::electron_release_for(older),
        }
    );
    assert_eq!(std::fs::read(fixture.database()).unwrap(), before);
    assert!(fixture.backups().is_empty());
}

#[test]
fn a_ledger_that_is_not_the_start_of_the_pinned_one_is_not_migrated() {
    let head = MIGRATES_FROM + 2;
    let mut renamed = ledger_up_to(head);
    renamed[59].1 = "SomeOtherMigration";
    let mut gap = ledger_up_to(head);
    gap.retain(|(id, _)| *id != 100);
    for ledger in [renamed, gap] {
        let fixture = Fixture::new();
        fixture.write_database(&ledger);

        assert!(matches!(
            fixture.migrating_preflight(),
            PreflightOutcome::MigrationMismatch { found, electron_release: None, .. } if found == head
        ));
        assert!(fixture.backups().is_empty());
    }
}

#[test]
fn a_home_is_not_migrated_when_the_pinned_ferrum_never_migrates() {
    let fixture = Fixture::new();
    fixture.write_database(&ledger_up_to(MIGRATES_FROM));

    let outcome = Preflight::new(&fixture.home)
        .with_release_grace(Duration::from_millis(500))
        .migrating_from(None)
        .run();

    assert!(
        matches!(outcome, PreflightOutcome::MigrationMismatch {
            found, electron_release: Some("v0.1.0"), ..
        } if found == MIGRATES_FROM),
        "{outcome:?}"
    );
    assert!(fixture.backups().is_empty());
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

#[test]
fn a_missing_default_database_with_move_or_live_evidence_is_not_a_fresh_home() {
    for name in [
        "statev2.sqlite.moved-20261213T000000Z",
        "ferrum-private.sqlite.moved-20261213T000000Z",
        "ferrum-private.sqlite",
        "statev2.sqlite-wal",
        "statev2.sqlite-shm",
        "statev2.sqlite-journal",
        "ferrum-private.sqlite-wal",
        "ferrum-private.sqlite-shm",
        "ferrum-private.sqlite-journal",
        "backups/live/statev2.sqlite",
        "backups/live/ferrum-private.sqlite",
        "backups/live/live.json",
    ] {
        let fixture = Fixture::new();
        let prior = fixture.userdata().join(name);
        std::fs::create_dir_all(prior.parent().unwrap()).unwrap();
        std::fs::write(&prior, b"preserve").unwrap();
        let PreflightOutcome::BackupFailed { error } = fixture.preflight() else {
            panic!("expected missing database to block startup with {name}");
        };
        assert!(error.contains("previous database folder"));
        assert!(error.contains("statev2.sqlite"));
        assert!(!fixture.database().exists());
        assert_eq!(std::fs::read(&prior).unwrap(), b"preserve");
    }
}

#[test]
fn only_a_previously_launched_home_needs_its_external_database_back() {
    let fixture = Fixture::new();
    let userdata = fixture.userdata();
    std::fs::create_dir_all(userdata.join("backups/live")).unwrap();
    std::fs::write(userdata.join("environment-id"), "preset").unwrap();
    std::fs::write(userdata.join("server-owner.sqlite"), b"").unwrap();
    assert_eq!(
        fixture.preflight(),
        PreflightOutcome::Ready { backup: None }
    );

    // A sidecar started with an external database on its first run has no
    // moved files and may never have completed a live backup.
    SidecarRecord::new(1234).write(&userdata).unwrap();
    assert!(matches!(
        fixture.preflight(),
        PreflightOutcome::BackupFailed { .. }
    ));
    assert!(!fixture.database().exists());

    fixture.write_database(&ledger_up_to(PINNED_MIGRATION));
    assert!(matches!(
        fixture.preflight(),
        PreflightOutcome::Ready { backup: Some(_) }
    ));
}

#[test]
fn migration_progress_tracks_only_pending_committed_ledger_steps() {
    let fixture = Fixture::new();
    let start = PINNED_LEDGER.len() - 2;
    let from = PINNED_LEDGER[start - 1].0;
    assert_eq!(migration_progress(&fixture.userdata(), from), None);
    fixture.write_database(&PINNED_LEDGER[..start]);
    let mut conn = Connection::open(fixture.database()).unwrap();
    for (index, (id, name)) in PINNED_LEDGER[start..].iter().enumerate() {
        let tx = conn.transaction().unwrap();
        tx.execute(
            "INSERT INTO effect_sql_migrations (migration_id, name) VALUES (?1, ?2)",
            rusqlite::params![id, name],
        )
        .unwrap();
        assert_eq!(
            migration_progress(&fixture.userdata(), from),
            Some(MigrationProgress {
                current: index as u32 + 1,
                total: 2
            })
        );
        tx.commit().unwrap();
    }
    assert_eq!(migration_progress(&fixture.userdata(), from), None);
}
