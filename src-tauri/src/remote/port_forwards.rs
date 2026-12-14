//! User-requested SSH port forwards (`preview.forwardPort` / `stopPortForward` /
//! `listPortForwards` / `sharesLoopback`). Each active forward owns an `ssh -N -L` child process
//! multiplexed over the SSH environment's session, and stops when stopped, disconnected, or on quit.

use super::SshEnvironments;
use crate::commands::connection_catalog::{CatalogLocality, ConnectionCatalog};
use crate::snapshot::{
    LocalEnvironmentBootstrap, PRIMARY_ENVIRONMENT_ID, WSL_ENVIRONMENT_ID_PREFIX,
};
use serde::Serialize;
use specta::Type;
use std::collections::HashMap;
use std::process::Child;
use std::sync::{Arc, Mutex};

pub const PORT_FORWARDS_EVENT: &str = "preview-port-forwards";

pub const SAME_MACHINE_ERROR: &str =
    "LoopbackTunnelSameMachineError: This environment already shares loopback with this machine.";
pub const UNAVAILABLE_ERROR: &str =
    "LoopbackTunnelUnavailableError: Connect to this SSH environment before forwarding a port.";
pub const UNKNOWN_ENVIRONMENT_ERROR: &str =
    "LoopbackTunnelUnavailableError: This environment can't be reached right now.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DesktopPortForward {
    pub environment_id: String,
    pub remote_port: u16,
    pub local_port: u16,
}

pub trait PortForwardSink {
    fn emit(&self, forwards: Vec<DesktopPortForward>);
}

struct ActiveForward {
    forward: DesktopPortForward,
    ssh_key: String,
    child: Child,
}

type StartingLocks = Mutex<HashMap<(String, u16), Arc<Mutex<()>>>>;

#[derive(Clone, Copy)]
pub struct ForwardContext<'a> {
    pub host_environment_id: Option<&'a str>,
    pub bootstraps: &'a [LocalEnvironmentBootstrap],
    pub ssh: &'a SshEnvironments,
    pub catalog: &'a ConnectionCatalog,
}

#[derive(Default)]
pub struct PortForwards {
    forwards: Mutex<Vec<ActiveForward>>,
    starting: StartingLocks,
    bootstrap_env_ids: Mutex<HashMap<String, String>>,
}

impl PortForwards {
    pub fn cache_bootstrap_environment_id(&self, http_base_url: &str, environment_id: &str) {
        let key = normalized_base_url(http_base_url);
        let environment_id = environment_id.trim();
        if key.is_empty() || environment_id.is_empty() {
            return;
        }
        self.bootstrap_env_ids
            .lock()
            .expect("bootstrap env ids lock")
            .insert(key, environment_id.to_string());
    }

    pub fn uncached_bootstrap_urls(
        &self,
        bootstraps: &[LocalEnvironmentBootstrap],
        include_primary: bool,
    ) -> Vec<String> {
        let cache = self
            .bootstrap_env_ids
            .lock()
            .expect("bootstrap env ids lock");
        bootstraps
            .iter()
            .filter(|entry| {
                entry.id.starts_with(WSL_ENVIRONMENT_ID_PREFIX)
                    || (include_primary && entry.id == PRIMARY_ENVIRONMENT_ID)
            })
            .filter_map(|entry| entry.http_base_url.as_deref())
            .filter(|url| !cache.contains_key(&normalized_base_url(url)))
            .map(str::to_string)
            .collect()
    }

    pub fn matches_local_or_cached(
        &self,
        environment_id: &str,
        host_environment_id: Option<&str>,
        bootstraps: &[LocalEnvironmentBootstrap],
    ) -> bool {
        if host_environment_id == Some(environment_id) {
            return true;
        }
        if environment_id == PRIMARY_ENVIRONMENT_ID
            || environment_id.starts_with(WSL_ENVIRONMENT_ID_PREFIX)
            || bootstraps.iter().any(|entry| entry.id == environment_id)
        {
            return true;
        }
        let cache = self
            .bootstrap_env_ids
            .lock()
            .expect("bootstrap env ids lock");
        bootstraps
            .iter()
            .filter_map(|entry| entry.http_base_url.as_deref())
            .any(|url| {
                cache.get(&normalized_base_url(url)).map(String::as_str) == Some(environment_id)
            })
    }

