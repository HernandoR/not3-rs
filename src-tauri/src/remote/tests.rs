//! Most tests run `launcher.sh` against a temporary home with a fake Ferrum, a shell script that
//! records its arguments, reads the bootstrap JSON to its end, publishes a runtime record as
//! Ferrum does, and runs until it is stopped.

use super::artifacts::{self, Artifacts, Pin};
use super::install::{self, parse_steps, LaunchHooks, LaunchRequest, Launched, Step, Transport};
use super::ssh::{
    self, HostKeyChange, HostKeyPolicy, HostKeyTrustRequest, PasswordRequest, SshClient, SshTarget,
};
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub(super) const COMMIT: &str = "03f0d9ecc42185aaffcfc894a5fec9ed752e7232";
pub(super) const LAUNCHER: &str = "0123456789abcdef0123456789abcdef";
const OTHER_LAUNCHER: &str = "fedcba9876543210fedcba9876543210";

/// Publishes the runtime record after `FAKE_FERRUM_DELAY` seconds, like a server that answers.
pub(super) const FAKE_FERRUM: &str = r#"#!/bin/sh
home=""
previous=""
for argument in "$@"; do
  [ "$previous" = "--base-dir" ] && home="$argument"
  previous="$argument"
done
printf '%s\n' "$@" >"$home/arguments"
if env | grep -Eq '^T3CODE_(HOME=|DATA_DIR=|DATABASE_|MIGRATE_DATABASE=)'; then
  : >"$home/inherited-database-settings"
fi
[ -f "$home/userdata/tauri-backup-119.done" ] && : >"$home/backup-existed-at-start"
cat >"$home/bootstrap.json"
sleep "${FAKE_FERRUM_DELAY:-0}"
mkdir -p "$home/userdata"
printf '{"version":1,"pid":%s,"port":4100,"origin":"http://127.0.0.1:4100","serverVersion":"0.1.13"}\n' "$$" \
  >"$home/userdata/server-runtime.json"
trap 'rm -f "$home/userdata/server-runtime.json"; exit 0' TERM
while :; do sleep 1; done
"#;

/// Another server: publishes a record naming itself, then runs until it is stopped.
const OTHER_SERVER: &str = r#"#!/bin/sh
printf '{"version":1,"pid":%s,"port":%s,"origin":"http://127.0.0.1:%s","serverVersion":"%s"}\n' \
  "$$" "$2" "$2" "$3" >"$1"
trap 'exit 0' TERM
while :; do sleep 1; done
"#;

/// `cp` writes the file, so no descriptor open for writing lives in this process: a test thread
/// that forks meanwhile would inherit one and make running the script fail with ETXTBSY.
pub(super) fn write_executable(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), contents).unwrap();
    let copied = Command::new("cp")
        .arg(source.path())
        .arg(path)
        .status()
        .unwrap();
    assert!(copied.success());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

pub(super) fn alive(pid: u32) -> bool {
    if cfg!(target_os = "macos") {
        let output = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "state="])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&output.stdout);
        return output.status.success()
            && !state.trim().is_empty()
            && !state.trim().starts_with('Z');
    }
    let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    !state.is_empty()
        && !state
            .rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with('Z'))
}

