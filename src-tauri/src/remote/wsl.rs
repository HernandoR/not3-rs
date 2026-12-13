//! WSL2 distros on Windows. The pinned Ferrum runs inside a distro, installed by `launcher.sh`
//! through `wsl.exe`. WSL2 forwards the distro's loopback ports, so the app reaches it directly.
//!
//! WSL stops a distro soon after its last `wsl.exe` session ends, whatever still runs in it. So
//! while the server is wanted, a `wsl.exe` child stays attached and waits on the server's pid.

use super::artifacts::{Artifacts, Download};
use super::install::{self, LaunchHooks, LaunchRequest, Transport};
use super::launcher_id;
use crate::snapshot::{LocalEnvironmentBootstrap, WSL_ENVIRONMENT_ID_PREFIX};
use crate::utils::random_hex;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const WSL_SETTINGS_FILE: &str = "tauri-wsl-settings.json";
pub const INSTALL_HINT: &str =
    "No WSL distro is installed. Run `wsl --install` in a terminal, then choose the distro here.";
const LIST_TIMEOUT: Duration = Duration::from_secs(15);

/// One line of `wsl.exe --list --verbose` (`DesktopWslDistro`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Distro {
    pub name: String,
    pub is_default: bool,
    pub version: u8,
    /// `Running` or `Stopped`; the contract has no field for it.
    #[serde(skip)]
    pub state: String,
}

/// `wsl.exe` prints UTF-16LE unless `WSL_UTF8=1` is honoured; the Linux side prints UTF-8.
pub fn decode_output(bytes: &[u8]) -> String {
    let bom = bytes.starts_with(&[0xff, 0xfe]);
    let odd_zeros = bytes
        .iter()
        .take(80)
        .skip(1)
        .step_by(2)
        .filter(|byte| **byte == 0)
        .count();
    let text = if bom || odd_zeros > 10 {
        let body = if bom { &bytes[2..] } else { bytes };
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.trim_start_matches('\u{feff}').to_string()
}

/// The table under the header line; columns are separated by two spaces or more.
pub fn parse_distro_list(stdout: &[u8]) -> Vec<Distro> {
    decode_output(stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .skip(1)
        .filter_map(|line| {
            let line = line.trim();
            let is_default = line.starts_with('*');
            let line = line.trim_start_matches('*').trim();
            let fields: Vec<&str> = line
                .split("  ")
                .map(str::trim)
                .filter(|field| !field.is_empty())
                .collect();
            let [name, state, version, ..] = fields.as_slice() else {
                return None;
            };
            let version = version.parse::<u8>().ok().filter(|v| *v == 1 || *v == 2)?;
            Some(Distro {
                name: name.to_string(),
                is_default,
                version,
                state: state.to_string(),
            })
        })
        .collect()
}

/// A name that is safe in `\\wsl$\<name>`: ASCII letters, digits, `_`, `.`, `-` and inner spaces.
pub fn is_valid_distro_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.chars().all(|c| allowed(c) || c == ' ')
        && name.starts_with(allowed)
        && name.ends_with(allowed)
}

/// The distro to run in: the configured one, or WSL's default. WSL 1 is refused.
pub fn choose_distro(configured: Option<&str>, distros: &[Distro]) -> Result<String, String> {
    if distros.is_empty() {
        return Err(INSTALL_HINT.to_string());
    }
    let chosen = match configured {
        Some(name) => distros
            .iter()
            .find(|distro| distro.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                format!("The WSL distro {name} is not installed. Choose another distro here.")
            })?,
        None => distros
            .iter()
            .find(|distro| distro.is_default)
            .ok_or_else(|| "WSL has no default distro. Choose a distro here.".to_string())?,
    };
    if chosen.version != 2 {
        let name = &chosen.name;
        return Err(format!(
            "{name} runs on WSL 1, and {brand} runs its server only on WSL 2. Convert it with \
             `wsl --set-version {name} 2`, or choose another distro.",
            brand = crate::brand::BRAND_NAME
        ));
    }
    Ok(chosen.name.clone())
}

/// What `getWslState` returns (`DesktopWslState`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WslState {
    pub enabled: bool,
    /// `None` follows WSL's default distro.
    pub distro: Option<String>,
    pub available: bool,
    /// Always false: the WSL backend runs alongside the Windows one.
    pub wsl_only: bool,
    pub distros: Vec<Distro>,
    pub preflight_error: Option<String>,
}

/// Runs `command` and kills it after `timeout`. Its output must fit in the pipe buffers.
fn output_within(command: &mut Command, timeout: Duration) -> Result<Output, String> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not run wsl.exe: {error}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .map_err(|error| format!("wsl.exe: {error}"))
            }
            Ok(None) if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("wsl.exe did not answer in time.".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(format!("wsl.exe: {error}")),
        }
    }
}

