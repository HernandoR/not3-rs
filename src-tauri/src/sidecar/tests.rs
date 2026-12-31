//! The supervisor against stub sidecars: a shell script that re-runs this test binary in a
//! helper mode, whose behavior the `NOT3_STUB_MODE` variable picks.

use super::*;
use crate::utils::free_port;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const STUB_TEST: &str = "sidecar::tests::stub_sidecar_process";
const STUB_MODE: &str = "NOT3_STUB_MODE";
const STUB_DIR: &str = "NOT3_STUB_DIR";
#[cfg(target_os = "linux")]
const PARENT_TEST: &str = "sidecar::tests::sidecar_parent_process";
const PARENT_DIR: &str = "NOT3_PARENT_DIR";

/// `#!/bin/sh` wrapper that records Ferrum's arguments, one per line, and runs the stub test.
fn stub_binary() -> &'static Path {
    static STUB: OnceLock<PathBuf> = OnceLock::new();
    STUB.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("not3-sidecar-stub-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ferrum-stub");
        let test_binary = std::env::current_exe().unwrap();
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >\"${STUB_DIR}/args\"\nexec '{}' --exact {STUB_TEST} --ignored --nocapture --test-threads 1\n",
            test_binary.display()
        );
        std::fs::write(&path, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    })
}

struct Harness {
    dir: tempfile::TempDir,
    states: Arc<Mutex<Vec<SidecarState>>>,
    pauses: Arc<Mutex<Vec<Duration>>>,
}

impl Harness {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            states: Arc::default(),
            pauses: Arc::default(),
        }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join(".not3")
    }

    fn stub_dir(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    fn config(&self, mode: &str) -> SidecarConfig {
        let mut config = SidecarConfig::new(stub_binary().to_path_buf(), self.home());
        config.preferred_port = free_port();
        config.inherited_env = vec![
            (STUB_MODE.into(), mode.into()),
            (STUB_DIR.into(), self.stub_dir().into_os_string()),
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
            ("T3CODE_RELAY_URL".into(), "https://relay.example".into()),
            ("T3CODE_CLERK_PUBLISHABLE_KEY".into(), "pk_test".into()),
            ("T3CODE_PORT".into(), "1".into()),
        ];
        config.pause = Pause::Recorded(self.pauses.clone());
        config
    }

    fn start(&self, mode: &str) -> Sidecar {
        let states = self.states.clone();
        Sidecar::start(self.config(mode), move |state| {
            states.lock().unwrap().push(state.clone())
        })
    }

    fn wait_for(&self, done: impl Fn(&SidecarState) -> bool) -> SidecarState {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(state) = self.states.lock().unwrap().iter().find(|s| done(s)) {
                return state.clone();
            }
            assert!(
                Instant::now() < deadline,
                "timed out; states: {:?}",
                self.states.lock().unwrap()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A home whose ledger is the pinned one up to `head`.
    fn write_database(&self, head: u32) {
        let userdata = self.home().join("userdata");
        std::fs::create_dir_all(&userdata).unwrap();
        Self::write_ledger(&userdata.join("statev2.sqlite"), head);
    }

    fn write_ledger(path: &Path, head: u32) {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE effect_sql_migrations (migration_id INTEGER PRIMARY KEY, name TEXT NOT NULL);",
        )
        .unwrap();
        for (id, name) in crate::home::PINNED_LEDGER
            .iter()
            .filter(|(id, _)| *id <= head)
        {
            conn.execute(
                "INSERT INTO effect_sql_migrations (migration_id, name) VALUES (?1, ?2)",
                rusqlite::params![id, name],
            )
            .unwrap();
        }
    }

    fn arguments(&self) -> Vec<String> {
        std::fs::read_to_string(self.stub_dir().join("args"))
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
    }

    fn runs(&self) -> usize {
        std::fs::read_to_string(self.stub_dir().join("runs"))
            .map(|runs| runs.lines().count())
            .unwrap_or(0)
    }
}

fn is_ready(state: &SidecarState) -> bool {
    matches!(state, SidecarState::Ready { .. })
}

fn is_failed(state: &SidecarState) -> bool {
    matches!(state, SidecarState::Failed { .. })
}

#[test]
fn a_stub_that_reads_stdin_to_eof_becomes_ready() {
    let harness = Harness::new();
    let sidecar = harness.start("serve");
    harness.wait_for(is_ready);
    sidecar.stop();
}

#[test]
fn the_bootstrap_names_the_home_and_token_and_the_env_is_scrubbed() {
    let harness = Harness::new();
    let sidecar = harness.start("serve");
    harness.wait_for(is_ready);
    sidecar.stop();

    let bootstrap: serde_json::Value =
        serde_json::from_slice(&std::fs::read(harness.stub_dir().join("bootstrap.json")).unwrap())
            .unwrap();
    assert_eq!(bootstrap["host"], "127.0.0.1");
    assert_eq!(bootstrap["privateHosts"], serde_json::json!([]));
    assert!(harness
        .arguments()
        .windows(2)
        .any(|pair| pair == ["--host", "127.0.0.1"]));
    assert_eq!(bootstrap["t3Home"], harness.home().to_str().unwrap());
    let token = bootstrap["desktopBootstrapToken"].as_str().unwrap();
    assert!(token.len() >= 32, "{token}");
    let env = std::fs::read_to_string(harness.stub_dir().join("env")).unwrap();
    for name in [
        "T3CODE_RELAY_URL",
        "T3CODE_CLERK_PUBLISHABLE_KEY",
        "T3CODE_PORT",
    ] {
        assert!(
            !env.lines()
                .any(|line| line.starts_with(&format!("{name}="))),
            "{name} reached the sidecar"
        );
    }
}

#[test]
fn additional_listeners_are_bootstrapped_as_ip_strings_without_changing_the_primary_host() {
    let harness = Harness::new();
    let supervisor = Supervisor {
        config: harness.config("exit1"),
        stop_requests: mpsc::channel().1,
        on_state: Box::new(|_| {}),
    };
    let mut child = supervisor
        .spawn(
            supervisor.config.preferred_port,
            vec![Ipv4Addr::new(192, 168, 1, 20), Ipv4Addr::new(100, 64, 0, 7)],
            false,
            &supervisor.config.inherited_env,
            None,
        )
        .unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1));
    let bootstrap: serde_json::Value =
        serde_json::from_slice(&std::fs::read(harness.stub_dir().join("bootstrap.json")).unwrap())
            .unwrap();
    assert_eq!(bootstrap["host"], "127.0.0.1");
    assert_eq!(
        bootstrap["privateHosts"],
        serde_json::json!(["192.168.1.20", "100.64.0.7"])
    );
}