/// A temporary `$HOME` with `.not3` in it; every process a test starts is stopped on drop.
struct Home {
    dir: tempfile::TempDir,
    pids: std::sync::Mutex<Vec<u32>>,
    path_prefix: Option<PathBuf>,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            pids: std::sync::Mutex::new(Vec::new()),
            path_prefix: None,
        }
    }

    fn not3(&self) -> PathBuf {
        self.dir.path().join(".not3")
    }

    fn request(&self, launcher_id: &str, token: &str) -> LaunchRequest {
        LaunchRequest {
            home: format!("'{}'", self.not3().display()),
            commit: COMMIT.to_string(),
            launcher_id: launcher_id.to_string(),
            migration: 119,
            migrate: false,
            bootstrap_token: token.to_string(),
            needs_pairing: false,
            stop_electron: false,
            sha256: artifacts::sha256_of(
                &self
                    .not3()
                    .join(format!("ferrum/staging/{COMMIT}.{launcher_id}")),
            )
            .ok(),
            database_dir: None,
        }
    }

    /// A request whose database folder is `folder`, quoted as `database_dir_text` would.
    fn request_with_database_dir(&self, folder: &Path) -> LaunchRequest {
        LaunchRequest {
            database_dir: install::database_dir_text(folder.to_str().unwrap()).unwrap(),
            ..self.request(LAUNCHER, "token")
        }
    }

    fn stage_fake_ferrum(&self, launcher_id: &str) {
        write_executable(
            &self
                .not3()
                .join(format!("ferrum/staging/{COMMIT}.{launcher_id}")),
            FAKE_FERRUM,
        );
    }

    fn command(&self, extra_env: &[(&str, &str)]) -> Command {
        let mut command = Command::new("sh");
        command
            .arg("-s")
            .env("HOME", self.dir.path())
            .current_dir(self.dir.path());
        if let Some(prefix) = &self.path_prefix {
            let path = std::env::var("PATH").unwrap_or_default();
            command.env("PATH", format!("{}:{path}", prefix.display()));
        }
        for (name, value) in extra_env {
            command.env(name, value);
        }
        command
    }

    /// Runs the launcher; its steps, stderr and whether it succeeded.
    fn launch(&self, request: &LaunchRequest, extra_env: &[(&str, &str)]) -> Run {
        let mut child = self
            .command(extra_env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(request.script(None, false).as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let run = Run {
            steps: parse_steps(&stdout).unwrap(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            success: output.status.success(),
        };
        for step in &run.steps {
            if let Step::Ready { pid, .. } = step {
                self.pids.lock().unwrap().push(*pid);
            }
        }
        run
    }

    /// Starts another server owning the home, from `program`, and returns its pid.
    fn start_other_server(&self, program: &Path, version: &str) -> u32 {
        write_executable(program, OTHER_SERVER);
        let runtime = self.not3().join("userdata/server-runtime.json");
        std::fs::create_dir_all(runtime.parent().unwrap()).unwrap();
        let child = Command::new(program)
            .args([runtime.to_str().unwrap(), "4321", version])
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        self.pids.lock().unwrap().push(pid);
        // The child is reaped by the test's end; wait for its record.
        std::mem::forget(child);
        for _ in 0..50 {
            if std::fs::read_to_string(&runtime)
                .is_ok_and(|record| record.contains(&pid.to_string()))
            {
                return pid;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the other server published no record");
    }

    fn arguments(&self) -> Vec<String> {
        self.read("arguments").lines().map(String::from).collect()
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.not3().join(relative)).unwrap_or_default()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        for pid in self.pids.lock().unwrap().iter() {
            unsafe { libc::kill(*pid as i32, libc::SIGKILL) };
        }
    }
}

struct Run {
    steps: Vec<Step>,
    stderr: String,
    success: bool,
}

impl Run {
    fn last(&self) -> &Step {
        self.steps
            .last()
            .unwrap_or_else(|| panic!("no steps; stderr: {}", self.stderr))
    }

    fn ready(&self) -> (u32, bool) {
        match self.last() {
            Step::Ready { pid, reused, .. } => (*pid, *reused),
            other => panic!("expected ready, got {other:?}; stderr: {}", self.stderr),
        }
    }

    fn has(&self, matches: impl Fn(&Step) -> bool) -> bool {
        self.steps.iter().any(matches)
    }
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn installs_and_launches_on_the_first_run_and_reuses_the_server_on_the_second() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);

    let first = home.launch(&home.request(LAUNCHER, "token-one"), &[]);
    let (pid, reused) = first.ready();
    assert!(!reused);
    assert!(first.has(|step| matches!(step, Step::Install { path } if path.ends_with(&format!("versions/{COMMIT}/ferrum")))));
    assert!(home
        .not3()
        .join(format!("ferrum/versions/{COMMIT}/ferrum"))
        .is_file());
    assert!(!home
        .not3()
        .join(format!("ferrum/staging/{COMMIT}.{LAUNCHER}"))
        .exists());
    assert_eq!(
        home.read("bootstrap.json").trim(),
        r#"{"host":"127.0.0.1","port":0,"desktopBootstrapToken":"token-one"}"#
    );
    assert!(alive(pid));

    let second = home.launch(&home.request(LAUNCHER, "token-two"), &[]);
    assert_eq!(second.ready(), (pid, true));
    assert!(!second.has(|step| matches!(step, Step::Install { .. })));
    assert!(home.read("bootstrap.json").contains("token-one"));
}

#[test]
fn a_truncated_launch_cannot_create_a_home_or_return_a_successful_probe() {
    let home = Home::new();
    let script = home.request(LAUNCHER, "token").script(None, false);
    let interrupted = script.strip_suffix("}\n").unwrap();
    let input = home.dir.path().join("interrupted.sh");
    std::fs::write(&input, interrupted).unwrap();
    let output = home
        .command(&[])
        .stdin(std::fs::File::open(input).unwrap())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(!home.not3().exists());
}

#[test]
fn probe_selects_the_host_asset_or_refuses_before_creating_the_home() {
    for (os, arch, target) in [
        ("Darwin", "arm64", Some("aarch64-apple-darwin")),
        ("Darwin", "aarch64", Some("aarch64-apple-darwin")),
        ("Darwin", "x86_64", Some("x86_64-apple-darwin")),
        ("Linux", "x86_64", Some("x86_64-unknown-linux-musl")),
        ("Linux", "aarch64", Some("aarch64-unknown-linux-musl")),
        ("Linux", "armv7l", None),
        ("Darwin", "i386", None),
        ("FreeBSD", "x86_64", None),
    ] {
        let mut home = Home::new();
        let bin = home.dir.path().join("fake-bin");
        write_executable(
            &bin.join("uname"),
            &format!("#!/bin/sh\ncase $1 in -s) echo {os} ;; -m) echo {arch} ;; esac\n"),
        );
        home.path_prefix = Some(bin);
        let run = home.launch(&home.request(LAUNCHER, "token"), &[]);
        assert!(run.success, "{}", run.stderr);
        assert_eq!(artifacts::target_for_host(os, arch), target);
        let expected = if target.is_some() {
            Step::NeedBinary {
                os: os.into(),
                arch: arch.into(),
            }
        } else {
            assert!(!home.not3().exists());
            Step::Unsupported {
                os: os.into(),
                arch: arch.into(),
            }
        };
        assert_eq!(run.last(), &expected);
    }
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_second_launch_waits_on_the_lock_then_reuses_the_server_the_first_started() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let slow = [("FAKE_FERRUM_DELAY", "2")];

    std::thread::scope(|scope| {
        let first = scope.spawn(|| home.launch(&home.request(LAUNCHER, "token-one"), &slow));
        std::thread::sleep(Duration::from_millis(500));
        let second = home.launch(&home.request(LAUNCHER, "token-two"), &slow);
        let first = first.join().unwrap();

        let (pid, reused) = first.ready();
        assert!(!reused);
        assert_eq!(second.ready(), (pid, true));
        assert!(second.has(|step| matches!(step, Step::Lock { waited } if *waited >= 1)));
        assert!(!second.has(|step| matches!(step, Step::Install { .. })));
    });
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn takes_over_a_lock_whose_owner_died() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let mut exited = Command::new("true").spawn().unwrap();
    let dead_pid = exited.id();
    exited.wait().unwrap();
    let lock = home.not3().join("ferrum/.launch.lock");
    std::fs::create_dir_all(&lock).unwrap();
    std::fs::write(lock.join("pid"), format!("{dead_pid}\n")).unwrap();

    let run = home.launch(
        &home.request(LAUNCHER, "token"),
        &[("NOT3_LOCK_WAIT_SECONDS", "3")],
    );
    run.ready();
    assert!(!lock.exists());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn offers_a_server_it_did_not_start_for_adoption_and_leaves_it_running() {
    let home = Home::new();
    let other =
        home.start_other_server(&home.not3().join("ferrum/versions/other/ferrum"), "0.1.12");

    let run = home.launch(&home.request(LAUNCHER, "token"), &[]);
    assert_eq!(
        run.last(),
        &Step::Adoptable {
            port: 4321,
            pid: other,
            server_version: "0.1.12".to_string()
        }
    );
    assert!(alive(other));
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn reports_electrons_server_separately_and_stops_it_only_when_confirmed() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let electron =
        home.start_other_server(&home.not3().join("runtime/versions/0.1.12/not3"), "0.1.12");

    let unconfirmed = home.launch(&home.request(LAUNCHER, "token"), &[]);
    assert_eq!(
        unconfirmed.last(),
        &Step::ElectronServer {
            port: 4321,
            pid: electron,
            server_version: "0.1.12".to_string()
        }
    );
    assert!(alive(electron));

    let mut confirmed = home.request(LAUNCHER, "token");
    confirmed.stop_electron = true;
    let run = home.launch(&confirmed, &[]);
    assert!(run.has(|step| matches!(step, Step::Stop { pid, reason } if *pid == electron && reason == "electron")));
    run.ready();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!alive(electron));
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn restarts_its_own_server_with_a_new_token_when_no_session_is_stored() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let (first_pid, _) = home
        .launch(&home.request(LAUNCHER, "token-one"), &[])
        .ready();

    let mut pairing = home.request(LAUNCHER, "token-two");
    pairing.needs_pairing = true;
    let run = home.launch(&pairing, &[]);
    let (pid, reused) = run.ready();
    assert!(!reused);
    assert_ne!(pid, first_pid);
    assert_eq!(
        run.steps
            .iter()
            .filter(|step| matches!(step, Step::Stop { reason, .. } if reason == "pairing"))
            .count(),
        1
    );
    assert!(!alive(first_pid));
    assert!(home.read("bootstrap.json").contains("token-two"));
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn cannot_pair_a_server_another_launcher_started_and_leaves_it_running() {
    let home = Home::new();
    home.stage_fake_ferrum(OTHER_LAUNCHER);
    let (other_pid, _) = home
        .launch(&home.request(OTHER_LAUNCHER, "theirs"), &[])
        .ready();

    let mut pairing = home.request(LAUNCHER, "mine");
    pairing.needs_pairing = true;
    let run = home.launch(&pairing, &[]);
    assert_eq!(
        run.last(),
        &Step::CannotPair {
            port: 4100,
            pid: other_pid
        }
    );
    assert!(alive(other_pid));
    assert!(home.read("bootstrap.json").contains("theirs"));
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn backs_up_the_database_before_the_first_launch_only() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    std::fs::create_dir_all(&userdata).unwrap();
    std::fs::write(userdata.join("statev2.sqlite"), "db").unwrap();
    std::fs::write(userdata.join("statev2.sqlite-wal"), "wal").unwrap();

    let first = home.launch(&home.request(LAUNCHER, "token"), &[]);
    let (pid, _) = first.ready();
    let backup = first
        .steps
        .iter()
        .find_map(|step| match step {
            Step::Backup { path } => Some(PathBuf::from(path)),
            _ => None,
        })
        .expect("a backup step");
    assert!(backup.starts_with(userdata.join("backups")));
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), "db");
    assert_eq!(
        std::fs::read_to_string(format!("{}-wal", backup.display())).unwrap(),
        "wal"
    );
    assert!(userdata.join("tauri-backup-119.done").is_file());
    assert!(home.not3().join("backup-existed-at-start").is_file());

    assert!(!home
        .arguments()
        .iter()
        .any(|argument| argument == "--migrate-database"));

    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    std::thread::sleep(Duration::from_millis(1500));
    let second = home.launch(&home.request(LAUNCHER, "token"), &[]);
    second.ready();
    assert!(!second.has(|step| matches!(step, Step::Backup { .. })));
}

fn backup_step(run: &Run) -> Option<String> {
    run.steps.iter().find_map(|step| match step {
        Step::Backup { path } => Some(path.clone()),
        _ => None,
    })
}

/// Run the same script we send over SSH or WSL against two real binaries on this host.
/// Include the stop, version switch, backup and reuse paths in one temporary home.
#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[ignore = "requires a 0.1.15 Ferrum binary and the new desktop binary"]
fn managed_launcher_upgrades_a_real_ferrum_home_once() {
    let home = Home::new();
    let stage = |name: &str, commit: String, migration, migrate| {
        let mut request = home.request(LAUNCHER, "launcher-migration-fixture-token-1234567890");
        request.commit = commit;
        request.migration = migration;
        request.migrate = migrate;
        let binary = PathBuf::from(std::env::var_os(name).expect("path to Ferrum"));
        let staged = home.not3().join(request.staged_name());
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::copy(&binary, &staged).unwrap();
        request.sha256 = Some(artifacts::sha256_of(&binary).unwrap());
        request
    };
    let launch = |request| {
        home.launch(
            request,
            &[
                ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
                ("SHELL", "/bin/sh"),
                ("NOT3_READY_WAIT_TICKS", "150"),
                ("NOT3_MIGRATE_WAIT_TICKS", "150"),
            ],
        )
    };

    let database = home.not3().join("userdata/statev2.sqlite");
    let old = stage("NOT3_TEST_OLD_FERRUM", COMMIT.to_owned(), 133, false);
    let (old_pid, reused) = launch(&old).ready();
    assert!(!reused);
    crate::home::assert_migration(&database, 133);

    let current = crate::home::PINNED_MIGRATION;
    let new = stage("NOT3_TEST_NEW_FERRUM", Pin::bundled().commit, current, true);
    let upgraded = launch(&new);
    let (pid, reused) = upgraded.ready();
    assert!(!reused);
    assert_ne!(pid, old_pid);
    assert!(!alive(old_pid));
    home.pids.lock().unwrap().retain(|&id| id != old_pid);
    let backup = PathBuf::from(backup_step(&upgraded).expect("pre-upgrade backup"));
    crate::home::assert_migration(&backup, 133);
    crate::home::assert_migration(&database, current);
    let again = launch(&new);
    assert_eq!(again.ready(), (pid, true));
    assert!(backup_step(&again).is_none());
    crate::home::assert_migration(&backup, 133);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_host_environment_cannot_redirect_the_managed_database() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let run = home.launch(
        &home.request(LAUNCHER, "token"),
        &[
            ("T3CODE_HOME", "/wrong"),
            ("T3CODE_DATA_DIR", "/wrong"),
            ("T3CODE_DATABASE_DIR", "/wrong"),
            ("T3CODE_MIGRATE_DATABASE", "true"),
            ("T3CODE_DATABASE_BACKUP", "/wrong.sqlite"),
            ("T3CODE_DATABASE_LIVE_BACKUP_DIR", "/wrong"),
            ("T3CODE_DATABASE_LIVE_BACKUP_INTERVAL", "1"),
        ],
    );
    run.ready();
    assert!(!home.not3().join("inherited-database-settings").exists());
    assert!(!home
        .arguments()
        .iter()
        .any(|arg| arg == "--migrate-database"));
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn the_launcher_refuses_to_replace_a_moved_or_live_database_with_an_empty_one() {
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
        let home = Home::new();
        home.stage_fake_ferrum(LAUNCHER);
        let userdata = home.not3().join("userdata");
        let prior = userdata.join(name);
        std::fs::create_dir_all(prior.parent().unwrap()).unwrap();
        std::fs::write(&prior, b"preserve").unwrap();
        let run = home.launch(&home.request(LAUNCHER, "token"), &[]);
        assert!(!run.success, "{name}");
        assert!(run.stderr.contains("Set Database folder"), "{}", run.stderr);
        assert!(!home.not3().join("arguments").exists());
        assert!(!userdata.join("statev2.sqlite").exists());
        assert_eq!(std::fs::read(&prior).unwrap(), b"preserve");
    }
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_preset_identity_and_an_unrelated_database_variable_do_not_block_first_launch() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    std::fs::create_dir_all(userdata.join("backups/live")).unwrap();
    std::fs::write(userdata.join("environment-id"), "preset").unwrap();
    std::fs::write(userdata.join("server-owner.sqlite"), b"").unwrap();
    let unrelated = home.dir.path().join("unrelated");
    std::fs::create_dir_all(&unrelated).unwrap();
    std::fs::write(unrelated.join("statev2.sqlite"), b"other").unwrap();
    home.launch(
        &home.request(LAUNCHER, "token"),
        &[("T3CODE_DATABASE_DIR", unrelated.to_str().unwrap())],
    )
    .ready();
    assert!(!home.not3().join("inherited-database-settings").exists());
    assert!(!home.arguments().iter().any(|arg| arg == "--database-dir"));
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_previous_external_deployment_without_moved_files_needs_an_explicit_folder() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    let state = home.not3().join("ferrum/server");
    std::fs::create_dir_all(&userdata).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(userdata.join("environment-id"), "old").unwrap();
    std::fs::write(userdata.join("server-owner.sqlite"), b"").unwrap();
    std::fs::write(state.join("launcher"), LAUNCHER).unwrap();
    std::fs::write(state.join("commit"), "old").unwrap();
    // The old launcher saved an empty setting even when Ferrum used
    // T3CODE_DATABASE_DIR. The variable itself can be gone by the upgrade.
    std::fs::write(state.join("database-dir"), b"\n").unwrap();
    let default = home.request(LAUNCHER, "token");
    let refused = home.launch(&default, &[]);
    assert!(!refused.success);
    assert!(refused.stderr.contains("Set Database folder"));
    assert_eq!(home.read("ferrum/server/commit"), "old");

    let typo = home.dir.path().join("missing database");
    let wrong = home.request_with_database_dir(&typo);
    let refused = home.launch(&wrong, &[]);
    assert!(!refused.success);
    assert!(refused.stderr.contains(typo.to_str().unwrap()));
    assert!(!typo.exists());
    std::fs::write(&typo, b"file").unwrap();
    let refused = home.launch(&wrong, &[]);
    assert!(!refused.success);
    assert!(refused.stderr.contains("not a directory"));
    assert_eq!(std::fs::read(&typo).unwrap(), b"file");

    let local = home.dir.path().join("original database");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(local.join("statev2.sqlite"), b"kept").unwrap();
    let explicit = home.request_with_database_dir(&local);
    let (pid, _) = home.launch(&explicit, &[]).ready();
    let refused = home.launch(&default, &[]);
    assert!(!refused.success);
    assert!(!refused.has(|step| matches!(step, Step::Stop { .. })));
    assert!(alive(pid));
    assert_eq!(home.launch(&explicit, &[]).ready(), (pid, true));
    assert!(!userdata.join("statev2.sqlite").exists());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn an_explicit_empty_database_folder_can_still_restore_a_live_backup() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let live = home.not3().join("userdata/backups/live");
    std::fs::create_dir_all(&live).unwrap();
    std::fs::write(live.join("statev2.sqlite"), b"snapshot").unwrap();
    let target = home.dir.path().join("replacement disk");
    home.launch(&home.request_with_database_dir(&target), &[])
        .ready();
    assert!(home
        .arguments()
        .windows(2)
        .any(|args| args == ["--database-dir", target.to_str().unwrap()]));
    assert_eq!(
        std::fs::read(live.join("statev2.sqlite")).unwrap(),
        b"snapshot"
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_pin_that_migrates_hands_ferrum_the_copy_just_taken_or_lets_it_take_its_own() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    std::fs::create_dir_all(&userdata).unwrap();
    std::fs::write(userdata.join("statev2.sqlite"), "db").unwrap();
    let request = LaunchRequest {
        migrate: true,
        ..home.request(LAUNCHER, "token")
    };

    let first = home.launch(&request, &[]);
    let (pid, _) = first.ready();
    let backup = backup_step(&first).expect("a backup step");
    let arguments = home.arguments();
    let flags = arguments
        .iter()
        .position(|argument| argument == "--migrate-database")
        .expect("--migrate-database");
    assert_eq!(
        arguments[flags + 1..],
        ["--database-backup", backup.as_str()]
    );

    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    std::thread::sleep(Duration::from_millis(1500));
    let second = home.launch(&request, &[]);
    second.ready();
    assert_eq!(backup_step(&second), None);
    let arguments = home.arguments();
    assert_eq!(
        arguments.last().map(String::as_str),
        Some("--migrate-database")
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_pin_that_migrates_waits_longer_until_its_server_has_answered_once() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    std::fs::create_dir_all(&userdata).unwrap();
    std::fs::write(userdata.join("statev2.sqlite"), "db").unwrap();
    let request = LaunchRequest {
        migrate: true,
        ..home.request(LAUNCHER, "token")
    };
    // One tick is 0.2 s: one second to answer, or ten while migrating; the fake takes two.
    let slow = [
        ("NOT3_READY_WAIT_TICKS", "5"),
        ("NOT3_MIGRATE_WAIT_TICKS", "50"),
        ("FAKE_FERRUM_DELAY", "2"),
    ];

    let (pid, _) = home.launch(&request, &slow).ready();
    assert!(userdata.join("tauri-opened-119.done").is_file());

    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    std::thread::sleep(Duration::from_millis(1500));
    let second = home.launch(&request, &slow);
    assert!(!second.success);
    assert!(
        second.stderr.contains("did not become ready"),
        "{}",
        second.stderr
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_remote_backup_avoids_old_journals_and_dangling_partial_links() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let mut home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    let backups = userdata.join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(userdata.join("statev2.sqlite"), "db").unwrap();
    std::fs::write(userdata.join("statev2.sqlite-wal"), "wal").unwrap();
    let stem = "statev2-20260101-000000";
    let journal = backups.join(format!("{stem}.sqlite-journal"));
    std::fs::write(&journal, "old journal").unwrap();
    let missing = backups.join("unrelated");
    let link = backups.join(format!("{stem}-1.sqlite-wal.partial"));
    symlink(&missing, &link).unwrap();
    let shims = home.dir.path().join("shims");
    write_executable(&shims.join("date"), "#!/bin/sh\necho 20260101-000000\n");
    home.path_prefix = Some(shims);

    let run = home.launch(&home.request(LAUNCHER, "token"), &[]);
    run.ready();
    let backup = PathBuf::from(backup_step(&run).unwrap());
    assert_eq!(backup, backups.join(format!("{stem}-2.sqlite")));
    assert_eq!(std::fs::read_to_string(journal).unwrap(), "old journal");
    assert_eq!(std::fs::read_link(link).unwrap(), missing);
    assert!(!missing.exists());
    for copy in [backup.clone(), backup.with_extension("sqlite-wal")] {
        assert_eq!(copy.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_failed_backup_copy_leaves_no_file_under_the_final_name_and_no_partial() {
    let mut home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    std::fs::create_dir_all(&userdata).unwrap();
    std::fs::write(userdata.join("statev2.sqlite"), "db").unwrap();
    std::fs::write(userdata.join("statev2.sqlite-wal"), "wal").unwrap();
    // A copy that writes part of the file, then fails, as a full disk does.
    let shims = home.dir.path().join("shims");
    write_executable(
        &shims.join("cp"),
        "#!/bin/sh\nfor last; do :; done\nprintf 'part' >\"$last\"\ncase \"$last\" in *-wal.partial) exit 1 ;; esac\n",
    );
    home.path_prefix = Some(shims);

    let run = home.launch(&home.request(LAUNCHER, "token"), &[]);

    assert!(!run.success);
    assert!(run.stderr.contains("Could not copy"), "{}", run.stderr);
    let left: Vec<String> = std::fs::read_dir(userdata.join("backups"))
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    assert!(!userdata.join("tauri-backup-119.done").exists());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn waits_for_a_ferrum_that_is_still_migrating_instead_of_starting_a_second_one() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let first = home.launch(&home.request(LAUNCHER, "token"), &[]);
    let (first_pid, _) = first.ready();
    unsafe { libc::kill(first_pid as i32, libc::SIGTERM) };
    std::thread::sleep(Duration::from_millis(1500));

    // The same binary, started by an earlier launch that is still waiting on it: no runtime
    // record yet, a log in progress.
    let binary = home.not3().join(format!("ferrum/versions/{COMMIT}/ferrum"));
    let state = home.not3().join("ferrum/server");
    let log = home.not3().join("ferrum/server.log");
    std::fs::write(&log, "migration 125 done\n").unwrap();
    std::fs::remove_file(home.not3().join("arguments")).unwrap();
    let child = Command::new(&binary)
        .args(["--base-dir", home.not3().to_str().unwrap()])
        .env("FAKE_FERRUM_DELAY", "2")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    home.pids.lock().unwrap().push(pid);
    std::mem::forget(child);
    std::fs::write(state.join("pid"), format!("{pid}\n")).unwrap();
    std::fs::write(state.join("launcher"), format!("{LAUNCHER}\n")).unwrap();
    std::fs::write(state.join("commit"), format!("{COMMIT}\n")).unwrap();

    let run = home.launch(&home.request(LAUNCHER, "token"), &[]);

    assert_eq!(run.ready(), (pid, true));
    assert!(alive(pid));
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "migration 125 done\n"
    );
    assert_eq!(home.read("ferrum/server/pid").trim(), pid.to_string());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn prunes_version_directories_no_process_runs_from() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let versions = home.not3().join("ferrum/versions");
    std::fs::create_dir_all(versions.join("old")).unwrap();
    let running = versions.join("running/ferrum");
    write_executable(&running, "#!/bin/sh\nwhile :; do sleep 1; done\n");
    let process = Command::new(&running).stdin(Stdio::null()).spawn().unwrap();
    home.pids.lock().unwrap().push(process.id());
    std::mem::forget(process);

    let run = home.launch(&home.request(LAUNCHER, "token"), &[]);
    run.ready();
    assert!(run.has(|step| matches!(step, Step::Prune { removed } if removed == "old")));
    assert!(!versions.join("old").exists());
    assert!(versions.join("running").exists());
    assert!(versions.join(COMMIT).exists());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn deletes_a_pushed_binary_whose_sha256_differs() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let mut request = home.request(LAUNCHER, "token");
    request.sha256 = Some("0".repeat(64));

    let run = home.launch(&request, &[]);
    assert!(!run.success);
    assert!(run.stderr.contains("not the pinned"), "{}", run.stderr);
    assert!(!home
        .not3()
        .join(format!("ferrum/staging/{COMMIT}.{LAUNCHER}"))
        .exists());
}

#[test]
fn rejects_and_deletes_a_download_whose_sha256_differs_from_the_pin() {
    let cache = tempfile::tempdir().unwrap();
    let artifacts = Artifacts {
        pin: Pin::parse(&format!(
            "commit = \"{COMMIT}\"\n[sha256]\n\"x86_64-unknown-linux-musl\" = \"{}\"\n",
            "a".repeat(64)
        )),
        cache_dir: cache.path().to_path_buf(),
        release_tag: "v0.1.0".to_string(),
        local_build_dir: None,
    };
    let urls = RefCell::new(Vec::new());
    let download = |url: &str, path: &Path| {
        urls.borrow_mut().push(url.to_string());
        std::fs::write(path, "not ferrum").map_err(|error| error.to_string())
    };

    let error = artifacts
        .binary_for("Linux", "x86_64", &download)
        .unwrap_err();
    assert!(error.contains("not the pinned"), "{error}");
    assert_eq!(
        urls.borrow().as_slice(),
        [format!(
            "{}/download/v0.1.0/ferrum-x86_64-unknown-linux-musl",
            artifacts::RELEASES_URL
        )]
    );
    let left: Vec<_> = walk(cache.path());
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn keeps_a_verified_download_and_does_not_fetch_it_again() {
    let cache = tempfile::tempdir().unwrap();
    let digest = {
        let probe = cache.path().join("probe");
        std::fs::write(&probe, "ferrum").unwrap();
        artifacts::sha256_of(&probe).unwrap()
    };
    let artifacts = Artifacts {
        pin: Pin::parse(&format!(
            "commit = \"{COMMIT}\"\n[sha256]\naarch64-unknown-linux-musl = \"{digest}\"\n"
        )),
        cache_dir: cache.path().join("cache"),
        release_tag: "v0.1.0".to_string(),
        local_build_dir: None,
    };
    let downloads = RefCell::new(0);
    let download = |_: &str, path: &Path| {
        *downloads.borrow_mut() += 1;
        std::fs::write(path, "ferrum").map_err(|error| error.to_string())
    };

    let first = artifacts.binary_for("Linux", "aarch64", &download).unwrap();
    let second = artifacts.binary_for("Linux", "aarch64", &download).unwrap();
    assert_eq!(first, second);
    assert_eq!(*downloads.borrow(), 1);
}

#[test]
fn the_release_asset_url_is_the_updater_feeds_repository() {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    let endpoint = config["plugins"]["updater"]["endpoints"][0]
        .as_str()
        .unwrap();
    assert!(
        endpoint.starts_with(&format!("{}/", artifacts::RELEASES_URL)),
        "{endpoint}"
    );
}

fn walk(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap().flatten() {
        if entry.path().is_dir() {
            files.extend(walk(&entry.path()));
        } else {
            files.push(entry.path());
        }
    }
    files
}

#[test]
fn ssh_g_output_yields_the_host_user_port_and_identity_files() {
    let output = "host build\nhostname 10.0.0.5\nuser deploy\nport 2222\n\
                  identityfile ~/.ssh/id_ed25519\nidentityfile ~/.ssh/id_rsa\nuser ignored\n";
    let resolved = ssh::parse_ssh_g("build", output);
    assert_eq!(
        resolved.target,
        SshTarget {
            alias: "build".to_string(),
            hostname: "10.0.0.5".to_string(),
            username: Some("deploy".to_string()),
            port: Some(2222),
            host_key_policy: HostKeyPolicy::Strict,
            database_dir: None,
        }
    );
    assert_eq!(
        resolved.identity_files,
        ["~/.ssh/id_ed25519", "~/.ssh/id_rsa"]
    );
}

/// Runs the launcher with `sh -s` in a temporary home, as ssh would on the host.
struct LocalTransport<'a> {
    home: &'a Home,
    staged: RefCell<Vec<String>>,
}

impl Transport for LocalTransport<'_> {
    fn run_script(&self, script: &str) -> Result<String, String> {
        use std::io::Write;
        let mut child = self
            .home
            .command(&[])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(script.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        for step in parse_steps(&stdout).unwrap_or_default() {
            if let Step::Ready { pid, .. } = step {
                self.home.pids.lock().unwrap().push(pid);
            }
        }
        if output.status.success() {
            Ok(stdout)
        } else {
            Err(String::from_utf8_lossy(&output.stderr).to_string())
        }
    }

    fn stage(&self, binary: &Path, relative: &str) -> Result<(), String> {
        let target = self.home.not3().join(relative);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(binary, target).unwrap();
        self.staged.borrow_mut().push(relative.to_string());
        Ok(())
    }

    fn describe(&self) -> String {
        "build-host".to_string()
    }
}

#[test]
fn a_home_moved_from_intel_to_apple_silicon_replaces_the_same_pin() {
    let mut home = Home::new();
    let bin = home.dir.path().join("bin");
    let uname = bin.join("uname");
    home.path_prefix = Some(bin);
    let probe = |arch: &str| {
        write_executable(
            &uname,
            &format!("#!/bin/sh\ncase $1 in -s) echo Darwin ;; -m) echo {arch} ;; esac\n"),
        );
    };
    probe("x86_64");
    home.stage_fake_ferrum(LAUNCHER);
    let (intel, _) = home.launch(&home.request(LAUNCHER, "initial"), &[]).ready();
    unsafe { libc::kill(intel as i32, libc::SIGTERM) };
    for _ in 0..50 {
        if !alive(intel) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!alive(intel));

    probe("arm64");
    let request = home.request(LAUNCHER, "new");
    assert_eq!(
        home.launch(&request, &[]).last(),
        &Step::NeedBinary {
            os: "Darwin".into(),
            arch: "arm64".into()
        }
    );
    home.stage_fake_ferrum(LAUNCHER);
    let installed = home.launch(&home.request(LAUNCHER, "new"), &[]);
    assert!(installed.has(|step| matches!(step, Step::Install { .. })));
    let (arm, _) = installed.ready();
    probe("aarch64");
    assert_eq!(home.launch(&request, &[]).ready(), (arm, true));
}

#[test]
fn managed_darwin_update_pushes_the_verified_replacement_and_reuses_it() {
    for (arch, target) in [
        ("arm64", "aarch64-apple-darwin"),
        ("x86_64", "x86_64-apple-darwin"),
    ] {
        let mut home = Home::new();
        let bin = home.dir.path().join("bin");
        write_executable(
            &bin.join("uname"),
            &format!("#!/bin/sh\ncase $1 in -s) echo Darwin ;; -m) echo {arch} ;; esac\n"),
        );
        home.path_prefix = Some(bin);
        home.stage_fake_ferrum(LAUNCHER);
        let (old, _) = home.launch(&home.request(LAUNCHER, "initial"), &[]).ready();
        let replacement = home.dir.path().join("replacement");
        write_executable(&replacement, &format!("{FAKE_FERRUM}\n# new build\n"));
        let digest = artifacts::sha256_of(&replacement).unwrap();
        let commit = "a".repeat(40);
        let artifacts = Artifacts {
            pin: Pin::parse(&format!(
                r#"commit = "{commit}"
[sha256]
"{target}" = "{digest}"
"#
            )),
            cache_dir: home.dir.path().join("cache"),
            release_tag: "v0.1.0".into(),
            local_build_dir: None,
        };
        let transport = LocalTransport {
            home: &home,
            staged: RefCell::new(vec![]),
        };
        let hooks = LaunchHooks {
            artifacts: &artifacts,
            download: &|url, path| {
                assert!(url.ends_with(&format!("/v0.1.0/ferrum-{target}")));
                std::fs::copy(&replacement, path).unwrap();
                Ok(())
            },
            confirm_stop_electron: &|_| panic!("managed server"),
        };
        let reconnect = || {
            install::launch(
                &transport,
                LaunchRequest {
                    commit: commit.clone(),
                    ..home.request(LAUNCHER, "unused")
                },
                &hooks,
            )
            .unwrap()
        };
        let updated = reconnect();
        assert_eq!(updated.kind, "managed");
        assert_ne!(updated.pid, old);
        assert!(!alive(old));
        assert_eq!(home.read("ferrum/server/launcher").trim(), LAUNCHER);
        assert_eq!(home.read("ferrum/server/commit").trim(), commit);
        assert_eq!(
            artifacts::sha256_of(&home.not3().join(format!("ferrum/versions/{commit}/ferrum")))
                .unwrap(),
            digest
        );
        let reused = reconnect();
        assert_eq!(reused.pid, updated.pid);
        assert_eq!(reused.bootstrap_token, None);
        assert_eq!(transport.staged.borrow().len(), 1);
    }
}

/// Exercise the real launcher with a local release and no network. No Linux /proc access
/// is needed on the first launch, so this also covers the protocol on macOS.
fn sfx_release(curl: &str) -> (Home, Artifacts) {
    let mut home = Home::new();
    let root = home.dir.path();
    let bin = root.join("bin");
    write_executable(
        &bin.join("uname"),
        "#!/bin/sh\ncase \"$1\" in -s) echo Linux ;; -m) echo x86_64 ;; esac\n",
    );
    write_executable(
        &bin.join("curl"),
        &format!(
            r#"#!/bin/sh
while [ "$1" != "-o" ]; do shift || exit 1; done
echo "$3" >>"$HOME/fetched"
{curl}
"#
        ),
    );
    home.path_prefix = Some(bin);
    let binary = root.join("release");
    write_executable(&binary, FAKE_FERRUM);
    // Exercise the launcher's SFX contract. CI separately round-trips the native decoder.
    let archive = root.join("release.sfx");
    std::fs::write(
        &archive,
        r#"#!/bin/sh
[ "$1" = --stdout ] || exit 2
cat "$HOME/release"
"#,
    )
    .unwrap();
    let sha = artifacts::sha256_of(&binary).unwrap();
    let sfx_sha = artifacts::sha256_of(&archive).unwrap();
    let artifacts = Artifacts {
        pin: Pin::parse(&format!(
            r#"commit = "{COMMIT}"
[sha256]
"x86_64-unknown-linux-musl" = "{sha}"
"x86_64-unknown-linux-musl.sfx" = "{sfx_sha}"
"#
        )),
        cache_dir: root.join("cache"),
        release_tag: "v0.1.0".into(),
        local_build_dir: None,
    };
    (home, artifacts)
}

#[test]
fn sfx_host_fetch_avoids_the_desktop_download_and_push() {
    let (home, artifacts) = sfx_release(r#"cp "$HOME/release.sfx" "$2""#);
    let transport = LocalTransport {
        home: &home,
        staged: RefCell::new(vec![]),
    };
    install::launch(
        &transport,
        home.request(LAUNCHER, "token"),
        &LaunchHooks {
            artifacts: &artifacts,
            download: &|_, _| panic!("download on host only"),
            confirm_stop_electron: &|_| unreachable!(),
        },
    )
    .unwrap();
    assert!(transport.staged.borrow().is_empty());
    assert_eq!(
        std::fs::read_to_string(home.dir.path().join("fetched")).unwrap(),
        format!(
            "{}/download/v0.1.0/ferrum-x86_64-unknown-linux-musl.sfx\n",
            artifacts::RELEASES_URL
        )
    );
    assert_eq!(
        home.read(&format!("ferrum/versions/{COMMIT}/ferrum")),
        FAKE_FERRUM
    );
}

#[test]
fn sfx_wrong_host_digest_falls_back_to_verified_compressed_push() {
    let (home, artifacts) = sfx_release(r#"echo corrupted >"$2""#);
    let transport = LocalTransport {
        home: &home,
        staged: RefCell::new(vec![]),
    };
    install::launch(
        &transport,
        home.request(LAUNCHER, "token"),
        &LaunchHooks {
            artifacts: &artifacts,
            download: &|url, path| {
                assert!(url.ends_with("ferrum-x86_64-unknown-linux-musl.sfx"));
                std::fs::copy(home.dir.path().join("release.sfx"), path).unwrap();
                Ok(())
            },
            confirm_stop_electron: &|_| unreachable!(),
        },
    )
    .unwrap();
    assert_eq!(
        *transport.staged.borrow(),
        [format!("ferrum/staging/{COMMIT}.{LAUNCHER}.sfx")]
    );
    artifacts
        .sfx_for("Linux", "x86_64")
        .unwrap()
        .download(&|_, _| panic!("already cached"))
        .unwrap();
    assert_eq!(
        home.read(&format!("ferrum/versions/{COMMIT}/ferrum")),
        FAKE_FERRUM
    );
}

#[test]
fn sfx_unavailable_on_host_and_desktop_uses_verified_plain_release() {
    let (home, artifacts) = sfx_release("exit 1");
    let transport = LocalTransport {
        home: &home,
        staged: RefCell::new(vec![]),
    };
    install::launch(
        &transport,
        home.request(LAUNCHER, "token"),
        &LaunchHooks {
            artifacts: &artifacts,
            download: &|url, path| {
                if url.ends_with(".sfx") {
                    return Err("HTTP 404".into());
                }
                std::fs::write(path, FAKE_FERRUM).unwrap();
                Ok(())
            },
            confirm_stop_electron: &|_| unreachable!(),
        },
    )
    .unwrap();
    assert_eq!(
        *transport.staged.borrow(),
        [format!("ferrum/staging/{COMMIT}.{LAUNCHER}")]
    );
}

#[test]
fn sfx_rejects_corrupt_download_and_checks_both_digests_on_host() {
    let (home, artifacts) = sfx_release("exit 1");
    let mut asset = artifacts.sfx_for("Linux", "x86_64").unwrap();
    let error = asset
        .download(&|_, path| {
            std::fs::write(path, "corrupt").unwrap();
            Ok(())
        })
        .unwrap_err();
    assert!(error.contains("not the pinned"));
    assert!(walk(&artifacts.cache_dir).is_empty());

    let transport = LocalTransport {
        home: &home,
        staged: RefCell::new(vec![]),
    };
    let request = home.request(LAUNCHER, "token");
    let archive = format!("{}.sfx", request.staged_name());
    let binary = home.dir.path().join("release");
    let untrusted = home.dir.path().join("untrusted");
    write_executable(&untrusted, "#!/bin/sh\ntouch \"$HOME/ran-untrusted\"\n");
    transport.stage(&untrusted, &archive).unwrap();
    let error = transport
        .run_script(&request.script(Some(&asset), false))
        .unwrap_err();
    assert!(error.contains("archive does not match"), "{error}");
    assert!(!home.dir.path().join("ran-untrusted").exists());
    // Even a pinned extractor that emits correct bytes but exits unsuccessfully
    // must leave the old installation untouched.
    let failed = home.dir.path().join("failed");
    write_executable(&failed, "#!/bin/sh\ncat \"$HOME/release\"\nexit 1\n");
    let original = asset.sfx_sha256.clone();
    asset.sfx_sha256 = artifacts::sha256_of(&failed).unwrap();
    transport.stage(&failed, &archive).unwrap();
    let error = transport
        .run_script(&request.script(Some(&asset), false))
        .unwrap_err();
    assert!(error.contains("Could not decompress"), "{error}");
    asset.sfx_sha256 = original;
    asset.sha256 = "0".repeat(64);
    transport
        .stage(&binary.with_extension("sfx"), &archive)
        .unwrap();
    let error = transport
        .run_script(&request.script(Some(&asset), false))
        .unwrap_err();
    assert!(error.contains("not the pinned"), "{error}");
    assert!(!home
        .not3()
        .join(format!("ferrum/versions/{COMMIT}/ferrum"))
        .exists());
    assert!(walk(&home.not3().join("ferrum/staging")).is_empty());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn launch_pushes_the_binary_the_launcher_asks_for_and_returns_the_new_server() {
    let home = Home::new();
    let target = artifacts::target_for_host(
        if cfg!(target_os = "macos") {
            "Darwin"
        } else {
            "Linux"
        },
        std::env::consts::ARCH,
    )
    .unwrap();
    write_executable(
        &home.dir.path().join(format!("ferrum-{target}")),
        FAKE_FERRUM,
    );
    let transport = LocalTransport {
        home: &home,
        staged: RefCell::new(Vec::new()),
    };
    let artifacts = Artifacts {
        pin: Pin::parse(&format!("commit = \"{COMMIT}\"\n")),
        cache_dir: home.dir.path().join("cache"),
        release_tag: "v0.0.0".into(),
        local_build_dir: Some(home.dir.path().to_owned()),
    };
    let launched = install::launch(
        &transport,
        home.request(LAUNCHER, "fresh-token"),
        &LaunchHooks {
            artifacts: &artifacts,
            download: &|_, _| panic!("development binary is local"),
            confirm_stop_electron: &|_| panic!("no Electron server runs"),
        },
    )
    .unwrap();
    assert!(alive(launched.pid));
    home.pids.lock().unwrap().push(launched.pid);
    assert_eq!(
        launched,
        Launched {
            port: 4100,
            pid: launched.pid,
            kind: "managed",
            bootstrap_token: Some("fresh-token".to_string()),
            backup: None,
        }
    );
    assert_eq!(
        transport.staged.borrow().as_slice(),
        [format!("ferrum/staging/{COMMIT}.{LAUNCHER}")]
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn launch_refuses_without_stopping_electrons_server_when_the_user_declines() {
    let home = Home::new();
    let electron =
        home.start_other_server(&home.not3().join("runtime/versions/0.1.12/not3"), "0.1.12");
    let transport = LocalTransport {
        home: &home,
        staged: RefCell::new(Vec::new()),
    };
    let asked = RefCell::new(Vec::new());
    let decline = |host: &str| {
        asked.borrow_mut().push(host.to_string());
        false
    };

    let error = install::launch(
        &transport,
        home.request(LAUNCHER, "token"),
        &LaunchHooks {
            artifacts: &Artifacts {
                pin: Pin::bundled(),
                cache_dir: home.dir.path().join("cache"),
                release_tag: "v0.0.0".into(),
                local_build_dir: None,
            },
            download: &|_, _| panic!("nothing is installed"),
            confirm_stop_electron: &decline,
        },
    )
    .unwrap_err();
    assert!(error.contains("Electron"), "{error}");
    assert_eq!(asked.borrow().as_slice(), ["build-host"]);
    assert!(alive(electron));
}

/// A fake `ssh`: `-M` signs in only with the right password from its askpass program, `-O
/// check` succeeds once the master's socket exists, and a command runs here with `sh -c`.
const FAKE_SSH: &str = r#"#!/bin/sh
master=0; check=0; socket=""
while [ $# -gt 0 ]; do
  case "$1" in
    -M) master=1 ;;
    -N) ;;
    -O) check=1; shift ;;
    -o) case "$2" in ControlPath=*) socket="${2#ControlPath=}" ;; esac; shift ;;
    -p|-F) shift ;;
    --) shift; shift; break ;;
  esac
  shift
done
if [ "$check" = 1 ]; then [ -e "$socket" ]; exit; fi
if [ "$master" = 1 ]; then
  if [ -z "${SSH_ASKPASS:-}" ] || [ "$("$SSH_ASKPASS" "password:")" != "hunter2" ]; then
    echo "user@host: Permission denied (publickey,password)." >&2
    exit 255
  fi
  : >"$socket"
  trap 'exit 0' TERM
  while :; do sleep 1; done
fi
exec sh -c "$*"
"#;

fn fake_ssh_client(dir: &Path) -> SshClient {
    write_executable(&dir.join("ssh"), FAKE_SSH);
    write_executable(
        &dir.join("askpass"),
        "#!/bin/sh\n[ -n \"${NOT3_SSH_ASKPASS:-}\" ] && printf '%s\\n' \"$NOT3_SSH_AUTH_SECRET\"\n",
    );
    let control = dir.join("control");
    std::fs::create_dir_all(&control).unwrap();
    SshClient {
        program: dir.join("ssh"),
        keygen: dir.join("ssh-keygen"),
        askpass: dir.join("askpass"),
        control_dir: Some(control),
    }
}

fn target() -> SshTarget {
    SshTarget {
        alias: "build".to_string(),
        hostname: "build.example".to_string(),
        username: Some("deploy".to_string()),
        port: None,
        host_key_policy: HostKeyPolicy::Strict,
        database_dir: None,
    }
}

fn never_trusts(_: HostKeyTrustRequest) -> bool {
    panic!("no host key changed")
}

#[test]
fn a_refused_sign_in_asks_for_a_password_and_later_commands_reuse_the_master() {
    let dir = tempfile::tempdir().unwrap();
    let client = fake_ssh_client(dir.path());
    let requests = RefCell::new(Vec::new());
    let prompt = |request: PasswordRequest| {
        requests.borrow_mut().push(request);
        Some("hunter2".to_string())
    };

    let session = client
        .open(&target(), Vec::new(), None, &prompt, &never_trusts)
        .unwrap();
    assert_eq!(
        requests.borrow().as_slice(),
        [PasswordRequest {
            destination: "build".to_string(),
            username: Some("deploy".to_string()),
            prompt: "Enter the SSH password or verification code for deploy@build.".to_string(),
        }]
    );
    assert_eq!(
        session
            .run_script("echo through-the-master")
            .unwrap()
            .trim(),
        "through-the-master"
    );
}

#[test]
fn standalone_ssh_skips_recompressing_sfx_transfers() {
    let dir = tempfile::tempdir().unwrap();
    let mut client = fake_ssh_client(dir.path());
    client.control_dir = None;
    write_executable(
        &dir.path().join("ssh"),
        r#"#!/bin/sh
echo "$*" >>"$(dirname "$0")/ssh.log"
cat >/dev/null
"#,
    );
    let session = client
        .open(&target(), Vec::new(), None, &|_| None, &never_trusts)
        .unwrap();
    let binary = dir.path().join("binary");
    std::fs::write(&binary, "bytes").unwrap();
    session.stage(&binary, "file.sfx").unwrap();
    session.stage(&binary, "file").unwrap();
    let commands = read_log(&dir.path().join("ssh.log"));
    assert!(commands[1].contains("Compression=no"));
    assert!(commands[2].contains("Compression=yes"));
}

#[test]
fn a_cancelled_password_prompt_fails_the_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let client = fake_ssh_client(dir.path());

    let error = client
        .open(&target(), Vec::new(), None, &|_| None, &never_trusts)
        .err()
        .expect("the sign-in fails");
    assert_eq!(error, "SSH authentication cancelled for deploy@build.");
}

/// What OpenSSH 9.6 prints when `known_hosts` holds another key for the host.
const CHANGED_HOST_KEY: &str = "\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@
@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@
IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!
Someone could be eavesdropping on you right now (man-in-the-middle attack)!
It is also possible that a host key has just been changed.
The fingerprint for the ED25519 key sent by the remote host is
SHA256:RiMPp5GHmE8CcnuvA8bUB0YsEgnl+3wZC2OopciCfhs.
Please contact your system administrator.
Add correct host key in /Users/me/.ssh/kno to get rid of this message.
Offending ED25519 key in /Users/me/.ssh/known_hosts:1
  remove with:
  ssh-keygen -f '/Users/me/.ssh/known_hosts' -R '[127.0.0.1]:22999'
Host key for [127.0.0.1]:22999 has changed and you have requested strict checking.
Host key verification failed.
";

#[test]
fn a_changed_host_key_report_yields_the_new_key_the_file_and_the_host() {
    assert_eq!(
        ssh::parse_host_key_change(CHANGED_HOST_KEY),
        Some(HostKeyChange {
            key_type: "ED25519".to_string(),
            fingerprint: "SHA256:RiMPp5GHmE8CcnuvA8bUB0YsEgnl+3wZC2OopciCfhs".to_string(),
            known_hosts_file: "/Users/me/.ssh/known_hosts".to_string(),
            host_pattern: "[127.0.0.1]:22999".to_string(),
        })
    );
    assert_eq!(
        ssh::parse_host_key_change("user@host: Permission denied (publickey,password)."),
        None
    );
    let unknown_host = "No ED25519 host key is known for build and you have requested strict \
                        checking.\nHost key verification failed.\n";
    assert_eq!(ssh::parse_host_key_change(unknown_host), None);
    let without_removal = CHANGED_HOST_KEY.replace("ssh-keygen -f", "ssh-keygen-f");
    assert_eq!(ssh::parse_host_key_change(&without_removal), None);
}

#[test]
fn a_database_folder_is_saved_only_when_set_and_is_not_part_of_the_key() {
    let saved: SshTarget = serde_json::from_str(
        r#"{"alias":"pod","hostname":"pod.example","username":null,"port":null}"#,
    )
    .unwrap();
    assert_eq!(saved.database_dir, None);
    let local: SshTarget = serde_json::from_str(
        r#"{"alias":"pod","hostname":"pod.example","username":null,"port":null,"databaseDir":"~/.local/state/not3"}"#,
    )
    .unwrap();
    assert_eq!(local.database_dir.as_deref(), Some("~/.local/state/not3"));
    assert_eq!(local.key(), saved.key());
    assert_eq!(
        serde_json::to_value(&local).unwrap()["databaseDir"],
        "~/.local/state/not3"
    );
}

#[test]
fn a_database_folder_is_quoted_under_the_host_home_or_as_an_absolute_path() {
    let text = |folder: &str| install::database_dir_text(folder);
    assert_eq!(text(""), Ok(None));
    assert_eq!(text("  "), Ok(None));
    assert_eq!(text("~"), Ok(Some(r#""$HOME""#.to_string())));
    assert_eq!(
        text("~/.local/state/not3"),
        Ok(Some(r#""$HOME"/'.local/state/not3'"#.to_string()))
    );
    assert_eq!(
        text("$HOME/.cache/not3 db"),
        Ok(Some(r#""$HOME"/'.cache/not3 db'"#.to_string()))
    );
    assert_eq!(
        text("/var/lib/it's $(here)"),
        Ok(Some(r#"'/var/lib/it'\''s $(here)'"#.to_string()))
    );
    assert!(text("relative/db").is_err());
    assert!(text("~other/db").is_err());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_database_folder_is_created_passed_to_ferrum_and_restarts_a_server_started_with_another() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let local = home.dir.path().join("local disk/not3");
    let request = home.request_with_database_dir(&local);

    let (first_pid, reused) = home.launch(&request, &[]).ready();
    assert!(!reused);
    let arguments = home.arguments();
    let flag = arguments
        .iter()
        .position(|argument| argument == "--database-dir")
        .expect("--database-dir");
    assert_eq!(arguments[flag + 1], local.to_str().unwrap());
    assert_eq!(
        std::fs::metadata(&local).unwrap().permissions().mode() & 0o777,
        0o700
    );

    let (pid, reused) = home.launch(&request, &[]).ready();
    assert_eq!((pid, reused), (first_pid, true));

    let other = home.dir.path().join("other");
    let moved = home.launch(&home.request_with_database_dir(&other), &[]);
    assert!(moved.has(|step| matches!(step, Step::Stop { pid, reason } if *pid == first_pid && reason == "database-dir")));
    let (moved_pid, reused) = moved.ready();
    assert!(!reused);
    assert!(home
        .arguments()
        .contains(&other.to_str().unwrap().to_string()));

    let back = home.launch(&home.request(LAUNCHER, "token"), &[]);
    assert!(back.has(|step| matches!(step, Step::Stop { pid, reason } if *pid == moved_pid && reason == "database-dir")));
    back.ready();
    assert!(!home.arguments().contains(&"--database-dir".to_string()));
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_database_still_in_userdata_waits_as_long_as_a_migration_while_ferrum_moves_it() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    std::fs::create_dir_all(&userdata).unwrap();
    std::fs::write(userdata.join("statev2.sqlite"), "db").unwrap();
    let local = home.dir.path().join("local");
    // One tick is 0.2 s: one second to answer, or ten while moving; the fake takes two.
    let slow = [
        ("NOT3_READY_WAIT_TICKS", "5"),
        ("NOT3_MIGRATE_WAIT_TICKS", "50"),
        ("FAKE_FERRUM_DELAY", "2"),
    ];

    let (pid, _) = home
        .launch(&home.request_with_database_dir(&local), &slow)
        .ready();

    // Once the folder holds the database, a start gets the ordinary wait.
    std::fs::write(local.join("statev2.sqlite"), "db").unwrap();
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    std::thread::sleep(Duration::from_millis(1500));
    let second = home.launch(&home.request_with_database_dir(&local), &slow);
    assert!(!second.success);
    assert!(
        second.stderr.contains("did not become ready"),
        "{}",
        second.stderr
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn the_backup_before_a_migration_copies_the_database_from_the_database_folder() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let userdata = home.not3().join("userdata");
    std::fs::create_dir_all(&userdata).unwrap();
    std::fs::write(
        userdata.join("statev2.sqlite.moved-20261213T000000Z"),
        "old",
    )
    .unwrap();
    let local = home.dir.path().join("local");
    std::fs::create_dir_all(&local).unwrap();
    std::fs::write(local.join("statev2.sqlite"), "live").unwrap();
    let request = LaunchRequest {
        migrate: true,
        ..home.request_with_database_dir(&local)
    };

    let run = home.launch(&request, &[]);
    run.ready();
    let backup = backup_step(&run).expect("a backup step");
    assert!(backup.starts_with(userdata.join("backups").to_str().unwrap()));
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), "live");
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_relative_database_folder_is_refused_on_the_host() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let request = LaunchRequest {
        database_dir: Some("'relative/db'".to_string()),
        ..home.request(LAUNCHER, "token")
    };

    let run = home.launch(&request, &[]);
    assert!(!run.success);
    assert!(run.stderr.contains("absolute path"), "{}", run.stderr);
}

#[test]
fn a_saved_target_without_a_host_key_policy_is_strict_and_the_policy_is_not_its_key() {
    let saved: SshTarget = serde_json::from_str(
        r#"{"alias":"pod","hostname":"pod.example","username":null,"port":2222}"#,
    )
    .unwrap();
    assert_eq!(saved.host_key_policy, HostKeyPolicy::Strict);
    assert_eq!(
        serde_json::to_value(&saved).unwrap(),
        serde_json::json!({"alias":"pod","hostname":"pod.example","username":null,"port":2222})
    );
    let ask: SshTarget = serde_json::from_str(
        r#"{"alias":"pod","hostname":"pod.example","username":null,"port":2222,"hostKeyPolicy":"ask"}"#,
    )
    .unwrap();
    assert_eq!(ask.host_key_policy, HostKeyPolicy::Ask);
    assert_eq!(ask.key(), saved.key());
}

/// A fake `ssh` that keeps one host key in `$dir/known`: "old" there makes it print OpenSSH's
/// changed-key report, no key with `StrictHostKeyChecking=accept-new` records "new" and signs
/// in, unless `$dir/retry-fails` exists. Every run appends its arguments to `$dir/ssh.log`.
const HOST_KEY_SSH: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
echo "$*" >>"$dir/ssh.log"
master=0; check=0; socket=""; accept_new=0
while [ $# -gt 0 ]; do
  case "$1" in
    -M) master=1 ;;
    -O) check=1; shift ;;
    -o) case "$2" in
          ControlPath=*) socket="${2#ControlPath=}" ;;
          StrictHostKeyChecking=accept-new) accept_new=1 ;;
        esac; shift ;;
    -p|-F) shift ;;
    --) break ;;
  esac
  shift
done
if [ "$check" = 1 ]; then [ -e "$socket" ]; exit; fi
case "$(cat "$dir/known" 2>/dev/null)" in
  old) cat "$dir/changed.txt" >&2; exit 255 ;;
  "") if [ -e "$dir/retry-fails" ]; then
        echo "ssh: connect to host build port 22: Connection timed out" >&2; exit 255
      elif [ "$accept_new" = 1 ]; then echo new >"$dir/known"; else
        echo "Host key verification failed." >&2; exit 255; fi ;;
esac
: >"$socket"
trap 'exit 0' TERM
while :; do sleep 1; done
"#;

/// A fake `ssh-keygen` that logs its arguments and forgets the key.
const HOST_KEY_KEYGEN: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
for argument in "$@"; do printf '%s\n' "$argument" >>"$dir/keygen.log"; done
rm -f "$dir/known"
"#;

fn host_key_client(dir: &Path) -> SshClient {
    let client = fake_ssh_client(dir);
    write_executable(&dir.join("ssh"), HOST_KEY_SSH);
    write_executable(&dir.join("ssh-keygen"), HOST_KEY_KEYGEN);
    std::fs::write(dir.join("changed.txt"), CHANGED_HOST_KEY).unwrap();
    std::fs::write(dir.join("known"), "old\n").unwrap();
    client
}

fn read_log(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The sign-ins `ssh` ran (the master starts), without the `-O check` probes.
fn sign_ins(dir: &Path) -> Vec<String> {
    read_log(&dir.join("ssh.log"))
        .into_iter()
        .filter(|line| line.contains(" -M "))
        .collect()
}

fn asking_target() -> SshTarget {
    SshTarget {
        host_key_policy: HostKeyPolicy::Ask,
        database_dir: None,
        ..target()
    }
}

#[test]
fn a_trusted_changed_host_key_is_forgotten_and_the_sign_in_runs_once_more() {
    let dir = tempfile::tempdir().unwrap();
    let client = host_key_client(dir.path());
    let asked = RefCell::new(Vec::new());
    let trust = |request: HostKeyTrustRequest| {
        asked.borrow_mut().push(request);
        true
    };

    let session = client
        .open(&asking_target(), Vec::new(), None, &|_| None, &trust)
        .unwrap();
    assert_eq!(
        asked.borrow().as_slice(),
        [HostKeyTrustRequest {
            destination: "build".to_string(),
            key_type: "ED25519".to_string(),
            fingerprint: "SHA256:RiMPp5GHmE8CcnuvA8bUB0YsEgnl+3wZC2OopciCfhs".to_string(),
            known_hosts_file: "/Users/me/.ssh/known_hosts".to_string(),
        }]
    );
    assert_eq!(
        read_log(&dir.path().join("keygen.log")),
        [
            "-f",
            "/Users/me/.ssh/known_hosts",
            "-R",
            "[127.0.0.1]:22999"
        ]
    );
    let sign_ins = sign_ins(dir.path());
    assert_eq!(sign_ins.len(), 2, "{sign_ins:?}");
    assert!(!sign_ins[0].contains("StrictHostKeyChecking"));
    assert!(sign_ins[1].contains("StrictHostKeyChecking=accept-new"));
    drop(session);
    let commands = read_log(&dir.path().join("ssh.log"));
    assert_eq!(
        commands
            .iter()
            .filter(|line| line.contains("StrictHostKeyChecking"))
            .count(),
        1,
        "{commands:?}"
    );
}

#[test]
fn a_failed_retry_after_trusting_says_the_old_key_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let client = host_key_client(dir.path());
    std::fs::write(dir.path().join("retry-fails"), "").unwrap();

    let error = client
        .open(&asking_target(), Vec::new(), None, &|_| None, &|_| true)
        .err()
        .expect("the sign-in fails");
    assert!(
        error.starts_with(
            "The old host key for [127.0.0.1]:22999 was removed from /Users/me/.ssh/known_hosts"
        ),
        "{error}"
    );
    assert!(error.contains("Connection timed out"), "{error}");
    assert_eq!(sign_ins(dir.path()).len(), 2);
}

#[test]
fn a_declined_changed_host_key_fails_as_under_exact_match() {
    let dir = tempfile::tempdir().unwrap();
    let client = host_key_client(dir.path());
    let asked = RefCell::new(0);
    let decline = |_| {
        *asked.borrow_mut() += 1;
        false
    };

    let error = client
        .open(&asking_target(), Vec::new(), None, &|_| None, &decline)
        .err()
        .expect("the sign-in fails");
    assert_eq!(*asked.borrow(), 1);
    assert!(
        error.starts_with("SSH could not verify the host key for deploy@build."),
        "{error}"
    );
    assert!(read_log(&dir.path().join("keygen.log")).is_empty());
    assert_eq!(sign_ins(dir.path()).len(), 1);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("known")).unwrap(),
        "old\n"
    );
}

#[test]
fn exact_match_never_asks_about_a_changed_host_key() {
    let dir = tempfile::tempdir().unwrap();
    let client = host_key_client(dir.path());
    let strict = SshTarget {
        host_key_policy: HostKeyPolicy::Strict,
        database_dir: None,
        ..target()
    };

    let error = client
        .open(&strict, Vec::new(), None, &|_| None, &never_trusts)
        .err()
        .expect("the sign-in fails");
    assert!(
        error.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "{error}"
    );
    assert!(read_log(&dir.path().join("keygen.log")).is_empty());
    assert_eq!(sign_ins(dir.path()).len(), 1);
}

#[test]
fn the_app_answers_as_askpass_only_when_its_ssh_asked() {
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };
    assert_eq!(
        ssh::askpass_reply(env(&[
            ("NOT3_SSH_ASKPASS", "1"),
            ("NOT3_SSH_AUTH_SECRET", "hunter2")
        ])),
        Some("hunter2".to_string())
    );
    assert_eq!(
        ssh::askpass_reply(env(&[("NOT3_SSH_AUTH_SECRET", "x")])),
        None
    );
}

#[test]
fn discovery_lists_config_aliases_and_known_hosts_no_alias_reaches() {
    let dir = tempfile::tempdir().unwrap();
    let client = fake_ssh_client(dir.path());
    let home = dir.path().join("home");
    std::fs::create_dir_all(home.join(".ssh/conf.d")).unwrap();
    std::fs::write(
        home.join(".ssh/config"),
        "Host build *.internal\n  HostName 10.0.0.5\nInclude conf.d/*\n",
    )
    .unwrap();
    std::fs::write(home.join(".ssh/conf.d/extra"), "Host extra\n").unwrap();
    std::fs::write(
        home.join(".ssh/known_hosts"),
        "build ssh-ed25519 AAAA\n[db.example]:2200 ssh-ed25519 AAAA\n|1|hashed ssh-rsa AAAA\n",
    )
    .unwrap();

    let hosts: Vec<_> = client
        .discover(&home)
        .into_iter()
        .map(|host| (host.alias, host.port, host.source))
        .collect();
    assert_eq!(
        hosts,
        [
            ("build".to_string(), None, "ssh-config".to_string()),
            (
                "db.example".to_string(),
                Some(2200),
                "known-hosts".to_string()
            ),
            ("extra".to_string(), None, "ssh-config".to_string()),
        ]
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn ignores_a_record_naming_a_live_process_that_is_not_ferrum() {
    let home = Home::new();
    home.stage_fake_ferrum(LAUNCHER);
    let bystander = Command::new("sleep")
        .arg("600")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let pid = bystander.id();
    home.pids.lock().unwrap().push(pid);
    std::mem::forget(bystander);
    let runtime = home.not3().join("userdata/server-runtime.json");
    std::fs::create_dir_all(runtime.parent().unwrap()).unwrap();
    std::fs::write(
        &runtime,
        format!(r#"{{"pid":{pid},"port":4321,"serverVersion":"1.0.0"}}"#),
    )
    .unwrap();
    let state = home.not3().join("ferrum/server");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("pid"), format!("{pid}\n")).unwrap();
    std::fs::write(state.join("launcher"), format!("{LAUNCHER}\n")).unwrap();
    std::fs::write(state.join("commit"), format!("{COMMIT}\n")).unwrap();

    let mut pairing = home.request(LAUNCHER, "token");
    pairing.needs_pairing = true;
    let run = home.launch(&pairing, &[]);
    let (new_pid, reused) = run.ready();
    assert!(!reused);
    assert_ne!(new_pid, pid);
    assert!(!run.has(|step| matches!(step, Step::Stop { .. })));
    assert!(alive(pid));

    let plain = home.launch(&home.request(LAUNCHER, "token"), &[]);
    assert_eq!(plain.ready().0, new_pid);
    assert!(alive(pid));
}

#[test]
fn a_forward_answers_only_when_a_reply_comes_back() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let limit = Duration::from_millis(300);

    // A live server: any HTTP status counts as an answer.
    let live = TcpListener::bind("127.0.0.1:0").unwrap();
    let live_port = live.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = live.accept().unwrap();
        let mut request = [0u8; 256];
        let _ = stream.read(&mut request);
        stream
            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n")
            .unwrap();
    });
    assert!(ssh::forward_answers(live_port, limit));
    server.join().unwrap();

    // A dead tunnel: the local listener accepts, but nothing comes back.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_port = silent.local_addr().unwrap().port();
    let started = std::time::Instant::now();
    assert!(!ssh::forward_answers(silent_port, limit));
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(silent);

    // A closed forward: nothing listens on the port.
    let closed_port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    assert!(!ssh::forward_answers(closed_port, limit));
}

