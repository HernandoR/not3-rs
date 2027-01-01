//! Drives `launcher.sh` on a remote host: it runs the script, pushes the pinned binary when the
//! script asks for it, asks the user before Electron Not3's server is stopped, and turns the last
//! status line into the server to connect to.

use super::artifacts::{Artifacts, Download, SfxAsset};
use serde::Deserialize;
use std::path::Path;

pub const LAUNCHER_SCRIPT: &str = include_str!("launcher.sh");

/// What the app sends with the script.
#[derive(Clone, Debug)]
pub struct LaunchRequest {
    /// Shell text for the data folder on the host, such as `"$HOME/.not3"`.
    pub home: String,
    pub commit: String,
    pub launcher_id: String,
    pub migration: u32,
    /// Whether the pinned Ferrum migrates an older home to `migration`.
    pub migrate: bool,
    pub bootstrap_token: String,
    pub needs_pairing: bool,
    pub stop_electron: bool,
    pub sha256: Option<String>,
    /// Shell text for the folder that holds Ferrum's SQLite files, from [`database_dir_text`].
    /// `None` keeps them in the data folder.
    pub database_dir: Option<String>,
}

/// Turns the folder the user typed into shell text for the script: `~`, `~/…` and `$HOME/…` are
/// under the host's home, anything else must be absolute. Everything but `$HOME` is quoted, so no
/// other expansion takes place. An empty folder is `None`.
pub fn database_dir_text(folder: &str) -> Result<Option<String>, String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Ok(None);
    }
    let quoted = crate::utils::sh_quote;
    let under_home = |rest: &str| {
        let rest = rest.trim_start_matches('/');
        if rest.is_empty() {
            "\"$HOME\"".to_string()
        } else {
            format!("\"$HOME\"/{}", quoted(rest))
        }
    };
    if folder == "~" || folder == "$HOME" {
        return Ok(Some(under_home("")));
    }
    if let Some(rest) = folder
        .strip_prefix("~/")
        .or_else(|| folder.strip_prefix("$HOME/"))
    {
        return Ok(Some(under_home(rest)));
    }
    if folder.starts_with('/') {
        return Ok(Some(quoted(folder)));
    }
    Err(format!(
        "The database folder {folder:?} must be an absolute path, or start with ~/ or $HOME/."
    ))
}

impl LaunchRequest {
    /// The script with its inputs set above it. It goes to `sh -s` on stdin, so the token never
    /// shows in a process list.
    pub fn script(&self, sfx: Option<&SfxAsset>, fetch: bool) -> String {
        let quoted = crate::utils::sh_quote;
        let flag = |on: bool| if on { "1" } else { "0" };
        let mut script = String::new();
        script.push_str(&format!("NOT3_HOME={}\n", self.home));
        script.push_str(&format!(
            "NOT3_DATABASE_DIR={}\n",
            self.database_dir.as_deref().unwrap_or_default()
        ));
        for (name, value) in [
            ("NOT3_COMMIT", quoted(&self.commit)),
            ("NOT3_LAUNCHER_ID", quoted(&self.launcher_id)),
            ("NOT3_MIGRATION", self.migration.to_string()),
            ("NOT3_MIGRATE", flag(self.migrate).to_string()),
            ("NOT3_BOOTSTRAP_TOKEN", quoted(&self.bootstrap_token)),
            ("NOT3_NEEDS_PAIRING", flag(self.needs_pairing).to_string()),
            ("NOT3_STOP_ELECTRON", flag(self.stop_electron).to_string()),
            (
                "NOT3_SHA256",
                quoted(
                    sfx.map(|asset| asset.sha256.as_str())
                        .or(self.sha256.as_deref())
                        .unwrap_or_default(),
                ),
            ),
            (
                "NOT3_SFX_SHA256",
                quoted(sfx.map_or("", |asset| &asset.sfx_sha256)),
            ),
            (
                "NOT3_RELEASE_URL",
                quoted(sfx.filter(|_| fetch).map_or("", |asset| &asset.url)),
            ),
        ] {
            script.push_str(&format!("{name}={value}\n"));
        }
        // A probe can exit before sh has consumed a script larger than the
        // pipe buffer. Parse one compound command before doing any work so
        // the writer sees no broken pipe and a truncated launch cannot run.
        script.push_str("{\n");
        script.push_str(LAUNCHER_SCRIPT);
        script.push_str("\n}\n");
        script
    }

    /// Where `stage` puts the binary, relative to the data folder; the script installs it.
    pub fn staged_name(&self) -> String {
        format!("ferrum/staging/{}.{}", self.commit, self.launcher_id)
    }
}

/// One status line of the script.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "step", rename_all = "kebab-case")]
pub enum Step {
    Probe {
        os: String,
        arch: String,
    },
    Unsupported {
        os: String,
        arch: String,
    },
    Lock {
        waited: u64,
    },
    Stop {
        pid: u32,
        reason: String,
    },
    NeedBinary {
        os: String,
        arch: String,
    },
    Install {
        path: String,
    },
    Backup {
        path: String,
    },
    Prune {
        removed: String,
    },
    ElectronServer {
        port: u16,
        pid: u32,
        #[serde(rename = "serverVersion")]
        server_version: String,
    },
    CannotPair {
        port: u16,
        pid: u32,
    },
    Adoptable {
        port: u16,
        pid: u32,
        #[serde(rename = "serverVersion")]
        server_version: String,
    },
    Ready {
        kind: String,
        port: u16,
        pid: u32,
        reused: bool,
    },
}

