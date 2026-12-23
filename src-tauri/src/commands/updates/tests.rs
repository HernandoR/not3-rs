use super::*;
use crate::commands::local_environment::{LocalEnvironment, LocalServer};
use crate::commands::window::local_auth::{ExchangeError, LocalEnvironmentAuth};
use crate::home::PINNED_MIGRATION;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<&'static str>>>;

struct FakeUpdate {
    summary: Option<serde_json::Value>,
    version: String,
    ferrum_migration: Option<u32>,
    ferrum_database_migration: Option<u32>,
    log: Log,
}

impl PendingUpdate for FakeUpdate {
    fn version(&self) -> &str {
        &self.version
    }

    fn release_summary(&self) -> Option<&serde_json::Value> {
        self.summary.as_ref()
    }

    fn ferrum_migration(&self) -> Option<u32> {
        self.ferrum_migration
    }

    fn ferrum_database_migration(&self) -> Option<u32> {
        self.ferrum_database_migration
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
        summary: None,
        ferrum_migration,
        ferrum_database_migration: None,
        log: Arc::clone(log),
    }
}

fn migrating_update(log: &Log, from: u32, to: u32) -> FakeUpdate {
    FakeUpdate {
        ferrum_database_migration: Some(to),
        ..update(log, Some(from))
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
    let checked = updates.finish_check(0, Ok(Some(update(&log, Some(PINNED_MIGRATION)))), "now");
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

    let checked = updates.finish_check(0, Ok(Some(update(&log, Some(newer)))), "now");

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
fn offers_an_update_that_migrates_this_builds_home_forward() {
    let log = Log::default();
    let updates = updates();

    let update = migrating_update(&log, PINNED_MIGRATION - 2, PINNED_MIGRATION + 12);
    let checked = updates.finish_check(0, Ok(Some(update)), "now");

    assert_eq!(checked.state.status, UpdateStatus::Available);
}

#[test]
fn refuses_an_update_that_cannot_open_this_builds_home() {
    let log = Log::default();
    let updates = updates();
    let older = PINNED_MIGRATION - 2;

    let update = migrating_update(&log, older - 2, older);
    let checked = updates.finish_check(0, Ok(Some(update)), "now");

    assert_eq!(checked.state.status, UpdateStatus::Error);
    let message = checked.state.message.expect("the refusal is reported");
    assert!(message.contains(&older.to_string()), "{message}");
    assert!(updates.begin_download().is_err());
}

#[test]
fn the_release_workflow_writes_the_migration_fields_the_check_reads() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows/release.yml");
    let workflow = std::fs::read_to_string(path).expect("read release.yml");
    for field in [FERRUM_MIGRATION_FIELD, FERRUM_DATABASE_MIGRATION_FIELD] {
        assert!(
            workflow.contains(&format!(".{field} = $")),
            "release.yml no longer writes {field} into latest.json"
        );
    }
}

fn versioned(log: &Log, version: &str) -> FakeUpdate {
    FakeUpdate {
        version: version.to_string(),
        ..update(log, Some(PINNED_MIGRATION))
    }
}

fn version_of(found: Result<Option<FakeUpdate>, String>) -> Result<Option<String>, String> {
    found.map(|update| update.map(|update| update.version))
}

#[test]
fn beta_offers_the_newer_of_the_stable_and_beta_feeds() {
    let log = Log::default();
    let pick = |stable: &str, beta: &str| {
        version_of(newer_update(
            Ok(Some(versioned(&log, stable))),
            Ok(Some(versioned(&log, beta))),
        ))
    };
    assert_eq!(
        pick("0.2.0", "0.3.0-beta.1"),
        Ok(Some("0.3.0-beta.1".into()))
    );
    // A stable release passes the prereleases before it.
    assert_eq!(pick("0.3.0", "0.3.0-beta.2"), Ok(Some("0.3.0".into())));
}

#[test]
fn beta_passes_over_a_feed_that_fails_or_has_nothing_newer() {
    let log = Log::default();
    let beta = || Ok(Some(versioned(&log, "0.3.0-beta.1")));
    assert_eq!(
        version_of(newer_update(Err("offline".into()), beta())),
        Ok(Some("0.3.0-beta.1".into()))
    );
    assert_eq!(
        version_of(newer_update(Ok(None), beta())),
        Ok(Some("0.3.0-beta.1".into()))
    );
    // The Beta feed release does not exist before the first prerelease.
    assert_eq!(
        version_of(newer_update(
            Ok(Some(versioned(&log, "0.2.0"))),
            Err("404".into())
        )),
        Ok(Some("0.2.0".into()))
    );
    assert_eq!(
        version_of(newer_update::<FakeUpdate>(
            Err("stable".into()),
            Err("beta".into())
        )),
        Err("beta".into())
    );
}

#[test]
fn the_chosen_channel_is_saved_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("userdata").join(UPDATE_CHANNEL_FILE);
    let first = updates().saved_at(file.clone());
    assert_eq!(first.state().channel, UpdateChannel::Latest);
    assert_eq!(
        first.set_channel(UpdateChannel::Nightly).unwrap().channel,
        UpdateChannel::Nightly
    );
    assert_eq!(
        updates().saved_at(file).state().channel,
        UpdateChannel::Nightly
    );
}

