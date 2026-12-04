//! The `not3` terminal command. It is a small launcher script that opens a folder in the
//! desktop app through a `not3code://open` link; Settings installs it onto PATH.

use crate::brand::{APP_ID, BRAND_NAME, CLI_BIN_NAME, URL_SCHEME};
use serde::Serialize;
use specta::Type;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PathSetupState {
    pub file: String,
    pub added: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CliCommandState {
    pub supported: bool,
    pub installed_path: Option<String>,
    pub on_path: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub shadowed_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub path_setup: Option<PathSetupState>,
    pub launcher_path: Option<String>,
}

pub enum LauncherTarget {
    /// The app executable (or the AppImage), run with the link as its argument.
    Executable(PathBuf),
    /// macOS opens the link with the app's bundle id.
    MacBundle,
}

pub struct CliEnvironment {
    pub home: PathBuf,
    pub userdata: PathBuf,
    pub path: OsString,
    pub shell: Option<String>,
    pub config_home: Option<String>,
    pub zdotdir: Option<String>,
    pub target: LauncherTarget,
    pub packaged: bool,
}

pub struct CliCommand {
    environment: CliEnvironment,
    /// One change at a time, so Settings and onboarding cannot both append the PATH line.
    changing: Mutex<()>,
}

/// Identifies the launcher as this app's: the Electron app's launcher carries its own marker,
/// and its `bin/not3` is never written.
const MARKER: &str = "Written by the desktop app's Tauri shell: opens a folder in the app.";
/// Our launcher is a few KB; never read a large binary another `not3` points at.
const LAUNCHER_MAX_BYTES: u64 = 16_384;
const WINDOWS_PATH_MARKER_FILE: &str = "tauri-cli-command-path-entry";

struct StartupLine {
    file: String,
    path: PathBuf,
    line: String,
}

impl CliCommand {
    pub fn new(environment: CliEnvironment) -> Self {
        Self {
            environment,
            changing: Mutex::new(()),
        }
    }

    fn windows(&self) -> bool {
        cfg!(windows)
    }

    pub fn launcher(&self) -> PathBuf {
        let name = if self.windows() {
            format!("{CLI_BIN_NAME}.cmd")
        } else {
            CLI_BIN_NAME.to_string()
        };
        self.environment.userdata.join("tauri-bin").join(name)
    }

    fn user_candidates(&self) -> [PathBuf; 2] {
        let home = &self.environment.home;
        [home.join(".local/bin"), home.join("bin")]
    }

    /// Where a link of ours may be: the user folders, plus the macOS folders older builds used.
    fn known_locations(&self) -> Vec<PathBuf> {
        let mut locations = self.user_candidates().to_vec();
        if cfg!(target_os = "macos") {
            locations.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        }
        locations
    }

    fn path_entries(&self) -> Vec<PathBuf> {
        std::env::split_paths(&self.environment.path)
            .filter(|entry| !entry.as_os_str().is_empty())
            .collect()
    }

    fn marked_launcher(path: &Path) -> bool {
        let Ok(metadata) = std::fs::metadata(path) else {
            return false;
        };
        metadata.is_file()
            && metadata.len() <= LAUNCHER_MAX_BYTES
            && std::fs::read_to_string(path).is_ok_and(|content| content.contains(MARKER))
    }

    fn is_our_link(link: &Path) -> bool {
        std::fs::read_link(link).is_ok() && Self::marked_launcher(link)
    }

    fn leads_here(&self, link: &Path) -> bool {
        std::fs::read_link(link).is_ok_and(|target| target == self.launcher())
    }

    fn runs_our_launcher(&self, candidate: &Path) -> bool {
        let (Ok(resolved), Ok(ours)) = (candidate.canonicalize(), self.launcher().canonicalize())
        else {
            return false;
        };
        resolved == ours && Self::marked_launcher(candidate)
    }

    fn first_on_path(&self) -> Option<PathBuf> {
        self.path_entries()
            .into_iter()
            .map(|directory| directory.join(CLI_BIN_NAME))
            .find(|candidate| is_executable_file(candidate))
    }

    fn foreign_first_on_path(&self) -> Option<PathBuf> {
        if self.windows() {
            return None;
        }
        self.first_on_path()
            .filter(|first| !self.runs_our_launcher(first))
    }

    fn installed_at(&self) -> Option<PathBuf> {
        if self.windows() {
            let marked = self
                .environment
                .userdata
                .join(WINDOWS_PATH_MARKER_FILE)
                .exists();
            let bin = self.launcher().parent()?.to_path_buf();
            return (marked && windows::user_path_has(&bin).unwrap_or(false))
                .then(|| self.launcher());
        }
        self.known_locations()
            .into_iter()
            .map(|directory| directory.join(CLI_BIN_NAME))
            .find(|link| Self::is_our_link(link))
    }

    fn folder_on_path(&self, link: &Path) -> bool {
        let Some(folder) = link.parent() else {
            return false;
        };
        self.path_entries().iter().any(|entry| entry == folder)
    }

    fn startup_line(&self, installed: &Path) -> Option<StartupLine> {
        let safe = |value: &str| {
            !value.is_empty()
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-'))
        };
        let directory = installed.parent()?.to_str()?;
        let home = self.environment.home.to_str()?;
        if !directory.starts_with('/') {
            return None;
        }
        let under_home = directory
            .strip_prefix(home)
            .filter(|rest| rest.starts_with('/'));
        let rest = under_home.unwrap_or(directory);
        if !safe(rest) {
            return None;
        }
        let directory = match under_home {
            Some(rest) => format!("$HOME{rest}"),
            None => rest.to_string(),
        };
        let read_from = |value: &Option<String>, fallback: &str| match value.as_deref() {
            None | Some("") => Some(fallback.to_string()),
            Some(value) if value.starts_with('/') && safe(value) => Some(value.to_string()),
            Some(_) => None,
        };
        let shell = self
            .environment
            .shell
            .as_deref()
            .and_then(|shell| shell.rsplit('/').next());
        let (file, line) = match shell {
            Some("fish") => (
                format!(
                    "{}/fish/config.fish",
                    read_from(&self.environment.config_home, "~/.config")?
                ),
                format!("fish_add_path --append --path {directory}"),
            ),
            Some("zsh") => (
                format!("{}/.zshrc", read_from(&self.environment.zdotdir, "~")?),
                format!("export PATH=\"$PATH:{directory}\""),
            ),
            // macOS bash reads only the first of .bash_profile, .bash_login and .profile.
            Some("bash") if !cfg!(target_os = "macos") => (
                "~/.bashrc".to_string(),
                format!("export PATH=\"$PATH:{directory}\""),
            ),
            _ => return None,
        };
        let path = match file.strip_prefix("~/") {
            Some(rest) => self.environment.home.join(rest),
            None => PathBuf::from(&file),
        };
        Some(StartupLine { file, path, line })
    }

    fn has_line(setup: &StartupLine) -> bool {
        std::fs::read_to_string(&setup.path)
            .is_ok_and(|content| content.lines().any(|line| line.trim() == setup.line))
    }

    pub fn state(&self) -> CliCommandState {
        let unsupported = CliCommandState {
            supported: false,
            installed_path: None,
            on_path: false,
            shadowed_by: None,
            path_setup: None,
            launcher_path: None,
        };
        if !self.environment.packaged {
            return unsupported;
        }
        let launcher = self.launcher();
        let launcher_path = launcher.exists().then(|| display(&launcher));
        let found = self.installed_at();
        if self.windows() {
            return CliCommandState {
                supported: true,
                on_path: found.is_some(),
                installed_path: found.as_deref().map(display),
                launcher_path,
                ..unsupported
            };
        }
        let installed = found.clone().filter(|link| self.leads_here(link));
        let shadowed_by = self
            .foreign_first_on_path()
            .filter(|first| Some(first) != found.as_ref());
        let on_path = self
            .first_on_path()
            .is_some_and(|first| self.runs_our_launcher(&first));
        let path_setup = match &installed {
            Some(link) if !on_path && shadowed_by.is_none() && !self.folder_on_path(link) => {
                self.startup_line(link).map(|setup| PathSetupState {
                    added: Self::has_line(&setup),
                    file: setup.file,
                })
            }
            _ => None,
        };
        CliCommandState {
            supported: true,
            installed_path: installed.as_deref().map(display),
            on_path,
            shadowed_by: shadowed_by.as_deref().map(display),
            path_setup,
            launcher_path,
        }
    }

    fn write_launcher(&self) -> Result<(), String> {
        let launcher = self.launcher();
        let failed = |error: std::io::Error| {
            format!(
                "Could not set up the {CLI_BIN_NAME} launcher at {}: {error}",
                launcher.display()
            )
        };
        let content = if self.windows() {
            render_windows_launcher(&self.environment.target)
        } else {
            render_unix_launcher(&self.environment.target)
        };
        std::fs::create_dir_all(launcher.parent().expect("the launcher has a folder"))
            .map_err(failed)?;
        crate::home::write_atomic(&launcher, content.as_bytes()).map_err(failed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755))
                .map_err(failed)?;
        }
        Ok(())
    }

    pub fn install(&self) -> Result<CliCommandState, String> {
        let _changing = self.changing.lock().expect("cli command lock");
        if !self.environment.packaged {
            return Err(format!(
                "The {CLI_BIN_NAME} command needs an installed app."
            ));
        }
        self.write_launcher()?;
        let launcher = self.launcher();
        if self.windows() {
            let bin = launcher.parent().expect("the launcher has a folder");
            windows::add_to_user_path(bin)?;
            crate::home::write_atomic(
                &self.environment.userdata.join(WINDOWS_PATH_MARKER_FILE),
                format!("{}\n", bin.display()).as_bytes(),
            )
            .map_err(|_| format!("Added {CLI_BIN_NAME} to your PATH but could not record it."))?;
            return Ok(self.state());
        }
        let replaced = self.installed_at();
        if replaced
            .as_deref()
            .is_some_and(|link| self.leads_here(link))
        {
            return Ok(self.state());
        }
        if let Some(shadow) = self.foreign_first_on_path() {
            if Some(&shadow) != replaced.as_ref() {
                return Err(format!(
                    "Another {CLI_BIN_NAME} at {} runs first in a new terminal. Remove it, or run the launcher directly at {}.",
                    shadow.display(),
                    launcher.display()
                ));
            }
        }
        // An old link of ours is updated where it is; new links prefer a folder already on PATH.
        let on_path = self.path_entries();
        let candidates = self.user_candidates();
        let mut directories: Vec<PathBuf> = replaced
            .iter()
            .filter_map(|link| link.parent().map(Path::to_path_buf))
            .collect();
        directories.extend(candidates.iter().filter(|c| on_path.contains(c)).cloned());
        directories.extend(candidates.iter().filter(|c| !on_path.contains(c)).cloned());
        let mut seen = Vec::new();
        for directory in directories {
            if seen.contains(&directory) {
                continue;
            }
            seen.push(directory.clone());
            if std::fs::create_dir_all(&directory).is_err() {
                continue;
            }
            let link = directory.join(CLI_BIN_NAME);
            if link_launcher(
                &launcher,
                &link,
                replaced.as_deref() == Some(link.as_path()),
            )
            .is_err()
            {
                continue;
            }
            if let Some(old) = replaced.as_ref().filter(|old| **old != link) {
                let _ = std::fs::remove_file(old);
            }
            return Ok(self.state());
        }
        Err(format!(
            "Another {CLI_BIN_NAME} command is already in ~/.local/bin and ~/bin, or neither is writable. Run the launcher directly at {}.",
            launcher.display()
        ))
    }

    pub fn uninstall(&self) -> Result<CliCommandState, String> {
        let _changing = self.changing.lock().expect("cli command lock");
        if self.windows() {
            let marker = self.environment.userdata.join(WINDOWS_PATH_MARKER_FILE);
            if marker.exists() {
                let launcher = self.launcher();
                windows::remove_from_user_path(
                    launcher.parent().expect("the launcher has a folder"),
                )?;
                let _ = std::fs::remove_file(marker);
            }
            return Ok(self.state());
        }
        for directory in self.known_locations() {
            let link = directory.join(CLI_BIN_NAME);
            if Self::is_our_link(&link) {
                std::fs::remove_file(&link)
                    .map_err(|_| format!("Could not remove {}.", link.display()))?;
            }
        }
        Ok(self.state())
    }

    pub fn add_to_path(&self) -> Result<CliCommandState, String> {
        let _changing = self.changing.lock().expect("cli command lock");
        let installed = self
            .installed_at()
            .filter(|link| self.windows() || self.leads_here(link))
            .ok_or_else(|| format!("Install the {CLI_BIN_NAME} command first."))?;
        let setup = self
            .startup_line(&installed)
            .ok_or_else(|| format!("Cannot add {CLI_BIN_NAME} to this shell's PATH."))?;
        if let Some(shadow) = self.foreign_first_on_path() {
            return Err(format!(
                "Another {CLI_BIN_NAME} at {} runs first; it is left in place.",
                shadow.display()
            ));
        }
        if !self.folder_on_path(&installed) && !Self::has_line(&setup) {
            let append = || -> std::io::Result<()> {
                if let Some(folder) = setup.path.parent() {
                    std::fs::create_dir_all(folder)?;
                }
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&setup.path)?;
                writeln!(file, "\n# Added by {BRAND_NAME}\n{}", setup.line)
            };
            append().map_err(|_| format!("Could not add {CLI_BIN_NAME} to {}.", setup.file))?;
        }
        Ok(self.state())
    }
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// Links `link` to the launcher; our own old link is swapped in place, anything else stays.
fn link_launcher(launcher: &Path, link: &Path, replace: bool) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        if !replace {
            return symlink(launcher, link);
        }
        let staging = link.with_extension(format!("{}.tmp", std::process::id()));
        symlink(launcher, &staging)?;
        std::fs::rename(&staging, link).inspect_err(|_| {
            let _ = std::fs::remove_file(&staging);
        })
    }
    #[cfg(not(unix))]
    {
        let _ = (launcher, link, replace);
        Err(std::io::Error::other(
            "Windows puts the launcher folder on PATH instead",
        ))
    }
}

