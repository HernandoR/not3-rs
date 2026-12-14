//! `launcher.sh` runs here against a temporary home with a fake Ferrum: a shell script that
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
            sha256: None,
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
            .write_all(request.script().as_bytes())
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
fn refuses_a_machine_other_than_linux_x86_64_or_aarch64_and_names_it() {
    let mut home = Home::new();
    let bin = home.dir.path().join("fake-bin");
    write_executable(
        &bin.join("uname"),
        "#!/bin/sh\ncase \"$1\" in -s) echo Linux ;; -m) echo armv7l ;; esac\n",
    );
    home.path_prefix = Some(bin);

    let run = home.launch(&home.request(LAUNCHER, "token"), &[]);
    assert!(run.success);
    assert_eq!(
        run.last(),
        &Step::Unsupported {
            os: "Linux".to_string(),
            arch: "armv7l".to_string()
        }
    );
}

#[test]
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

#[test]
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

    let error = artifacts.binary_for("x86_64", &download).unwrap_err();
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

    let first = artifacts.binary_for("aarch64", &download).unwrap();
    let second = artifacts.binary_for("aarch64", &download).unwrap();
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
fn launch_pushes_the_binary_the_launcher_asks_for_and_returns_the_new_server() {
    let home = Home::new();
    let binary = home.dir.path().join("downloaded-ferrum");
    write_executable(&binary, FAKE_FERRUM);
    let transport = LocalTransport {
        home: &home,
        staged: RefCell::new(Vec::new()),
    };
    let arches = RefCell::new(Vec::new());
    let binary_for = |arch: &str| {
        arches.borrow_mut().push(arch.to_string());
        Ok(binary.clone())
    };

    let launched = install::launch(
        &transport,
        home.request(LAUNCHER, "fresh-token"),
        &LaunchHooks {
            binary_for: &binary_for,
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
    assert_eq!(arches.borrow().len(), 1);
    assert_eq!(
        transport.staged.borrow().as_slice(),
        [format!("ferrum/staging/{COMMIT}.{LAUNCHER}")]
    );
}

#[test]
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
            binary_for: &|_| panic!("nothing is installed"),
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
    -p) shift ;;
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
        r#"{"alias":"mewtant","hostname":"jcssh-hp.mewtant.io","username":null,"port":30096}"#,
    )
    .unwrap();
    assert_eq!(saved.host_key_policy, HostKeyPolicy::Strict);
    assert_eq!(
        serde_json::to_value(&saved).unwrap(),
        serde_json::json!({"alias":"mewtant","hostname":"jcssh-hp.mewtant.io","username":null,"port":30096})
    );
    let ask: SshTarget = serde_json::from_str(
        r#"{"alias":"mewtant","hostname":"jcssh-hp.mewtant.io","username":null,"port":30096,"hostKeyPolicy":"ask"}"#,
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
    -p) shift ;;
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