/// Fake `ssh` for port forwarding tests:
/// - `-G`: resolves to `10.0.0.5` and reports the requested `-L` forward
/// - `-M`: creates the ControlMaster socket and stays alive until SIGTERM
/// - `-O check`: verifies the socket exists
/// - `-O forward`: starts a listener owned by the master, not by the short-lived command
/// - `-O cancel`: stops the corresponding listener
/// - `-N`: a standalone listener that logs readiness to `-E` and relays TCP
///   (pauses before bind when `pause-once` exists, until `resume` appears)
/// - command (`sh -s`): runs with `HOME="$dir/remote-home"` so the test stays isolated
const PORT_FORWARD_SSH: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
echo "$*" >>"$dir/ssh.log"
resolve=0; master=0; standalone=0; ctrl_op=""; socket=""; ferrum_forward=0; forward_spec=""; logpath=""
while [ $# -gt 0 ]; do
  case "$1" in
    -G) resolve=1 ;;
    -M) master=1 ;;
    -N) standalone=1 ;;
    -O) ctrl_op="$2"; shift ;;
    -L) forward_spec="$2"; shift ;;
    -E) logpath="$2"; shift ;;
    -o) case "$2" in
          ControlPath=*) socket="${2#ControlPath=}" ;;
          ControlMaster=no) ferrum_forward=1 ;;
        esac; shift ;;
    -p|-i|-F|-S|-l) shift ;;
    --) shift; break ;;
    -*) ;;
    *) break ;;
  esac
  shift
