//! `wsl.exe` is faked by a shell script that runs commands here, with `$HOME` set to a temporary
//! folder that stands for the distro's home. `\\wsl$\<distro>` maps to `/` through a symlink.

use super::artifacts::{Artifacts, Pin};
use super::tests::{alive, write_executable, COMMIT, FAKE_FERRUM};
use super::wsl::{
    choose_distro, parse_distro_list, Distro, WslBackend, WslClient, WslHooks, INSTALL_HINT,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

const LIST: &str = "  NAME            STATE           VERSION\r\n\
                    * Ubuntu-22.04    Running         2\r\n  \
                    docker-desktop  Stopped         2\r\n  \
                    Debian          Stopped         1\r\n";
const EMPTY_LIST: &str = "  NAME            STATE           VERSION\r\n";

fn utf16le(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn distro(name: &str, is_default: bool, version: u8, state: &str) -> Distro {
    Distro {
        name: name.to_string(),
        is_default,
        version,
        state: state.to_string(),
    }
}

fn listed() -> Vec<Distro> {
    vec![
        distro("Ubuntu-22.04", true, 2, "Running"),
        distro("docker-desktop", false, 2, "Stopped"),
        distro("Debian", false, 1, "Stopped"),
    ]
}

#[test]
fn parses_the_utf16le_distro_list_into_names_states_and_versions() {
    assert_eq!(parse_distro_list(&utf16le(LIST)), listed());
    let mut with_bom = vec![0xff, 0xfe];
    with_bom.extend(utf16le(LIST));
    assert_eq!(parse_distro_list(&with_bom), listed());
    // `WSL_UTF8=1` makes wsl.exe print UTF-8.
    assert_eq!(parse_distro_list(LIST.as_bytes()), listed());
}

#[test]
fn a_wsl1_distro_gets_a_refusal_that_names_it() {
    let refusal = choose_distro(Some("Debian"), &listed()).unwrap_err();
    assert!(refusal.contains("Debian"), "{refusal}");
    assert!(refusal.contains("WSL 1"), "{refusal}");
    assert!(refusal.contains("wsl --set-version Debian 2"), "{refusal}");

    assert_eq!(choose_distro(None, &listed()).unwrap(), "Ubuntu-22.04");
    assert_eq!(
        choose_distro(Some("docker-desktop"), &listed()).unwrap(),
        "docker-desktop"
    );
    assert!(choose_distro(Some("Fedora"), &listed())
        .unwrap_err()
        .contains("Fedora"));
}

/// A distro home, a fake `wsl.exe` and the share that maps onto this machine's root.
struct Distros {
    dir: tempfile::TempDir,
}

impl Distros {
    fn new(list: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::write(root.join("list"), utf16le(list)).unwrap();
        write_executable(
            &root.join("bin/wsl.exe"),
            &format!(
                r#"#!/bin/sh
HOME='{home}'; export HOME
while [ $# -gt 0 ]; do
  case "$1" in
    --list) cat '{list}'; exit 0 ;;
    -d) printf '%s\n' "$2" >>'{calls}'; shift 2 ;;
    --cd) cd "$HOME" || exit 1; shift 2 ;;
    --exec) shift; exec "$@" ;;
    *) printf 'unexpected %s\n' "$1" >&2; exit 2 ;;
  esac
done
"#,
                home = root.join("home").display(),
                list = root.join("list").display(),
                calls = root.join("calls").display(),
            ),
        );
        let share = root.join("share");
        std::fs::create_dir_all(&share).unwrap();
        for name in ["Ubuntu-22.04", "docker-desktop"] {
            std::os::unix::fs::symlink("/", share.join(name)).unwrap();
        }
        // The fake wsl.exe runs here, so the install reads this machine's `uname -m`.
        write_executable(
            &root.join(format!(
                "build/ferrum-{}-unknown-linux-musl",
                std::env::consts::ARCH
            )),
            FAKE_FERRUM,
        );
        Self { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn not3(&self) -> PathBuf {
        self.root().join("home/.not3")
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.root().join("calls")).unwrap_or_default()
    }

    fn backend(&self) -> WslBackend {
        WslBackend::new(
            WslClient {
                program: self.root().join("bin/wsl.exe"),
                share_root: self.root().join("share"),
            },
            true,
            self.root().join("userdata"),
            Artifacts {
                pin: Pin::parse(&format!("commit = \"{COMMIT}\"\n")),
                cache_dir: self.root().join("cache"),
                release_tag: "v0.0.0".to_string(),
                local_build_dir: Some(self.root().join("build")),
            },
        )
    }

    fn server_pid(&self) -> u32 {
        std::fs::read_to_string(self.not3().join("ferrum/server/pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }
}

impl Drop for Distros {
    fn drop(&mut self) {
        if let Ok(pid) = std::fs::read_to_string(self.not3().join("ferrum/server/pid")) {
            if let Ok(pid) = pid.trim().parse::<i32>() {
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
    }
}

fn no_electron_server(_: &str) -> bool {
    panic!("no Electron server runs")
}

fn no_download(_: &str, _: &Path) -> Result<(), String> {
    panic!("the development build is used")
}

fn no_backup(_: &str, path: &str) {
    panic!("no database exists to back up, yet {path} was taken")
}

const HOOKS: WslHooks<'static> = WslHooks {
    confirm_stop_electron: &no_electron_server,
    download: &no_download,
    backup_taken: &no_backup,
};

fn wait_dead(pid: u32) -> bool {
    for _ in 0..50 {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
fn no_distros_yields_an_empty_state_with_the_install_hint() {
    let distros = Distros::new(EMPTY_LIST);
    let state = distros.backend().state();
    assert!(state.available);
    assert!(!state.enabled);
    assert!(!state.wsl_only);
    assert!(state.distros.is_empty());
    assert_eq!(state.preflight_error.as_deref(), Some(INSTALL_HINT));
    assert_eq!(choose_distro(None, &[]).unwrap_err(), INSTALL_HINT);
}

#[test]
fn the_backend_settings_outlive_the_app_and_take_only_distro_names() {
    let distros = Distros::new(LIST);
    let backend = distros.backend();
    backend.set_enabled(true).unwrap();
    backend
        .set_distro(Some("docker-desktop".to_string()))
        .unwrap();
    assert!(backend.set_distro(Some("..".to_string())).is_err());
    assert!(backend.set_distro(Some(r"a\b".to_string())).is_err());

    let state = distros.backend().state();
    assert!(state.enabled);
    assert_eq!(state.distro.as_deref(), Some("docker-desktop"));
    assert_eq!(state.distros, listed());
    assert!(distros
        .root()
        .join("userdata/tauri-wsl-settings.json")
        .is_file());
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "runs the Linux launcher locally")]
fn installs_and_starts_ferrum_in_the_default_distro_and_lists_it_until_turned_off() {
    let distros = Distros::new(LIST);
    let backend = distros.backend();
    assert_eq!(backend.reconcile(true, &HOOKS), None);
    assert_eq!(distros.calls(), "", "nothing runs while the backend is off");

    backend.set_enabled(true).unwrap();
    let entry = backend
        .reconcile(true, &HOOKS)
        .expect("the WSL server is listed");
    assert_eq!(entry.id, "wsl:default");
    assert_eq!(entry.label, "WSL (default distro)");
    assert_eq!(entry.running_distro.as_deref(), Some("Ubuntu-22.04"));
    assert_eq!(
        entry.http_base_url.as_deref(),
        Some("http://127.0.0.1:4100/")
    );
    assert_eq!(entry.ws_base_url.as_deref(), Some("ws://127.0.0.1:4100/"));
    let token = entry.bootstrap_token.clone().expect("a fresh token");
    assert_eq!(token.len(), 64);
    let bootstrap = std::fs::read_to_string(distros.not3().join("bootstrap.json")).unwrap();
    assert!(bootstrap.contains(&token));
    assert!(distros
        .not3()
        .join(format!("ferrum/versions/{COMMIT}/ferrum"))
        .is_file());
    assert!(distros.calls().lines().all(|line| line == "Ubuntu-22.04"));
    let pid = distros.server_pid();
    assert!(alive(pid));
    assert_eq!(backend.state().preflight_error, None);

    assert_eq!(
        backend.reconcile(true, &HOOKS),
        Some(entry.clone()),
        "a running server is kept"
    );
    assert_eq!(distros.server_pid(), pid);

    assert_eq!(
        backend.reconcile(false, &HOOKS),
        None,
        "the local environment is off"
    );
    assert!(wait_dead(pid));

    let entry = backend.reconcile(true, &HOOKS).unwrap();
    let pid = distros.server_pid();
    assert_ne!(entry.bootstrap_token.as_deref(), Some(token.as_str()));
    backend.set_enabled(false).unwrap();
    assert_eq!(backend.reconcile(true, &HOOKS), None);
    assert!(wait_dead(pid));
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "runs the Linux launcher locally")]
fn stopping_the_backend_stops_its_server() {
    let distros = Distros::new(LIST);
    let backend = distros.backend();
    backend.set_enabled(true).unwrap();
    backend.reconcile(true, &HOOKS).unwrap();
    let pid = distros.server_pid();

    backend.stop();
    assert!(wait_dead(pid));
}

#[test]
fn a_wsl1_distro_is_refused_before_anything_runs_in_it() {
    let distros = Distros::new(LIST);
    let backend = distros.backend();
    backend.set_enabled(true).unwrap();
    backend.set_distro(Some("Debian".to_string())).unwrap();

    assert_eq!(backend.reconcile(true, &HOOKS), None);
    assert_eq!(distros.calls(), "");
    let error = backend.state().preflight_error.unwrap();
    assert!(error.contains("WSL 1"), "{error}");
}