#[test]
fn a_taken_port_moves_up_when_not_exposed() {
    let _taken = TcpListener::bind(("127.0.0.1", 3773));
    let port = port::choose(3773, None).unwrap();
    assert!(port > 3773);
    assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
}

#[test]
fn a_taken_port_is_a_conflict_when_exposed() {
    let _taken = TcpListener::bind(("127.0.0.1", 3773));
    assert_eq!(
        port::choose(3773, Some(&[])),
        Err(FailureReason::PortConflict { port: 3773 })
    );
}

#[test]
fn a_sidecar_that_keeps_crashing_is_restarted_three_times_then_fails() {
    let harness = Harness::new();
    let sidecar = harness.start("exit1");
    let failed = harness.wait_for(is_failed);
    sidecar.stop();

    assert_eq!(
        failed,
        SidecarState::Failed {
            reason: FailureReason::RestartsExhausted { exit_code: Some(1) }
        }
    );
    assert_eq!(
        *harness.pauses.lock().unwrap(),
        [1, 4, 16].map(Duration::from_secs)
    );
    assert_eq!(harness.runs(), 4);
}

#[test]
fn a_sidecar_that_becomes_ready_then_keeps_exiting_still_runs_out_of_restarts() {
    let harness = Harness::new();
    let sidecar = harness.start("ready-then-exit");
    let failed = harness.wait_for(is_failed);
    sidecar.stop();

    assert_eq!(
        failed,
        SidecarState::Failed {
            reason: FailureReason::RestartsExhausted { exit_code: Some(1) }
        }
    );
    assert_eq!(
        *harness.pauses.lock().unwrap(),
        [1, 4, 16].map(Duration::from_secs)
    );
    assert_eq!(harness.runs(), 4);
}