done
if [ "$resolve" = 1 ]; then
  alias="${1:-build}"
  printf 'host %s\nhostname 10.0.0.5\nuser deploy\nport 22\n' "$alias"
  [ -z "$forward_spec" ] || printf 'localforward %s\n' "$forward_spec"
  exit 0
fi
if [ "$ctrl_op" = "check" ]; then
  [ -f "$socket" ] && kill -0 "$(cat "$socket")"
  exit $?
fi
if [ "$ctrl_op" = "forward" ] && [ "$ferrum_forward" = 1 ]; then
  local_port="$(printf '%s' "$forward_spec" | cut -d: -f2)"
  python3 -c '
import socket, sys, time
s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(sys.argv[1])))
s.listen(8)
while True:
    c, _ = s.accept()
    try:
        c.settimeout(1)
        if c.recv(256):
            c.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
    except OSError:
        pass
    c.close()
' "$local_port" </dev/null >/dev/null 2>&1 &
  echo "$!" >>"$dir/bg.pids"
  exit 0
fi
if [ "$master" = 1 ]; then
  echo "$$" >"$socket"
  echo "$$" >"$dir/master.pid"
  trap 'exit 0' TERM
  while :; do sleep 1; done
fi
if [ "$standalone" = 1 ]; then
  lh="$(printf '%s' "$forward_spec" | cut -d: -f1)"
  lp="$(printf '%s' "$forward_spec" | cut -d: -f2)"
  rh="$(printf '%s' "$forward_spec" | cut -d: -f3)"
  rp="$(printf '%s' "$forward_spec" | cut -d: -f4)"
  exec python3 -u - "$lh" "$lp" "$rh" "$rp" "$dir" "$logpath" <<'PY'
