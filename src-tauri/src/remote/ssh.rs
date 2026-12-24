//! The system `ssh`: host discovery, `ssh -G` resolution, and one authenticated session per
//! host. A session signs in once; on Unix it keeps a ControlMaster that later commands and the
//! port forward reuse, so a one-time code is asked for only once. A password or code the user
//! types reaches `ssh` through `SSH_ASKPASS`, which points at this app (see [`askpass_reply`]).
//! A host key that no longer matches `known_hosts` stops the sign-in, unless the environment's
//! [`HostKeyPolicy`] is `Ask` and the user trusts the new key.

use super::install::Transport;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

/// Set in the environment of an `ssh` this app starts, so the app answers as its askpass helper.
const ASKPASS_MARKER: &str = "NOT3_SSH_ASKPASS";
const ASKPASS_SECRET: &str = "NOT3_SSH_AUTH_SECRET";
const MAX_PASSWORD_PROMPTS: usize = 2;
const CONNECT_WAIT: Duration = Duration::from_secs(90);

/// What a sign-in does when the host's key differs from the one in `known_hosts`
/// (`DesktopSshHostKeyPolicy`). A target saved without one is `Strict`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum HostKeyPolicy {
    /// Refuse, as `ssh` does.
    #[default]
    Strict,
    /// Show the new key and, when the user trusts it, replace the old one and sign in again.
    Ask,
}

impl HostKeyPolicy {
    fn is_strict(&self) -> bool {
        *self == Self::Strict
    }
}

/// An SSH host as the UI saves it (`DesktopSshEnvironmentTarget`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct SshTarget {
    pub alias: String,
    pub hostname: String,
    pub username: Option<String>,
    pub port: Option<u16>,
    /// Not part of [`SshTarget::key`]: changing it keeps the environment and its connection.
    #[serde(
        rename = "hostKeyPolicy",
        default,
        skip_serializing_if = "HostKeyPolicy::is_strict"
    )]
    #[specta(optional)]
    pub host_key_policy: HostKeyPolicy,
    /// The host folder for Ferrum's SQLite files, such as a local disk when the home is on a
    /// network file system. Absent keeps them in the data folder. Not part of
    /// [`SshTarget::key`]: changing it restarts the server on the next connect, on the same
    /// environment.
    #[serde(
        rename = "databaseDir",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[specta(optional)]
    pub database_dir: Option<String>,
}

impl SshTarget {
    pub fn key(&self) -> String {
        format!(
            "{}\0{}\0{}\0{}",
            self.alias,
            self.hostname,
            self.username.as_deref().unwrap_or_default(),
            self.port.map(|port| port.to_string()).unwrap_or_default()
        )
    }

    fn destination(&self) -> &str {
        let alias = self.alias.trim();
        if alias.is_empty() {
            self.hostname.trim()
        } else {
            alias
        }
    }

    /// `user@host` as `ssh` takes it.
    pub fn host_spec(&self) -> Result<String, String> {
        let destination = self.destination();
        if destination.is_empty() {
            return Err("The SSH host has no alias or hostname.".to_string());
        }
        Ok(match &self.username {
            Some(user) => format!("{user}@{destination}"),
            None => destination.to_string(),
        })
    }
}

/// A host the UI offers (`DesktopDiscoveredSshHost`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct DiscoveredHost {
    pub alias: String,
    pub hostname: String,
    pub username: Option<String>,
    pub port: Option<u16>,
    pub source: String,
}

/// What `ssh -G <alias>` resolves for a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedHost {
    pub target: SshTarget,
    pub identity_files: Vec<String>,
}