fn moved_message() -> String {
    format!("{BRAND_NAME} has moved or been removed. Open the app once to update this command.")
}

fn render_unix_launcher(target: &LauncherTarget) -> String {
    let usage = crate::utils::sh_quote(&format!("Usage: {CLI_BIN_NAME} [folder]"));
    let launch = match target {
        LauncherTarget::Executable(app) => format!(
            "app={app}\n\
             if [ ! -e \"$app\" ]; then\n  echo {moved} >&2\n  exit 1\nfi\n\
             if [ -n \"$url\" ]; then\n  nohup \"$app\" \"$url\" >/dev/null 2>&1 &\n\
             else\n  nohup \"$app\" >/dev/null 2>&1 &\nfi\n",
            app = crate::utils::sh_quote(&app.display().to_string()),
            moved = crate::utils::sh_quote(&moved_message()),
        ),
        LauncherTarget::MacBundle => format!(
            "if [ -n \"$url\" ]; then\n  exec open -b {id} \"$url\"\nfi\nexec open -b {id}\n",
            id = crate::utils::sh_quote(APP_ID),
        ),
    };
    format!(
        "#!/bin/sh\n\
         # {MARKER}\n\
         url=\n\
         case $# in\n\
         0) ;;\n\
         1)\n  case $1 in\n  -h|--help) echo {usage}; exit 0 ;;\n  esac\n  \
         dir=$(CDPATH= cd -- \"$1\" 2>/dev/null && pwd -P) || {{\n    \
         echo \"{CLI_BIN_NAME}: $1 is not a folder.\" >&2\n    exit 1\n  }}\n  \
         # Every byte is percent-encoded, so any folder name survives the link.\n  \
         url=\"{URL_SCHEME}://open?path=$(printf '%s' \"$dir\" | od -An -tx1 -v | tr -d ' \\n' | sed 's/../%&/g')\"\n  \
         ;;\n\
         *) echo {usage} >&2; exit 2 ;;\n\
         esac\n\
         {launch}"
    )
}