import os, socket, sys, threading, time

lh, lp, rh, rp, root, log_path = sys.argv[1], int(sys.argv[2]), sys.argv[3], int(sys.argv[4]), sys.argv[5], sys.argv[6]

def log(line):
    if log_path:
        with open(log_path, "a") as output:
            output.write(line + "\n")

pause = os.path.join(root, "pause-once")
if os.path.exists(pause):
    try:
        os.unlink(pause)
    except FileNotFoundError:
        pass
    partial = os.path.join(root, "paused.part")
    with open(partial, "w") as output:
        output.write(f"{lp} {os.getpid()}\n")
    os.replace(partial, os.path.join(root, "paused"))
    deadline = time.monotonic() + 8
    while not os.path.exists(os.path.join(root, "resume")):
        if time.monotonic() > deadline:
            log("ssh: setup timed out before bind")
            sys.exit(1)
        time.sleep(.02)

def relay(src, dst):
    try:
        while True:
            data = src.recv(4096)
            if not data:
                break
            dst.sendall(data)
    except OSError:
        pass
    finally:
        try:
            dst.shutdown(socket.SHUT_WR)
        except OSError:
            pass

srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
try:
    srv.bind((lh, lp))
except OSError as exc:
    log("bind: Address already in use: " + str(exc))
    log("channel_setup_fwd_listener_tcpip: cannot listen to port: " + str(lp))
    sys.exit(255)