/// How this app runs `wsl.exe`, and where Windows sees the distros' files.
pub struct WslClient {
    pub program: PathBuf,
    /// `\\wsl$`, under which each distro's root is a folder named after it.
    pub share_root: PathBuf,
}

impl WslClient {
    pub fn system() -> Self {
        let system32 = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("WINDIR"))
            .map(|root| PathBuf::from(root).join("System32").join("wsl.exe"))
            .filter(|path| path.is_file());
        Self {
            program: system32.unwrap_or_else(|| PathBuf::from("wsl.exe")),
            share_root: PathBuf::from(r"\\wsl$"),
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        super::ssh::hide_console(&mut command);
        command.env("WSL_UTF8", "1");
        command
    }

    /// The distros. `wsl.exe` fails when none is installed, which reads as an empty list.
    pub fn list(&self) -> Result<Vec<Distro>, String> {
        let output = output_within(
            self.command()
                .args(["--list", "--verbose"])
                .stdin(Stdio::null()),
            LIST_TIMEOUT,
        )?;
        if !output.status.success() {
            log::info!(
                "wsl.exe --list --verbose failed: {}",
                decode_output(&output.stdout).trim()
            );
            return Ok(Vec::new());
        }
        Ok(parse_distro_list(&output.stdout))
    }

    fn shell(&self, distro: &str) -> DistroShell<'_> {
        DistroShell {
            client: self,
            distro: distro.to_string(),
        }
    }
}

/// `sh` inside one distro. Scripts go on stdin: `wsl.exe` re-quotes its arguments.
struct DistroShell<'a> {
    client: &'a WslClient,
    distro: String,
}

impl DistroShell<'_> {
    fn sh(&self) -> Command {
        let mut command = self.client.command();
        command.args(["-d", &self.distro, "--cd", "~", "--exec", "sh", "-s"]);
        command
    }

    fn spawn_with(&self, script: &str, stdout: Stdio, stderr: Stdio) -> Result<Child, String> {
        let mut child = self
            .sh()
            .stdin(Stdio::piped())
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .map_err(|error| format!("Could not run wsl.exe: {error}"))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let written = stdin.write_all(script.as_bytes());
        drop(stdin);
        if let Err(error) = written {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "Could not send a script to {}: {error}",
                self.describe()
            ));
        }
        Ok(child)
    }

    /// The Windows path of `$HOME/<relative>` inside the distro.
    fn windows_path(&self, relative: &str) -> Result<PathBuf, String> {
        let home = self.run_script("printf '%s' \"$HOME\"\n")?;
        if !home.starts_with('/') {
            return Err(format!("{} reports no home folder.", self.describe()));
        }
        let mut path = self.client.share_root.join(&self.distro);
        for part in home.split('/').chain(relative.split('/')) {
            if !part.is_empty() {
                path.push(part);
            }
        }
        Ok(path)
    }

    /// Keeps the distro running while the server with `pid` runs.
    fn hold(&self, pid: u32) -> Result<Child, String> {
        self.spawn_with(
            &format!("while kill -0 {pid} 2>/dev/null; do sleep 5; done\n"),
            Stdio::null(),
            Stdio::null(),
        )
    }

    /// Stops the server with `pid` if the launcher still records it as the one it started.
    fn stop_server(&self, pid: u32) -> Result<(), String> {
        let state = format!("$HOME/{}/ferrum/server/pid", crate::brand::HOME_DIR_NAME);
        self.run_script(&format!(
            "[ \"$(cat \"{state}\" 2>/dev/null)\" = {pid} ] && kill {pid}\nexit 0\n"
        ))
        .map(drop)
    }
}

impl Transport for DistroShell<'_> {
    fn run_script(&self, script: &str) -> Result<String, String> {
        let output = self
            .spawn_with(script, Stdio::piped(), Stdio::piped())?
            .wait_with_output()
            .map_err(|error| format!("wsl.exe: {error}"))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(format!(
                "{}: {}",
                self.describe(),
                decode_output(&output.stderr).trim()
            ))
        }
    }

    /// Copies through `\\wsl$`, then renames, so the launcher never sees half a file.
    fn stage(&self, binary: &Path, relative: &str) -> Result<(), String> {
        let target = self.windows_path(&format!("{}/{relative}", crate::brand::HOME_DIR_NAME))?;
        let parent = target.parent().expect("the staged file has a folder");
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
        let file_name = target
            .file_name()
            .expect("the staged file has a name")
            .to_string_lossy();
        let partial = target.with_file_name(format!(".{file_name}.part"));
        std::fs::copy(binary, &partial)
            .map_err(|error| format!("copy Ferrum to {}: {error}", partial.display()))?;
        std::fs::rename(&partial, &target)
            .map_err(|error| format!("move {}: {error}", target.display()))
    }

    fn describe(&self) -> String {
        format!("WSL ({})", self.distro)
    }
}

