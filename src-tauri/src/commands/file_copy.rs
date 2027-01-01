//! Only bytes of an already authorized asset cross this boundary. The shell never opens a
//! path supplied by a remote machine or fetches a URL on behalf of the renderer.
use crate::snapshot::MAIN_WEBVIEW;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use specta::Type;
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::{Manager, Webview};
use tempfile::TempDir;

/// The main webview also checks the size while reading to avoid a large IPC payload.
const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum FileCopyResult {
    Copied,
    Superseded,
    TooLarge,
    WriteFailed,
    ClipboardFailed,
}

#[derive(Default)]
struct Current {
    version: u64,
    // Native clipboards hold a file reference. Keep it alive until the next successful copy.
    directory: Option<TempDir>,
}

#[derive(Clone, Default)]
pub struct CopiedFiles(Arc<Mutex<Current>>);

impl CopiedFiles {
    fn begin(&self) -> u64 {
        let mut current = self.0.lock().expect("file clipboard lock");
        current.version = current.version.wrapping_add(1);
        current.version
    }

    fn publish(
        &self,
        version: u64,
        (directory, path): (TempDir, PathBuf),
        write: impl FnOnce(&Path) -> bool,
    ) -> FileCopyResult {
        let mut current = self.0.lock().expect("file clipboard lock");
        if version != current.version {
            return FileCopyResult::Superseded;
        }
        if !write(&path) {
            return FileCopyResult::ClipboardFailed;
        }
        current.directory = Some(directory);
        FileCopyResult::Copied
    }

    pub fn clear(&self) {
        let mut current = self.0.lock().expect("file clipboard lock");
        current.version = current.version.wrapping_add(1);
        current.directory = None;
    }
}

/// A portable single path component. Strip control and bidi override characters, Windows
/// device names and alternate stream separators even when receiving a file on another OS.
fn safe_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut safe = name.replace(
        |c: char| {
            c.is_control()
                || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        },
        "_",
    );
    safe.truncate(safe.trim_end_matches([' ', '.']).len());
    if safe.is_empty() {
        return "file".into();
    }
    // Leave room for the temporary directory on systems with short path limits.
    const LIMIT: usize = 159;
    if safe.len() > LIMIT {
        let suffix = safe
            .rfind('.')
            .map(|index| &safe[index..])
            .filter(|s| s.len() <= 32)
            .unwrap_or_default();
        let end = safe.floor_char_boundary(LIMIT - suffix.len());
        safe = format!("{}{}", safe[..end].trim_end_matches([' ', '.']), suffix);
        if safe.is_empty() {
            return "file".into();
        }
    }
    let stem = safe
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.chars().count() == 1 && "0123456789¹²³".contains(suffix)
            })
        })
    {
        safe.insert(0, '_');
    }
    safe
}

fn mark_downloaded(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let seconds = chrono::Utc::now().timestamp();
        let brand = crate::brand::BRAND_NAME;
        let flags = format!("0081;{seconds:x};{brand};");
        let _ = xattr::set(path, "com.apple.quarantine", flags.as_bytes());
    }
    #[cfg(windows)]
    {
        let mut zone = path.as_os_str().to_owned();
        zone.push(":Zone.Identifier");
        let _ = std::fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = path;
}