srv.listen(16)
log("debug1: Local connections to %s:%d forwarded to remote address %s:%d" % (lh, lp, rh, rp))
log("debug1: Entering interactive session.")

def handle(c):
    try:
        upstream = socket.create_connection((rh, rp), timeout=5)
    except OSError:
        c.close()
        return
    t1 = threading.Thread(target=relay, args=(c, upstream), daemon=True)
    t2 = threading.Thread(target=relay, args=(upstream, c), daemon=True)
    t1.start()
    t2.start()
    t1.join()
    t2.join()
    c.close()
    upstream.close()

while True:
    try:
        client, _ = srv.accept()
    except OSError:
        break
    threading.Thread(target=handle, args=(client,), daemon=True).start()
PY
fi
if [ "$ctrl_op" = "forward" ] || [ "$ctrl_op" = "cancel" ]; then
  local_host="$(printf '%s' "$forward_spec" | cut -d: -f1)"
  local_port="$(printf '%s' "$forward_spec" | cut -d: -f2)"
  remote_host="$(printf '%s' "$forward_spec" | cut -d: -f3)"
  remote_port="$(printf '%s' "$forward_spec" | cut -d: -f4)"
  ready="$dir/listener-$local_port"
  if [ "$ctrl_op" = "cancel" ]; then
    if [ -f "$dir/refuse-cancel" ]; then
      echo "mux_client_forward: forwarding request failed: fixture refused cancel" >&2
      exit 0
    fi
    kill "$(cat "$ready")" || exit 1
    for _ in $(seq 1 100); do
      [ ! -e "$ready" ] && exit 0
      sleep .02
    done
    exit 1
  fi
  if [ -f "$dir/bind-conflict-once" ]; then
    rm -f "$dir/bind-conflict-once"
    echo "Port forwarding failed" >&2
    exit 1
  fi
  python3 -u -c '
