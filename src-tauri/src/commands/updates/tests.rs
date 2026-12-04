use super::*;
use crate::commands::local_environment::{LocalEnvironment, LocalServer};
use crate::commands::window::local_auth::{ExchangeError, LocalEnvironmentAuth};
use crate::home::PINNED_MIGRATION;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<&'static str>>>;

struct FakeUpdate {
    version: String,
    ferrum_migration: Option<u32>,
    log: Log,
}

impl PendingUpdate for FakeUpdate {
    fn version(&self) -> &str {
        &self.version
    }

    fn ferrum_migration(&self) -> Option<u32> {
        self.ferrum_migration
    }

    fn install(&self, _bytes: &[u8]) -> Result<(), String> {
        self.log.lock().unwrap().push("install");
        Ok(())
    }
}

struct FakeServer(Log);

impl LocalServer for FakeServer {
    fn stop(self: Box<Self>) {
        self.0.lock().unwrap().push("stop sidecar");
    }
}

fn update(log: &Log, ferrum_migration: Option<u32>) -> FakeUpdate {
    FakeUpdate {
        version: "0.2.0".to_string(),
        ferrum_migration,
        log: Arc::clone(log),
    }
}

fn updates() -> Updates<FakeUpdate> {
    Updates::new("0.1.0", Ok(()))
}

fn ready_environment(log: &Log) -> LocalEnvironment {
    let auth = LocalEnvironmentAuth::new(|_, _| {
        Box::pin(async { Err(ExchangeError::Fatal("unused".into())) })
    });
    let environment = LocalEnvironment::new(PathBuf::from("/unused"), auth);
    environment.running(Box::new(FakeServer(Arc::clone(log))));
    environment
}

#[test]
fn install_stops_the_sidecar_before_the_update_installs() {
    let log = Log::default();
    let environment = ready_environment(&log);
    let updates = updates();
    let checked = updates.finish_check(Ok(Some(update(&log, Some(PINNED_MIGRATION)))), "now");
    assert_eq!(checked.state.status, UpdateStatus::Available);
    updates.begin_download().expect("an update to download");
    updates.finish_download(Ok(vec![1, 2, 3]));

    let result = updates.install(
        Some("0.2.0"),
        || environment.stop(),
        || log.lock().unwrap().push("restart sidecar"),
    );

    assert!(result.accepted && result.completed);
    assert_eq!(*log.lock().unwrap(), ["stop sidecar", "install"]);
}

#[test]
fn refuses_an_update_whose_ferrum_migration_is_past_the_pinned_ledger() {
    let log = Log::default();
    let updates = updates();
    let newer = PINNED_MIGRATION + 2;

    let checked = updates.finish_check(Ok(Some(update(&log, Some(newer)))), "now");

    assert!(checked.checked);
    assert_eq!(checked.state.status, UpdateStatus::Error);
    assert_eq!(checked.state.available_version, None);
    let message = checked.state.message.expect("the refusal is reported");
    assert!(message.contains("0.2.0"), "{message}");
    assert!(message.contains(&newer.to_string()), "{message}");
    assert!(message.contains(&PINNED_MIGRATION.to_string()), "{message}");
    assert!(updates.begin_download().is_err());
}

#[test]
fn the_release_workflow_writes_the_migration_field_the_check_reads() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/release.yml");
    let workflow = std::fs::read_to_string(path).expect("read release.yml");
    assert!(
        workflow.contains(&format!(".{FERRUM_MIGRATION_FIELD} = $migration")),
        "release.yml no longer writes {FERRUM_MIGRATION_FIELD} into latest.json"
    );
}