#[test]
fn a_sidecar_that_crashes_once_is_ready_after_one_restart() {
    let harness = Harness::new();
    let sidecar = harness.start("exit1-once");
    harness.wait_for(is_ready);
    sidecar.stop();

    assert_eq!(*harness.pauses.lock().unwrap(), [Duration::from_secs(1)]);
    assert_eq!(harness.runs(), 2);
}

#[test]
fn an_owned_home_exit_is_not_restarted() {
    let harness = Harness::new();
    let sidecar = harness.start("exit78");
    let failed = harness.wait_for(is_failed);
    sidecar.stop();

    assert_eq!(
        failed,
        SidecarState::Failed {
            reason: FailureReason::HomeOwned
        }
    );
    assert!(harness.pauses.lock().unwrap().is_empty());
    assert_eq!(harness.runs(), 1);
}

#[test]
fn readiness_waits_for_the_first_200() {
    let harness = Harness::new();
    let started = Instant::now();
    let sidecar = harness.start("serve-after-2s");
    harness.wait_for(is_ready);
    sidecar.stop();

    assert!(started.elapsed() >= Duration::from_secs(2));
    assert!(harness.pauses.lock().unwrap().is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn the_sidecar_dies_with_a_killed_parent() {
    let harness = Harness::new();
    let mut parent = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", PARENT_TEST, "--ignored", "--nocapture"])
        .env(PARENT_DIR, harness.stub_dir())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid_file = harness.stub_dir().join("pid");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !pid_file.exists() {
        assert!(Instant::now() < deadline, "the sidecar never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let sidecar_pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    parent.kill().unwrap();
    parent.wait().unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    // SAFETY: signal 0 only probes whether the pid exists.
    while unsafe { libc::kill(sidecar_pid, 0) } == 0 {
        assert!(Instant::now() < deadline, "the sidecar outlived its parent");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The oldest migration the migrating tests let the stub "migrate" from.
const MIGRATES_FROM: u32 = 119;

impl Harness {
    fn start_migrating(&self, mode: &str) -> Sidecar {
        let states = self.states.clone();
        let mut config = self.config(mode);
        config.migrates_from = Some(MIGRATES_FROM);
        Sidecar::start(config, move |state| {
            states.lock().unwrap().push(state.clone())
        })
    }

    fn starting_backup(&self) -> PathBuf {
        let starting = self.wait_for(|state| matches!(state, SidecarState::Starting { .. }));
        let SidecarState::Starting {
            backup: Some(backup),
            ..
        } = starting
        else {
            panic!("a migrating start names its backup: {starting:?}");
        };
        backup
    }
}

#[test]
fn a_home_to_migrate_is_started_with_the_flag_and_the_copy_just_taken() {
    let harness = Harness::new();
    harness.write_database(MIGRATES_FROM + 2);
    let sidecar = harness.start_migrating("serve");
    harness.wait_for(is_ready);
    sidecar.stop();

    let backup = harness.starting_backup();
    assert!(backup.is_file(), "{}", backup.display());
    let arguments = harness.arguments();
    let flags = arguments
        .iter()
        .position(|argument| argument == "--migrate-database")
        .expect("--migrate-database");
    assert_eq!(arguments[flags + 1], "--database-backup");
    assert_eq!(Path::new(&arguments[flags + 2]), backup);
}

#[test]
fn a_home_at_the_pin_is_started_without_the_flag() {
    let harness = Harness::new();
    harness.write_database(crate::home::PINNED_MIGRATION);
    let sidecar = harness.start_migrating("serve");
    harness.wait_for(is_ready);
    sidecar.stop();

    assert!(!harness
        .arguments()
        .iter()
        .any(|argument| argument.starts_with("--migrate") || argument == "--database-backup"));
}

#[test]
fn a_migrating_start_that_exits_before_it_answers_fails_without_a_restart() {
    let harness = Harness::new();
    harness.write_database(MIGRATES_FROM);
    let sidecar = harness.start_migrating("exit1");
    let failed = harness.wait_for(is_failed);
    sidecar.stop();

    assert_eq!(
        failed,
        SidecarState::Failed {
            reason: FailureReason::MigrationFailed {
                from: MIGRATES_FROM,
                to: crate::home::PINNED_MIGRATION,
                backup: harness.starting_backup(),
                exit_code: Some(1),
            }
        }
    );
    assert!(harness.pauses.lock().unwrap().is_empty());
    assert_eq!(harness.runs(), 1);
}

#[test]
fn a_failed_migration_names_the_oldest_copy_not_the_one_this_attempt_used() {
    let harness = Harness::new();
    harness.write_database(MIGRATES_FROM + 1);
    let backups = harness.home().join("userdata/backups");
    std::fs::create_dir_all(&backups).unwrap();
    let original = backups.join(format!(
        "statev2-before-migration-{MIGRATES_FROM}-to-{}-20200101-000000.sqlite",
        crate::home::PINNED_MIGRATION
    ));
    Harness::write_ledger(&original, MIGRATES_FROM);
    // Even older filenames must not supersede a usable recovery point.
    let invalid = backups.join(format!(
        "statev2-before-migration-{MIGRATES_FROM}-to-{}-20191231-000000.sqlite",
        crate::home::PINNED_MIGRATION
    ));
    Harness::write_ledger(&invalid, MIGRATES_FROM);
    rusqlite::Connection::open(&invalid)
        .unwrap()
        .execute("UPDATE effect_sql_migrations SET name = 'unknown'", [])
        .unwrap();
    let sidecar = harness.start_migrating("exit1");
    let failed = harness.wait_for(is_failed);
    sidecar.stop();

    let SidecarState::Failed {
        reason: FailureReason::MigrationFailed { backup, .. },
    } = failed
    else {
        panic!("expected a migration failure: {failed:?}");
    };
    assert_eq!(backup, original);
}

/// Exercise the real bootstrap, backup and restart paths with two local binaries.
/// See docs/developer/releases.md. Each launch uses the same private temporary home.
#[test]
#[ignore = "requires a 0.1.15 Ferrum binary and the new desktop binary"]
fn automatically_upgrades_a_real_ferrum_home_once() {
    let old = PathBuf::from(std::env::var_os("NOT3_TEST_OLD_FERRUM").expect("0.1.15 binary"));
    let new = PathBuf::from(std::env::var_os("NOT3_TEST_NEW_FERRUM").expect("new binary"));
    let harness = Harness::new();
    let userdata = harness.home().join("userdata");
    std::fs::create_dir_all(&userdata).unwrap();
    let database = userdata.join("statev2.sqlite");
    let launch = |binary: &Path| {
        harness.states.lock().unwrap().clear();
        let states = harness.states.clone();
        let mut config = SidecarConfig::new(binary.to_owned(), harness.home());
        config.preferred_port = free_port();
        config.inherited_env = vec![
            ("HOME".into(), harness.stub_dir().into_os_string()),
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("SHELL".into(), "/bin/sh".into()),
        ];
        let sidecar = Sidecar::start(config, move |state| {
            states.lock().unwrap().push(state.clone());
        });
        let terminal = harness.wait_for(|s| {
            is_ready(s)
                || is_failed(s)
                || matches!(
                    s,
                    SidecarState::Blocked { .. } | SidecarState::Crashed { .. }
                )
        });
        sidecar.stop();
        assert!(is_ready(&terminal), "{terminal:?}");
        let states = harness.states.lock().unwrap();
        states.iter().find_map(|s| match s {
            SidecarState::Starting {
                migration_from: Some(from),
                backup,
                ..
            } => Some((*from, backup.clone().unwrap())),
            _ => None,
        })
    };
    assert_eq!(launch(&old), None);
    crate::home::assert_migration(&database, 133);
    let (from, backup) = launch(&new).expect("automatic migration");
    assert_eq!(from, 133);
    crate::home::assert_migration(&backup, 133);
    crate::home::assert_migration(&database, crate::home::PINNED_MIGRATION);
    assert_eq!(launch(&new), None);
    crate::home::assert_migration(&backup, 133);
    crate::home::assert_migration(&database, crate::home::PINNED_MIGRATION);
    let copies = std::fs::read_dir(userdata.join("backups"))
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("statev2-before-migration-")
        })
        .count();
    assert_eq!(copies, 1);
}

/// Helper mode: a parent that starts a sidecar and waits to be killed.
#[test]
#[ignore]
fn sidecar_parent_process() {
    let Some(dir) = std::env::var_os(PARENT_DIR) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let mut config = SidecarConfig::new(stub_binary().to_path_buf(), dir.join(".not3"));
    config.preferred_port = free_port();
    config.inherited_env = vec![
        (STUB_MODE.into(), "serve".into()),
        (STUB_DIR.into(), OsString::from(&dir)),
    ];
    let _sidecar = Sidecar::start(config, |_| {});
    std::thread::sleep(Duration::from_secs(120));
}

/// Helper mode: the stub sidecar.
#[test]
#[ignore]
fn stub_sidecar_process() {
    let (Some(mode), Some(dir)) = (std::env::var(STUB_MODE).ok(), std::env::var_os(STUB_DIR))
    else {
        return;
    };
    let dir = PathBuf::from(dir);
    let mut runs = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("runs"))
        .unwrap();
    writeln!(runs, "{mode}").unwrap();
    let mut bootstrap = Vec::new();
    std::io::stdin().read_to_end(&mut bootstrap).unwrap();
    std::fs::write(dir.join("bootstrap.json"), &bootstrap).unwrap();
    let env: String = std::env::vars()
        .map(|(name, value)| format!("{name}={value}\n"))
        .collect();
    std::fs::write(dir.join("env"), env).unwrap();
    std::fs::write(dir.join("pid"), std::process::id().to_string()).unwrap();
    let port = serde_json::from_slice::<serde_json::Value>(&bootstrap).unwrap()["port"]
        .as_u64()
        .unwrap() as u16;
    match mode.as_str() {
        "exit1" => std::process::exit(1),
        "exit78" => std::process::exit(78),
        "exit1-once" if !dir.join("crashed").exists() => {
            std::fs::write(dir.join("crashed"), b"").unwrap();
            std::process::exit(1)
        }
        "ready-then-exit" => {
            let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
            let deadline = Instant::now() + Duration::from_millis(600);
            listener.set_nonblocking(true).unwrap();
            while Instant::now() < deadline {
                if let Ok((mut stream, _)) = listener.accept() {
                    stream.set_nonblocking(false).unwrap();
                    respond(&mut stream);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            std::process::exit(1)
        }
        "serve-after-2s" => std::thread::sleep(Duration::from_secs(2)),
        _ => {}
    }
    serve_descriptor(port);
}

fn serve_descriptor(port: u16) {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        respond(&mut stream);
    }
}

fn respond(stream: &mut TcpStream) {
    let mut request_line = String::new();
    let _ = BufReader::new(&*stream).read_line(&mut request_line);
    let status = if request_line.starts_with("GET /.well-known/t3/environment ") {
        "200 OK"
    } else {
        "404 Not Found"
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}"
    );
}

/// The pinned Ferrum on a fresh home, end to end. Needs `pnpm run ferrum:build`; run with
/// `cargo test real_ferrum -- --ignored`.
#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn real_ferrum_starts_on_a_fresh_home_and_stops() {
    let binary = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "binaries/ferrum-{}-unknown-linux-gnu",
        std::env::consts::ARCH
    ));
    assert!(binary.exists(), "build it first: {}", binary.display());
    let harness = Harness::new();
    let mut config = SidecarConfig::new(binary, harness.home());
    config.preferred_port = free_port();
    let states = harness.states.clone();
    let sidecar = Sidecar::start(config, move |state| {
        states.lock().unwrap().push(state.clone())
    });

    let deadline = Instant::now() + Duration::from_secs(120);
    let ready = loop {
        let states = harness.states.lock().unwrap().clone();
        if let Some(ready) = states.iter().find(|state| is_ready(state)) {
            break ready.clone();
        }
        assert!(!states.iter().any(is_failed), "{states:?}");
        assert!(Instant::now() < deadline, "{states:?}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let SidecarState::Ready { port } = ready else {
        unreachable!()
    };
    let pid = crate::home::SidecarRecord::read(&harness.home().join("userdata"))
        .expect("sidecar record")
        .pid;
    assert!(serves_descriptor(port));

    sidecar.stop();

    assert_eq!(
        harness.states.lock().unwrap().last(),
        Some(&SidecarState::Stopped)
    );
    // SAFETY: signal 0 only probes whether the pid exists.
    assert_ne!(
        unsafe { libc::kill(pid as i32, 0) },
        0,
        "Ferrum is still running"
    );
    assert!(harness.home().join("userdata/statev2.sqlite").exists());
}