/// cmd.exe expands `%` even inside quotes, and a parenthesized block would end at the `)` of
/// "Program Files (x86)", so the script uses labels.
fn render_windows_launcher(target: &LauncherTarget) -> String {
    let app = match target {
        LauncherTarget::Executable(app) => app.display().to_string().replace('%', "%%"),
        LauncherTarget::MacBundle => String::new(),
    };
    let usage = format!("Usage: {CLI_BIN_NAME} [folder]");
    [
        "@echo off".to_string(),
        format!("rem {MARKER}"),
        "setlocal EnableExtensions DisableDelayedExpansion".to_string(),
        format!("set \"app={app}\""),
        "if exist \"%app%\" goto run".to_string(),
        format!("echo {} 1>&2", moved_message()),
        "exit /b 1".to_string(),
        ":run".to_string(),
        "if \"%~1\"==\"\" goto launch".to_string(),
        "if /i \"%~1\"==\"--help\" goto help".to_string(),
        "if not \"%~2\"==\"\" goto usage".to_string(),
        "if not exist \"%~f1\\\" goto notfolder".to_string(),
        format!("start \"\" \"%app%\" \"{URL_SCHEME}://open?path=%~f1\""),
        "exit /b 0".to_string(),
        ":launch".to_string(),
        "start \"\" \"%app%\"".to_string(),
        "exit /b 0".to_string(),
        ":help".to_string(),
        format!("echo {usage}"),
        "exit /b 0".to_string(),
        ":usage".to_string(),
        format!("echo {usage} 1>&2"),
        "exit /b 2".to_string(),
        ":notfolder".to_string(),
        format!("echo {CLI_BIN_NAME}: %1 is not a folder. 1>&2"),
        "exit /b 1".to_string(),
        String::new(),
    ]
    .join("\r\n")
}

