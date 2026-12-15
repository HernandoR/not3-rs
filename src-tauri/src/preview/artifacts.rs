//! Saved preview captures (screenshots and recordings) under
//! `<app_local_data_dir>/preview-artifacts/`. Every read, reveal, clipboard copy, and save validates
//! identifiers and verifies that canonical paths stay strictly inside that directory.

use base64::Engine;
use serde::Serialize;
use specta::Type;
#[cfg(unix)]
use std::ffi::CString;
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::path::{Component, Path, PathBuf};
use tauri::{AppHandle, Manager};

pub const ARTIFACTS_DIR_NAME: &str = "preview-artifacts";
pub const MAX_RECORDING_SAVE_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_ARTIFACT_READ_BYTES: u64 = 50 * 1024 * 1024;
const MAX_ARTIFACT_ID_LEN: usize = 255;

/// `DesktopPreviewRecordingArtifact` in `packages/contracts/src/ipc.ts`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRecordingArtifact {
    pub id: String,
    pub tab_id: String,
    pub path: String,
    pub mime_type: String,
    pub size_bytes: u32,
    pub created_at: String,
}

pub fn artifacts_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(|error| error.to_string())?
        .join(ARTIFACTS_DIR_NAME))
}

pub fn validate_tab_id(tab_id: &str) -> Result<(), String> {
    if tab_id.is_empty() || tab_id.trim() != tab_id {
        return Err("Preview tabId must be a trimmed non-empty string.".to_string());
    }
    Ok(())
}

pub fn validate_artifact_id(artifact_id: &str) -> Result<(), String> {
    if artifact_id.is_empty()
        || artifact_id.len() > MAX_ARTIFACT_ID_LEN
        || artifact_id == "."
        || artifact_id.contains("..")
        || !artifact_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(format!("Invalid preview artifact id: {artifact_id}"));
    }
    Ok(())
}

pub fn extension_for_mime_type(mime_type: &str) -> Result<&'static str, String> {
    let base = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "video/webm" => Ok("webm"),
        "video/mp4" => Ok("mp4"),
        "video/quicktime" => Ok("mov"),
        "video/x-matroska" => Ok("mkv"),
        "video/ogg" => Ok("ogv"),
        "image/png" => Ok("png"),
        "image/jpeg" => Ok("jpg"),
        "image/webp" => Ok("webp"),
        _ => Err(format!(
            "Unsupported preview artifact mimeType: {mime_type}"
        )),
    }
}

fn canonical_artifacts_dir(dir: &Path) -> Result<PathBuf, String> {
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|error| format!("Preview artifacts directory is unavailable: {error}"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err("Preview artifacts directory is invalid.".to_string());
    }
    let canonical = std::fs::canonicalize(dir)
        .map_err(|error| format!("Preview artifacts directory is unavailable: {error}"))?;
    if !canonical.is_dir() {
        return Err("Preview artifacts directory is invalid.".to_string());
    }
    Ok(canonical)
}

fn ensure_canonical_artifacts_dir(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("Could not create preview artifacts directory: {error}"))?;
    canonical_artifacts_dir(dir)
}

/// A trusted handle to the artifacts directory. A path is authorized relative to this directory
/// and then opened through this handle, so a concurrent filesystem change cannot move the open
/// outside it.
struct ArtifactsDir {
    canonical: PathBuf,
    #[cfg(any(unix, windows))]
    handle: File,
}

impl ArtifactsDir {
    fn open(dir: &Path) -> Result<Self, String> {
        let canonical = canonical_artifacts_dir(dir)?;
        #[cfg(any(unix, windows))]
        let handle = open_dir_handle(&canonical)?;
        Ok(Self {
            canonical,
            #[cfg(any(unix, windows))]
            handle,
        })
    }