    pub fn shares_loopback(
        &self,
        environment_id: &str,
        context: ForwardContext<'_>,
    ) -> Result<bool, String> {
        if self.matches_local_or_cached(
            environment_id,
            context.host_environment_id,
            context.bootstraps,
        ) {
            return Ok(true);
        }
        let fallback_targets = context
            .catalog
            .ssh_targets_for_environment(environment_id)
            .unwrap_or_default();
        if context
            .ssh
            .forward_transport_for_environment(environment_id, &fallback_targets)
            .is_some()
        {
            return Ok(false);
        }
        match context.catalog.environment_locality(environment_id)? {
            Some(CatalogLocality::Loopback) => Ok(true),
            Some(CatalogLocality::NonLoopback) => Ok(false),
            None => Err(UNKNOWN_ENVIRONMENT_ERROR.to_string()),
        }
    }

    pub fn forward_port(
        &self,
        environment_id: &str,
        remote_port: u16,
        context: ForwardContext<'_>,
        sink: &impl PortForwardSink,
    ) -> Result<DesktopPortForward, String> {
        if remote_port == 0 {
            return Err("Remote port must be between 1 and 65535.".to_string());
        }
        let op_lock = self.starting_lock(environment_id, remote_port);
        let _op_guard = op_lock.lock().expect("port forward starting lock");

        let mut pruned_on_check;
        let mut stale_child: Option<Child> = None;
        {
            let mut forwards = self.forwards.lock().expect("port forwards lock");
            pruned_on_check = prune_dead(&mut forwards);
            if let Some(index) = forwards.iter().position(|entry| {
                entry.forward.environment_id == environment_id
                    && entry.forward.remote_port == remote_port
            }) {
                let ssh_key = forwards[index].ssh_key.clone();
                if context.ssh.is_session_connected(&ssh_key, environment_id) {
                    let existing = forwards[index].forward.clone();
                    let snapshot = pruned_on_check.then(|| collect_forwards(&forwards));
                    drop(forwards);
                    if let Some(snapshot) = snapshot {
                        sink.emit(snapshot);
                    }
                    return Ok(existing);
                }
                stale_child = Some(forwards.remove(index).child);
                pruned_on_check = true;
            }
        }
        if let Some(child) = stale_child {
            stop_child(child);
        }

        let maybe_emit_pruned = |pruned: bool| {
            if pruned {
                let snapshot = {
                    let forwards = self.forwards.lock().expect("port forwards lock");
                    collect_forwards(&forwards)
                };
                sink.emit(snapshot);
            }
        };

        match self.shares_loopback(environment_id, context) {
            Ok(true) => {
                maybe_emit_pruned(pruned_on_check);
                return Err(SAME_MACHINE_ERROR.to_string());
            }
            Ok(false) => {}
            Err(error) => {
                maybe_emit_pruned(pruned_on_check);
                return Err(error);
            }
        }

        let fallback_targets = context
            .catalog
            .ssh_targets_for_environment(environment_id)
            .unwrap_or_default();
        let Some((ssh_key, transport)) = context
            .ssh
            .forward_transport_for_environment(environment_id, &fallback_targets)
        else {
            maybe_emit_pruned(pruned_on_check);
            return Err(UNAVAILABLE_ERROR.to_string());
        };

        let (local_port, child) = match transport.spawn_port_forward(remote_port) {
            Ok(spawned) => spawned,
            Err(error) => {
                maybe_emit_pruned(pruned_on_check);
                return Err(error);
            }
        };

        let forward = DesktopPortForward {
            environment_id: environment_id.to_string(),
            remote_port,
            local_port,
        };
        let mut rejected_child: Option<Child> = None;
        let snapshot = {
            let mut forwards = self.forwards.lock().expect("port forwards lock");
            let dead = prune_dead(&mut forwards);
            if !context.ssh.is_session_connected(&ssh_key, environment_id) {
                rejected_child = Some(child);
                (pruned_on_check || dead).then(|| collect_forwards(&forwards))
            } else {
                forwards.push(ActiveForward {
                    forward: forward.clone(),
                    ssh_key,
                    child,
                });
                Some(collect_forwards(&forwards))
            }
        };

        if let Some(child) = rejected_child {
            stop_child(child);
            if let Some(snapshot) = snapshot {
                sink.emit(snapshot);
            }
            return Err(UNAVAILABLE_ERROR.to_string());
        }

        if let Some(snapshot) = snapshot {
            sink.emit(snapshot);
        }
        Ok(forward)
    }