/// The user PATH lives in the registry; PowerShell keeps its REG_EXPAND_SZ type and tells
/// Explorer about the change. A failed read exits nonzero so PATH is never replaced wholesale.
mod windows {
    use std::path::Path;

    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
if ($env:NOT3_SET -eq '1') {
  $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
  $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
  if ($key.GetValueNames() -contains 'Path' -and $key.GetValueKind('Path') -eq 'String') {
    $kind = [Microsoft.Win32.RegistryValueKind]::String
  }
  $key.SetValue('Path', $env:NOT3_PATH, $kind)
  Add-Type -Namespace Not3 -Name Env -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern System.IntPtr SendMessageTimeout(System.IntPtr hWnd, uint Msg, System.UIntPtr wParam, string lParam, uint fuFlags, uint uTimeout, out System.UIntPtr lpdwResult);'
  $result = [System.UIntPtr]::Zero
  [void][Not3.Env]::SendMessageTimeout([System.IntPtr]0xffff, 0x1A, [System.UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$result)
} else {
  $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
  $value = if ($key) { $key.GetValue('Path', '', 'DoNotExpandEnvironmentNames') } else { '' }
  [Console]::Out.Write([Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes([string]$value)))
}
"#;

    fn powershell(set: Option<&str>) -> Result<String, String> {
        use base64::Engine;
        let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"));
        let program = root.map_or_else(
            || "powershell.exe".into(),
            |root| {
                Path::new(&root)
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
                    .into_os_string()
            },
        );
        let mut command = std::process::Command::new(program);
        command
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                SCRIPT,
            ])
            .env("NOT3_SET", if set.is_some() { "1" } else { "0" })
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if let Some(value) = set {
            command.env("NOT3_PATH", value);
        }
        let output = command.output().map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!("powershell exited with {}", output.status));
        }
        let encoded = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| error.to_string())?;
        Ok(String::from_utf8_lossy(&decoded).into_owned())
    }

    fn entries() -> Result<Vec<String>, String> {
        let value = powershell(None)
            .map_err(|_| "Could not read your PATH, so it was left unchanged.".to_string())?;
        Ok(value
            .split(';')
            .filter(|entry| !entry.is_empty())
            .map(str::to_string)
            .collect())
    }

    fn same(entry: &str, folder: &Path) -> bool {
        let trim = |value: &str| value.trim_end_matches(['\\', '/']).to_lowercase();
        trim(entry) == trim(&folder.display().to_string())
    }

    pub fn user_path_has(folder: &Path) -> Result<bool, String> {
        Ok(entries()?.iter().any(|entry| same(entry, folder)))
    }

    pub fn add_to_user_path(folder: &Path) -> Result<(), String> {
        let shown = folder.display().to_string();
        // PATH would split the folder at the `;`.
        if shown.contains(';') {
            return Err(format!("{shown} cannot go on PATH because it has a \";\"."));
        }
        let mut entries = entries()?;
        if entries.iter().any(|entry| same(entry, folder)) {
            return Ok(());
        }
        entries.push(shown);
        powershell(Some(&entries.join(";")))
            .map(|_| ())
            .map_err(|_| "Could not update your PATH.".to_string())
    }

    pub fn remove_from_user_path(folder: &Path) -> Result<(), String> {
        let entries = entries()?;
        let kept: Vec<&String> = entries
            .iter()
            .filter(|entry| !same(entry, folder))
            .collect();
        if kept.len() == entries.len() {
            return Ok(());
        }
        let joined = kept
            .iter()
            .map(|entry| entry.as_str())
            .collect::<Vec<_>>()
            .join(";");
        powershell(Some(&joined))
            .map(|_| ())
            .map_err(|_| "Could not update your PATH.".to_string())
    }
}