    /// The path below the artifacts directory that `raw_path` names. The parent is resolved first
    /// only to authorize it against the artifacts directory; the returned relative path is then
    /// opened without following symlinks or reparse points.
    fn relative_path(&self, raw_path: &str) -> Result<PathBuf, String> {
        if raw_path.trim().is_empty() || raw_path.contains('\0') {
            return Err("Preview artifact path must be non-empty.".to_string());
        }
        if raw_path.ends_with(std::path::MAIN_SEPARATOR)
            || (cfg!(windows) && raw_path.ends_with('/'))
        {
            return Err(format!(
                "Preview artifact is not a regular file: {raw_path}"
            ));
        }
        let candidate = Path::new(raw_path);
        if !candidate.is_absolute() {
            return Err(format!(
                "Preview artifact path {raw_path} is outside {}",
                self.canonical.display()
            ));
        }
        let Some(Component::Normal(file_name)) = candidate.components().next_back() else {
            return Err(format!(
                "Preview artifact is not a regular file: {raw_path}"
            ));
        };
        let parent = candidate
            .parent()
            .ok_or_else(|| format!("Preview artifact does not exist: {raw_path}"))?;
        let canonical_parent = std::fs::canonicalize(parent)
            .map_err(|_| format!("Preview artifact does not exist: {raw_path}"))?;
        let relative_parent = canonical_parent
            .strip_prefix(&self.canonical)
            .map_err(|_| {
                format!(
                    "Preview artifact path {raw_path} is outside {}",
                    self.canonical.display()
                )
            })?;
        Ok(relative_parent.join(file_name))
    }

    fn open_relative(&self, relative: &Path) -> Result<File, String> {
        open_regular_file_no_follow(self, relative)
    }

    fn path_of(&self, relative: &Path) -> PathBuf {
        self.canonical.join(relative)
    }
}

#[cfg(unix)]
fn open_dir_handle(canonical: &Path) -> Result<File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.read(true);
    options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let handle = options
        .open(canonical)
        .map_err(|error| format!("Preview artifacts directory is unavailable: {error}"))?;
    let meta = handle
        .metadata()
        .map_err(|error| format!("Preview artifacts directory is unavailable: {error}"))?;
    if !meta.is_dir() {
        return Err("Preview artifacts directory is invalid.".to_string());
    }
    Ok(handle)
}

/// Opens `relative` beneath the trusted directory handle, walking each component with `O_NOFOLLOW`
/// and checking the opened file's own metadata. `O_NONBLOCK` keeps a FIFO or other special file
/// from blocking the open before the regular-file check rejects it.
#[cfg(unix)]
fn open_regular_file_no_follow(dir: &ArtifactsDir, relative: &Path) -> Result<File, String> {
    let mut components = relative.components().peekable();
    let mut owned_dir: Option<File> = None;
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err("Preview artifact is not a regular file.".to_string());
        };
        let name = CString::new(name.as_bytes())
            .map_err(|_| "Preview artifact path is not valid.".to_string())?;
        let is_last = components.peek().is_none();
        let flags = if is_last {
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY
        } else {
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC
        };
        let parent_fd = owned_dir
            .as_ref()
            .map_or_else(|| dir.handle.as_raw_fd(), |file| file.as_raw_fd());
        let fd = unsafe { libc::openat(parent_fd, name.as_ptr(), flags, 0) };
        if fd < 0 {
            let error = std::io::Error::last_os_error();
            return Err(format!("Could not open preview artifact: {error}"));
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let meta = file
            .metadata()
            .map_err(|error| format!("Could not inspect preview artifact: {error}"))?;
        if is_last {
            if !meta.is_file() {
                return Err("Preview artifact is not a regular file.".to_string());
            }
            return Ok(file);
        }
        if !meta.is_dir() {
            return Err("Preview artifact is not a regular file.".to_string());
        }
        owned_dir = Some(file);
    }
    Err("Preview artifact is not a regular file.".to_string())
}

#[cfg(windows)]
fn open_dir_handle(canonical: &Path) -> Result<File, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_TRAVERSE,
    };

    let mut options = OpenOptions::new();
    options.read(true);
    options.access_mode(FILE_GENERIC_READ | FILE_TRAVERSE);
    options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    let handle = options
        .open(canonical)
        .map_err(|error| format!("Preview artifacts directory is unavailable: {error}"))?;
    let meta = handle
        .metadata()
        .map_err(|error| format!("Preview artifacts directory is unavailable: {error}"))?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY == 0
    {
        return Err("Preview artifacts directory is invalid.".to_string());
    }
    Ok(handle)
}

