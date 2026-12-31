//! The local Ferrum server: started on the home once the pre-flight allows it, watched until it
//! answers its environment descriptor, restarted within bounds, and stopped on quit. A home the
//! pre-flight hands over for migrating is migrated by that start, and is not restarted when it
//! stops before it answers.

mod bootstrap;
mod orphan;
pub(crate) mod port;
#[cfg(all(test, unix))]
mod tests;

use crate::home::{Preflight, PreflightOutcome, SidecarRecord};
use bootstrap::Bootstrap;
use serde::Serialize;
use specta::Type;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const DEFAULT_PORT: u16 = 3773;
/// The wait before each restart after an unexpected exit; one restart per entry.
const RESTART_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(4),
    Duration::from_secs(16),
];
/// How long a ready server must stay up before its exit stops counting against the restart budget.
const STABLE_UPTIME: Duration = Duration::from_secs(60);
/// A large database can take over a minute to become ready.
const READINESS_TIMEOUT: Duration = Duration::from_secs(180);
/// Migrating rewrites every stored tool output that holds an image, and a stop part of the way
/// throws away the migration in progress, so a migrating start gets far longer.
const MIGRATION_READINESS_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const READINESS_REQUEST_TIMEOUT: Duration = Duration::from_secs(1);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const STOP_GRACE: Duration = Duration::from_secs(5);
/// Ferrum's exit codes for a home another server owns, and for a bad managed policy file.
const EXIT_HOME_OWNED: i32 = 78;
const EXIT_MANAGED_POLICY: i32 = 77;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FailureReason {
    HomeOwned,
    ManagedPolicy,
    #[serde(rename_all = "camelCase")]
    RestartsExhausted {
        exit_code: Option<i32>,
    },
    PortConflict {
        port: u16,
    },
    SpawnFailed {
        error: String,
    },
    /// The start that was to migrate the home from `from` to `to` stopped before it answered.
    /// Migrations it finished are kept; `backup` holds the home from before them.
    #[serde(rename_all = "camelCase")]
    MigrationFailed {
        from: u32,
        to: u32,
        backup: PathBuf,
        exit_code: Option<i32>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SidecarState {
    Preflight,
    /// The pre-flight refused the home; nothing was started.
    Blocked {
        outcome: PreflightOutcome,
    },
    /// `backup` is the database copy the pre-flight just took, if any.
    Starting {
        port: u16,
        #[serde(skip)]
        migration_from: Option<u32>,
        backup: Option<PathBuf>,
    },
    Ready {
        port: u16,
    },
    #[serde(rename_all = "camelCase")]
    Crashed {
        exit_code: Option<i32>,
        restart_in_ms: u32,
    },
    Failed {
        reason: FailureReason,
    },
    Stopping,
    Stopped,
}

/// How the supervisor waits before a restart.
pub(crate) enum Pause {
    Real,
    #[cfg(all(test, unix))]
    Recorded(std::sync::Arc<std::sync::Mutex<Vec<Duration>>>),
}

pub struct SidecarConfig {
    pub binary: PathBuf,
    pub home: PathBuf,
    pub preferred_port: u16,
    /// Resolve additional listeners on the supervisor thread. Even an empty list pins
    /// the port when network access is enabled.
    pub(crate) private_hosts: Option<Box<dyn Fn() -> Vec<Ipv4Addr> + Send>>,
    /// The secret Ferrum accepts in exchange for a bearer session; fixed for this supervisor.
    pub bootstrap_token: String,
    pub(crate) inherited_env: Vec<(OsString, OsString)>,
    pub(crate) pause: Pause,
    /// The oldest migration `binary` migrates from; see [`Preflight::migrating_from`].
    pub(crate) migrates_from: Option<u32>,
}

impl SidecarConfig {
    pub fn new(binary: PathBuf, home: PathBuf) -> Self {
        Self {
            binary,
            home,
            preferred_port: DEFAULT_PORT,
            private_hosts: None,
            bootstrap_token: bootstrap::new_token(),
            inherited_env: std::env::vars_os().collect(),
            pause: Pause::Real,
            migrates_from: crate::home::PINNED_MIGRATES_FROM,
        }
    }

    /// Ferrum's command line; its flags win over the bootstrap.
    pub fn arguments(&self) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = ["--bootstrap-fd", "0", "--base-dir"]
            .into_iter()
            .map(OsString::from)
            .collect();
        arguments.push(self.home.clone().into_os_string());
        arguments.extend(
            ["--mode", "desktop", "--no-browser", "true"]
                .into_iter()
                .map(OsString::from),
        );
        arguments.push("--host".into());
        arguments.push(Ipv4Addr::LOCALHOST.to_string().into());
        arguments
    }
}

/// The PATH a terminal sees, which a GUI launch on macOS does not inherit.
#[cfg(unix)]
pub fn login_shell_path() -> Option<OsString> {
    bootstrap::login_shell_environment(std::env::var_os("SHELL"))?
        .into_iter()
        .find(|(name, _)| name == "PATH")
        .map(|(_, value)| value.into())
}

/// The bundled Ferrum, next to the app executable as Tauri places `externalBin`.
pub fn bundled_binary() -> std::io::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let dir = executable
        .parent()
        .ok_or_else(|| std::io::Error::other("the app executable has no directory"))?;
    Ok(dir.join(if cfg!(windows) {
        "ferrum.exe"
    } else {
        "ferrum"
    }))
}

