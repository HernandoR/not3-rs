//! User-requested SSH port forwards (`preview.forwardPort` / `stopPortForward` /
//! `listPortForwards` / `sharesLoopback`). Each active forward owns an OpenSSH listener
//! and releases it on stop, disconnect, or quit.

use super::ssh::{ForwardListener, SessionLifetime};
use super::SshEnvironments;
use crate::commands::connection_catalog::{CatalogLocality, ConnectionCatalog};
use crate::snapshot::{
    LocalEnvironmentBootstrap, PRIMARY_ENVIRONMENT_ID, WSL_ENVIRONMENT_ID_PREFIX,
};
use serde::Serialize;
use specta::Type;
use std::collections::HashMap;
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
    lifetime: SessionLifetime,
    listener: ForwardListener,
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

        {
            let mut forwards = self.forwards.lock().expect("port forwards lock");
            let mut changed = prune_dead(&mut forwards);
            if let Some(index) = forwards.iter().position(|entry| {
                entry.forward.environment_id == environment_id
                    && entry.forward.remote_port == remote_port
            }) {
                let existing = &forwards[index];
                if let Some(forward) = context.ssh.with_forward_session(
                    &existing.ssh_key,
                    environment_id,
                    &existing.lifetime,
                    || existing.forward.clone(),
                ) {
                    emit_if_changed(&forwards, changed, sink);
                    return Ok(forward);
                }
                drop(forwards.remove(index));
                changed = true;
            }
            emit_if_changed(&forwards, changed, sink);
        }

        if self.shares_loopback(environment_id, context)? {
            return Err(SAME_MACHINE_ERROR.to_string());
        }

        let fallback_targets = context
            .catalog
            .ssh_targets_for_environment(environment_id)
            .unwrap_or_default();
        let Some((ssh_key, transport)) = context
            .ssh
            .forward_transport_for_environment(environment_id, &fallback_targets)
        else {
            return Err(UNAVAILABLE_ERROR.to_string());
        };

        let (local_port, mut listener) = transport.open_port_forward(remote_port)?;
        let lifetime = transport.lifetime.clone();

        let forward = DesktopPortForward {
            environment_id: environment_id.to_string(),
            remote_port,
            local_port,
        };
        let mut forwards = self.forwards.lock().expect("port forwards lock");
        let pruned = prune_dead(&mut forwards);
        let published =
            context
                .ssh
                .with_forward_session(&ssh_key, environment_id, &lifetime, || {
                    if !listener.is_open() {
                        return false;
                    }
                    forwards.push(ActiveForward {
                        forward: forward.clone(),
                        ssh_key: ssh_key.clone(),
                        lifetime: lifetime.clone(),
                        listener,
                    });
                    sink.emit(collect_forwards(&forwards));
                    true
                });
        if published != Some(true) {
            emit_if_changed(&forwards, pruned, sink);
            return Err(UNAVAILABLE_ERROR.to_string());
        }
        Ok(forward)
    }

    pub fn stop_port_forward(
        &self,
        environment_id: &str,
        remote_port: u16,
        sink: &impl PortForwardSink,
    ) -> Result<(), String> {
        // If a start is still opening its listener, stop it after it registers.
        let op_lock = self.starting_lock(environment_id, remote_port);
        let _op_guard = op_lock.lock().expect("port forward starting lock");
        let mut forwards = self.forwards.lock().expect("port forwards lock");
        let mut changed = prune_dead(&mut forwards);
        if let Some(index) = forwards.iter().position(|entry| {
            entry.forward.environment_id == environment_id
                && entry.forward.remote_port == remote_port
        }) {
            if let Err(error) = forwards[index].listener.close() {
                emit_if_changed(&forwards, changed, sink);
                return Err(error);
            }
            drop(forwards.remove(index));
            changed = true;
        }
        emit_if_changed(&forwards, changed, sink);
        Ok(())
    }

    pub fn list_port_forwards(
        &self,
        sink: Option<&impl PortForwardSink>,
    ) -> Vec<DesktopPortForward> {
        let mut forwards = self.forwards.lock().expect("port forwards lock");
        let pruned = prune_dead(&mut forwards);
        let list = collect_forwards(&forwards);
        if pruned {
            if let Some(sink) = sink {
                sink.emit(list.clone());
            }
        }
        list
    }

    pub(crate) fn stop_for_ssh(&self, lifetime: &SessionLifetime, sink: &impl PortForwardSink) {
        let mut forwards = self.forwards.lock().expect("port forwards lock");
        let pruned = prune_dead(&mut forwards);
        let before = forwards.len();
        forwards.retain(|entry| !entry.lifetime.is_same(lifetime));
        emit_if_changed(&forwards, pruned || forwards.len() != before, sink);
    }

    pub fn close_all(&self) {
        let removed: Vec<ActiveForward> = {
            let mut forwards = self.forwards.lock().expect("port forwards lock");
            std::mem::take(&mut *forwards)
        };
        drop(removed);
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
    forwards.retain_mut(|entry| entry.lifetime.is_active() && entry.listener.is_open());
    forwards.len() != before
}

fn collect_forwards(forwards: &[ActiveForward]) -> Vec<DesktopPortForward> {
    forwards.iter().map(|entry| entry.forward.clone()).collect()
}

// Publish while holding the registry lock so observers never see snapshots in reverse order.
fn emit_if_changed(forwards: &[ActiveForward], changed: bool, sink: &impl PortForwardSink) {
    if changed {
        sink.emit(collect_forwards(forwards));
    }
}
