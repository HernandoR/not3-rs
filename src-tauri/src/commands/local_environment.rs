//! The local environment group: whether the shell runs its own Ferrum server, and the id that
//! server records for this machine.

use crate::commands::server_exposure::ServerExposure;
use crate::commands::window::local_auth::LocalEnvironmentAuth;
use crate::sidecar::{Sidecar, SidecarState};
use crate::snapshot::{BridgeSnapshot, SnapshotState};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};

/// A started local server; stopping it waits until it has exited.
pub trait LocalServer: Send {
    fn stop(self: Box<Self>);
}

pub struct LocalEnvironment {
    server: Mutex<Option<Box<dyn LocalServer>>>,
    pub auth: LocalEnvironmentAuth,
    userdata: PathBuf,
}

impl LocalEnvironment {
    pub fn new(userdata: PathBuf, auth: LocalEnvironmentAuth) -> Self {
        Self {
            server: Mutex::new(None),
            auth,
            userdata,
        }
    }

    pub fn running(&self, server: Box<dyn LocalServer>) {
        *self.server.lock().expect("local server lock") = Some(server);
    }

    /// Turns the local server on or off; the snapshot to publish when it changed.
    pub fn set_enabled(
        &self,
        enabled: bool,
        snapshot: &SnapshotState,
        start: impl FnOnce() -> Option<Box<dyn LocalServer>>,
    ) -> Option<BridgeSnapshot> {
        if enabled {
            let mut server = self.server.lock().expect("local server lock");
            if server.is_none() {
                *server = start();
            }
            drop(server);
            return snapshot.apply(|snapshot| snapshot.local_environment_enabled = true);
        }
        self.stop();
        snapshot.apply(|snapshot| {
            snapshot.local_environment_enabled = false;
            snapshot.apply_local_server(SidecarState::Stopped, "");
        })
    }

    /// Stops the server, if one runs, and waits for it.
    pub fn stop(&self) {
        let running = self.server.lock().expect("local server lock").take();
        if let Some(running) = running {
            running.stop();
        }
    }

    /// The id the local server records in the data folder, shared with any other app on it.
    pub fn host_environment_id(&self) -> Option<String> {
        let contents = std::fs::read_to_string(self.userdata.join("environment-id")).ok()?;
        let id = contents.trim();
        (!id.is_empty()).then(|| id.to_string())
    }
}

/// Starts Ferrum on the data folder. Each state reaches the webview through the snapshot, and
/// each new server process drops the bearer token the previous one issued.
pub fn start_sidecar(app: &AppHandle) -> Option<Box<dyn LocalServer>> {
    let binary = match crate::sidecar::bundled_binary() {
        Ok(binary) => binary,
        Err(error) => {
            log::error!("Could not find the bundled Ferrum: {error}");
            return None;
        }
    };
    let home = app
        .path()
        .home_dir()
        .ok()?
        .join(crate::brand::HOME_DIR_NAME);
    let mut config = crate::sidecar::SidecarConfig::new(binary, home);
    app.state::<ServerExposure>().configure_sidecar(&mut config);
    let token = config.bootstrap_token.clone();
    let handle = app.clone();
    let sidecar = Sidecar::start(config, move |state| {
        match state {
            SidecarState::Blocked { .. } | SidecarState::Failed { .. } => {
                log::error!("Ferrum sidecar: {state:?}")
            }
            _ => log::info!("Ferrum sidecar: {state:?}"),
        }
        if matches!(state, SidecarState::Starting { .. }) {
            handle.state::<LocalEnvironment>().auth.server_restarted();
        }
        handle.state::<SnapshotState>().update(&handle, |snapshot| {
            snapshot.apply_local_server(state.clone(), &token)
        });
    });
    Some(Box::new(sidecar))
}

#[tauri::command]
#[specta::specta]
pub async fn set_local_environment_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let environment = app.state::<LocalEnvironment>();
        let changed = environment.set_enabled(enabled, &app.state::<SnapshotState>(), || {
            start_sidecar(&app)
        });
        if let Some(changed) = changed {
            crate::snapshot::publish(&app, changed);
        }
        crate::commands::wsl::reconcile_in_background(&app);
        app.state::<ServerExposure>()
            .set_local_environment_enabled(enabled)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn get_host_environment_id(
    environment: State<'_, LocalEnvironment>,
) -> Result<Option<String>, String> {
    Ok(environment.host_environment_id())
}

#[tauri::command]
#[specta::specta]
pub async fn get_database_migration_progress(
    environment: State<'_, LocalEnvironment>,
    snapshot: State<'_, SnapshotState>,
) -> Result<Option<crate::home::MigrationProgress>, String> {
    let pending = || {
        snapshot.read(|s| match s.local_server {
            SidecarState::Starting { migration_from, .. } => migration_from,
            _ => None,
        })
    };
    let Some(from) = pending() else {
        return Ok(None);
    };
    let userdata = environment.userdata.clone();
    let progress =
        super::blocking(move || Ok(crate::home::migration_progress(&userdata, from))).await?;
    Ok(progress.filter(|_| pending() == Some(from)))
}

impl LocalServer for Sidecar {
    fn stop(self: Box<Self>) {
        Sidecar::stop(*self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::window::local_auth::ExchangeError;
    use crate::snapshot::{AppBranding, PRIMARY_ENVIRONMENT_ID};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    struct FakeServer(Arc<AtomicBool>);

    impl LocalServer for FakeServer {
        fn stop(self: Box<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn disabling_stops_the_server_and_the_snapshot_reports_it() {
        let auth = LocalEnvironmentAuth::new(|_, _| {
            Box::pin(async { Err(ExchangeError::Fatal("unused".into())) })
        });
        let environment = LocalEnvironment::new(PathBuf::from("/unused"), auth);
        let stopped = Arc::new(AtomicBool::new(false));
        environment.running(Box::new(FakeServer(Arc::clone(&stopped))));
        let snapshot = SnapshotState::new(BridgeSnapshot::new(AppBranding::for_build(true)));
        snapshot.apply(|s| s.apply_local_server(SidecarState::Ready { port: 3773 }, "token"));

        let published = environment.set_enabled(false, &snapshot, || {
            panic!("disabling never starts a server")
        });

        assert!(stopped.load(Ordering::SeqCst));
        let published = published.expect("the snapshot changed");
        assert!(!published.local_environment_enabled);
        assert!(published.bootstrap(PRIMARY_ENVIRONMENT_ID).is_none());
        assert_eq!(published.local_server, SidecarState::Stopped);
        assert_eq!(snapshot.get(), published);
    }
}
