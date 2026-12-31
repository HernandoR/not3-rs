//! What the sidecar learns from the shell at start: the bootstrap JSON Ferrum reads from stdin
//! to EOF, and the environment it inherits.

use serde::Serialize;
use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Bootstrap {
    pub(super) host: Ipv4Addr,
    pub(super) private_hosts: Vec<Ipv4Addr>,
    pub(super) port: u16,
    pub(super) t3_home: PathBuf,
    pub(super) desktop_bootstrap_token: String,
    pub(super) shell_environment_prepared: bool,
}

pub(super) fn new_token() -> String {
    crate::utils::random_hex(32)
}

/// Variables that would point Ferrum at another relay, auth tenant, port, home or mode than
/// the ones the shell passes.
fn is_scrubbed(name: &str) -> bool {
    // Windows resolves environment variables case-insensitively.
    #[cfg(windows)]
    let uppercase = name.to_ascii_uppercase();
    #[cfg(windows)]
    let name = uppercase.as_str();
    const NAMES: &[&str] = &[
        "T3CODE_RELAY_URL",
        "T3CODE_PORT",
        "T3CODE_HOST",
        "T3CODE_MODE",
        "T3CODE_NO_BROWSER",
        "T3CODE_HOME",
        "T3CODE_DATA_DIR",
        "T3CODE_MIGRATE_DATABASE",
        "T3CODE_BOOTSTRAP_FD",
        "T3CODE_STATIC_DIR",
        "T3CODE_TAILSCALE_SERVE",
        "T3CODE_TAILSCALE_SERVE_PORT",
    ];
    const PREFIXES: &[&str] = &["T3CODE_CLERK_", "T3CODE_DESKTOP_", "T3CODE_DATABASE_"];
    NAMES.contains(&name) || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// The sidecar's environment: the inherited one without scrubbed variables, overlaid with
/// what the login shell sets.
pub(super) fn environment(
    inherited: &[(OsString, OsString)],
    login_shell: &[(String, String)],
) -> Vec<(OsString, OsString)> {
    let mut environment: Vec<(OsString, OsString)> = inherited
        .iter()
        .filter(|(name, _)| !name.to_str().is_some_and(is_scrubbed))
        .filter(|(name, _)| {
            !login_shell
                .iter()
                .any(|(shell_name, _)| name == shell_name.as_str())
        })
        .cloned()
        .collect();
    environment.extend(
        login_shell
            .iter()
            .filter(|(name, _)| !is_scrubbed(name))
            .map(|(name, value)| (name.into(), value.into())),
    );
    // Ferrum opens terminal URLs according to this shell's preferences. The
    // Electron shell can have different settings in the very same home.
    environment.push(("T3CODE_DESKTOP_SHELL".into(), "tauri".into()));
    environment
}

#[test]
fn only_the_preflight_can_choose_the_database_and_migration() {
    let names = [
        "T3CODE_MIGRATE_DATABASE",
        "T3CODE_DATA_DIR",
        "T3CODE_DATABASE_DIR",
        "T3CODE_DATABASE_BACKUP",
        "T3CODE_DATABASE_LIVE_BACKUP_DIR",
        "T3CODE_DATABASE_LIVE_BACKUP_INTERVAL",
        #[cfg(windows)]
        "t3code_database_dir",
    ];
    let inherited = names.map(|name| (OsString::from(name), OsString::from("bad")));
    let login = names.map(|name| (name.to_owned(), "bad".to_owned()));
    let expected = vec![("T3CODE_DESKTOP_SHELL".into(), "tauri".into())];
    assert_eq!(environment(&inherited, &[]), expected);
    assert_eq!(environment(&[], &login), expected);
}

#[test]
fn terminal_links_identify_this_shell_even_with_an_inherited_desktop_marker() {
    let inherited = [("T3CODE_DESKTOP_SHELL".into(), "other".into())];
    assert_eq!(
        environment(&inherited, &[]),
        [("T3CODE_DESKTOP_SHELL".into(), "tauri".into())]
    );
}

/// The variables Ferrum itself takes from a login shell when the launcher did not.
#[cfg(unix)]
const LOGIN_SHELL_NAMES: [&str; 4] = ["PATH", "__MISE_DIFF", "JAVA_HOME", "T3CODE_FEATURE_FLAGS"];

/// Reads [`LOGIN_SHELL_NAMES`] from the user's login shell, as a terminal would see them.
/// `None` unless the shell answered with a PATH; Ferrum then reads the shell itself.
#[cfg(unix)]
pub(super) fn login_shell_environment(shell: Option<OsString>) -> Option<Vec<(String, String)>> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const MARKER: &str = "__NOT3_LOGIN_ENV__";
    const TIMEOUT: Duration = Duration::from_secs(5);
    let fallback = if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/bash"
    };
    let shell = shell
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| fallback.into());
    let names = LOGIN_SHELL_NAMES.join(" ");
    let script = format!(
        "printf '{MARKER}'; for n in {names}; do eval \"s=\\${{$n+x}} v=\\${{$n-}}\"; \
         [ -n \"$s\" ] && printf '%s=%s\\0' \"$n\" \"$v\"; done; printf '{MARKER}'"
    );
    let mut command = Command::new(&shell);
    command
        .args(["-ilc", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe. In its own session an interactive shell cannot be
    // stopped by job control on a terminal the app was started from.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout.read_to_end(&mut output);
        output
    });
    let deadline = Instant::now() + TIMEOUT;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            log::warn!(
                "Login shell {} did not answer in time",
                shell.to_string_lossy()
            );
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let output = String::from_utf8(reader.join().ok()?).ok()?;
    let variables = parse_marked(&output, MARKER)?;
    variables
        .iter()
        .any(|(name, value)| name == "PATH" && !value.is_empty())
        .then_some(variables)
}

/// The `NAME=value\0` pairs between two markers; a profile may print around them.
#[cfg(unix)]
fn parse_marked(output: &str, marker: &str) -> Option<Vec<(String, String)>> {
    let start = output.find(marker)? + marker.len();
    let end = start + output[start..].find(marker)?;
    Some(
        output[start..end]
            .split('\0')
            .filter_map(|pair| pair.split_once('='))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    /// A login shell whose profile prints around the answer and sets its own PATH.
    #[test]
    fn reads_the_path_a_login_shell_sets() {
        let dir = tempfile::tempdir().unwrap();
        let shell = dir.path().join("login-shell");
        std::fs::write(
            &shell,
            "#!/bin/sh\necho 'welcome'\nPATH=/opt/profile/bin:/usr/bin:/bin JAVA_HOME=/opt/jdk exec /bin/sh -c \"$2\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();

        let variables = super::login_shell_environment(Some(shell.into_os_string()))
            .expect("the shell answers with a PATH");

        assert!(variables.contains(&("PATH".into(), "/opt/profile/bin:/usr/bin:/bin".into())));
        assert!(variables.contains(&("JAVA_HOME".into(), "/opt/jdk".into())));
    }
}