/// Reads `ssh -G` output: one lower-case keyword and its value per line, first value wins,
/// except `identityfile`, which may repeat.
pub fn parse_ssh_g(alias: &str, stdout: &str) -> ResolvedHost {
    let mut values = BTreeMap::new();
    let mut identity_files = Vec::new();
    for line in stdout.lines() {
        let Some((key, value)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let value = value.trim().to_string();
        if key == "identityfile" {
            identity_files.push(value);
        } else {
            values.entry(key.to_string()).or_insert(value);
        }
    }
    let non_empty = |key: &str| values.get(key).filter(|value| !value.is_empty()).cloned();
    ResolvedHost {
        target: SshTarget {
            alias: alias.to_string(),
            hostname: non_empty("hostname").unwrap_or_else(|| alias.to_string()),
            username: non_empty("user"),
            port: non_empty("port").and_then(|port| port.parse().ok()),
            host_key_policy: HostKeyPolicy::Strict,
            database_dir: None,
        },
        identity_files,
    }
}

/// The `Host` aliases in an OpenSSH config file and the files it includes, without patterns.
pub fn config_aliases(home: &Path) -> Vec<String> {
    let mut aliases = Vec::new();
    let mut visited = Vec::new();
    collect_aliases(&home.join(".ssh/config"), home, &mut visited, &mut aliases);
    aliases.dedup();
    aliases
}

fn collect_aliases(
    file: &Path,
    home: &Path,
    visited: &mut Vec<PathBuf>,
    aliases: &mut Vec<String>,
) {
    if visited.iter().any(|seen| seen == file) {
        return;
    }
    visited.push(file.to_path_buf());
    let Ok(contents) = std::fs::read_to_string(file) else {
        return;
    };
    for line in contents.lines() {
        let line = line.trim();
        let Some((keyword, rest)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        let arguments = rest.trim().trim_start_matches('=').split_whitespace();
        match keyword.to_ascii_lowercase().as_str() {
            "host" => {
                for alias in arguments.map(|alias| alias.trim_matches('"')) {
                    let pattern = alias.contains(['*', '?']) || alias.starts_with('!');
                    if !pattern && !alias.is_empty() && !aliases.iter().any(|seen| seen == alias) {
                        aliases.push(alias.to_string());
                    }
                }
            }
            "include" => {
                for pattern in arguments.map(|pattern| pattern.trim_matches('"')) {
                    for included in expand_include(pattern, home) {
                        collect_aliases(&included, home, visited, aliases);
                    }
                }
            }
            _ => {}
        }
    }
}

/// An `Include` path: `~` is the home, a relative path is under `~/.ssh`, and `*` may appear in
/// the last component.
fn expand_include(pattern: &str, home: &Path) -> Vec<PathBuf> {
    let path = match pattern.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if Path::new(pattern).is_absolute() => PathBuf::from(pattern),
        None => home.join(".ssh").join(pattern),
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    if !name.contains('*') {
        return vec![path];
    }
    let (prefix, suffix) = name.split_once('*').unwrap_or((&name, ""));
    let Some(directory) = path.parent() else {
        return Vec::new();
    };
    let mut matches: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|candidate| {
            let file = candidate
                .file_name()
                .map(|name| name.to_string_lossy().to_string());
            file.is_some_and(|file| {
                !file.starts_with('.') && file.starts_with(prefix) && file.ends_with(suffix)
            })
        })
        .collect();
    matches.sort();
    matches
}

/// Hosts in `known_hosts`, skipping hashed entries and patterns.
pub fn known_hosts(contents: &str) -> Vec<(String, Option<u16>)> {
    let mut hosts: Vec<(String, Option<u16>)> = Vec::new();
    for line in contents.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let mut field = fields.next().unwrap_or_default();
        if field.starts_with('@') {
            field = fields.next().unwrap_or_default();
        }
        if field.starts_with('|') {
            continue;
        }
        for raw in field.split(',') {
            let host = match raw.strip_prefix('[').and_then(|rest| rest.split_once("]:")) {
                Some((name, port)) => (name.to_string(), port.parse().ok()),
                None => (raw.to_string(), None),
            };
            if host.0.is_empty() || host.0.contains(['*', '?']) || host.0.starts_with('!') {
                continue;
            }
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
    }
    hosts.sort();
    hosts
}

/// `Permission denied (publickey,password)` and the like: the host refused every method tried.
pub fn is_auth_failure(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("permission denied (")
        || lower.contains("authentication failed")
        || lower.contains("too many authentication failures")
}

/// A local agent that could not sign; a password would not help.
fn is_agent_signing_failure(stderr: &str) -> bool {
    stderr.contains("sign_and_send_pubkey: signing failed")
}

/// A host key that differs from the one `known_hosts` holds, as `ssh` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKeyChange {
    pub key_type: String,
    /// The fingerprint of the key the host sent now.
    pub fingerprint: String,
    pub known_hosts_file: String,
    /// The host as `known_hosts` names it (`[host]:port` for a port other than 22).
    pub host_pattern: String,
}

/// Reads the "REMOTE HOST IDENTIFICATION HAS CHANGED" report. The file comes from the
/// "Offending <type> key in <file>:<line>" line, because OpenSSH cuts the "Add correct host key
/// in" line short; the host comes from the `-R '<host>'` of the `ssh-keygen` line it suggests.
pub fn parse_host_key_change(stderr: &str) -> Option<HostKeyChange> {
    if !stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        return None;
    }
    let lines: Vec<&str> = stderr.lines().map(str::trim).collect();
    let (mut key_type, mut fingerprint, mut file, mut host) = (None, None, None, None);
    for (index, line) in lines.iter().enumerate() {
        if let Some(sent) = line
            .strip_prefix("The fingerprint for the ")
            .and_then(|rest| rest.strip_suffix(" key sent by the remote host is"))
        {
            key_type = key_type.or(Some(sent));
            let next = lines.get(index + 1).copied().unwrap_or_default();
            fingerprint = fingerprint.or(Some(next.strip_suffix('.').unwrap_or(next)));
        } else if let Some((_, location)) = line
            .strip_prefix("Offending ")
            .and_then(|rest| rest.split_once(" key in "))
        {
            let path = location
                .rsplit_once(':')
                .filter(|(_, number)| number.parse::<u64>().is_ok())
                .map(|(path, _)| path);
            file = file.or(path);
        } else if line.starts_with("ssh-keygen ") {
            let quoted = line.rsplit_once(" -R ").map(|(_, argument)| argument);
            host = host.or(quoted.and_then(|argument| {
                ['\'', '"']
                    .into_iter()
                    .find_map(|quote| argument.strip_prefix(quote)?.strip_suffix(quote))
            }));
        }
    }
    let word = |value: Option<&str>| {
        value
            .filter(|value| !value.is_empty() && !value.contains(char::is_whitespace))
            .map(str::to_string)
    };
    Some(HostKeyChange {
        key_type: word(key_type)?,
        fingerprint: word(fingerprint)?,
        known_hosts_file: file.filter(|file| !file.is_empty())?.to_string(),
        host_pattern: host.filter(|host| !host.is_empty())?.to_string(),
    })
}

fn failure_message(host: &str, stderr: &str, identity_files: &[String]) -> String {
    let stderr = stderr.trim();
    if stderr.contains("Host key verification failed") {
        return format!(
            "SSH could not verify the host key for {host}. Run `ssh {host}` in a terminal, check \
             that the fingerprint is the one you expect, then try again.\n\n{stderr}"
        );
    }
    if is_auth_failure(stderr) && !identity_files.is_empty() {
        return format!(
            "SSH authentication failed for {host} (keys tried: {}).\n\n{stderr}",
            identity_files.join(", ")
        );
    }
    if stderr.is_empty() {
        format!("SSH to {host} failed.")
    } else {
        stderr.to_string()
    }
}

