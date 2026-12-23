//! Remote environments: the pinned Ferrum installed and started on a Linux host over SSH,
//! reached through a local port forward, or inside a WSL2 distro.

pub mod artifacts;
pub mod install;
pub mod port_forwards;
pub mod ssh;
// Both test harnesses use Unix permissions and shell scripts to fake remote hosts.
#[cfg(all(test, unix))]
mod tests;
pub mod wsl;
#[cfg(all(test, unix))]
mod wsl_tests;

use crate::utils::random_hex;
use artifacts::{Artifacts, Download};
use install::{LaunchHooks, LaunchRequest};
use serde::Serialize;
use specta::Type;
use ssh::{
    ForwardTransport, HostKeyPrompt, Prompt, Session, SessionLifetime, SshClient, SshTarget,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// This install's id, which the launcher records beside each server it starts. It has to
/// outlive restarts and updates, so it is kept in `tauri-ssh-launcher-id`.
pub fn launcher_id(userdata: &std::path::Path) -> Result<String, String> {
    let path = userdata.join("tauri-ssh-launcher-id");
    match std::fs::read_to_string(&path) {
        Ok(stored) if is_launcher_id(stored.trim()) => return Ok(stored.trim().to_string()),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("read {}: {error}", path.display()))
        }
        _ => {}
    }
    let id = random_hex(16);
    std::fs::create_dir_all(userdata)
        .and_then(|()| crate::home::write_atomic(&path, format!("{id}\n").as_bytes()))
        .map_err(|error| format!("write {}: {error}", path.display()))?;
    Ok(id)
}

fn is_launcher_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// What `ensureSshEnvironment` returns (`DesktopSshEnvironmentBootstrap`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SshBootstrap {
    pub target: SshTarget,
    pub http_base_url: String,
    pub ws_base_url: String,
    pub pairing_token: Option<String>,
    pub remote_port: u16,
    pub remote_server_kind: String,
}

/// What a connect needs from the app.
pub struct EnsureHooks<'a> {
    pub prompt: Prompt<'a>,
    pub trust_host_key: HostKeyPrompt<'a>,
    pub confirm_stop_electron: &'a dyn Fn(&str) -> bool,
    pub download: Download<'a>,
    /// Told the host and the path of a database backup the launcher took there.
    pub backup_taken: &'a dyn Fn(&str, &str),
}

struct Connected {
    session: Session,
    bootstrap: SshBootstrap,
    /// The loopback port here that forwards to the server.
    local_port: u16,
    /// The database folder the launcher started or kept the server with.
    database_dir: Option<String>,
    /// Remote environment id observed from `/.well-known/t3/environment`.
    environment_id: Option<String>,
}

/// How long a saved forward has to answer before `ensure` signs in again. The UI's own
/// request through a dead forward waits 10 s, then retries with a growing delay.
const FORWARD_CHECK_LIMIT: Duration = Duration::from_millis(2_500);

/// The SSH environments this app is connected to, one session and forward per host.
pub struct SshEnvironments {
    client: Result<SshClient, String>,
    userdata: PathBuf,
    artifacts: Artifacts,
    connections: Mutex<HashMap<String, Arc<Mutex<Option<Connected>>>>>,
    environment_keys: Mutex<HashMap<String, String>>,
}

impl SshEnvironments {
    pub fn new(client: Result<SshClient, String>, userdata: PathBuf, artifacts: Artifacts) -> Self {
        Self {
            client,
            userdata,
            artifacts,
            connections: Mutex::new(HashMap::new()),
            environment_keys: Mutex::new(HashMap::new()),
        }
    }

    pub fn client(&self) -> Result<&SshClient, String> {
        self.client.as_ref().map_err(Clone::clone)
    }

    /// The target with what `ssh -G` resolves, keeping the user's explicit user and port.
    fn resolve(&self, target: &SshTarget) -> Result<(SshTarget, Vec<String>), String> {
        let alias = if target.alias.trim().is_empty() {
            &target.hostname
        } else {
            &target.alias
        };
        let resolved = self.client()?.resolve(alias);
        let mut merged = resolved.target;
        if target.username.is_some() {
            merged.username.clone_from(&target.username);
        }
        if target.port.is_some() {
            merged.port = target.port;
        }
        merged.host_key_policy = target.host_key_policy;
        Ok((merged, resolved.identity_files))
    }

    fn slot(&self, key: &str) -> Arc<Mutex<Option<Connected>>> {
        let mut connections = self.connections.lock().expect("ssh connections lock");
        Arc::clone(connections.entry(key.to_string()).or_default())
    }

    fn all_slots(&self) -> Vec<(String, Arc<Mutex<Option<Connected>>>)> {
        let connections = self.connections.lock().expect("ssh connections lock");
        connections
            .iter()
            .map(|(key, slot)| (key.clone(), Arc::clone(slot)))
            .collect()
    }