    pub fn stop_port_forward(
        &self,
        environment_id: &str,
        remote_port: u16,
        sink: &impl PortForwardSink,
    ) -> Result<(), String> {
        let mut removed_child = None;
        let snapshot = {
            let mut forwards = self.forwards.lock().expect("port forwards lock");
            let pruned = prune_dead(&mut forwards);
            if let Some(index) = forwards.iter().position(|entry| {
                entry.forward.environment_id == environment_id
                    && entry.forward.remote_port == remote_port
            }) {
                removed_child = Some(forwards.remove(index).child);
            }
            (pruned || removed_child.is_some()).then(|| collect_forwards(&forwards))
        };
        if let Some(child) = removed_child {
            stop_child(child);
        }
        if let Some(snapshot) = snapshot {
            sink.emit(snapshot);
        }
        Ok(())
    }

    pub fn list_port_forwards(
        &self,
        sink: Option<&impl PortForwardSink>,
    ) -> Vec<DesktopPortForward> {
        let (list, pruned) = {
            let mut forwards = self.forwards.lock().expect("port forwards lock");
            let pruned = prune_dead(&mut forwards);
            (collect_forwards(&forwards), pruned)
        };
        if pruned {
            if let Some(sink) = sink {
                sink.emit(list.clone());
            }
        }
        list
    }

    pub fn stop_for_ssh(
        &self,
        ssh_key: &str,
        environment_id: Option<&str>,
        sink: &impl PortForwardSink,
    ) {
        let mut removed = Vec::new();
        let snapshot = {
            let mut forwards = self.forwards.lock().expect("port forwards lock");
            let pruned = prune_dead(&mut forwards);
            let mut index = 0;
            while index < forwards.len() {
                let matches = forwards[index].ssh_key == ssh_key
                    || environment_id
                        .is_some_and(|id| forwards[index].forward.environment_id == id);
                if matches {
                    removed.push(forwards.remove(index).child);
                } else {
                    index += 1;
                }
            }
            (pruned || !removed.is_empty()).then(|| collect_forwards(&forwards))
        };
        for child in removed {
            stop_child(child);
        }
        if let Some(snapshot) = snapshot {
            sink.emit(snapshot);
        }
    }

    pub fn close_all(&self) {
        let removed: Vec<ActiveForward> = {
            let mut forwards = self.forwards.lock().expect("port forwards lock");
            std::mem::take(&mut *forwards)
        };
        for entry in removed {
            stop_child(entry.child);
        }
    }

    fn starting_lock(&self, environment_id: &str, remote_port: u16) -> Arc<Mutex<()>> {
        let mut starting = self
            .starting
            .lock()
            .expect("port forward starting map lock");
        Arc::clone(
            starting
                .entry((environment_id.to_string(), remote_port))
                .or_default(),
        )
    }
}

impl Drop for PortForwards {
    fn drop(&mut self) {
        self.close_all();
    }
}

fn normalized_base_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn prune_dead(forwards: &mut Vec<ActiveForward>) -> bool {
    let before = forwards.len();
    forwards.retain_mut(|entry| matches!(entry.child.try_wait(), Ok(None)));
    forwards.len() != before
}

fn collect_forwards(forwards: &[ActiveForward]) -> Vec<DesktopPortForward> {
    forwards.iter().map(|entry| entry.forward.clone()).collect()
}

fn stop_child(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}