import os, signal, socket, sys, threading

signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
lh, lp, rh, rp = sys.argv[1], int(sys.argv[2]), sys.argv[3], int(sys.argv[4])
ready, master_socket = sys.argv[5:7]

def relay(src, dst):
    try:
        while True:
            data = src.recv(4096)
            if not data:
                break
            dst.sendall(data)
    except OSError:
        pass
    finally:
        try:
            dst.shutdown(socket.SHUT_WR)
        except OSError:
            pass

srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
try:
    srv.bind((lh, lp))
except OSError as exc:
    sys.stderr.write(f"Address already in use: {exc}\n")
    sys.exit(255)
srv.listen(16)
srv.settimeout(.05)
with open(ready, "w") as output:
    output.write(str(os.getpid()))

def handle(c):
    try:
        upstream = socket.create_connection((rh, rp), timeout=5)
    except OSError:
        c.close()
        return
    t1 = threading.Thread(target=relay, args=(c, upstream), daemon=True)
    t2 = threading.Thread(target=relay, args=(upstream, c), daemon=True)
    t1.start()
    t2.start()
    t1.join()
    t2.join()
    c.close()
    upstream.close()

try:
    while os.path.exists(master_socket):
        try:
            client, _ = srv.accept()
        except socket.timeout:
            continue
        threading.Thread(target=handle, args=(client,), daemon=True).start()
finally:
    srv.close()
    os.unlink(ready)
' "$local_host" "$local_port" "$remote_host" "$remote_port" "$ready" "$socket" </dev/null >/dev/null 2>>"$dir/ssh.log" &
  pid=$!
  echo "$pid" >>"$dir/bg.pids"
  for _ in $(seq 1 250); do
    [ -s "$ready" ] && exit 0
    kill -0 "$pid" 2>/dev/null || break
    sleep .02
  done
  echo "Port forwarding failed" >&2
  exit 1
fi
shift
HOME="$dir/remote-home"
export HOME
export PATH="$dir/remote-bin:$PATH"
export FAKE_FERRUM_PID_LOG="$dir/bg.pids"
mkdir -p "$HOME"
cd "$HOME" || exit 1
exec sh -c "$*"
"#;

#[derive(Default)]
struct SinkRecorder {
    events: std::sync::Mutex<Vec<Vec<super::port_forwards::DesktopPortForward>>>,
}

impl super::port_forwards::PortForwardSink for SinkRecorder {
    fn emit(&self, forwards: Vec<super::port_forwards::DesktopPortForward>) {
        self.events.lock().unwrap().push(forwards);
    }
}

impl SinkRecorder {
    fn take(&self) -> Vec<Vec<super::port_forwards::DesktopPortForward>> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

struct PortForwardHarness {
    dir: tempfile::TempDir,
    environments: super::SshEnvironments,
    catalog: crate::commands::connection_catalog::ConnectionCatalog,
    forwards: super::port_forwards::PortForwards,
}

impl PortForwardHarness {
    fn new() -> Self {
        Self::with_control_master(true)
    }

    fn with_control_master(use_control_master: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut client = fake_ssh_client(root);
        if !use_control_master {
            client.control_dir = None;
        }
        write_executable(&root.join("ssh"), PORT_FORWARD_SSH);
        write_executable(
            &root.join("remote-bin/uname"),
            "#!/bin/sh\ncase \"$1\" in -s) echo Linux ;; -m) echo x86_64 ;; esac\n",
        );
        write_executable(
            &root.join("build/ferrum-x86_64-unknown-linux-musl"),
            &FAKE_FERRUM.replacen(
                "#!/bin/sh\n",
                "#!/bin/sh\necho \"$$\" >>\"$FAKE_FERRUM_PID_LOG\"\n",
                1,
            ),
        );
        let userdata = root.join("userdata");
        std::fs::create_dir_all(&userdata).unwrap();
        let environments = super::SshEnvironments::new(
            Ok(client),
            userdata.clone(),
            Artifacts {
                pin: Pin::parse(&format!("commit = \"{COMMIT}\"\n")),
                cache_dir: root.join("cache"),
                release_tag: "v0.0.0".to_string(),
                local_build_dir: Some(root.join("build")),
            },
        );
        let store = std::sync::Arc::new(crate::credentials::testing::MemoryStore::default());
        let catalog = crate::commands::connection_catalog::ConnectionCatalog::new(
            &userdata,
            crate::credentials::Credentials::new(Box::new(store)),
        );
        Self {
            dir,
            environments,
            catalog,
            forwards: super::port_forwards::PortForwards::default(),
        }
    }

    fn connect_ssh(&self, ssh_target: &SshTarget, env_id: Option<&str>) -> super::SshBootstrap {
        let bootstrap = self
            .environments
            .ensure(
                ssh_target,
                false,
                &super::EnsureHooks {
                    prompt: &|_| None,
                    trust_host_key: &never_trusts,
                    confirm_stop_electron: &|_| false,
                    download: &|_, _| Err("unused".to_string()),
                    backup_taken: &|_, _| {},
                },
            )
            .unwrap_or_else(|error| {
                let log =
                    std::fs::read_to_string(self.dir.path().join("ssh.log")).unwrap_or_default();
                panic!("{error}\nssh.log:\n{log}")
            });
        if let Some(env_id) = env_id {
            self.environments
                .record_environment_id(&bootstrap.http_base_url, env_id);
        }
        bootstrap
    }

    fn context<'a>(
        &'a self,
        host_environment_id: Option<&'a str>,
        bootstraps: &'a [crate::snapshot::LocalEnvironmentBootstrap],
    ) -> super::port_forwards::ForwardContext<'a> {
        super::port_forwards::ForwardContext {
            host_environment_id,
            bootstraps,
            ssh: &self.environments,
            catalog: &self.catalog,
        }
    }
}