/// The answer this app gives when `ssh` runs it as `SSH_ASKPASS`: the secret the session put in
/// the environment. `None` when the app was started for anything else.
pub fn askpass_reply(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    env(ASKPASS_MARKER)?;
    Some(env(ASKPASS_SECRET).unwrap_or_default())
}

/// What the UI is asked when `ssh` needs a password or one-time code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasswordRequest {
    pub destination: String,
    pub username: Option<String>,
    pub prompt: String,
}

/// Asks the user; `None` when they cancel.
pub type Prompt<'a> = &'a dyn Fn(PasswordRequest) -> Option<String>;

/// What the UI is asked when the host's key changed and the policy is `Ask`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKeyTrustRequest {
    pub destination: String,
    pub key_type: String,
    pub fingerprint: String,
    pub known_hosts_file: String,
}

/// Asks the user whether to trust a changed host key; `false` when they decline, the prompt
/// expires or nobody can answer it.
pub type HostKeyPrompt<'a> = &'a dyn Fn(HostKeyTrustRequest) -> bool;

#[cfg(windows)]
pub(super) fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(super) fn hide_console(_command: &mut Command) {}

/// How this app runs `ssh`.
#[derive(Clone, Debug)]
pub struct SshClient {
    pub program: PathBuf,
    /// `ssh-keygen`, which removes a host key the user no longer trusts.
    pub keygen: PathBuf,
    /// The program `SSH_ASKPASS` names: this app's executable.
    pub askpass: PathBuf,
    /// Where ControlMaster sockets go; `None` where ssh has no ControlMaster (Windows).
    pub control_dir: Option<PathBuf>,
}

impl SshClient {
    pub fn system() -> Result<Self, String> {
        let askpass = std::env::current_exe()
            .map_err(|error| format!("Could not find this app's executable: {error}"))?;
        Ok(Self {
            program: PathBuf::from(if cfg!(windows) { "ssh.exe" } else { "ssh" }),
            keygen: PathBuf::from(if cfg!(windows) {
                "ssh-keygen.exe"
            } else {
                "ssh-keygen"
            }),
            askpass,
            control_dir: if cfg!(windows) {
                None
            } else {
                Some(control_dir()?)
            },
        })
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        hide_console(&mut command);
        command
    }

    /// Resolves an alias through the user's config; a host ssh cannot resolve stays as typed.
    pub fn resolve(&self, alias: &str) -> ResolvedHost {
        let alias = alias.trim();
        let output = self
            .command()
            .args(["-G", "--", alias])
            .stdin(Stdio::null())
            .output();
        match output {
            Ok(output) if output.status.success() => {
                parse_ssh_g(alias, &String::from_utf8_lossy(&output.stdout))
            }
            _ => parse_ssh_g(alias, ""),
        }
    }

    /// Hosts from `~/.ssh/config` and `~/.ssh/known_hosts`. A known host that a config alias
    /// already reaches is left out.
    pub fn discover(&self, home: &Path) -> Vec<DiscoveredHost> {
        let mut hosts = Vec::new();
        let mut reached = Vec::new();
        for alias in config_aliases(home) {
            let resolved = self.resolve(&alias);
            reached.push((alias.to_ascii_lowercase(), resolved.target.port));
            reached.push((
                resolved.target.hostname.to_ascii_lowercase(),
                resolved.target.port,
            ));
            hosts.push(DiscoveredHost {
                alias: alias.clone(),
                hostname: resolved.target.hostname,
                username: None,
                port: None,
                source: "ssh-config".to_string(),
            });
        }
        let known = std::fs::read_to_string(home.join(".ssh/known_hosts")).unwrap_or_default();
        for (hostname, port) in known_hosts(&known) {
            let name = hostname.to_ascii_lowercase();
            let covered = reached.iter().any(|(reached, reached_port)| {
                *reached == name && (port.is_none() || port == *reached_port)
            });
            if !covered {
                hosts.push(DiscoveredHost {
                    alias: hostname.clone(),
                    hostname,
                    username: None,
                    port,
                    source: "known-hosts".to_string(),
                });
            }
        }
        hosts.sort_by(|left, right| left.alias.cmp(&right.alias));
        hosts
    }