#[cfg(windows)]
fn open_windows_relative(parent: &File, name: &OsStr, directory: bool) -> Result<File, String> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{
        NtCreateFile, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
        FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    };
    use windows_sys::Win32::Foundation::{OBJ_CASE_INSENSITIVE, UNICODE_STRING};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
    };
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

    let wide: Vec<u16> = name.encode_wide().collect();
    let length = wide
        .len()
        .checked_mul(std::mem::size_of::<u16>())
        .and_then(|length| u16::try_from(length).ok())
        .ok_or_else(|| "Preview artifact path is not valid.".to_string())?;
    if length == 0 {
        return Err("Preview artifact path is not valid.".to_string());
    }
    let object_name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: wide.as_ptr() as *mut u16,
    };
    let mut attributes = OBJECT_ATTRIBUTES::default();
    attributes.Length = std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32;
    attributes.RootDirectory = parent.as_raw_handle();
    attributes.ObjectName = &object_name;
    attributes.Attributes = OBJ_CASE_INSENSITIVE;

    let access = if directory {
        FILE_GENERIC_READ | FILE_TRAVERSE
    } else {
        FILE_GENERIC_READ
    };
    let create_options = FILE_OPEN_REPARSE_POINT
        | FILE_SYNCHRONOUS_IO_NONALERT
        | if directory {
            FILE_DIRECTORY_FILE
        } else {
            FILE_NON_DIRECTORY_FILE
        };
    let mut handle: windows_sys::Win32::Foundation::HANDLE = std::ptr::null_mut();
    let mut io_status = IO_STATUS_BLOCK::default();
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attributes,
            &mut io_status,
            std::ptr::null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            create_options,
            std::ptr::null(),
            0,
        )
    };
    if status < 0 {
        return Err(format!(
            "Could not open preview artifact: NTSTATUS 0x{:08X}",
            status as u32
        ));
    }
    if handle.is_null() {
        return Err("Could not open preview artifact.".to_string());
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}

/// Opens `relative` by walking each component through the trusted directory handle with
/// `NtCreateFile`, opening reparse points themselves and rejecting them before continuing.
#[cfg(windows)]
fn open_regular_file_no_follow(dir: &ArtifactsDir, relative: &Path) -> Result<File, String> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    let mut components = relative.components().peekable();
    let mut owned_dir: Option<File> = None;
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err("Preview artifact is not a regular file.".to_string());
        };
        let is_last = components.peek().is_none();
        let parent = owned_dir.as_ref().unwrap_or(&dir.handle);
        let file = open_windows_relative(parent, name, !is_last)?;
        let meta = file
            .metadata()
            .map_err(|error| format!("Could not inspect preview artifact: {error}"))?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("Preview artifact is not a regular file.".to_string());
        }
        if is_last {
            if !meta.is_file() {
                return Err("Preview artifact is not a regular file.".to_string());
            }
            return Ok(file);
        }
        if !meta.is_dir() {
            return Err("Preview artifact is not a regular file.".to_string());
        }
        owned_dir = Some(file);
    }
    Err("Preview artifact is not a regular file.".to_string())
}

#[cfg(not(any(unix, windows)))]
fn open_regular_file_no_follow(_dir: &ArtifactsDir, _relative: &Path) -> Result<File, String> {
    Err("Preview artifacts are not available on this platform.".to_string())
}

/// Validates and opens `raw_path` beneath `dir`, returning the trusted path of the opened file.
pub fn resolve_existing_artifact_path(dir: &Path, raw_path: &str) -> Result<PathBuf, String> {
    let artifacts = ArtifactsDir::open(dir)?;
    let relative = artifacts.relative_path(raw_path)?;
    let _file = artifacts.open_relative(&relative)?;
    Ok(artifacts.path_of(&relative))
}