/// A running supervisor. Its thread owns the sidecar process.
pub struct Sidecar {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Sidecar {
    pub fn start(config: SidecarConfig, on_state: impl Fn(&SidecarState) + Send + 'static) -> Self {
        let (stop, stop_requests) = mpsc::channel();
        let supervisor = Supervisor {
            config,
            stop_requests,
            on_state: Box::new(on_state),
        };
        let thread = std::thread::Builder::new()
            .name("ferrum-supervisor".into())
            .spawn(move || supervisor.run())
            .expect("spawn the sidecar supervisor thread");
        Self {
            stop,
            thread: Some(thread),
        }
    }

    /// Stops the sidecar (SIGTERM, then a kill after 5 s) and waits for the supervisor.
    pub fn stop(mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A start that migrates the home first.
struct Migration {
    from: u32,
    to: u32,
    backup: PathBuf,
}

impl Migration {
    /// Ferrum's flags to migrate, with the copy the pre-flight took so it does not take another.
    fn arguments(&self) -> [OsString; 3] {
        [
            "--migrate-database".into(),
            "--database-backup".into(),
            self.backup.clone().into_os_string(),
        ]
    }
}

enum Ended {
    Stopped,
    Exited {
        code: Option<i32>,
        /// How long the server had been ready when it exited; `None` if it never was.
        ready_for: Option<Duration>,
    },
}

struct Supervisor {
    config: SidecarConfig,
    stop_requests: Receiver<()>,
    on_state: Box<dyn Fn(&SidecarState) + Send>,
}

impl Supervisor {
    fn emit(&self, state: SidecarState) {
        (self.on_state)(&state);
    }

    fn run(self) {
        #[cfg(unix)]
        let login_shell = bootstrap::login_shell_environment(std::env::var_os("SHELL"));
        #[cfg(not(unix))]
        let login_shell: Option<Vec<(String, String)>> = None;
        let shell_environment_prepared = login_shell.is_some();
        let environment = bootstrap::environment(
            &self.config.inherited_env,
            login_shell.as_deref().unwrap_or_default(),
        );

        let mut restarts = 0;
        loop {
            self.emit(SidecarState::Preflight);
            let preflight =
                Preflight::new(&self.config.home).migrating_from(self.config.migrates_from);
            let (backup, migration) = match preflight.run() {
                PreflightOutcome::Ready { backup } => (backup, None),
                PreflightOutcome::Migrate { from, to, backup } => {
                    log::info!(
                        "Ferrum migrates the home from {from} to {to}; backup {}",
                        backup.display()
                    );
                    let migration = Migration {
                        from,
                        to,
                        backup: backup.clone(),
                    };
                    (Some(backup), Some(migration))
                }
                outcome => return self.emit(SidecarState::Blocked { outcome }),
            };
            let private_hosts = self.config.private_hosts.as_ref().map(|resolve| resolve());
            let port = match port::choose(self.config.preferred_port, private_hosts.as_deref()) {
                Ok(port) => port,
                Err(reason) => return self.emit(SidecarState::Failed { reason }),
            };
            self.emit(SidecarState::Starting {
                port,
                backup,
                migration_from: migration.as_ref().map(|m| m.from),
            });
            let child = match self.spawn(
                port,
                private_hosts.unwrap_or_default(),
                shell_environment_prepared,
                &environment,
                migration.as_ref(),
            ) {
                Ok(child) => child,
                Err(error) => {
                    let reason = FailureReason::SpawnFailed {
                        error: error.to_string(),
                    };
                    return self.emit(SidecarState::Failed { reason });
                }
            };
            let readiness_timeout = match migration {
                Some(_) => MIGRATION_READINESS_TIMEOUT,
                None => READINESS_TIMEOUT,
            };
            let (code, ready_for) = match self.watch(child, port, readiness_timeout) {
                Ended::Stopped => return self.emit(SidecarState::Stopped),
                Ended::Exited { code, ready_for } => (code, ready_for),
            };
            let reason = match code {
                Some(EXIT_HOME_OWNED) => Some(FailureReason::HomeOwned),
                Some(EXIT_MANAGED_POLICY) => Some(FailureReason::ManagedPolicy),
                // A failed migration fails the same way again; each retry would copy the home
                // once more.
                _ if ready_for.is_none() && migration.is_some() => migration.map(
                    |Migration { from, to, backup }| FailureReason::MigrationFailed {
                        from,
                        to,
                        // Prefer the latest intact copy at the original level. A retry
                        // can have started partway through the migration.
                        backup: crate::home::original_backup_before_migration(
                            &self.config.home,
                            to,
                        )
                        .unwrap_or(backup),
                        exit_code: code,
                    },
                ),
                _ if ready_for.is_some_and(|uptime| uptime >= STABLE_UPTIME) => {
                    restarts = 0;
                    None
                }
                _ if restarts == RESTART_DELAYS.len() => {
                    Some(FailureReason::RestartsExhausted { exit_code: code })
                }
                _ => None,
            };
            if let Some(reason) = reason {
                return self.emit(SidecarState::Failed { reason });
            }
            let delay = RESTART_DELAYS[restarts];
            restarts += 1;
            self.emit(SidecarState::Crashed {
                exit_code: code,
                restart_in_ms: delay.as_millis() as u32,
            });
            if self.pause(delay) {
                return self.emit(SidecarState::Stopped);
            }
        }
    }

    /// Waits `delay`; `true` when a stop was requested meanwhile.
    fn pause(&self, delay: Duration) -> bool {
        match &self.config.pause {
            Pause::Real => !matches!(
                self.stop_requests.recv_timeout(delay),
                Err(RecvTimeoutError::Timeout)
            ),
            #[cfg(all(test, unix))]
            Pause::Recorded(pauses) => {
                pauses.lock().unwrap().push(delay);
                !matches!(
                    self.stop_requests.try_recv(),
                    Err(mpsc::TryRecvError::Empty)
                )
            }
        }
    }

    fn spawn(
        &self,
        port: u16,
        private_hosts: Vec<Ipv4Addr>,
        shell_environment_prepared: bool,
        environment: &[(OsString, OsString)],
        migration: Option<&Migration>,
    ) -> std::io::Result<Child> {
        let bootstrap = Bootstrap {
            host: Ipv4Addr::LOCALHOST,
            private_hosts,
            port,
            t3_home: self.config.home.clone(),
            desktop_bootstrap_token: self.config.bootstrap_token.clone(),
            shell_environment_prepared,
        };
        let mut command = Command::new(&self.config.binary);
        command
            .args(self.config.arguments())
            .args(migration.into_iter().flat_map(Migration::arguments))
            .env_clear()
            .envs(environment.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        orphan::configure(&mut command);
        let mut child = command.spawn()?;
        orphan::adopt(&child);

        // Ferrum reads the bootstrap to EOF, so stdin closes right after the JSON.
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(error) = serde_json::to_writer(&mut stdin, &bootstrap) {
                log::warn!("Could not write the Ferrum bootstrap: {error}");
            }
        }

        let userdata = self.config.home.join("userdata");
        let recorded = std::fs::create_dir_all(&userdata)
            .and_then(|()| SidecarRecord::new(child.id()).write(&userdata));
        if let Err(error) = recorded {
            log::warn!("Could not record the Ferrum sidecar pid: {error}");
        }
        forward_output(child.stdout.take(), log::Level::Info);
        forward_output(child.stderr.take(), log::Level::Warn);
        Ok(child)
    }

    fn watch(&self, mut child: Child, port: u16, readiness_timeout: Duration) -> Ended {
        let readiness_deadline = Instant::now() + readiness_timeout;
        let mut ready_since: Option<Instant> = None;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Ended::Exited {
                    code: status.code(),
                    ready_for: ready_since.map(|since| since.elapsed()),
                };
            }
            if ready_since.is_none() {
                if serves_descriptor(port) {
                    ready_since = Some(Instant::now());
                    self.emit(SidecarState::Ready { port });
                } else if Instant::now() >= readiness_deadline {
                    log::error!("Ferrum did not become ready within {readiness_timeout:?}");
                    stop_child(&mut child);
                    return Ended::Exited {
                        code: None,
                        ready_for: None,
                    };
                }
            }
            match self.stop_requests.recv_timeout(POLL_INTERVAL) {
                Err(RecvTimeoutError::Timeout) => {}
                Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                    self.emit(SidecarState::Stopping);
                    stop_child(&mut child);
                    return Ended::Stopped;
                }
            }
        }
    }
}