    fn clear_environment_keys_for(&self, ssh_key: &str) {
        self.environment_keys
            .lock()
            .expect("ssh environment keys lock")
            .retain(|_, mapped_key| mapped_key != ssh_key);
    }

    fn set_environment_key(&self, environment_id: &str, ssh_key: &str) {
        let mut keys = self
            .environment_keys
            .lock()
            .expect("ssh environment keys lock");
        keys.retain(|_, mapped_key| mapped_key != ssh_key);
        keys.insert(environment_id.to_string(), ssh_key.to_string());
    }

    /// Installs or reuses the pinned Ferrum on the host and forwards a local port to it. With
    /// `issue_pairing`, the UI holds no session, so the server must accept a fresh token.
    #[cfg(test)]
    pub fn ensure(
        &self,
        target: &SshTarget,
        issue_pairing: bool,
        hooks: &EnsureHooks<'_>,
    ) -> Result<SshBootstrap, String> {
        self.ensure_session(target, issue_pairing, hooks)
            .map(|(bootstrap, _)| bootstrap)
            .map_err(|(error, _)| error)
    }

    /// Same as [`Self::ensure`], also returning the lifetime of any previous SSH session
    /// that was replaced (whether the new connect succeeded or failed) so callers can drop
    /// its port forwards after releasing the session lock.
    pub(crate) fn ensure_session(
        &self,
        target: &SshTarget,
        issue_pairing: bool,
        hooks: &EnsureHooks<'_>,
    ) -> Result<(SshBootstrap, Option<SessionLifetime>), (String, Option<SessionLifetime>)> {
        let database_dir =
            install::database_dir_text(target.database_dir.as_deref().unwrap_or_default())
                .map_err(|error| (error, None))?;
        let (resolved, identity_files) = self.resolve(target).map_err(|error| (error, None))?;
        let key = resolved.key();
        let slot = self.slot(&key);
        let mut connected = slot.lock().expect("ssh connection lock");
        if let Some(existing) = connected.as_mut() {
            // A new database folder takes a launcher run: it restarts the server with it.
            if !issue_pairing && existing.session.is_open() && existing.database_dir == database_dir
            {
                if ssh::forward_answers(existing.local_port, FORWARD_CHECK_LIMIT) {
                    return Ok((
                        SshBootstrap {
                            target: target_for_ui(&existing.bootstrap.target, target),
                            ..existing.bootstrap.clone()
                        },
                        None,
                    ));
                }
                // The ssh process runs, but its connection died (sleep, a network change).
                log::warn!(
                    "The SSH forward to {} stopped answering; signing in again.",
                    existing.session.host()
                );
            }
        }
        let previous = connected.take();
        let replaced = previous
            .as_ref()
            .map(|previous| previous.session.lifetime().clone());
        if previous.is_some() {
            self.clear_environment_keys_for(&key);
        }
        let secret = previous.and_then(|previous| previous.session.secret.clone());
        let open_and_launch = || -> Result<Connected, String> {
            let client = self.client()?;
            let mut session = client.open(
                &resolved,
                identity_files,
                secret,
                hooks.prompt,
                hooks.trust_host_key,
            )?;
            let pin = &self.artifacts.pin;
            let request = LaunchRequest {
                home: format!("\"$HOME/{}\"", crate::brand::HOME_DIR_NAME),
                commit: pin.commit.clone(),
                launcher_id: launcher_id(&self.userdata)?,
                migration: crate::home::PINNED_MIGRATION,
                migrate: crate::home::PINNED_MIGRATES_FROM.is_some(),
                bootstrap_token: random_hex(32),
                needs_pairing: issue_pairing,
                stop_electron: false,
                sha256: None,
                database_dir: database_dir.clone(),
            };
            let binary_for = |arch: &str| self.artifacts.binary_for(arch, hooks.download);
            let launched = install::launch(
                &session,
                request,
                &LaunchHooks {
                    binary_for: &binary_for,
                    confirm_stop_electron: hooks.confirm_stop_electron,
                },
            )?;
            if let Some(backup) = &launched.backup {
                (hooks.backup_taken)(session.host(), backup);
            }
            let local_port = session.forward(launched.port)?;
            let bootstrap = SshBootstrap {
                target: resolved,
                http_base_url: format!("http://127.0.0.1:{local_port}/"),
                ws_base_url: format!("ws://127.0.0.1:{local_port}/"),
                pairing_token: launched.bootstrap_token.filter(|_| issue_pairing),
                remote_port: launched.port,
                remote_server_kind: launched.kind.to_string(),
            };
            Ok(Connected {
                session,
                bootstrap,
                local_port,
                database_dir,
                environment_id: None,
            })
        };
        let next = match open_and_launch() {
            Ok(next) => next,
            Err(error) => return Err((error, replaced)),
        };
        let answer = SshBootstrap {
            target: target_for_ui(&next.bootstrap.target, target),
            ..next.bootstrap.clone()
        };
        *connected = Some(next);
        Ok((answer, replaced))
    }

