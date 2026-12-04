//! The editors that open a remote folder through a link, mirrored from the contracts' `EDITORS`
//! (a test keeps the two equal), and the probe for which of them this machine has.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub struct RemoteEditor {
    pub id: &'static str,
    pub commands: &'static [&'static str],
    /// macOS bundle names, without `.app`.
    pub bundles: &'static [&'static str],
    pub scheme: &'static str,
    /// Shares VS Code's `<scheme>://file/<path>` link for a local file.
    pub opens_local_files: bool,
}

const fn vscode_family(
    id: &'static str,
    command: &'static [&'static str],
    bundles: &'static [&'static str],
) -> RemoteEditor {
    RemoteEditor {
        id,
        commands: command,
        bundles,
        scheme: id,
        opens_local_files: true,
    }
}

const fn jetbrains(
    id: &'static str,
    command: &'static [&'static str],
    bundles: &'static [&'static str],
) -> RemoteEditor {
    RemoteEditor {
        id,
        commands: command,
        bundles,
        scheme: "jetbrains",
        opens_local_files: false,
    }
}

pub const REMOTE_EDITORS: &[RemoteEditor] = &[
    vscode_family("cursor", &["cursor"], &["Cursor"]),
    vscode_family("vscode", &["code"], &["Visual Studio Code"]),
    vscode_family(
        "vscode-insiders",
        &["code-insiders"],
        &["Visual Studio Code - Insiders"],
    ),
    vscode_family("vscodium", &["codium"], &["VSCodium"]),
    RemoteEditor {
        id: "zed",
        commands: &["zed", "zeditor"],
        bundles: &["Zed"],
        scheme: "zed",
        opens_local_files: false,
    },
    jetbrains(
        "idea",
        &["idea"],
        &[
            "IntelliJ IDEA",
            "IntelliJ IDEA CE",
            "IntelliJ IDEA Ultimate",
        ],
    ),
    jetbrains("aqua", &["aqua"], &["Aqua"]),
    jetbrains("clion", &["clion"], &["CLion"]),
    jetbrains("datagrip", &["datagrip"], &["DataGrip"]),
    jetbrains("dataspell", &["dataspell"], &["DataSpell"]),
    jetbrains("goland", &["goland"], &["GoLand"]),
    jetbrains("phpstorm", &["phpstorm"], &["PhpStorm"]),
    jetbrains("pycharm", &["pycharm"], &["PyCharm", "PyCharm CE"]),
    jetbrains("rider", &["rider"], &["Rider", "JetBrains Rider"]),
    jetbrains("rubymine", &["rubymine"], &["RubyMine"]),
    jetbrains("rustrover", &["rustrover"], &["RustRover"]),
    jetbrains("webstorm", &["webstorm"], &["WebStorm"]),
];

/// Where to look besides PATH.
pub struct ProbeEnvironment {
    pub path: Option<std::ffi::OsString>,
    pub home: Option<PathBuf>,
    pub data_home: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
}

impl ProbeEnvironment {
    pub fn current() -> Self {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
        Self {
            path: std::env::var_os("PATH"),
            home,
            data_home,
            local_app_data: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        }
    }