/// SIGTERM (CTRL_BREAK_EVENT on Windows), then a kill after [`STOP_GRACE`].
fn stop_child(child: &mut Child) {
    if orphan::request_stop(child) {
        let deadline = Instant::now() + STOP_GRACE;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Readiness: `GET /.well-known/t3/environment` answers 200.
fn serves_descriptor(port: u16) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, READINESS_REQUEST_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(READINESS_REQUEST_TIMEOUT));
    let _ = stream.set_write_timeout(Some(READINESS_REQUEST_TIMEOUT));
    let request = format!(
        "GET /.well-known/t3/environment HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut status_line = String::new();
    if BufReader::new(stream).read_line(&mut status_line).is_err() {
        return false;
    }
    status_line.split_whitespace().nth(1) == Some("200")
}

/// Classify the raw line before the desktop logger attaches its own timestamp
/// and severity. Plain process output uses the stream's fallback level.
pub(crate) fn ferrum_level(fallback: log::Level, message: &str) -> log::Level {
    use log::Level;
    let mut fields = message.split_ascii_whitespace();
    let Some(stamp) = fields.next() else {
        return fallback;
    };
    let field = if stamp.contains('T') && stamp.contains('Z') {
        fields.next().unwrap_or_default()
    } else {
        stamp
    };
    match field {
        "ERROR" | "\x1b[31mERROR\x1b[0m" => Level::Error,
        "WARN" | "\x1b[33mWARN\x1b[0m" => Level::Warn,
        "INFO" | "\x1b[32mINFO\x1b[0m" => Level::Info,
        "DEBUG" | "\x1b[34mDEBUG\x1b[0m" => Level::Debug,
        "TRACE" | "\x1b[35mTRACE\x1b[0m" => Level::Trace,
        _ => fallback,
    }
}

/// Copies each line of the sidecar's output to the log under the `ferrum` target.
fn forward_output(stream: Option<impl Read + Send + 'static>, level: log::Level) {
    let Some(stream) = stream else { return };
    let spawned = std::thread::Builder::new()
        .name("ferrum-output".into())
        .spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                let severity = ferrum_level(level, &line);
                log::log!(target: "ferrum", severity, "{line}");
            }
        });
    if let Err(error) = spawned {
        log::warn!("Could not forward Ferrum output: {error}");
    }
}
