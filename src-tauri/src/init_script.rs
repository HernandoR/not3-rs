//! The main window's initialization script: the bundled `packages/tauri-bridge` IIFE, installed
//! with the bridge snapshot and the origins it may run on. Detached application threads also receive their scoped location.

use crate::snapshot::BridgeSnapshot;
use serde::Serialize;
use std::collections::BTreeMap;
use tauri::Url;

/// Built by `pnpm run bridge:build`; `build.rs` names the command when the file is missing.
const BRIDGE_IIFE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../packages/tauri-bridge/dist/bridge.iife.js"
));

/// Where Tauri serves the bundled UI: `tauri://localhost` on macOS and Linux, and the
/// `http(s)://tauri.localhost` forms on Windows and Android.
const APP_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Boot<'a> {
    snapshot: &'a BridgeSnapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread_window: Option<&'a crate::commands::thread_window::ThreadLocation>,
    allowed_origins: Vec<String>,
    /// Electron Not3's web storage, on the launch that imports it.
    #[serde(skip_serializing_if = "Option::is_none")]
    legacy_local_storage: Option<&'a BTreeMap<String, String>>,
}

/// The origins the bridge installs on: the app's own, plus the dev server in development.
pub fn allowed_origins(dev_url: Option<&Url>) -> Vec<String> {
    let mut origins: Vec<String> = APP_ORIGINS
        .iter()
        .map(|origin| origin.to_string())
        .collect();
    if let Some(url) = dev_url {
        origins.push(url.origin().ascii_serialization());
    }
    origins
}

pub fn script(
    snapshot: &BridgeSnapshot,
    allowed_origins: Vec<String>,
    legacy_local_storage: Option<&BTreeMap<String, String>>,
) -> String {
    build(Boot {
        snapshot,
        allowed_origins,
        legacy_local_storage,
        thread_window: None,
    })
}

pub fn thread_script(
    snapshot: &BridgeSnapshot,
    allowed_origins: Vec<String>,
    thread: &crate::commands::thread_window::ThreadLocation,
) -> String {
    build(Boot {
        snapshot,
        allowed_origins,
        legacy_local_storage: None,
        thread_window: Some(thread),
    })
}

fn build(boot: Boot<'_>) -> String {
    let boot = serde_json::to_string(&boot).expect("the bridge snapshot serializes");
    format!("(function () {{\n{BRIDGE_IIFE}\n__not3TauriBridge.install({boot});\n}})();\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::AppBranding;

    #[test]
    fn installs_the_bundled_bridge_with_the_snapshot() {
        let snapshot = BridgeSnapshot::new(AppBranding::for_build(false));
        let script = script(&snapshot, allowed_origins(None), None);
        assert!(script.contains(BRIDGE_IIFE));
        let call = script
            .split("__not3TauriBridge.install(")
            .last()
            .and_then(|rest| rest.strip_suffix(");\n})();\n"))
            .expect("the script ends by installing the bridge");
        let boot: serde_json::Value = serde_json::from_str(call).unwrap();
        assert_eq!(
            boot["snapshot"]["appBranding"]["displayName"],
            "Not3 Code (Beta)"
        );
        assert_eq!(boot["allowedOrigins"], serde_json::json!(APP_ORIGINS));
    }

    #[test]
    fn development_adds_the_dev_server_origin() {
        let dev = Url::parse("http://localhost:5733/").unwrap();
        let origins = allowed_origins(Some(&dev));
        assert_eq!(
            origins.last().map(String::as_str),
            Some("http://localhost:5733")
        );
    }
}