    fn installed(&self, editor: &RemoteEditor) -> bool {
        let mut candidates: Vec<PathBuf> = Vec::new();
        let jetbrains = editor.scheme == "jetbrains";
        if let Some(path) = &self.path {
            for directory in std::env::split_paths(path) {
                candidates.extend(editor.commands.iter().map(|name| directory.join(name)));
            }
        }
        if cfg!(target_os = "linux") {
            let mut directories: Vec<PathBuf> = ["/usr/local/bin", "/usr/bin", "/snap/bin"]
                .iter()
                .map(PathBuf::from)
                .collect();
            directories.extend(self.home.as_ref().map(|home| home.join(".local/bin")));
            if jetbrains {
                directories.extend(
                    self.data_home
                        .as_ref()
                        .map(|data| data.join("JetBrains/Toolbox/scripts")),
                );
            }
            for directory in directories {
                candidates.extend(editor.commands.iter().map(|name| directory.join(name)));
            }
        }
        if cfg!(target_os = "macos") {
            let roots = self
                .home
                .iter()
                .map(|home| home.join("Applications"))
                .chain([PathBuf::from("/Applications")]);
            for root in roots {
                candidates.extend(
                    editor
                        .bundles
                        .iter()
                        .map(|bundle| root.join(format!("{bundle}.app"))),
                );
            }
            if jetbrains {
                if let Some(home) = &self.home {
                    let scripts =
                        home.join("Library/Application Support/JetBrains/Toolbox/scripts");
                    candidates.extend(editor.commands.iter().map(|name| scripts.join(name)));
                }
            }
        }
        if cfg!(windows) && jetbrains {
            if let Some(local) = &self.local_app_data {
                let scripts = local.join("JetBrains/Toolbox/scripts");
                candidates.extend(editor.commands.iter().map(|name| scripts.join(name)));
            }
        }
        candidates
            .iter()
            .any(|candidate| exists_as_command(candidate))
    }
}

/// A file (with a Windows launcher extension there), or a macOS app bundle.
fn exists_as_command(candidate: &Path) -> bool {
    if candidate.extension() == Some(OsStr::new("app")) {
        return candidate.is_dir();
    }
    if cfg!(windows) {
        return ["exe", "cmd", "bat"]
            .iter()
            .any(|extension| candidate.with_extension(extension).is_file());
    }
    candidate.is_file()
}

/// The remote-capable editors installed here, in the contracts' order.
pub fn probe_remote_editors(environment: &ProbeEnvironment) -> Vec<String> {
    REMOTE_EDITORS
        .iter()
        .filter(|editor| environment.installed(editor))
        .map(|editor| editor.id.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(id, commands, remote scheme, opens local files)` for each editor in editor.ts that has
    /// a remote scheme, read from its `EDITORS` entries.
    fn contract_editors() -> Vec<(String, Vec<String>, String, bool)> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../packages/contracts/src/editor.ts");
        let source = std::fs::read_to_string(path).expect("read editor.ts");
        let start = source.find("export const EDITORS = [").expect("EDITORS");
        let body = &source[start..source[start..].find("] as const").expect("end") + start];
        let field = |entry: &str, name: &str| -> Option<String> {
            let rest = &entry[entry.find(&format!("{name}: "))? + name.len() + 2..];
            let end = rest.find([',', '\n', '}']).unwrap_or(rest.len());
            Some(rest[..end].trim().trim_matches('"').to_string())
        };
        body.split("\n  {")
            .skip(1)
            .filter_map(|entry| {
                let id = field(entry, "id")?;
                let launch_style = field(entry, "launchStyle")?;
                let scheme = field(entry, "remoteScheme")
                    .or_else(|| field(entry, "jetbrainsProductCode").map(|_| "jetbrains".into()))?;
                let commands_start = entry.find("commands: [")? + "commands: [".len();
                let commands = entry
                    [commands_start..entry[commands_start..].find(']')? + commands_start]
                    .split(',')
                    .map(|command| command.trim().trim_matches('"').to_string())
                    .filter(|command| !command.is_empty())
                    .collect();
                let opens_local_files =
                    launch_style == "goto" && field(entry, "remoteScheme").is_some();
                Some((id, commands, scheme, opens_local_files))
            })
            .collect()
    }

    #[test]
    fn mirrors_the_remote_capable_editors_of_the_contracts() {
        let rust: Vec<(String, Vec<String>, String, bool)> = REMOTE_EDITORS
            .iter()
            .map(|editor| {
                (
                    editor.id.to_string(),
                    editor.commands.iter().map(|c| c.to_string()).collect(),
                    editor.scheme.to_string(),
                    editor.opens_local_files,
                )
            })
            .collect();
        assert_eq!(rust, contract_editors());
    }
}