    /// Signs in to `target`, asking for a password when keys and the agent are refused. Under
    /// [`HostKeyPolicy::Ask`], a changed host key asks once whether to trust it.
    pub fn open(
        &self,
        target: &SshTarget,
        identity_files: Vec<String>,
        secret: Option<String>,
        prompt: Prompt<'_>,
        trust_host_key: HostKeyPrompt<'_>,
    ) -> Result<Session, String> {
        let mut session = Session {
            client: self.clone(),
            host: target.host_spec()?,
            target: target.clone(),
            identity_files,
            secret,
            master: None,
            forward: None,
            accept_new_host_key: false,
            lifetime: SessionLifetime::new(),
        };
        let mut prompts = 0;
        let mut asked_host_key = false;
        let mut forgotten: Option<HostKeyChange> = None;
        loop {
            let attempt = session.sign_in();
            session.accept_new_host_key = false;
            let stderr = match attempt {
                Ok(()) => return Ok(session),
                Err(stderr) => stderr,
            };
            let ask = target.host_key_policy == HostKeyPolicy::Ask && !asked_host_key;
            if let Some(change) = parse_host_key_change(&stderr).filter(|_| ask) {
                asked_host_key = true;
                let trusted = trust_host_key(HostKeyTrustRequest {
                    destination: target.destination().to_string(),
                    key_type: change.key_type.clone(),
                    fingerprint: change.fingerprint.clone(),
                    known_hosts_file: change.known_hosts_file.clone(),
                });
                log::info!(
                    "SSH host key for {} changed ({} {}); trusted: {trusted}",
                    change.host_pattern,
                    change.key_type,
                    change.fingerprint
                );
                if trusted {
                    self.forget_host_key(&change)?;
                    forgotten = Some(change);
                    // Records whatever key the host presents on this attempt, which is not
                    // checked against the fingerprint the user saw.
                    session.accept_new_host_key = true;
                    continue;
                }
            }
            if !is_auth_failure(&stderr)
                || is_agent_signing_failure(&stderr)
                || prompts >= MAX_PASSWORD_PROMPTS
            {
                let message = failure_message(&session.host, &stderr, &session.identity_files);
                return Err(match &forgotten {
                    // The next sign-in finds no key at all, which the Ask policy does not cover.
                    Some(change) => format!(
                        "The old host key for {} was removed from {}, but signing in with the new \
                         key failed, so no key is saved for the host now. Run `ssh {}` in a \
                         terminal to check and save its key.\n\n{message}",
                        change.host_pattern, change.known_hosts_file, session.host
                    ),
                    None => message,
                });
            }
            prompts += 1;
            let answer = prompt(PasswordRequest {
                destination: target.destination().to_string(),
                username: target.username.clone(),
                prompt: format!(
                    "Enter the SSH password or verification code for {}.",
                    session.host
                ),
            });
            match answer {
                Some(secret) => session.secret = Some(secret),
                None => {
                    return Err(format!(
                        "SSH authentication cancelled for {}.",
                        session.host
                    ))
                }
            }
        }
    }
}

impl SshClient {
    /// Removes the old key with `ssh-keygen -R`, run directly with the values `ssh` reported:
    /// never through a shell, and never the command line `ssh` printed.
    fn forget_host_key(&self, change: &HostKeyChange) -> Result<(), String> {
        let mut command = Command::new(&self.keygen);
        hide_console(&mut command);
        let output = command
            .arg("-f")
            .arg(&change.known_hosts_file)
            .arg("-R")
            .arg(&change.host_pattern)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("Could not run ssh-keygen: {error}"))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "Could not remove the old host key for {} from {}.\n\n{}",
            change.host_pattern,
            change.known_hosts_file,
            stderr.trim()
        )
        .trim_end()
        .to_string())
    }
}

/// A short private directory for ControlMaster sockets; a socket path may not exceed ~100 bytes.
fn control_dir() -> Result<PathBuf, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let uid = unsafe { libc::getuid() };
        let directory = std::env::temp_dir().join(format!("not3-ssh-{uid}"));
        let _ = std::fs::DirBuilder::new().mode(0o700).create(&directory);
        let metadata = std::fs::symlink_metadata(&directory)
            .map_err(|error| format!("create {}: {error}", directory.display()))?;
        if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
            return Err(format!(
                "{} is not a private directory of this user.",
                directory.display()
            ));
        }
        Ok(directory)
    }
    #[cfg(not(unix))]
    Err("ControlMaster sockets need Unix.".to_string())
}

/// A signed-in connection to one host. Dropping it closes the master and the forward.
pub struct Session {
    client: SshClient,
    host: String,
    target: SshTarget,
    identity_files: Vec<String>,
    /// The password or code the user typed; kept in memory for this session only.
    pub secret: Option<String>,
    master: Option<(Child, PathBuf)>,
    forward: Option<StandaloneForward>,
    /// Set for the one sign-in after the user trusted a changed host key.
    accept_new_host_key: bool,
    lifetime: SessionLifetime,
}

/// Identifies and cancels one authenticated session. Clones share an identity, so replacing
/// a session ends its previous generation: setup and cleanup for that session cannot touch
/// its replacement.
#[derive(Clone, Debug)]
pub(crate) struct SessionLifetime(Arc<AtomicBool>);