    /// Associates the descriptor's `environmentId` with the connected SSH session whose forwarded
    /// `http_base_url` served it.
    pub fn record_environment_id(&self, http_base_url: &str, environment_id: &str) {
        let environment_id = environment_id.trim();
        if environment_id.is_empty() {
            return;
        }
        let wanted = normalized_base_url(http_base_url);
        if wanted.is_empty() {
            return;
        }
        for (key, slot) in self.all_slots() {
            let mut guard = slot.lock().expect("ssh connection lock");
            let Some(connected) = guard.as_mut() else {
                continue;
            };
            if normalized_base_url(&connected.bootstrap.http_base_url) == wanted
                && connected.session.is_open()
            {
                connected.environment_id = Some(environment_id.to_string());
                self.set_environment_key(environment_id, &key);
                return;
            }
        }
    }

    /// Looks up the active SSH session for `environment_id` (via observed descriptor mapping,
    /// falling back to saved catalog SSH targets whose open session matches).
    pub fn forward_transport_for_environment(
        &self,
        environment_id: &str,
        fallback_targets: &[SshTarget],
    ) -> Option<(String, ForwardTransport)> {
        let mapped_key = self
            .environment_keys
            .lock()
            .expect("ssh environment keys lock")
            .get(environment_id)
            .cloned();
        if let Some(key) = mapped_key {
            if let Some(transport) = self.transport_from_slot(&key, environment_id, false) {
                return Some((key, transport));
            }
        }
        for target in fallback_targets {
            let Ok((resolved, _)) = self.resolve(target) else {
                continue;
            };
            let key = resolved.key();
            if let Some(transport) = self.transport_from_slot(&key, environment_id, true) {
                return Some((key, transport));
            }
        }
        None
    }

    fn transport_from_slot(
        &self,
        key: &str,
        environment_id: &str,
        record_if_matched: bool,
    ) -> Option<ForwardTransport> {
        let slot = self.slot(key);
        let mut guard = slot.lock().expect("ssh connection lock");
        let connected = guard.as_mut()?;
        if !connected.session.is_open() {
            *guard = None;
            self.clear_environment_keys_for(key);
            return None;
        }
        if !connected
            .environment_id
            .as_deref()
            .is_none_or(|id| id == environment_id)
        {
            return None;
        }
        let transport = connected.session.forward_transport()?;
        if record_if_matched && connected.environment_id.is_none() {
            connected.environment_id = Some(environment_id.to_string());
            self.set_environment_key(environment_id, key);
        }
        Some(transport)
    }

    /// Runs `publish` while holding the session lock and confirming that `lifetime` is the
    /// connected generation for `environment_id`. Registration and cleanup stay on the exact
    /// SSH session that authorized a listener, even across a reconnect.
    pub(crate) fn with_forward_session<T>(
        &self,
        ssh_key: &str,
        environment_id: &str,
        lifetime: &SessionLifetime,
        publish: impl FnOnce() -> T,
    ) -> Option<T> {
        let slot = self.slot(ssh_key);
        let mut guard = slot.lock().expect("ssh connection lock");
        let connected = guard.as_mut()?;
        if !connected.session.is_open() {
            *guard = None;
            self.clear_environment_keys_for(ssh_key);
            return None;
        }
        if !connected.session.lifetime().is_same(lifetime)
            || !connected
                .environment_id
                .as_deref()
                .is_none_or(|id| id == environment_id)
        {
            return None;
        }
        Some(publish())
    }

    pub(crate) fn disconnect_session(
        &self,
        target: &SshTarget,
    ) -> Result<Option<SessionLifetime>, String> {
        let (resolved, _) = self.resolve(target)?;
        let key = resolved.key();
        let slot = self.slot(&key);
        let mut connected = slot.lock().expect("ssh connection lock");
        let removed = connected
            .take()
            .map(|entry| entry.session.lifetime().clone());
        self.clear_environment_keys_for(&key);
        Ok(removed)
    }

    pub fn close_all(&self) {
        let slots: Vec<_> = self
            .connections
            .lock()
            .expect("ssh connections lock")
            .drain()
            .map(|(_, slot)| slot)
            .collect();
        self.environment_keys
            .lock()
            .expect("ssh environment keys lock")
            .clear();
        for slot in slots {
            slot.lock().expect("ssh connection lock").take();
        }
    }
}

fn normalized_base_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

/// The UI saves the returned target; a port `ssh -G` resolved would pin the alias's current one.
/// A reused connection may predate a policy or database folder change, so the requested ones win.
fn target_for_ui(resolved: &SshTarget, requested: &SshTarget) -> SshTarget {
    SshTarget {
        port: requested.port,
        host_key_policy: requested.host_key_policy,
        database_dir: requested.database_dir.clone(),
        ..resolved.clone()
    }
}