/// The command for this install, made on first use: on macOS reading the PATH a terminal sees
/// starts the login shell, which a GUI launch does not inherit.
#[derive(Default)]
pub struct CliCommands(std::sync::OnceLock<CliCommand>);

impl CliCommands {
    fn get(&self, app: &tauri::AppHandle) -> &CliCommand {
        use tauri::Manager;
        self.0.get_or_init(|| {
            let home = app.path().home_dir().unwrap_or_default();
            #[cfg(unix)]
            let path = crate::sidecar::login_shell_path();
            #[cfg(not(unix))]
            let path: Option<OsString> = None;
            let target = if cfg!(target_os = "macos") {
                LauncherTarget::MacBundle
            } else {
                // An AppImage mounts somewhere new each run; the launcher starts the image.
                LauncherTarget::Executable(
                    std::env::var_os("APPIMAGE")
                        .map(PathBuf::from)
                        .or_else(|| std::env::current_exe().ok())
                        .unwrap_or_default(),
                )
            };
            CliCommand::new(CliEnvironment {
                userdata: home.join(crate::brand::HOME_DIR_NAME).join("userdata"),
                path: path
                    .or_else(|| std::env::var_os("PATH"))
                    .unwrap_or_default(),
                shell: std::env::var("SHELL").ok(),
                config_home: std::env::var("XDG_CONFIG_HOME").ok(),
                zdotdir: std::env::var("ZDOTDIR").ok(),
                home,
                target,
                packaged: !tauri::is_dev(),
            })
        })
    }