pub fn parse_steps(stdout: &str) -> Result<Vec<Step>, String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('{'))
        .map(|line| {
            serde_json::from_str(line).map_err(|error| {
                format!("The launcher printed {line:?}, which is not a step: {error}")
            })
        })
        .collect()
}

/// How the script reaches the host: over SSH, or into a WSL distro.
pub trait Transport {
    /// Runs `sh -s` on the host with `script` on stdin; returns its stdout.
    fn run_script(&self, script: &str) -> Result<String, String>;
    /// Copies `binary` to `<data folder>/<relative>` on the host.
    fn stage(&self, binary: &Path, relative: &str) -> Result<(), String>;
    /// The host's name in messages.
    fn describe(&self) -> String;
}

/// The server the app connects to on the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launched {
    pub port: u16,
    pub pid: u32,
    /// `managed` when this app started or reused its own server, `external` otherwise.
    pub kind: &'static str,
    /// The token the server accepts, when this run started it.
    pub bootstrap_token: Option<String>,
    /// A database backup this run took.
    pub backup: Option<String>,
}

/// What `launch` needs from the app beyond the transport.
pub struct LaunchHooks<'a> {
    pub artifacts: &'a Artifacts,
    pub download: Download<'a>,
    /// Asks the user whether Electron Not3's server on the host may be stopped.
    pub confirm_stop_electron: &'a dyn Fn(&str) -> bool,
}

/// Runs the script until it reports a server, pushing the binary and asking about Electron's
/// server at most once each.
pub fn launch(
    transport: &dyn Transport,
    mut request: LaunchRequest,
    hooks: &LaunchHooks<'_>,
) -> Result<Launched, String> {
    let host = transport.describe();
    let mut pushed = false;
    let mut sfx_asset = None;
    let mut backup = None;
    loop {
        let steps =
            parse_steps(&transport.run_script(&request.script(sfx_asset.as_ref(), !pushed))?)?;
        for step in &steps {
            log::info!("Remote launcher on {host}: {step:?}");
            if let Step::Backup { path } = step {
                backup = Some(path.clone());
            }
        }
        match steps.last() {
            Some(Step::Ready {
                kind,
                port,
                pid,
                reused,
            }) => {
                return Ok(Launched {
                    port: *port,
                    pid: *pid,
                    kind: if kind == "managed" {
                        "managed"
                    } else {
                        "external"
                    },
                    bootstrap_token: (!reused).then(|| request.bootstrap_token.clone()),
                    backup,
                })
            }
            Some(Step::Adoptable { port, pid, .. }) => {
                return Ok(Launched {
                    port: *port,
                    pid: *pid,
                    kind: "external",
                    bootstrap_token: None,
                    backup,
                })
            }
            Some(Step::NeedBinary { os, arch }) if !pushed => {
                // The probe supplies the architecture. Give a capable host one chance to fetch
                // directly before the desktop downloads anything or starts a push.
                if sfx_asset.is_none() {
                    sfx_asset = hooks.artifacts.sfx_for(os, arch);
                    if sfx_asset.is_some() {
                        continue;
                    }
                }
                if let Some(asset) = &sfx_asset {
                    match asset.download(hooks.download) {
                        Ok(path) => {
                            transport.stage(&path, &format!("{}.sfx", request.staged_name()))?;
                            pushed = true;
                            continue;
                        }
                        Err(error) => log::warn!("Compressed Ferrum unavailable: {error}"),
                    }
                    sfx_asset = None;
                }
                let (binary, digest) = hooks.artifacts.binary_for(os, arch, hooks.download)?;
                request.sha256 = Some(digest);
                transport.stage(&binary, &request.staged_name())?;
                pushed = true;
            }
            Some(Step::ElectronServer { .. }) if !request.stop_electron => {
                if !(hooks.confirm_stop_electron)(&host) {
                    return Err(format!(
                        "Electron {brand} runs its own server on {host}. Quit it there, or allow \
                         {brand} to stop it, then connect again.",
                        brand = crate::brand::BRAND_NAME
                    ));
                }
                request.stop_electron = true;
            }
            Some(Step::Unsupported { os, arch }) => {
                return Err(format!(
                    "{host} runs {os} on {arch}. Remote servers support Linux (x86_64, aarch64) \
                     and macOS (Apple silicon or Intel x86_64)."
                ))
            }
            Some(Step::CannotPair { .. }) => {
                return Err(format!(
                    "Another computer started the {brand} server on {host}, and this app has no \
                     session for it. Ferrum accepts a new pairing token only from the app that \
                     started it (pairing a running server from the command line is an upstream \
                     request). Connect from that computer, or stop that server, then try again.",
                    brand = crate::brand::BRAND_NAME
                ))
            }
            other => {
                return Err(format!(
                    "The launcher on {host} stopped without a server: {other:?}"
                ))
            }
        }
    }
}