impl SessionLifetime {
    fn new() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }

    pub(super) fn is_active(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub(super) fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn end(&self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A standalone `ssh -N -L` child and the private file holding its own diagnostic log.
struct StandaloneForward {
    child: Child,
    log_path: PathBuf,
    // OpenSSH keeps the log open for its lifetime; remove the directory after reaping it.
    _log_dir: tempfile::TempDir,
}

impl StandaloneForward {
    fn is_open(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn stop(&mut self) -> Result<(), String> {
        match self.child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {}
            Err(error) => return Err(format!("Could not stop SSH port forward: {error}")),
        }
        if let Err(error) = self.child.kill() {
            if !matches!(self.child.try_wait(), Ok(Some(_))) {
                return Err(format!("Could not stop SSH port forward: {error}"));
            }
        }
        self.child
            .wait()
            .map_err(|error| format!("Could not stop SSH port forward: {error}"))?;
        Ok(())
    }
}

impl Drop for StandaloneForward {
    fn drop(&mut self) {
        if self.is_open() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// What a port forward needs to open a listener without holding the session lock.
pub struct ForwardTransport {
    client: SshClient,
    host: String,
    target: SshTarget,
    identity_files: Vec<String>,
    secret: Option<String>,
    master_socket: Option<PathBuf>,
    pub(super) lifetime: SessionLifetime,
}

pub(super) struct ForwardListener(Option<ListenerKind>);

enum ListenerKind {
    Master(MasterListener),
    Child(StandaloneForward),
}

/// A multiplexed listener needs only the control socket, not authentication state.
struct MasterListener {
    client: SshClient,
    socket: PathBuf,
    host: String,
    spec: String,
}

impl MasterListener {
    fn control_forward(&self, operation: &str) -> Result<(), BindOrSshError> {
        let output = self
            .client
            .command()
            .args(["-F", "none", "-o"])
            .arg(format!("ControlPath={}", self.socket.display()))
            .args(["-O", operation, "-L", &self.spec, "--", &self.host])
            .stdin(Stdio::null())
            .output()
            .map_err(|error| BindOrSshError::Other(format!("Could not run ssh: {error}")))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        // Some OpenSSH versions report a failed cancellation on stderr but exit successfully.
        if output.status.success() && (operation != "cancel" || stderr.trim().is_empty()) {
            return Ok(());
        }
        if operation == "forward" && stderr.contains("Port forwarding failed") {
            return Err(BindOrSshError::BindConflict);
        }
        Err(BindOrSshError::Other(failure_message(
            &self.host,
            &stderr,
            &[],
        )))
    }
}

impl ForwardListener {
    pub(super) fn is_open(&mut self) -> bool {
        match self.0.as_mut() {
            Some(ListenerKind::Master(listener)) => {
                listener.socket.exists()
                    && check_master(&listener.client, &listener.socket, &listener.host)
            }
            Some(ListenerKind::Child(listener)) => listener.is_open(),
            None => false,
        }
    }

    pub(super) fn close(&mut self) -> Result<(), String> {
        match self.0.as_mut() {
            Some(ListenerKind::Master(listener)) => {
                if listener.socket.exists() {
                    listener
                        .control_forward("cancel")
                        .map_err(BindOrSshError::into_message)?;
                }
            }
            Some(ListenerKind::Child(listener)) => listener.stop()?,
            None => {}
        }
        self.0 = None;
        Ok(())
    }
}

impl Drop for ForwardListener {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            log::warn!("Could not stop SSH port forward: {error}");
        }
    }
}

impl ForwardTransport {
    fn standalone_command(&self, spec: &str) -> Command {
        let mut command =
            authenticating_command_for(&self.client, &self.target, self.secret.as_deref(), false);
        command.args([
            "-N",
            "-v",
            "-o",
            "Compression=yes",
            "-S",
            "none",
            "-o",
            "ControlMaster=no",
            "-o",
            "IgnoreUnknown=ForkAfterAuthentication",
            "-o",
            "ForkAfterAuthentication=no",
            "-o",
            "GatewayPorts=no",
            "-o",
            "ExitOnForwardFailure=yes",
            "-L",
            spec,
        ]);
        command
    }

    /// Listens on `127.0.0.1:<remote_port>` if free, otherwise on an ephemeral loopback port.
    pub(super) fn open_port_forward(
        &self,
        remote_port: u16,
    ) -> Result<(u16, ForwardListener), String> {
        // The reservation is released before ssh binds, so even a fallback port may be taken.
        let mut local_port = reserve_local_port(remote_port)?;
        for _ in 0..2 {
            match self.spawn_port_forward_on(local_port, remote_port) {
                Ok(listener) => return Ok((local_port, listener)),
                Err(BindOrSshError::BindConflict) => local_port = reserve_ephemeral_port()?,
                Err(error) => return Err(error.into_message()),
            }
        }
        self.spawn_port_forward_on(local_port, remote_port)
            .map(|listener| (local_port, listener))
            .map_err(BindOrSshError::into_message)
    }

    fn spawn_port_forward_on(
        &self,
        local_port: u16,
        remote_port: u16,
    ) -> Result<ForwardListener, BindOrSshError> {
        self.check_session()?;
        let spec = format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}");
        if let Some(socket) = &self.master_socket {
            // A multiplexed `ssh -N -L` can leave its listener on the master after
            // the client exits. Explicitly undo the same request when the forward stops.
            let listener = MasterListener {
                client: self.client.clone(),
                socket: socket.clone(),
                host: self.host.clone(),
                spec,
            };
            listener.control_forward("forward")?;
            self.check_session()?;
            return Ok(ForwardListener(Some(ListenerKind::Master(listener))));
        }
        // A standalone client reads the user's SSH config for authentication and routing.
        // Refuse extra forwards rather than opening listeners the UI did not request.
        let config = self
            .standalone_command(&spec)
            .args(["-G", "--", &self.host])
            .stdin(Stdio::null())
            .output()
            .map_err(|error| {
                BindOrSshError::Other(format!("Could not read SSH configuration: {error}"))
            })?;
        let effective = String::from_utf8_lossy(&config.stdout);
        if !config.status.success()
            || effective
                .lines()
                .filter(|line| line.starts_with("localforward "))
                .count()
                != 1
            || effective.lines().any(|line| {
                line.starts_with("remoteforward ") || line.starts_with("dynamicforward ")
            })
        {
            return Err(BindOrSshError::Other(
                "The SSH configuration must allow the requested forward without additional forwards.".to_string(),
            ));
        }
        self.check_session()?;
        let forward = spawn_standalone_forward(
            &self.host,
            &self.identity_files,
            &self.lifetime,
            |log_path| {
                let mut command = self.standalone_command(&spec);
                command.arg("-E").arg(log_path).args(["--", &self.host]);
                command
            },
        )?;
        Ok(ForwardListener(Some(ListenerKind::Child(forward))))
    }

    fn check_session(&self) -> Result<(), BindOrSshError> {
        if self.lifetime.is_active() {
            Ok(())
        } else {
            Err(BindOrSshError::Other(
                super::port_forwards::UNAVAILABLE_ERROR.to_string(),
            ))
        }
    }
}

enum BindOrSshError {
    BindConflict,
    Other(String),
}

impl BindOrSshError {
    fn into_message(self) -> String {
        match self {
            Self::BindConflict => "Could not bind a local forwarding port.".to_string(),
            Self::Other(message) => message,
        }
    }
}

impl Session {
    fn authenticating_command(&self) -> Command {
        authenticating_command_for(
            &self.client,
            &self.target,
            self.secret.as_deref(),
            self.accept_new_host_key,
        )
    }

    /// An `ssh` for one command: through the master when there is one.
    fn command(&self) -> Command {
        command_for(
            &self.client,
            &self.target,
            self.secret.as_deref(),
            self.master.as_ref().map(|(_, socket)| socket.as_path()),
            self.accept_new_host_key,
        )
    }

    /// Signs in once; `Err` carries ssh's stderr.
    fn sign_in(&mut self) -> Result<(), String> {
        let Some(control_dir) = self.client.control_dir.clone() else {
            let output = self
                .command()
                .args([
                    "-o",
                    "ClearAllForwardings=yes",
                    "--",
                    &self.host,
                    "exit",
                    "0",
                ])
                .stdin(Stdio::null())
                .output()
                .map_err(|error| format!("Could not run ssh: {error}"))?;
            return if output.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&output.stderr).to_string())
            };
        };
        // A pending cancellation from an old session must never reach its replacement.
        let socket = control_dir.join(socket_name(&crate::utils::random_hex(16)));
        // A shared connection negotiates compression once. Keep it enabled for the
        // WebSocket's large JSON snapshots, even when a channel later carries a self-extracting package.
        let mut master = self
            .authenticating_command()
            .args([
                "-o",
                "Compression=yes",
                "-M",
                "-N",
                "-o",
                "ControlPersist=no",
                "-o",
                "IgnoreUnknown=ForkAfterAuthentication",
                "-o",
                "ForkAfterAuthentication=no",
                "-o",
                "ClearAllForwardings=yes",
                "-o",
            ])
            .arg(format!("ControlPath={}", socket.display()))
            .args(["--", &self.host])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Could not run ssh: {error}"))?;
        let deadline = Instant::now() + CONNECT_WAIT;
        loop {
            if let Ok(Some(_)) = master.try_wait() {
                let mut stderr = String::new();
                if let Some(mut pipe) = master.stderr.take() {
                    use std::io::Read;
                    let _ = pipe.read_to_string(&mut stderr);
                }
                return Err(stderr);
            }
            if socket.exists() && check_master(&self.client, &socket, &self.host) {
                drain_stderr(master.stderr.take());
                self.master = Some((master, socket));
                return Ok(());
            }
            if Instant::now() > deadline {
                let _ = master.kill();
                let _ = master.wait();
                return Err(format!("SSH to {} did not connect in time.", self.host));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Runs `remote` on the host with `stdin` written to it.
    fn run(
        &self,
        remote: &[&str],
        stdin: &mut dyn std::io::Read,
        compress: bool,
    ) -> Result<Output, String> {
        let mut child = self
            .command()
            .args([
                "-o",
                if compress {
                    "Compression=yes"
                } else {
                    "Compression=no"
                },
            ])
            .args(["-o", "ClearAllForwardings=yes"])
            .arg("--")
            .arg(&self.host)
            .args(remote)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Could not run ssh: {error}"))?;
        let mut pipe = child.stdin.take().expect("piped stdin");
        let written = std::io::copy(stdin, &mut pipe);
        drop(pipe);
        let output = child
            .wait_with_output()
            .map_err(|error| format!("ssh to {}: {error}", self.host))?;
        if let Err(error) = written {
            return Err(format!("Could not send data to {}: {error}", self.host));
        }
        if output.status.success() {
            Ok(output)
        } else {
            Err(failure_message(
                &self.host,
                &String::from_utf8_lossy(&output.stderr),
                &self.identity_files,
            ))
        }
    }

    /// Forwards a free loopback port here to `remote_port` on the host's loopback.
    pub fn forward(&mut self, remote_port: u16) -> Result<u16, String> {
        let local_port = free_local_port()?;
        let spec = format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}");
        if self.master.is_some() {
            let output = self
                .command()
                .args(["-F", "none", "-O", "forward", "-L", &spec, "--", &self.host])
                .stdin(Stdio::null())
                .output()
                .map_err(|error| format!("Could not run ssh: {error}"))?;
            if !output.status.success() {
                return Err(failure_message(
                    &self.host,
                    &String::from_utf8_lossy(&output.stderr),
                    &self.identity_files,
                ));
            }
            // `-O forward` returns only after the master bound its listener.
            return Ok(local_port);
        }
        let forward = spawn_standalone_forward(
            &self.host,
            &self.identity_files,
            &self.lifetime,
            |log_path| {
                let mut command = self.command();
                command
                    .args([
                        "-N",
                        "-v",
                        "-o",
                        "Compression=yes",
                        "-S",
                        "none",
                        "-o",
                        "ControlMaster=no",
                        "-o",
                        "IgnoreUnknown=ForkAfterAuthentication",
                        "-o",
                        "ForkAfterAuthentication=no",
                        "-o",
                        "GatewayPorts=no",
                        "-o",
                        "ExitOnForwardFailure=yes",
                    ])
                    .arg("-E")
                    .arg(log_path)
                    .args(["-L", &spec, "--", &self.host]);
                command
            },
        )
        .map_err(BindOrSshError::into_message)?;
        self.forward = Some(forward);
        Ok(local_port)
    }

    pub fn forward_transport(&mut self) -> Option<ForwardTransport> {
        if !self.is_open() {
            return None;
        }
        Some(ForwardTransport {
            client: self.client.clone(),
            host: self.host.clone(),
            target: self.target.clone(),
            identity_files: self.identity_files.clone(),
            secret: if self.master.is_none() {
                self.secret.clone()
            } else {
                None
            },
            master_socket: self.master.as_ref().map(|(_, socket)| socket.clone()),
            lifetime: self.lifetime.clone(),
        })
    }

    pub(super) fn lifetime(&self) -> &SessionLifetime {
        &self.lifetime
    }

    /// Whether the master (or the forward, without one) still runs.
    pub fn is_open(&mut self) -> bool {
        if let Some((master, _)) = self.master.as_mut() {
            return matches!(master.try_wait(), Ok(None));
        }
        match self.forward.as_mut() {
            Some(forward) => forward.is_open(),
            None => true,
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.lifetime.end();
        if let Some(forward) = self.forward.as_mut() {
            let _ = forward.stop();
        }
        if let Some((master, socket)) = self.master.as_mut() {
            let _ = master.kill();
            let _ = master.wait();
            let _ = std::fs::remove_file(socket);
        }
    }
}

impl Transport for Session {
    fn run_script(&self, script: &str) -> Result<String, String> {
        let output = self.run(&["sh", "-s"], &mut script.as_bytes(), true)?;
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    fn stage(&self, binary: &Path, relative: &str) -> Result<(), String> {
        let path = format!("{}/{relative}", crate::brand::HOME_DIR_NAME);
        let directory = path
            .rsplit_once('/')
            .map(|(directory, _)| directory)
            .unwrap_or(".");
        let command = format!(
            "umask 077 && mkdir -p {directory} && cat >{path}.part && mv {path}.part {path}"
        );
        let mut file = std::fs::File::open(binary)
            .map_err(|error| format!("open {}: {error}", binary.display()))?;
        // Standalone transfers can skip redundant compression without another sign-in.
        self.run(
            &["sh", "-c", &format!("'{command}'")],
            &mut file,
            !relative.ends_with(".sfx"),
        )?;
        Ok(())
    }

    fn describe(&self) -> String {
        self.host.clone()
    }
}

/// Whether the server behind a local forward answers an HTTP request within `limit`.
///
/// After sleep or a network change the `ssh` process can outlive its connection: the local
/// listener still accepts, but nothing comes back. Only a reply proves the forward works, so
/// this sends a request and waits for the status line. Any status counts.
pub fn forward_answers(local_port: u16, limit: Duration) -> bool {
    use std::io::{Read, Write};
    let address = SocketAddr::from(([127, 0, 0, 1], local_port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, limit) else {
        return false;
    };
    if stream.set_read_timeout(Some(limit)).is_err()
        || stream.set_write_timeout(Some(limit)).is_err()
    {
        return false;
    }
    let request =
        "GET /.well-known/t3/environment HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut head = [0u8; 5];
    stream.read_exact(&mut head).is_ok() && &head == b"HTTP/"
}

fn base_args_for(target: &SshTarget, batch: bool, accept_new_host_key: bool) -> Vec<String> {
    let mut args: Vec<String> = [
        "-o",
        if batch {
            "BatchMode=yes"
        } else {
            "BatchMode=no"
        },
        "-o",
        "ConnectTimeout=10",
        "-o",
        "RemoteCommand=none",
        "-o",
        "RequestTTY=no",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
    ]
    .map(String::from)
    .to_vec();
    if accept_new_host_key {
        args.extend(["-o", "StrictHostKeyChecking=accept-new"].map(String::from));
    }
    if let Some(port) = target.port {
        args.extend(["-p".to_string(), port.to_string()]);
    }
    args
}

/// An `ssh` that signs in itself: with keys and the agent only, or with the typed secret.
fn authenticating_command_for(
    client: &SshClient,
    target: &SshTarget,
    secret: Option<&str>,
    accept_new_host_key: bool,
) -> Command {
    let mut command = client.command();
    command.args(base_args_for(target, secret.is_none(), accept_new_host_key));
    if let Some(secret) = secret {
        command
            .env("SSH_ASKPASS", &client.askpass)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(ASKPASS_MARKER, "1")
            .env(ASKPASS_SECRET, secret);
        if std::env::var_os("DISPLAY").is_none() {
            command.env("DISPLAY", crate::brand::URL_SCHEME);
        }
    }
    command
}

fn command_for(
    client: &SshClient,
    target: &SshTarget,
    secret: Option<&str>,
    master_socket: Option<&Path>,
    accept_new_host_key: bool,
) -> Command {
    match master_socket {
        Some(socket) => {
            let mut command = client.command();
            command
                .args(base_args_for(target, true, accept_new_host_key))
                .args([
                    "-o".to_string(),
                    "ControlMaster=no".to_string(),
                    "-o".to_string(),
                    format!("ControlPath={}", socket.display()),
                ]);
            command
        }
        None => authenticating_command_for(client, target, secret, accept_new_host_key),
    }
}

fn check_master(client: &SshClient, socket: &Path, host: &str) -> bool {
    client
        .command()
        .args(["-F", "none"])
        .arg("-o")
        .arg(format!("ControlPath={}", socket.display()))
        .args(["-O", "check", "--", host])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn is_bind_conflict(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("address already in use")
        || lower.contains("cannot listen to port")
        || lower.contains("could not request local forwarding")
}

/// Runs one standalone `ssh -N -L` child and waits until OpenSSH itself confirms that the
/// listener bound. A TCP connect to the local port proves nothing while setup can pause: an
/// unrelated local listener could answer it and be published as the forward.
fn spawn_standalone_forward(
    host: &str,
    identity_files: &[String],
    lifetime: &SessionLifetime,
    build: impl FnOnce(&Path) -> Command,
) -> Result<StandaloneForward, BindOrSshError> {
    // Keep readiness in OpenSSH's own diagnostic log, away from stderr where the remote
    // server and helper programs may print arbitrary text.
    let log_dir = tempfile::tempdir().map_err(|error| {
        BindOrSshError::Other(format!(
            "Could not create a private SSH log directory: {error}"
        ))
    })?;
    let log_path = log_dir.path().join("startup.log");
    let child = build(&log_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| BindOrSshError::Other(format!("Could not run ssh: {error}")))?;
    let mut forward = StandaloneForward {
        child,
        log_path,
        _log_dir: log_dir,
    };
    if let Err(error) = wait_for_standalone_forward(&mut forward, host, identity_files, lifetime) {
        let _ = forward.stop();
        return Err(error);
    }
    Ok(forward)
}

fn wait_for_standalone_forward(
    forward: &mut StandaloneForward,
    host: &str,
    identity_files: &[String],
    lifetime: &SessionLifetime,
) -> Result<(), BindOrSshError> {
    let deadline = Instant::now() + CONNECT_WAIT;
    loop {
        if !lifetime.is_active() {
            return Err(BindOrSshError::Other(
                super::port_forwards::UNAVAILABLE_ERROR.to_string(),
            ));
        }
        if !forward.is_open() {
            let log = read_ssh_log(&forward.log_path);
            if is_bind_conflict(&log) {
                return Err(BindOrSshError::BindConflict);
            }
            return Err(BindOrSshError::Other(failure_message(
                host,
                &ssh_log_message(&log),
                identity_files,
            )));
        }
        let log = read_ssh_log(&forward.log_path);
        if ssh_log_confirms_forward(&log) {
            if !lifetime.is_active() {
                return Err(BindOrSshError::Other(
                    super::port_forwards::UNAVAILABLE_ERROR.to_string(),
                ));
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(BindOrSshError::Other(format!(
                "The port forward to {host} did not come up."
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// OpenSSH logs this in `client_loop`, which it enters only after `ssh_init_forwarding`
/// bound every requested `-L` listener under `ExitOnForwardFailure=yes`.
fn ssh_log_confirms_forward(log: &str) -> bool {
    log.lines()
        .any(|line| line.trim_end() == "debug1: Entering interactive session.")
}

fn read_ssh_log(path: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    const LIMIT: u64 = 32 * 1024;
    let mut bytes = Vec::new();
    if let Ok(mut file) = std::fs::File::open(path) {
        if let Ok(metadata) = file.metadata() {
            let start = metadata.len().saturating_sub(LIMIT);
            if file.seek(SeekFrom::Start(start)).is_ok() {
                let _ = file.take(LIMIT).read_to_end(&mut bytes);
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Keeps ssh's error lines for the UI out of `-v` diagnostic noise.
fn ssh_log_message(log: &str) -> String {
    let lines: Vec<&str> = log
        .lines()
        .map(str::trim_end)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with("debug1: ")
                && !line.starts_with("debug2: ")
                && !line.starts_with("debug3: ")
        })
        .collect();
    if lines.is_empty() {
        log.trim().to_string()
    } else {
        lines.join("\n")
    }
}

fn drain_stderr(stream: Option<std::process::ChildStderr>) {
    let Some(stream) = stream else { return };
    let spawned = std::thread::Builder::new()
        .name("ssh-forward-stderr".into())
        .spawn(move || {
            use std::io::{BufRead, BufReader};
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                log::debug!(target: "ssh", "{line}");
            }
        });
    if let Err(error) = spawned {
        log::warn!("Could not drain ssh forward stderr: {error}");
    }
}

fn socket_name(key: &str) -> String {
    use sha2::{Digest, Sha256};
    crate::utils::hex(&Sha256::digest(key.as_bytes())[..8])
}

fn free_local_port() -> Result<u16, String> {
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|error| format!("Could not reserve a local port: {error}"))
}

fn ipv6_loopback_taken(port: u16) -> bool {
    matches!(
        TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, port)),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse
    )
}

pub(crate) fn reserve_local_port(preferred: u16) -> Result<u16, String> {
    if preferred == 0 {
        return Err("Remote port must be between 1 and 65535.".to_string());
    }
    if let Ok(listener) = TcpListener::bind(("127.0.0.1", preferred)) {
        if !ipv6_loopback_taken(preferred) {
            drop(listener);
            return Ok(preferred);
        }
    }
    reserve_ephemeral_port()
}

fn reserve_ephemeral_port() -> Result<u16, String> {
    const ATTEMPTS: usize = 8;
    let mut held = Vec::with_capacity(ATTEMPTS);
    for _ in 0..ATTEMPTS {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|error| format!("Could not reserve a local port: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("Could not read reserved local port: {error}"))?
            .port();
        if !ipv6_loopback_taken(port) {
            drop(listener);
            drop(held);
            return Ok(port);
        }
        held.push(listener);
    }
    held.into_iter()
        .next()
        .and_then(|listener| listener.local_addr().ok())
        .map(|address| address.port())
        .ok_or_else(|| "Could not reserve a local port.".to_string())
}
