//! Guards on the webview security surface declared in config: which webviews get
//! permissions, and what the content security policy lets the UI load.

use serde_json::Value;
use std::path::Path;

fn manifest_path(relative: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

fn capability_files() -> Vec<(String, Value)> {
    let dir = manifest_path("capabilities");
    let mut files: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .map(|entry| entry.expect("capability entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| (path.display().to_string(), read_json(&path)))
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(
        !files.is_empty(),
        "no capability files in {}",
        dir.display()
    );
    files
}

/// A label pattern can grant a preview webview only by globbing or by naming one.
fn could_match_preview_label(pattern: &str) -> bool {
    pattern.contains(['*', '?', '['])
        || pattern.starts_with("preview-")
        || pattern.ends_with("-pip")
}

#[test]
fn preview_label_matcher_catches_pip_windows() {
    assert!(could_match_preview_label("preview-1"));
    assert!(could_match_preview_label("preview-1-pip"));
    assert!(could_match_preview_label("*-pip"));
    assert!(!could_match_preview_label("main"));
}

#[test]
fn capabilities_scope_permissions_to_named_webviews() {
    for (path, capability) in capability_files() {
        assert!(
            capability.get("windows").is_none(),
            "{path} scopes by window; scope by webview so child webviews get nothing"
        );
        let webviews = capability
            .get("webviews")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("{path} names no webviews"));
        for label in webviews {
            let label = label.as_str().expect("webview label is a string");
            assert!(
                !could_match_preview_label(label),
                "{path} grants webview pattern {label:?}, which can match a preview webview"
            );
        }
    }
}

fn csp_directives() -> Vec<(String, Vec<String>)> {
    let config = read_json(&manifest_path("tauri.conf.json"));
    let csp = config["app"]["security"]["csp"]
        .as_str()
        .expect("app.security.csp is a policy string");
    csp.split(';')
        .filter_map(|directive| {
            let mut parts = directive.split_whitespace();
            let name = parts.next()?.to_string();
            Some((name, parts.map(str::to_string).collect()))
        })
        .collect()
}

fn sources(directives: &[(String, Vec<String>)], name: &str) -> Vec<String> {
    directives
        .iter()
        .find(|(directive, _)| directive == name)
        .map(|(_, sources)| sources.clone())
        .unwrap_or_else(|| panic!("CSP has no {name}"))
}

#[test]
fn csp_lets_the_ui_reach_user_configured_servers() {
    let directives = csp_directives();
    let connect = sources(&directives, "connect-src");
    for scheme in ["http:", "https:", "ws:", "wss:"] {
        assert!(
            connect.iter().any(|source| source == scheme),
            "connect-src lacks {scheme}"
        );
    }
    let img = sources(&directives, "img-src");
    assert!(
        img.iter().any(|source| source == "http:"),
        "img-src lacks http:"
    );
}

#[test]
fn csp_allows_webassembly_and_no_dropped_script_hosts() {
    let script = sources(&csp_directives(), "script-src");
    assert!(
        script.iter().any(|source| source == "'wasm-unsafe-eval'"),
        "script-src lacks 'wasm-unsafe-eval'"
    );
    for source in &script {
        let lower = source.to_ascii_lowercase();
        assert!(
            !lower.contains("clerk") && !lower.contains("cloudflare"),
            "script-src still names {source}"
        );
    }
}