#[test]
fn switching_channel_drops_an_update_found_on_the_old_one() {
    let log = Log::default();
    let updates = updates();
    updates.begin_check().unwrap();
    updates.finish_check(0, Ok(Some(versioned(&log, "0.2.0"))), "now");
    assert_eq!(updates.state().status, UpdateStatus::Available);
    let state = updates.set_channel(UpdateChannel::Nightly).unwrap();
    assert_eq!(state.status, UpdateStatus::Idle);
    assert_eq!(state.available_version, None);
    assert!(updates.begin_download().is_err());
}

#[test]
fn the_release_workflow_publishes_the_beta_feed_the_app_reads() {
    let workflow = include_str!("../../../../.github/workflows/release.yml");
    assert!(workflow.contains(&format!("BETA_FEED_TAG: {BETA_FEED_TAG}\n")));
    assert!(beta_feed_url().starts_with(crate::brand::REPOSITORY_URL));
}

#[test]
fn startup_hourly_and_resume_discovery_do_not_repeat_on_normal_ticks() {
    let start = SystemTime::UNIX_EPOCH;
    let mut schedule = DiscoverySchedule::new(start);
    assert!(!schedule.tick(start));
    let mut now = start + STARTUP_DELAY;
    assert!(schedule.tick(now));
    for _ in 1..240 {
        now += STARTUP_DELAY;
        assert!(!schedule.tick(now));
    }
    now += STARTUP_DELAY;
    assert!(schedule.tick(now));
    now += Duration::from_secs(300);
    assert!(schedule.tick(now));
    assert!(!schedule.tick(now + STARTUP_DELAY));
}

#[test]
fn old_channel_results_are_ignored_even_after_switching_back() {
    let updates = updates();
    let (original, _) = updates.begin_check().unwrap();
    assert!(updates.begin_check().is_none());
    updates.set_channel(UpdateChannel::Nightly).unwrap();
    let (beta, _) = updates.begin_check().unwrap();
    updates.set_channel(UpdateChannel::Latest).unwrap();
    let (current, _) = updates.begin_check().unwrap();
    for old in [original, beta] {
        assert!(!updates.finish_check(old, Err("late".into()), "now").checked);
        assert_eq!(updates.state().status, UpdateStatus::Checking);
    }
    assert!(updates.finish_check(current, Ok(None), "now").checked);
    assert_eq!(updates.state().status, UpdateStatus::UpToDate);
}

#[test]
fn accepts_only_notes_for_the_offered_version_without_requiring_them() {
    let updates = updates();
    for (summary, count) in [
        (
            Some(
                serde_json::json!({"version":"0.2.0","items":[" Fix a crash ", ""],"totalItems":22}),
            ),
            1,
        ),
        (None, 0),
        (
            Some(serde_json::json!({"version":"0.2.1","items":["Wrong offer"]})),
            0,
        ),
        (
            Some(serde_json::json!({"version":"0.2.0","items":false})),
            0,
        ),
    ] {
        let mut offer = versioned(&Log::default(), "0.2.0");
        offer.summary = summary;
        let (generation, _) = updates.begin_check().unwrap();
        let state = updates
            .finish_check(generation, Ok(Some(offer)), "now")
            .state;
        assert_eq!(state.status, UpdateStatus::Available);
        assert_eq!(state.release_notes.len(), count);
        if count != 0 {
            let note = &state.release_notes[0];
            assert_eq!(note.items, ["Fix a crash"]);
            assert_eq!(note.total_items, 22);
        }
    }
}