impl Drop for PortForwardHarness {
    fn drop(&mut self) {
        self.forwards.close_all();
        self.environments.close_all();
        if let Ok(pids) = std::fs::read_to_string(self.dir.path().join("bg.pids")) {
            for line in pids.lines() {
                if let Ok(pid) = line.trim().parse::<i32>() {
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
        }
    }
}

fn spawn_echo_server() -> u16 {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 256];
                while let Ok(read) = stream.read(&mut buf) {
                    if read == 0 {
                        break;
                    }
                    if stream.write_all(&buf[..read]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}

fn roundtrip_echo(port: u16, payload: &[u8]) -> Vec<u8> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream.write_all(payload).unwrap();
    let mut reply = vec![0u8; payload.len()];
    stream.read_exact(&mut reply).unwrap();
    reply
}

#[test]
fn shares_loopback_recognizes_host_wsl_catalog_and_connected_ssh() {
    let harness = PortForwardHarness::new();
    let wsl_bootstrap = crate::snapshot::LocalEnvironmentBootstrap {
        id: "wsl:Ubuntu".to_string(),
        label: "WSL (Ubuntu)".to_string(),
        running_distro: Some("Ubuntu".to_string()),
        http_base_url: Some("http://127.0.0.1:4200/".to_string()),
        ws_base_url: Some("ws://127.0.0.1:4200/".to_string()),
        bootstrap_token: None,
    };
    harness
        .forwards
        .cache_bootstrap_environment_id("http://127.0.0.1:4200/", "wsl-env-uuid");
    let bootstraps = [wsl_bootstrap];

    harness
        .catalog
        .set(
            r#"{
                "schemaVersion": 1,
                "targets": [],
                "profiles": [
                    {
                        "_tag": "BearerConnectionProfile",
                        "connectionId": "bearer:loopback",
                        "environmentId": "saved-loopback",
                        "label": "Saved Loopback",
                        "httpBaseUrl": "http://127.0.0.1:4300/",
                        "wsBaseUrl": "ws://127.0.0.1:4300/"
                    },
                    {
                        "_tag": "BearerConnectionProfile",
                        "connectionId": "bearer:remote",
                        "environmentId": "saved-remote",
                        "label": "Saved Remote",
                        "httpBaseUrl": "http://10.0.0.5:3773/",
                        "wsBaseUrl": "ws://10.0.0.5:3773/"
                    }
                ],
                "credentials": [],
                "remoteDpopTokens": [],
                "disabledEnvironmentIds": []
            }"#,
        )
        .unwrap();

    for id in [
        "host-env",
        "primary",
        "wsl:default",
        "wsl-env-uuid",
        "saved-loopback",
    ] {
        assert!(
            harness
                .forwards
                .shares_loopback(id, harness.context(Some("host-env"), &bootstraps))
                .unwrap(),
            "expected {id} to share loopback"
        );
    }
    assert!(!harness
        .forwards
        .shares_loopback(
            "saved-remote",
            harness.context(Some("host-env"), &bootstraps)
        )
        .unwrap());

    let unknown_error = harness
        .forwards
        .shares_loopback(
            "unknown-env",
            harness.context(Some("host-env"), &bootstraps),
        )
        .unwrap_err();
    assert!(
        unknown_error.contains("LoopbackTunnelUnavailableError"),
        "{unknown_error}"
    );

    harness.connect_ssh(&target(), Some("ssh-env-1"));
    assert!(!harness
        .forwards
        .shares_loopback("ssh-env-1", harness.context(Some("host-env"), &bootstraps))
        .unwrap());

    assert!(harness
        .environments
        .disconnect_session(&target())
        .unwrap()
        .is_some());
    let after_disconnect = harness
        .forwards
        .shares_loopback("ssh-env-1", harness.context(Some("host-env"), &bootstraps))
        .unwrap_err();
    assert!(
        after_disconnect.contains("LoopbackTunnelUnavailableError"),
        "{after_disconnect}"
    );
}

#[test]
fn forwards_ssh_ports_falls_back_when_taken_and_cleans_up_on_stop_disconnect_and_drop() {
    let harness = PortForwardHarness::new();
    let sink = SinkRecorder::default();
    let bootstraps: [crate::snapshot::LocalEnvironmentBootstrap; 0] = [];
    harness.connect_ssh(&target(), Some("ssh-env-1"));

    // Rejects invalid port 0, same-machine environments, and disconnected/non-SSH targets.
    assert!(harness
        .forwards
        .forward_port(
            "ssh-env-1",
            0,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .is_err());

    let same_machine = harness
        .forwards
        .forward_port(
            "host-env",
            4100,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .unwrap_err();
    assert!(
        same_machine.contains("LoopbackTunnelSameMachineError"),
        "{same_machine}"
    );

    let unavailable = harness
        .forwards
        .forward_port(
            "not-connected",
            4100,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .unwrap_err();
    assert!(
        unavailable.contains("LoopbackTunnelUnavailableError"),
        "{unavailable}"
    );

    // 1. A busy remote port falls back to an ephemeral port, and a raced bind retries.
    let echo_port = spawn_echo_server();
    std::fs::write(harness.dir.path().join("bind-conflict-once"), "").unwrap();
    let forward = harness
        .forwards
        .forward_port(
            "ssh-env-1",
            echo_port,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .unwrap_or_else(|error| {
            let log = std::fs::read_to_string(harness.dir.path().join("ssh.log")).unwrap();
            panic!("{error}\nssh.log:\n{log}")
        });
    assert_ne!(forward.local_port, echo_port);
    assert_eq!(forward.remote_port, echo_port);
    assert_eq!(forward.environment_id, "ssh-env-1");
    assert_eq!(roundtrip_echo(forward.local_port, b"ping"), b"ping");
    assert_eq!(sink.take(), vec![vec![forward.clone()]]);

    // Calling forward_port again for the active pair returns it without emitting again.
    let duplicate = harness
        .forwards
        .forward_port(
            "ssh-env-1",
            echo_port,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .unwrap();
    assert_eq!(duplicate, forward);
    assert!(sink.take().is_empty());

    // 2. When remote_port is free locally, local_port == remote_port.
    let free_port = {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        probe.local_addr().unwrap().port()
    };
    let same_port_forward = harness
        .forwards
        .forward_port(
            "ssh-env-1",
            free_port,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .unwrap();
    assert_eq!(same_port_forward.local_port, free_port);
    assert_eq!(
        sink.take(),
        vec![vec![forward.clone(), same_port_forward.clone()]]
    );

    // Verify the control request ignores ambient SSH config and uses loopback at both ends.
    let log = std::fs::read_to_string(harness.dir.path().join("ssh.log")).unwrap();
    assert!(
        log.lines().any(|line| {
            line.starts_with("-F none -o ControlPath=")
                && line.contains(" -O forward ")
                && line.contains(&format!("-L 127.0.0.1:{free_port}:127.0.0.1:{free_port}"))
        }),
        "{log}"
    );

    // 3. A failed cancel leaves the forward listed and can be retried.
    let refuse_cancel = harness.dir.path().join("refuse-cancel");
    std::fs::write(&refuse_cancel, "").unwrap();
    assert!(harness
        .forwards
        .stop_port_forward("ssh-env-1", free_port, &sink)
        .is_err());
    assert!(sink.take().is_empty());
    assert_eq!(
        harness.forwards.list_port_forwards(Some(&sink)),
        vec![forward.clone(), same_port_forward]
    );
    std::fs::remove_file(refuse_cancel).unwrap();

    // 4. A successful stop frees the port and emits the updated list.
    harness
        .forwards
        .stop_port_forward("ssh-env-1", free_port, &sink)
        .unwrap();
    assert_eq!(sink.take(), vec![vec![forward.clone()]]);
    assert_eq!(
        harness.forwards.list_port_forwards(Some(&sink)),
        vec![forward.clone()]
    );
    assert!(std::net::TcpListener::bind(("127.0.0.1", free_port)).is_ok());
    let log = std::fs::read_to_string(harness.dir.path().join("ssh.log")).unwrap();
    assert!(log.lines().any(|line| {
        line.starts_with("-F none -o ControlPath=")
            && line.contains(&format!(
                " -O cancel -L 127.0.0.1:{free_port}:127.0.0.1:{free_port}"
            ))
    }));

    // 5. disconnect_session + stop_for_ssh tears down remaining forwards and emits [].
    let disconnected = harness
        .environments
        .disconnect_session(&target())
        .unwrap()
        .unwrap();
    harness.forwards.stop_for_ssh(&disconnected, &sink);
    assert_eq!(sink.take(), vec![Vec::new()]);
    assert!(harness.forwards.list_port_forwards(Some(&sink)).is_empty());
    wait_for_forward_to_close(forward.local_port);
}

fn wait_for_forward_to_close(port: u16) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(
            std::time::Instant::now() < deadline,
            "port {port} stayed open"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn prunes_exited_forwards_and_cleans_up_on_drop() {
    let harness = PortForwardHarness::new();
    let sink = SinkRecorder::default();
    let bootstraps: [crate::snapshot::LocalEnvironmentBootstrap; 0] = [];
    harness.connect_ssh(&target(), Some("ssh-env-1"));

    let free_port = {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        probe.local_addr().unwrap().port()
    };
    let forward = harness
        .forwards
        .forward_port(
            "ssh-env-1",
            free_port,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .unwrap();
    sink.take();

    // 1. Losing the master is pruned on list_port_forwards and emits [].
    let pid: i32 = std::fs::read_to_string(harness.dir.path().join("master.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    unsafe { libc::kill(pid, libc::SIGKILL) };
    // Observe the process exit through the session, which also removes its fake socket.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        if harness
            .forwards
            .shares_loopback("ssh-env-1", harness.context(None, &[]))
            .is_err()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "exited forward was not pruned"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(harness.forwards.list_port_forwards(Some(&sink)).is_empty());
    assert_eq!(sink.take(), vec![Vec::new()]);
    wait_for_forward_to_close(forward.local_port);
    harness.connect_ssh(&target(), Some("ssh-env-1"));

    // 2. Forcing reprovision replaces the session and tears down old forwards.
    let replaced_port = {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        probe.local_addr().unwrap().port()
    };
    let replaced_forward = harness
        .forwards
        .forward_port(
            "ssh-env-1",
            replaced_port,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .unwrap();
    sink.take();
    let (bootstrap, replaced) = harness
        .environments
        .ensure_session(
            &target(),
            true,
            None,
            &super::EnsureHooks {
                prompt: &|_| None,
                trust_host_key: &never_trusts,
                confirm_stop_electron: &|_| false,
                download: &|_, _| Err("unused".to_string()),
                backup_taken: &|_, _| {},
            },
        )
        .unwrap();
    let replaced = replaced.expect("reprovision replaces previous ssh session");
    harness.forwards.stop_for_ssh(&replaced, &sink);
    assert_eq!(sink.take(), vec![Vec::new()]);
    wait_for_forward_to_close(replaced_forward.local_port);

    // 3. Dropping PortForwards cancels the remaining listeners.
    harness
        .environments
        .record_environment_id(&bootstrap.http_base_url, "ssh-env-1");
    let drop_port = {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        probe.local_addr().unwrap().port()
    };
    let drop_local_port = {
        let scoped = super::port_forwards::PortForwards::default();
        let fwd = scoped
            .forward_port(
                "ssh-env-1",
                drop_port,
                harness.context(Some("host-env"), &bootstraps),
                &sink,
            )
            .unwrap();
        fwd.local_port
    };
    assert!(std::net::TcpListener::bind(("127.0.0.1", drop_local_port)).is_ok());
}

fn wait_for_file(path: &Path) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !path.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "{} did not appear",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn paused_forward(dir: &Path) -> (u16, i32) {
    let contents = std::fs::read_to_string(dir.join("paused")).unwrap();
    let mut fields = contents.split_whitespace();
    let port = fields.next().unwrap().parse().unwrap();
    let pid = fields.next().unwrap().parse().unwrap();
    (port, pid)
}

fn wait_for_process_exit(pid: i32) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while unsafe { libc::kill(pid, 0) == 0 } {
        assert!(
            std::time::Instant::now() < deadline,
            "process {pid} stayed alive"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn standalone_forward_setup_cancels_when_its_session_is_replaced() {
    let harness = PortForwardHarness::with_control_master(false);
    let sink = SinkRecorder::default();
    let bootstraps: [crate::snapshot::LocalEnvironmentBootstrap; 0] = [];
    harness.connect_ssh(&target(), Some("ssh-env-1"));
    let echo_port = spawn_echo_server();
    let dir = harness.dir.path();
    std::fs::write(dir.join("pause-once"), "").unwrap();

    let (old_result, old_lifetime, old_pid) = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            harness.forwards.forward_port(
                "ssh-env-1",
                echo_port,
                harness.context(Some("host-env"), &bootstraps),
                &sink,
            )
        });
        wait_for_file(&dir.join("paused"));
        let (_, old_pid) = paused_forward(dir);
        let (bootstrap, replaced) = harness
            .environments
            .ensure_session(
                &target(),
                true,
                None,
                &super::EnsureHooks {
                    prompt: &|_| None,
                    trust_host_key: &never_trusts,
                    confirm_stop_electron: &|_| false,
                    download: &|_, _| Err("unused".to_string()),
                    backup_taken: &|_, _| {},
                },
            )
            .unwrap();
        harness
            .environments
            .record_environment_id(&bootstrap.http_base_url, "ssh-env-1");
        let old_lifetime = replaced.expect("reprovision replaces the old session");
        // The old session's cleanup runs while its standalone forward is still in setup.
        harness.forwards.stop_for_ssh(&old_lifetime, &sink);
        assert!(sink.take().is_empty());
        std::fs::write(dir.join("resume"), "").unwrap();
        let result = handle.join().unwrap();
        (result, old_lifetime, old_pid)
    });
    assert!(
        old_result
            .as_ref()
            .is_err_and(|error| error.contains("LoopbackTunnelUnavailableError")),
        "{old_result:?}"
    );
    wait_for_process_exit(old_pid);
    assert!(harness.forwards.list_port_forwards(Some(&sink)).is_empty());
    assert!(sink.take().is_empty());

    // A forward on the replacement session keeps working when old cleanup arrives late.
    let current = harness
        .forwards
        .forward_port(
            "ssh-env-1",
            echo_port,
            harness.context(Some("host-env"), &bootstraps),
            &sink,
        )
        .unwrap();
    assert_eq!(roundtrip_echo(current.local_port, b"new"), b"new");
    sink.take();
    harness.forwards.stop_for_ssh(&old_lifetime, &sink);
    assert!(sink.take().is_empty());
    assert_eq!(
        harness.forwards.list_port_forwards(Some(&sink)),
        vec![current.clone()]
    );
    assert_eq!(roundtrip_echo(current.local_port, b"ok"), b"ok");
}

#[test]
fn standalone_forward_waits_for_its_own_ssh_bind_and_falls_back_when_taken() {
    let harness = PortForwardHarness::with_control_master(false);
    let sink = SinkRecorder::default();
    let bootstraps: [crate::snapshot::LocalEnvironmentBootstrap; 0] = [];
    harness.connect_ssh(&target(), Some("ssh-env-1"));
    let echo_port = spawn_echo_server();
    let dir = harness.dir.path();
    std::fs::write(dir.join("pause-once"), "").unwrap();

    let (result, unrelated, reserved) = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            harness.forwards.forward_port(
                "ssh-env-1",
                echo_port,
                harness.context(Some("host-env"), &bootstraps),
                &sink,
            )
        });
        wait_for_file(&dir.join("paused"));
        let (reserved, _) = paused_forward(dir);
        assert_ne!(reserved, echo_port);
        let squatter = std::net::TcpListener::bind(("127.0.0.1", reserved))
            .expect("an unrelated local listener takes the released reservation");
        assert!(std::net::TcpStream::connect(("127.0.0.1", reserved)).is_ok());
        std::thread::sleep(Duration::from_millis(250));
        assert!(
            !handle.is_finished(),
            "readiness accepted an unrelated local listener"
        );
        std::fs::write(dir.join("resume"), "").unwrap();
        let result = handle.join().unwrap();
        (result, squatter, reserved)
    });
    let forward = result.unwrap_or_else(|error| {
        let log = std::fs::read_to_string(dir.join("ssh.log")).unwrap_or_default();
        panic!("{error}\nssh.log:\n{log}")
    });
    assert_ne!(forward.local_port, reserved);
    assert_ne!(forward.local_port, echo_port);
    assert_eq!(
        roundtrip_echo(forward.local_port, b"through-ssh"),
        b"through-ssh"
    );
    assert!(std::net::TcpStream::connect(("127.0.0.1", reserved)).is_ok());
    drop(unrelated);
    assert_eq!(sink.take(), vec![vec![forward.clone()]]);
    let log = std::fs::read_to_string(dir.join("ssh.log")).unwrap();
    assert!(
        log.lines().any(|line| {
            line.contains("-L 127.0.0.1:")
                && line.contains(&format!(":127.0.0.1:{echo_port}"))
                && line.contains("GatewayPorts=no")
        }),
        "{log}"
    );
}

fn claim_tunnel(
    harness: &PortForwardHarness,
    document: u64,
) -> Result<super::SshBootstrap, String> {
    let (bootstrap, _) = harness
        .environments
        .ensure_session(
            &target(),
            true,
            Some(document),
            &super::EnsureHooks {
                prompt: &|_| None,
                trust_host_key: &never_trusts,
                confirm_stop_electron: &|_| false,
                download: &|_, _| Err("unused".to_string()),
                backup_taken: &|_, _| {},
            },
        )
        .map_err(|(error, _)| error)?;
    Ok(bootstrap)
}

fn wait_for_ssh_bootstrap(url: &str) {
    let port = tauri::Url::parse(url).unwrap().port().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !ssh::forward_answers(port, Duration::from_millis(500)) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn provisional_ssh_last_release_closes_only_an_unretained_session() {
    let harness = PortForwardHarness::new();
    let env = &harness.environments;
    let first = claim_tunnel(&harness, env.document()).unwrap();
    let first_claim = first.tunnel_claim.unwrap();
    wait_for_ssh_bootstrap(&first.http_base_url);
    let second = claim_tunnel(&harness, env.document()).unwrap();
    assert_eq!(first.http_base_url, second.http_base_url);
    let second_claim = second.tunnel_claim.unwrap();
    assert_ne!(first_claim, second_claim);
    assert!(env.release_claim(&first_claim).is_none());
    assert!(env.release_claim(&first_claim).is_none());
    assert!(env
        .retain_claim(&second_claim, || Err("catalog write failed".into()))
        .is_err());
    let dropped = env
        .release_claim(&second_claim)
        .expect("last claim closes tunnel");
    assert!(!dropped.is_active());
    assert!(env.disconnect_session(&target()).unwrap().is_none());
}

#[test]
fn provisional_ssh_reload_invalidates_old_claims_but_keeps_saved_sessions() {
    let harness = PortForwardHarness::new();
    let env = &harness.environments;
    let document = env.document();
    let claim = claim_tunnel(&harness, document)
        .unwrap()
        .tunnel_claim
        .unwrap();
    assert_eq!(env.reload_document(), std::slice::from_ref(&claim));
    assert!(env.release_claim(&claim).is_some());
    assert!(claim_tunnel(&harness, document).is_err());
    let saved_bootstrap = claim_tunnel(&harness, env.document()).unwrap();
    let saved = saved_bootstrap.tunnel_claim.unwrap();
    env.retain_claim(&saved, || Ok(())).unwrap();
    wait_for_ssh_bootstrap(&saved_bootstrap.http_base_url);
    let shared = claim_tunnel(&harness, env.document()).unwrap();
    assert_eq!(saved_bootstrap.http_base_url, shared.http_base_url);
    assert!(env.release_claim(&shared.tunnel_claim.unwrap()).is_none());
    assert!(env.release_claim(&claim).is_none());
    assert!(env.release_claim(&saved).is_none());
    assert!(env.reload_document().is_empty());
    assert!(env.disconnect_session(&target()).unwrap().is_some());
}