fn read_capped(file: File, max_bytes: u64, what: &str) -> Result<Vec<u8>, String> {
    let meta = file
        .metadata()
        .map_err(|error| format!("Could not inspect {what}: {error}"))?;
    if meta.len() > max_bytes {
        return Err(format!(
            "{what} is {} bytes; the limit is {max_bytes}.",
            meta.len()
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read {what}: {error}"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!("{what} exceeds the {max_bytes} byte limit."));
    }
    Ok(bytes)
}

fn write_atomic_new(final_path: &Path, temp_path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp_path)
        .map_err(|error| format!("Could not stage preview artifact: {error}"))?;
    let write_result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(temp_path);
        return Err(format!("Could not write preview artifact: {error}"));
    }
    if let Err(error) = std::fs::rename(temp_path, final_path) {
        let _ = std::fs::remove_file(temp_path);
        return Err(format!("Could not finalize preview artifact: {error}"));
    }
    Ok(())
}

pub fn save_recording(
    dir: &Path,
    tab_id: &str,
    mime_type: &str,
    data_base64: &str,
) -> Result<PreviewRecordingArtifact, String> {
    validate_tab_id(tab_id)?;
    let extension = extension_for_mime_type(mime_type)?;
    let trimmed_mime = mime_type.trim();

    let max_encoded_len = (MAX_RECORDING_SAVE_BYTES / 3 + 1) * 4;
    if data_base64.len() > max_encoded_len {
        return Err(format!(
            "Preview recording exceeds the {MAX_RECORDING_SAVE_BYTES} byte limit."
        ));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64)
        .map_err(|_| "Preview recording data must be valid base64.".to_string())?;
    if bytes.len() > MAX_RECORDING_SAVE_BYTES {
        return Err(format!(
            "Preview recording is {} bytes; the limit is {MAX_RECORDING_SAVE_BYTES}.",
            bytes.len()
        ));
    }
    let size_bytes = u32::try_from(bytes.len())
        .map_err(|_| "Preview recording size exceeds supported bounds.".to_string())?;

    let canonical_dir = ensure_canonical_artifacts_dir(dir)?;
    let millis = chrono::Utc::now().timestamp_millis().max(0);
    let id = format!("browser-recording-{millis}-{}", crate::utils::random_hex(6));
    let filename = format!("{id}.{extension}");
    let final_path = canonical_dir.join(&filename);
    let temp_path = canonical_dir.join(format!(".{filename}.{}.tmp", crate::utils::random_hex(4)));

    write_atomic_new(&final_path, &temp_path, &bytes)?;

    Ok(PreviewRecordingArtifact {
        id,
        tab_id: tab_id.to_string(),
        path: final_path.to_string_lossy().into_owned(),
        mime_type: trimmed_mime.to_string(),
        size_bytes,
        created_at: crate::utils::now(),
    })
}

fn find_artifact_in_dir(canonical_dir: &Path, artifact_id: &str) -> Result<PathBuf, String> {
    let entries = std::fs::read_dir(canonical_dir)
        .map_err(|_| format!("Preview capture {artifact_id} is unavailable."))?;

    let mut exact_match: Option<PathBuf> = None;
    let mut stem_matches: Vec<PathBuf> = Vec::new();

    for entry in entries.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if name.starts_with('.') || name.ends_with(".tmp") {
            continue;
        }
        let filename = PathBuf::from(name);
        if name == artifact_id {
            exact_match = Some(filename);
            break;
        }
        if Path::new(name).file_stem() == Some(OsStr::new(artifact_id)) {
            stem_matches.push(filename);
        }
    }

    if let Some(path) = exact_match {
        return Ok(path);
    }
    if stem_matches.len() == 1 {
        return Ok(stem_matches.into_iter().next().expect("one stem match"));
    }
    Err(format!("Preview capture {artifact_id} is unavailable."))
}

