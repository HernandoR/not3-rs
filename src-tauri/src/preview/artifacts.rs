//! Saved preview captures (screenshots and recordings) under
//! `<app_local_data_dir>/preview-artifacts/`. Every read, reveal, clipboard copy, and save validates
//! identifiers and verifies that canonical paths stay strictly inside that directory.

use base64::Engine;
use serde::Serialize;
use specta::Type;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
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

/// Validates that `raw_path` names an existing regular (non-symlink) file strictly inside
/// `dir` after canonicalization.
pub fn resolve_existing_artifact_path(dir: &Path, raw_path: &str) -> Result<PathBuf, String> {
    if raw_path.trim().is_empty() || raw_path.contains('\0') {
        return Err("Preview artifact path must be non-empty.".to_string());
    }
    let canonical_dir = canonical_artifacts_dir(dir)?;
    let candidate = Path::new(raw_path);
    let link_meta = std::fs::symlink_metadata(candidate)
        .map_err(|_| format!("Preview artifact does not exist: {raw_path}"))?;
    if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
        return Err(format!(
            "Preview artifact is not a regular file: {raw_path}"
        ));
    }
    let canonical_path = std::fs::canonicalize(candidate)
        .map_err(|_| format!("Preview artifact does not exist: {raw_path}"))?;
    if canonical_path == canonical_dir || !canonical_path.starts_with(&canonical_dir) {
        return Err(format!(
            "Preview artifact path {raw_path} is outside {}",
            canonical_dir.display()
        ));
    }
    Ok(canonical_path)
}

fn open_regular_file_no_follow(path: &Path) -> Result<std::fs::File, String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|error| format!("Could not open preview artifact: {error}"))?;
    let meta = file
        .metadata()
        .map_err(|error| format!("Could not inspect preview artifact: {error}"))?;
    if !meta.is_file() {
        return Err("Preview artifact is not a regular file.".to_string());
    }
    Ok(file)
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
        let path = entry.path();
        if name == artifact_id {
            exact_match = Some(path);
            break;
        }
        if Path::new(name).file_stem() == Some(OsStr::new(artifact_id)) {
            stem_matches.push(path);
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

    let canonical_dir = canonical_artifacts_dir(dir)
        .map_err(|_| format!("Preview capture {artifact_id} is unavailable."))?;
    let candidate = find_artifact_in_dir(&canonical_dir, artifact_id)?;

    let link_meta = std::fs::symlink_metadata(&candidate)
        .map_err(|_| format!("Preview capture {artifact_id} is unavailable."))?;
    if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
        return Err(format!("Preview capture {artifact_id} is unavailable."));
    }
    let canonical_path = std::fs::canonicalize(&candidate)
        .map_err(|_| format!("Preview capture {artifact_id} is unavailable."))?;
    if canonical_path.parent() != Some(canonical_dir.as_path()) {
        return Err(format!("Preview capture {artifact_id} is unavailable."));
    }
    if link_meta.len() > effective_max {
        return Err(format!(
            "Preview capture {artifact_id} is {} bytes; the limit is {effective_max}.",
            link_meta.len()
        ));
    }

    let file = open_regular_file_no_follow(&canonical_path)?;
    let open_meta = file
        .metadata()
        .map_err(|error| format!("Could not inspect preview capture {artifact_id}: {error}"))?;
    if open_meta.len() > effective_max {
        return Err(format!(
            "Preview capture {artifact_id} is {} bytes; the limit is {effective_max}.",
            open_meta.len()
        ));
    }

    let mut bytes = Vec::with_capacity(open_meta.len() as usize);
    file.take(effective_max + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read preview capture {artifact_id}: {error}"))?;
    if bytes.len() as u64 > effective_max {
        return Err(format!(
            "Preview capture {artifact_id} exceeds the {effective_max} byte limit."
        ));
    }

    Ok(base64::engine::general_purpose::STANDARD.encode(&bytes))
}

pub fn read_artifact_png_bytes(dir: &Path, raw_path: &str) -> Result<Vec<u8>, String> {
    let canonical_path = resolve_existing_artifact_path(dir, raw_path)?;
    let is_png = canonical_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
    if !is_png {
        return Err("Only PNG preview artifacts can be copied to the clipboard.".to_string());
    }
    let file = open_regular_file_no_follow(&canonical_path)?;
    let meta = file
        .metadata()
        .map_err(|error| format!("Could not inspect PNG artifact: {error}"))?;
    if meta.len() > MAX_ARTIFACT_READ_BYTES {
        return Err(format!(
            "Preview PNG artifact is {} bytes; the limit is {MAX_ARTIFACT_READ_BYTES}.",
            meta.len()
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_ARTIFACT_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read PNG artifact: {error}"))?;
    if bytes.len() as u64 > MAX_ARTIFACT_READ_BYTES {
        return Err("Preview PNG artifact exceeds the size limit.".to_string());
    }
    Ok(bytes)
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
    }
}
