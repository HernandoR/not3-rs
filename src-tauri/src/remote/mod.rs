//! Remote environments: the pinned Ferrum installed and started on a Linux or macOS host over SSH,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tunnel_claim: Option<String>,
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

/// Only the main document can claim a tunnel. A reload invalidates even
/// outstanding ensure calls that have not yet finished opening a session.
#[derive(Default)]
struct TunnelClaims {
    document: u64,
    hosts: HashMap<String, String>,
}

struct Connected {
    retained: bool,
    started: std::time::SystemTime,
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
    forward_keys: Mutex<HashMap<String, String>>,
    environment_keys: Mutex<HashMap<String, String>>,
    claims: Mutex<TunnelClaims>,
}

impl SshEnvironments {
    pub fn new(client: Result<SshClient, String>, userdata: PathBuf, artifacts: Artifacts) -> Self {
        Self {
            client,
            userdata,
            artifacts,
            connections: Mutex::new(HashMap::new()),
            forward_keys: Mutex::default(),
            environment_keys: Mutex::new(HashMap::new()),
            claims: Mutex::default(),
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

    fn clear_environment_keys_for(&self, ssh_key: &str) {
        self.forward_keys
            .lock()
            .expect("ssh forward keys lock")
            .retain(|_, key| key != ssh_key);
        self.claims
            .lock()
            .expect("ssh claims lock")
            .hosts
            .retain(|_, key| key != ssh_key);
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

    pub(crate) fn document(&self) -> u64 {
        self.claims.lock().expect("ssh claims lock").document
    }

    pub(crate) fn reload_document(&self) -> Vec<String> {
        let mut claims = self.claims.lock().expect("ssh claims lock");
        claims.document += 1;
        claims.hosts.keys().cloned().collect()
    }

    // Always take the session lock before the claims lock. Never hold the claims
    // lock while waiting for a sign-in, writing credentials or dropping a session.
    fn claim_host(&self, claim: &str) -> Option<String> {
        self.claims
            .lock()
            .expect("ssh claims lock")
            .hosts
            .get(claim)
            .cloned()
    }

    /// Once a catalog write begins it decides ownership, even if the page reloads.
    pub(crate) fn retain_claim(
        &self,
        claim: &str,
        save: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let expired = || "SSH connection expired. Please connect again.".to_string();
        let key = self.claim_host(claim).ok_or_else(expired)?;
        let slot = self.slot(&key);
        let mut connected = slot.lock().expect("ssh connection lock");
        let active = connected.as_mut().ok_or_else(expired)?;
        if self.claim_host(claim).is_none() {
            return Err(expired());
        }
        save()?;
        active.retained = true;
        self.claims
            .lock()
            .expect("ssh claims lock")
            .hosts
            .remove(claim);
        Ok(())
    }

    pub(crate) fn release_claim(&self, claim: &str) -> Option<SessionLifetime> {
        let key = self.claim_host(claim)?;
        let slot = self.slot(&key);
        let mut connected = slot.lock().expect("ssh connection lock");
        let mut claims = self.claims.lock().expect("ssh claims lock");
        claims.hosts.remove(claim)?;
        if connected.as_ref()?.retained || claims.hosts.values().any(|host| host == &key) {
            return None;
        }
        drop(claims);
        self.clear_environment_keys_for(&key);
        Some(connected.take()?.session.lifetime().clone())
    }

    fn bootstrap_for(
        &self,
        connected: &mut Connected,
        key: &str,
        target: &SshTarget,
        document: Option<u64>,
    ) -> Result<SshBootstrap, String> {
        let mut answer = connected.bootstrap.clone();
        answer.target = target_for_ui(&answer.target, target);
        if let Some(document) = document {
            let mut claims = self.claims.lock().expect("ssh claims lock");
            if claims.document != document {
                return Err("SSH connection cancelled by reload.".into());
            }
            let claim = random_hex(16);
            claims.hosts.insert(claim.clone(), key.to_string());
            answer.tunnel_claim = Some(claim);
        } else {
            connected.retained = true;
        }
        Ok(answer)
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
        self.ensure_session(target, issue_pairing, None, hooks)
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
        document: Option<u64>,
        hooks: &EnsureHooks<'_>,
    ) -> Result<(SshBootstrap, Option<SessionLifetime>), (String, Option<SessionLifetime>)> {
        let database_dir =
            install::database_dir_text(target.database_dir.as_deref().unwrap_or_default())
                .map_err(|error| (error, None))?;
        let (resolved, identity_files) = self.resolve(target).map_err(|error| (error, None))?;
        let key = resolved.key();
        let slot = self.slot(&key);
        let mut connected = slot.lock().expect("ssh connection lock");
        if document.is_some_and(|id| id != self.document()) {
            return Err(("SSH connection cancelled by reload.".into(), None));
        }
        if let Some(existing) = connected.as_mut() {
            // Concurrent onboarding attempts can use the same bootstrap credential.
            // A new database folder or an explicit reprovision still runs the launcher.
            // Ferrum accepts its bootstrap credential for one day. Leave a
            // margin and never use a stale credential after a clock change.
            let share = document.is_some()
                && existing.bootstrap.pairing_token.is_some()
                && existing
                    .started
                    .elapsed()
                    .is_ok_and(|age| age < Duration::from_secs(23 * 3600));
            if (!issue_pairing || share)
                && existing.session.is_open()
                && existing.database_dir == database_dir
            {
                if ssh::forward_answers(existing.local_port, FORWARD_CHECK_LIMIT) {
                    let mut answer = self
                        .bootstrap_for(existing, &key, target, document)
                        .map_err(|error| (error, None))?;
                    if !issue_pairing {
                        answer.pairing_token = None;
                    }
                    return Ok((answer, None));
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
        let retained = previous.as_ref().is_some_and(|old| old.retained);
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
            let started = std::time::SystemTime::now();
            let launched = install::launch(
                &session,
                request,
                &LaunchHooks {
                    artifacts: &self.artifacts,
                    download: hooks.download,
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
                tunnel_claim: None,
                remote_port: launched.port,
                remote_server_kind: launched.kind.to_string(),
            };
            Ok(Connected {
                retained,
                started,
                session,
                bootstrap,
                local_port,
                database_dir,
                environment_id: None,
            })
        };
        let mut next = match open_and_launch() {
            Ok(next) => next,
            Err(error) => return Err((error, replaced)),
        };
        let answer = self.bootstrap_for(&mut next, &key, target, document);
        if answer.is_ok() || next.retained {
            self.forward_keys
                .lock()
                .expect("ssh forward keys lock")
                .insert(normalized_base_url(&next.bootstrap.http_base_url), key);
            *connected = Some(next);
        }
        match answer {
            Ok(answer) => Ok((answer, replaced)),
            Err(error) => Err((error, replaced)),
        }
    }

    /// Associates the descriptor's `environmentId` with the connected SSH session whose forwarded
    /// `http_base_url` served it.
    pub fn record_environment_id(&self, http_base_url: &str, environment_id: &str) {
        let environment_id = environment_id.trim();
        if environment_id.is_empty() {
            return;
        }
        let wanted = normalized_base_url(http_base_url);
        // An unrelated session may hold its lock throughout an SSH prompt. Find the
        // owner first, release the index lock, then recheck the URL after locking it.
        let key = self
            .forward_keys
            .lock()
            .expect("ssh forward keys lock")
            .get(&wanted)
            .cloned();
        let Some(key) = key else { return };
        let slot = self.slot(&key);
        let mut guard = slot.lock().expect("ssh connection lock");
        let Some(connected) = guard.as_mut() else {
            return;
        };
        if normalized_base_url(&connected.bootstrap.http_base_url) == wanted
            && connected.session.is_open()
        {
            connected.environment_id = Some(environment_id.to_string());
            self.set_environment_key(environment_id, &key);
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
        self.forward_keys
            .lock()
            .expect("ssh forward keys lock")
            .clear();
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