fn stage(name: &str, encoded: &str, limit: usize) -> Result<(TempDir, PathBuf), FileCopyResult> {
    use FileCopyResult::{TooLarge, WriteFailed};
    if encoded.len() > limit.div_ceil(3) * 4 {
        return Err(TooLarge);
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| WriteFailed)?;
    if bytes.len() > limit {
        return Err(TooLarge);
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix("not3-copy-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let directory = builder.tempdir().map_err(|_| WriteFailed)?;
    let path = directory.path().join(safe_name(name));
    let mut file = File::create_new(&path).map_err(|_| WriteFailed)?;
    file.write_all(&bytes).map_err(|_| WriteFailed)?;
    drop(file);
    mark_downloaded(&path);
    Ok((directory, path))
}

fn publish_native(path: &Path) -> bool {
    #[cfg(desktop)]
    {
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set().file_list(&[path]))
            .is_ok()
    }
    #[cfg(not(desktop))]
    {
        let _ = path;
        false
    }
}

/// Places a temporary file on the native clipboard. No filesystem paths are accepted from JS.
#[tauri::command]
#[specta::specta]
pub async fn copy_file(webview: Webview, name: String, data_base64: String) -> FileCopyResult {
    if webview.label() != MAIN_WEBVIEW
        && !webview
            .state::<super::thread_window::ThreadWindows>()
            .allows(webview.label(), "copy_file")
    {
        return FileCopyResult::ClipboardFailed;
    }
    let copies = webview.state::<CopiedFiles>().inner().clone();
    let version = copies.begin();
    tauri::async_runtime::spawn_blocking(move || match stage(&name, &data_base64, MAX_BYTES) {
        Ok(staged) => copies.publish(version, staged, publish_native),
        Err(error) => error,
    })
    .await
    .unwrap_or(FileCopyResult::WriteFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_name_cannot_change_the_directory_or_create_a_device_or_stream() {
        assert_eq!(safe_name("../../../../.env"), ".env");
        assert_eq!(safe_name(r"C:\Windows\NUL.txt"), "_NUL.txt");
        assert_eq!(safe_name("report:content"), "report_content");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name("a\u{202e}gpj.exe"), "a_gpj.exe");
        assert_eq!(safe_name("Lpt². "), "_Lpt²");
        assert_eq!(safe_name(&format!("NUL{}x", " ".repeat(180))), "_NUL");
        let name = safe_name(&format!("{}.txt", "🎉".repeat(70)));
        assert!(name.len() <= 160 && name.ends_with(".txt"));
    }

    #[test]
    fn bounds_encoded_and_decoded_data_and_preserves_binary_bytes() {
        assert_eq!(stage("x", "AQID", 2).unwrap_err(), FileCopyResult::TooLarge);
        assert_eq!(
            stage("x", "AQIDBA==", 3).unwrap_err(),
            FileCopyResult::TooLarge
        );
        assert_eq!(
            stage("x", "??", 3).unwrap_err(),
            FileCopyResult::WriteFailed
        );
        let (dir, file) = stage("../test.bin", "AP8=", 2).unwrap();
        assert_eq!(file, dir.path().join("test.bin"));
        assert_eq!(std::fs::read(&file).unwrap(), [0, 255]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                dir.path().metadata().unwrap().permissions().mode() & 0o077,
                0
            );
        }
        drop(dir);
        assert!(!file.exists());
    }

    #[test]
    fn stages_cleanup_without_replacing_a_newer_or_successful_copy() {
        let copies = CopiedFiles::default();
        let stale = copies.begin();
        let current = copies.begin();
        let first = stage("file.txt", "YQ==", 4).unwrap();
        let path = first.1.clone();
        assert_eq!(
            copies.publish(current, first, |p| p == path),
            FileCopyResult::Copied
        );
        let late = stage("late.txt", "", 4).unwrap();
        let late_path = late.1.clone();
        assert_eq!(
            copies.publish(stale, late, |_| panic!("stale write")),
            FileCopyResult::Superseded
        );
        assert!(!late_path.exists());
        let failed = stage("bad.txt", "", 4).unwrap();
        let failed_path = failed.1.clone();
        assert_eq!(
            copies.publish(copies.begin(), failed, |_| false),
            FileCopyResult::ClipboardFailed
        );
        assert!(!failed_path.exists() && path.exists());
        let next = stage("next.txt", "", 4).unwrap();
        let next_path = next.1.clone();
        assert_eq!(
            copies.publish(copies.begin(), next, |_| true),
            FileCopyResult::Copied
        );
        assert!(!path.exists() && next_path.exists());
        copies.clear();
        assert!(!next_path.exists());
    }
}