/// What starting the server needs from the app.
pub struct WslHooks<'a> {
    pub confirm_stop_electron: &'a dyn Fn(&str) -> bool,
    pub download: Download<'a>,
    /// Told the distro and the path of a database backup the launcher took there.
    pub backup_taken: &'a dyn Fn(&str, &str),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WslSettings {
    wsl_backend_enabled: bool,
    wsl_distro: Option<String>,
}

/// The server this app started in a distro, and the `wsl.exe` that keeps the distro up.
struct Running {
    entry: LocalEnvironmentBootstrap,
    distro: String,
    pid: u32,
    holder: Child,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.holder.kill();
        let _ = self.holder.wait();
    }
}

/// The WSL backend: its settings, and the one server that runs while it is on.
pub struct WslBackend {
    client: WslClient,
    available: bool,
    userdata: PathBuf,
    artifacts: Artifacts,
    settings_path: PathBuf,
    settings: Mutex<WslSettings>,
    running: Mutex<Option<Running>>,
    preflight_error: Mutex<Option<String>>,
}

impl WslBackend {
    pub fn new(
        client: WslClient,
        available: bool,
        userdata: PathBuf,
        artifacts: Artifacts,
    ) -> Self {
        let settings_path = userdata.join(WSL_SETTINGS_FILE);
        let settings = std::fs::read_to_string(&settings_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Self {
            client,
            available,
            userdata,
            artifacts,
            settings_path,
            settings: Mutex::new(settings),
            running: Mutex::new(None),
            preflight_error: Mutex::new(None),
        }
    }

    fn settings(&self) -> MutexGuard<'_, WslSettings> {
        self.settings.lock().expect("wsl settings lock")
    }

    fn set_preflight_error(&self, error: Option<String>) {
        *self.preflight_error.lock().expect("wsl preflight lock") = error;
    }

    /// Lists the distros, which runs `wsl.exe` when WSL is installed.
    pub fn state(&self) -> WslState {
        let settings = self.settings().clone();
        let listed = if self.available {
            self.client.list()
        } else {
            Ok(Vec::new())
        };
        let preflight_error = match &listed {
            Err(error) => Some(error.clone()),
            Ok(distros) if self.available && distros.is_empty() => Some(INSTALL_HINT.to_string()),
            Ok(_) => self
                .preflight_error
                .lock()
                .expect("wsl preflight lock")
                .clone(),
        };
        WslState {
            enabled: settings.wsl_backend_enabled,
            distro: settings.wsl_distro,
            available: self.available,
            wsl_only: false,
            distros: listed.unwrap_or_default(),
            preflight_error,
        }
    }