    async fn run(
        app: tauri::AppHandle,
        action: fn(&CliCommand) -> Result<CliCommandState, String>,
    ) -> Result<CliCommandState, String> {
        tauri::async_runtime::spawn_blocking(move || {
            use tauri::Manager;
            action(app.state::<CliCommands>().get(&app))
        })
        .await
        .map_err(|error| error.to_string())?
    }
}

#[tauri::command]
#[specta::specta]
pub async fn cli_command_get_state(app: tauri::AppHandle) -> Result<CliCommandState, String> {
    CliCommands::run(app, |command| Ok(command.state())).await
}

#[tauri::command]
#[specta::specta]
pub async fn cli_command_install(app: tauri::AppHandle) -> Result<CliCommandState, String> {
    CliCommands::run(app, CliCommand::install).await
}

#[tauri::command]
#[specta::specta]
pub async fn cli_command_uninstall(app: tauri::AppHandle) -> Result<CliCommandState, String> {
    CliCommands::run(app, CliCommand::uninstall).await
}

#[tauri::command]
#[specta::specta]
pub async fn cli_command_add_to_path(app: tauri::AppHandle) -> Result<CliCommandState, String> {
    CliCommands::run(app, CliCommand::add_to_path).await
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::commands::app_activation::workspace_root;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    #[test]
    fn install_puts_the_launcher_on_path_and_it_opens_folders_in_the_app() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let opened = home.join("opened-link");
        let app = home.join("fake-app");
        std::fs::write(
            &app,
            format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n", opened.display()),
        )
        .unwrap();
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}/.local/bin:/usr/bin:/bin", home.display());
        let command = CliCommand::new(CliEnvironment {
            home: home.clone(),
            userdata: home.join(".not3/userdata"),
            path: path.into(),
            shell: Some("/bin/bash".into()),
            config_home: None,
            zdotdir: None,
            target: LauncherTarget::Executable(app),
            packaged: true,
        });

        let installed = command.install().unwrap();
        let link = home.join(".local/bin/not3");
        assert_eq!(installed.installed_path.as_deref(), link.to_str());
        assert!(installed.on_path);
        assert_eq!(command.state(), installed);

        let folder = home.join("my project ü");
        std::fs::create_dir(&folder).unwrap();
        let status = std::process::Command::new(&link)
            .arg(&folder)
            .status()
            .unwrap();
        assert!(status.success());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !opened.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let link_url = tauri::Url::parse(&std::fs::read_to_string(&opened).unwrap()).unwrap();
        assert_eq!(workspace_root(&link_url).as_deref(), folder.to_str());
    }
}
