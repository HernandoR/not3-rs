use super::*;
use crate::commands::client_settings::CLIENT_SETTINGS_FILE;
use crate::commands::connection_catalog::CATALOG_FILE;
use crate::credentials::testing::MemoryStore;
use crate::credentials::Credentials;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DRAFTS_KEY: &str = "t3code:composer-drafts:v1";
const STASH_KEY: &str = "t3code:prompt-stash:v2";
const CLIENT_ID_KEY: &str = "t3.backgroundActivity.clientId";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/electron-home")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A copy of the fixture Electron home: `userdata` is shared with the shell, as in `~/.not3`.
struct Home {
    _root: tempfile::TempDir,
    userdata: PathBuf,
    appdata: PathBuf,
}

impl Home {
    fn with_fixture() -> Self {
        let root = tempfile::tempdir().unwrap();
        copy_dir(&fixture(), root.path());
        Self::at(root)
    }

    fn empty() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("userdata")).unwrap();
        Self::at(root)
    }

    fn at(root: tempfile::TempDir) -> Self {
        Self {
            userdata: root.path().join("userdata"),
            appdata: root.path().join("appdata"),
            _root: root,
        }
    }

    fn profile(&self) -> ElectronProfile {
        ElectronProfile::new(&self.userdata, &self.appdata)
    }

    fn leveldb(&self) -> PathBuf {
        self.profile().local_storage
    }

    fn run(&self) -> (LegacyImport, Option<BTreeMap<String, String>>) {
        let settings = ClientSettings::new(&self.userdata);
        let catalog = ConnectionCatalog::new(
            &self.userdata,
            Credentials::new(Box::new(Arc::new(MemoryStore::default()))),
        );
        LegacyImport::run(&self.profile(), &self.userdata, &settings, &catalog)
    }

    fn marked(&self) -> bool {
        self.userdata.join(IMPORT_MARKER).is_file()
    }

    fn shell_file(&self, name: &str) -> Option<Value> {
        let raw = std::fs::read_to_string(self.userdata.join(name)).ok()?;
        Some(serde_json::from_str(&raw).unwrap())
    }
}

fn parse(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}

#[test]
fn imports_settings_environments_and_web_storage_then_marks_after_the_merge() {
    let home = Home::with_fixture();

    let (import, storage) = home.run();

    assert_eq!(
        home.shell_file(CLIENT_SETTINGS_FILE),
        Some(
            json!({"language": "de", "confirmThreadDelete": false, "sidebarProjectSortOrder": "manual"})
        )
    );
    let catalog = home
        .shell_file(CATALOG_FILE)
        .expect("the catalog was written");
    assert_eq!(
        catalog["catalog"]["targets"],
        json!([
            {"_tag": "SshConnectionTarget", "environmentId": "env-devbox", "label": "Devbox", "connectionId": "ssh:env-devbox"},
            {"_tag": "BearerConnectionTarget", "environmentId": "env-studio", "label": "Studio Mac", "connectionId": "bearer:env-studio"}
        ])
    );
    assert_eq!(
        catalog["catalog"]["profiles"],
        json!([
            {"_tag": "SshConnectionProfile", "connectionId": "ssh:env-devbox", "environmentId": "env-devbox", "label": "Devbox",
             "target": {"alias": "devbox", "hostname": "devbox.lan", "username": "me", "port": null}},
            {"_tag": "BearerConnectionProfile", "connectionId": "bearer:env-studio", "environmentId": "env-studio", "label": "Studio Mac",
             "httpBaseUrl": "http://192.168.1.20:3773/", "wsBaseUrl": "ws://192.168.1.20:3773/"}
        ])
    );
    assert_eq!(catalog["catalog"]["credentials"], json!([]));
    assert_eq!(catalog["secrets"], json!([]));
    let file = std::fs::read_to_string(home.userdata.join(CATALOG_FILE)).unwrap();
    assert!(!file.contains("djEw"), "{file}");

    let storage = storage.expect("web storage to merge");
    let drafts = parse(&storage[DRAFTS_KEY]);
    assert_eq!(
        drafts["state"]["draftsByThreadKey"]["env-1:thread-a"]["prompt"],
        "Fix the \u{2260}3 logo"
    );
    let stash = parse(&storage[STASH_KEY]);
    assert_eq!(stash["state"]["entries"][0]["id"], "stash-1");
    assert_eq!(storage["t3code:sidebar-width"], "312");
    assert!(
        !storage.contains_key("t3code:old-layout"),
        "deleted in the log"
    );

    assert!(!home.marked(), "the marker waits for the webview's merge");
    import.complete_merge().unwrap();
    assert!(home.marked());
}

#[test]
fn a_marked_home_imports_nothing_even_after_electron_changes() {
    let home = Home::with_fixture();
    let (import, _) = home.run();
    import.complete_merge().unwrap();
    let imported_settings = home.shell_file(CLIENT_SETTINGS_FILE);
    std::fs::write(
        home.userdata.join("client-settings.json"),
        r#"{"language": "ja"}"#,
    )
    .unwrap();

    let (_, storage) = home.run();

    assert_eq!(storage, None);
    assert_eq!(home.shell_file(CLIENT_SETTINGS_FILE), imported_settings);
}

#[test]
fn a_corrupt_log_keeps_the_table_entries_and_leaves_the_marker_unwritten() {
    let home = Home::with_fixture();
    let log = home.leveldb().join("000004.log");
    let mut bytes = std::fs::read(&log).unwrap();
    // Inside the first record's payload: its checksum fails, and the rest of the block is skipped.
    bytes[10] ^= 0xff;
    std::fs::write(&log, bytes).unwrap();

    let read = leveldb::read_local_storage(&home.leveldb(), &electron_origin()).unwrap();
    assert!(!read.complete);
    assert!(read.items.contains_key(DRAFTS_KEY));
    assert!(read.items.contains_key("t3code:sidebar-width"));
    assert!(!read.items.contains_key(STASH_KEY), "only in the log");

    let (import, storage) = home.run();
    assert!(storage.expect("table entries").contains_key(DRAFTS_KEY));
    import.complete_merge().unwrap();
    assert!(!home.marked(), "the next launch retries");
}

#[test]
fn no_electron_data_marks_the_home_and_imports_nothing() {
    let home = Home::empty();

    let (_, storage) = home.run();

    assert_eq!(storage, None);
    assert!(home.marked());
    assert_eq!(home.shell_file(CLIENT_SETTINGS_FILE), None);
    assert_eq!(home.shell_file(CATALOG_FILE), None);
}

#[test]
fn never_imports_the_background_activity_client_id() {
    let home = Home::with_fixture();
    let read = leveldb::read_local_storage(&home.leveldb(), &electron_origin()).unwrap();
    assert_eq!(read.items[CLIENT_ID_KEY], "client-electron-1");

    let (_, storage) = home.run();

    assert!(!storage.unwrap().contains_key(CLIENT_ID_KEY));
}