pub fn read_artifact(dir: &Path, artifact_id: &str, max_bytes: f64) -> Result<String, String> {
    validate_artifact_id(artifact_id)?;
    if !max_bytes.is_finite() || max_bytes <= 0.0 || max_bytes.fract() != 0.0 {
        return Err("maxBytes must be a positive integer.".to_string());
    }
    let requested_max = if max_bytes >= u64::MAX as f64 {
        u64::MAX
    } else {
        max_bytes as u64
    };
    let effective_max = requested_max.min(MAX_ARTIFACT_READ_BYTES);

    let artifacts = ArtifactsDir::open(dir)
        .map_err(|_| format!("Preview capture {artifact_id} is unavailable."))?;
    let relative = find_artifact_in_dir(&artifacts.canonical, artifact_id)?;
    let file = artifacts
        .open_relative(&relative)
        .map_err(|_| format!("Preview capture {artifact_id} is unavailable."))?;
    let what = format!("Preview capture {artifact_id}");
    let bytes = read_capped(file, effective_max, &what)?;

    Ok(base64::engine::general_purpose::STANDARD.encode(&bytes))
}

pub fn read_artifact_png_bytes(dir: &Path, raw_path: &str) -> Result<Vec<u8>, String> {
    let artifacts = ArtifactsDir::open(dir)?;
    let relative = artifacts.relative_path(raw_path)?;
    let file = artifacts.open_relative(&relative)?;
    let is_png = relative
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
    if !is_png {
        return Err("Only PNG preview artifacts can be copied to the clipboard.".to_string());
    }
    read_capped(file, MAX_ARTIFACT_READ_BYTES, "Preview PNG artifact")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn validates_artifact_ids_strictly() {
        for valid in ["browser-recording-123-abcd", "shot_01.png", "a.b-c_d", "A0"] {
            assert!(validate_artifact_id(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "",
            ".",
            "..",
            "../secret",
            "a/../b",
            "a..b",
            "sub/file",
            r"sub\file",
            "/abs/path",
            "with space",
            "bad\0null",
            "bad?query",
        ] {
            assert!(validate_artifact_id(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn maps_only_safe_media_mime_types() {
        assert_eq!(extension_for_mime_type("video/webm").unwrap(), "webm");
        assert_eq!(
            extension_for_mime_type("video/webm;codecs=vp9").unwrap(),
            "webm"
        );
        assert_eq!(
            extension_for_mime_type(" video/mp4 ; codecs=avc1 ").unwrap(),
            "mp4"
        );
        assert_eq!(extension_for_mime_type("image/png").unwrap(), "png");
        for unsafe_mime in ["text/html", "image/svg+xml", "application/x-msdownload", ""] {
            assert!(
                extension_for_mime_type(unsafe_mime).is_err(),
                "{unsafe_mime}"
            );
        }
    }

    #[test]
    fn save_recording_and_read_artifact_roundtrip() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(ARTIFACTS_DIR_NAME);
        let payload = b"webm-recording-bytes";
        let artifact =
            save_recording(&dir, "tab-a", "video/webm;codecs=vp9", &encode(payload)).unwrap();

        assert_eq!(artifact.tab_id, "tab-a");
        assert_eq!(artifact.mime_type, "video/webm;codecs=vp9");
        assert_eq!(artifact.size_bytes, payload.len() as u32);
        assert!(artifact.id.starts_with("browser-recording-"));
        assert!(artifact.path.ends_with(".webm"));
        assert!(Path::new(&artifact.path).is_file());

        let read_back = read_artifact(&dir, &artifact.id, 1024.0).unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(read_back)
                .unwrap(),
            payload
        );
        // Repeated reads work and exact filename also works.
        let filename = Path::new(&artifact.path)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        assert!(read_artifact(&dir, filename, 1024.0).is_ok());

        // No leftover temp files.
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn save_recording_rejects_empty_tab_id_and_bad_base64() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(ARTIFACTS_DIR_NAME);
        assert!(save_recording(&dir, "", "video/webm", &encode(b"ok")).is_err());
        assert!(save_recording(&dir, "   ", "video/webm", &encode(b"ok")).is_err());
        assert!(save_recording(&dir, " tab-a ", "video/webm", &encode(b"ok")).is_err());
        assert!(save_recording(&dir, "tab-a", "video/webm", "!!!not-base64!!!").is_err());
    }

    #[test]
    fn read_artifact_enforces_max_bytes_and_rejects_traversal() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(ARTIFACTS_DIR_NAME);
        let outside = root.path().join("secret.txt");
        std::fs::write(&outside, b"top-secret").unwrap();

        let artifact = save_recording(&dir, "tab-a", "video/mp4", &encode(b"0123456789")).unwrap();

        // Exact limit passes; 1 byte smaller fails.
        assert!(read_artifact(&dir, &artifact.id, 10.0).is_ok());
        let too_large = read_artifact(&dir, &artifact.id, 9.0).unwrap_err();
        assert!(too_large.contains("limit"), "{too_large}");
        assert!(read_artifact(&dir, &artifact.id, 0.0).is_err());
        assert!(read_artifact(&dir, &artifact.id, -5.0).is_err());
        assert!(read_artifact(&dir, &artifact.id, 1.5).is_err());

        // Path traversal and raw path are rejected.
        assert!(read_artifact(&dir, "../secret.txt", 1024.0).is_err());
        assert!(read_artifact(&dir, &artifact.path, 1024.0).is_err());
    }

    #[test]
    fn rejects_paths_outside_artifacts_dir_and_non_png_for_clipboard() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(ARTIFACTS_DIR_NAME);
        std::fs::create_dir_all(&dir).unwrap();

        let outside = root.path().join("outside.png");
        std::fs::write(&outside, b"png").unwrap();

        let traversal = dir.join("../outside.png");
        assert!(resolve_existing_artifact_path(&dir, outside.to_str().unwrap()).is_err());
        assert!(resolve_existing_artifact_path(&dir, traversal.to_str().unwrap()).is_err());
        assert!(resolve_existing_artifact_path(&dir, dir.to_str().unwrap()).is_err());

        let video = save_recording(&dir, "tab-a", "video/webm", &encode(b"video")).unwrap();
        assert!(resolve_existing_artifact_path(&dir, &video.path).is_ok());
        assert!(read_artifact_png_bytes(&dir, &video.path).is_err());

        let png = save_recording(&dir, "tab-a", "image/png", &encode(b"png-data")).unwrap();
        assert_eq!(
            read_artifact_png_bytes(&dir, &png.path).unwrap(),
            b"png-data"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_inside_artifacts_dir() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(ARTIFACTS_DIR_NAME);
        std::fs::create_dir_all(&dir).unwrap();

        let outside = root.path().join("secret.png");
        std::fs::write(&outside, b"secret-png").unwrap();
        let link = dir.join("evil-link.png");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        assert!(resolve_existing_artifact_path(&dir, link.to_str().unwrap()).is_err());
        assert!(read_artifact_png_bytes(&dir, link.to_str().unwrap()).is_err());
        assert!(read_artifact(&dir, "evil-link", 1024.0).is_err());
        assert!(read_artifact(&dir, "evil-link.png", 1024.0).is_err());

        let outside_dir = root.path().join("outside-dir");
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(outside_dir.join("nested.png"), b"secret-png").unwrap();
        let linked_dir = dir.join("linked-dir");
        std::os::unix::fs::symlink(&outside_dir, &linked_dir).unwrap();
        let nested = linked_dir.join("nested.png");
        assert!(resolve_existing_artifact_path(&dir, nested.to_str().unwrap()).is_err());
        assert!(read_artifact_png_bytes(&dir, nested.to_str().unwrap()).is_err());
    }

    #[test]
    fn reads_nested_artifacts_inside_the_artifacts_dir() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(ARTIFACTS_DIR_NAME);
        let subdir = dir.join("nested");
        std::fs::create_dir_all(&subdir).unwrap();
        std::fs::write(subdir.join("ok.png"), b"ok-png").unwrap();

        assert_eq!(
            read_artifact_png_bytes(&dir, subdir.join("ok.png").to_str().unwrap()).unwrap(),
            b"ok-png"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_special_files_without_blocking() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::time::{Duration, Instant};

        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(ARTIFACTS_DIR_NAME);
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("pipe.png");
        let path = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);

        let started = Instant::now();
        assert!(resolve_existing_artifact_path(&dir, fifo.to_str().unwrap()).is_err());
        assert!(read_artifact_png_bytes(&dir, fifo.to_str().unwrap()).is_err());
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