    fn change(&self, change: impl FnOnce(&mut WslSettings)) -> Result<(), String> {
        let mut settings = self.settings();
        let mut next = settings.clone();
        change(&mut next);
        if next == *settings {
            return Ok(());
        }
        let contents = serde_json::to_vec_pretty(&next).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&self.userdata)
            .and_then(|()| crate::home::write_atomic(&self.settings_path, &contents))
            .map_err(|error| format!("Could not save the WSL settings: {error}"))?;
        *settings = next;
        Ok(())
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        self.change(|settings| settings.wsl_backend_enabled = enabled)
    }

    /// `None` follows WSL's default distro.
    pub fn set_distro(&self, distro: Option<String>) -> Result<(), String> {
        if let Some(name) = distro.as_deref().filter(|name| !is_valid_distro_name(name)) {
            return Err(format!("{name:?} is not a WSL distro name."));
        }
        self.change(|settings| settings.wsl_distro = distro)
    }

    /// Starts, replaces or stops the server to match the settings. Returns the environment to
    /// list while one runs; a failure is kept as the preflight error.
    pub fn reconcile(
        &self,
        local_enabled: bool,
        hooks: &WslHooks<'_>,
    ) -> Option<LocalEnvironmentBootstrap> {
        let mut running = self.running.lock().expect("wsl backend lock");
        let settings = self.settings().clone();
        if !(local_enabled && settings.wsl_backend_enabled && self.available) {
            self.stop_running(running.take());
            self.set_preflight_error(None);
            return None;
        }
        let distro = match self
            .client
            .list()
            .and_then(|distros| choose_distro(settings.wsl_distro.as_deref(), &distros))
        {
            Ok(distro) => distro,
            Err(error) => {
                self.stop_running(running.take());
                self.set_preflight_error(Some(error));
                return None;
            }
        };
        let id = format!(
            "{WSL_ENVIRONMENT_ID_PREFIX}{}",
            settings.wsl_distro.as_deref().unwrap_or("default")
        );
        if let Some(current) = running.as_mut() {
            let holding = matches!(current.holder.try_wait(), Ok(None));
            if current.entry.id == id && current.distro == distro && holding {
                return Some(current.entry.clone());
            }
        }
        self.stop_running(running.take());
        match self.start(&distro, id, settings.wsl_distro.is_none(), hooks) {
            Ok(started) => {
                let entry = started.entry.clone();
                *running = Some(started);
                self.set_preflight_error(None);
                Some(entry)
            }
            Err(error) => {
                log::warn!("The WSL backend in {distro} did not start: {error}");
                self.set_preflight_error(Some(error));
                None
            }
        }
    }

    fn start(
        &self,
        distro: &str,
        id: String,
        follows_default: bool,
        hooks: &WslHooks<'_>,
    ) -> Result<Running, String> {
        let shell = self.client.shell(distro);
        let pin = &self.artifacts.pin;
        let request = LaunchRequest {
            home: format!("\"$HOME/{}\"", crate::brand::HOME_DIR_NAME),
            commit: pin.commit.clone(),
            launcher_id: launcher_id(&self.userdata)?,
            migration: crate::home::PINNED_MIGRATION,
            migrate: crate::home::PINNED_MIGRATES_FROM.is_some(),
            bootstrap_token: random_hex(32),
            // The token lives only in this process, so a server left from an earlier run restarts.
            needs_pairing: true,
            stop_electron: false,
            sha256: None,
            database_dir: None,
        };
        let binary_for = |arch: &str| self.artifacts.binary_for(arch, hooks.download);
        let launched = install::launch(
            &shell,
            request,
            &LaunchHooks {
                binary_for: &binary_for,
                confirm_stop_electron: hooks.confirm_stop_electron,
            },
        )?;
        if let Some(backup) = &launched.backup {
            (hooks.backup_taken)(&shell.describe(), backup);
        }
        let Some(bootstrap_token) = launched.bootstrap_token else {
            return Err(format!(
                "Another server already runs on the {brand} data folder in {distro}, on port {}, \
                 and it accepts no token from this app. Stop it, then turn the WSL backend on \
                 again.",
                launched.port,
                brand = crate::brand::BRAND_NAME
            ));
        };
        let holder = shell.hold(launched.pid)?;
        let port = launched.port;
        let label = if follows_default {
            "WSL (default distro)".to_string()
        } else {
            format!("WSL ({distro})")
        };
        Ok(Running {
            entry: LocalEnvironmentBootstrap {
                id,
                label,
                running_distro: Some(distro.to_string()),
                http_base_url: Some(format!("http://127.0.0.1:{port}/")),
                ws_base_url: Some(format!("ws://127.0.0.1:{port}/")),
                bootstrap_token: Some(bootstrap_token),
            },
            distro: distro.to_string(),
            pid: launched.pid,
            holder,
        })
    }

    fn stop_running(&self, running: Option<Running>) {
        let Some(running) = running else {
            return;
        };
        if let Err(error) = self.client.shell(&running.distro).stop_server(running.pid) {
            log::warn!(
                "Could not stop the server in WSL ({}): {error}",
                running.distro
            );
        }
    }

    /// Stops the server this app started, unless a start is under way: the distro then stops
    /// by itself once no `wsl.exe` holds it.
    pub fn stop(&self) {
        if let Ok(mut running) = self.running.try_lock() {
            self.stop_running(running.take());
        }
    }
}

/// WSL is installed: `System32\wsl.exe` is also a stub on Windows without WSL, so its service
/// must be registered too.
#[cfg(windows)]
pub fn installed() -> bool {
    if !WslClient::system().program.is_absolute() {
        return false;
    }
    let query = |key: &str| {
        let mut command = Command::new("reg.exe");
        super::ssh::hide_console(&mut command);
        output_within(
            command.args(["query", key]).stdin(Stdio::null()),
            Duration::from_secs(5),
        )
        .is_ok_and(|output| output.status.success())
    };
    // When the registry cannot be read at all, trust wsl.exe.
    !query(r"HKLM\SYSTEM\CurrentControlSet\Services")
        || query(r"HKLM\SYSTEM\CurrentControlSet\Services\WSLService")
        || query(r"HKLM\SYSTEM\CurrentControlSet\Services\LxssManager")
}

#[cfg(not(windows))]
pub fn installed() -> bool {
    false
}
