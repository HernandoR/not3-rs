//! The static musl Ferrum that remote installs push. It is downloaded once per pinned commit
//! into the app cache and must match the sha256 that `ferrum.pin.toml` records for its target.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const PIN: &str = include_str!("../../../ferrum.pin.toml");
/// Release assets live beside the app's own updates.
pub const RELEASES_URL: &str = "https://github.com/HernandoR/not3-rs/releases";

/// The parts of `ferrum.pin.toml` a remote install needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub commit: String,
    sha256: Vec<(String, String)>,
}

impl Pin {
    pub fn bundled() -> Self {
        Self::parse(PIN)
    }

    /// Reads `key = "value"` lines; the `[sha256]` table maps a target triple to its digest.
    pub fn parse(source: &str) -> Self {
        let mut commit = String::new();
        let mut sha256 = Vec::new();
        let mut table = String::new();
        for line in source.lines().map(str::trim) {
            if let Some(name) = line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
            {
                table = name.trim().to_string();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().trim_matches('"').to_string();
            let value = value.trim().trim_matches('"').to_string();
            match table.as_str() {
                "" if key == "commit" => commit = value,
                "sha256" => sha256.push((key, value)),
                _ => {}
            }
        }
        Self { commit, sha256 }
    }

    pub fn sha256(&self, target: &str) -> Option<&str> {
        self.sha256
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, digest)| digest.as_str())
    }
}

/// The musl target triple for a Linux machine name, as `uname -m` prints it.
pub fn target_for_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("x86_64-unknown-linux-musl"),
        "aarch64" => Some("aarch64-unknown-linux-musl"),
        _ => None,
    }
}

pub fn sha256_of(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(crate::utils::hex(&hasher.finalize()))
}

/// Keeps `path` only when its digest is the pinned one; a wrong file is deleted.
pub fn verify(path: &Path, expected: &str) -> Result<(), String> {
    let actual = sha256_of(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    if actual.eq_ignore_ascii_case(expected) {
        return Ok(());
    }
    let _ = std::fs::remove_file(path);
    Err(format!(
        "The downloaded Ferrum has sha256 {actual}, not the pinned {expected}. It was deleted."
    ))
}

/// Downloads the asset to a partial file, then verifies it and moves it into place.
pub type Download<'a> = &'a dyn Fn(&str, &Path) -> Result<(), String>;

/// Finds remote binaries: the app cache, filled from the release that matches this build.
pub struct Artifacts {
    pub pin: Pin,
    pub cache_dir: PathBuf,
    pub release_tag: String,
    /// A locally built binary to use when the pin records no digest (development builds).
    pub local_build_dir: Option<PathBuf>,
}

impl Artifacts {
    pub fn binary_for(&self, arch: &str, download: Download<'_>) -> Result<PathBuf, String> {
        let target = target_for_arch(arch)
            .ok_or_else(|| format!("No Ferrum build exists for the {arch} architecture."))?;
        let file_name = format!("ferrum-{target}");
        let Some(expected) = self.pin.sha256(target) else {
            if let Some(local) = self
                .local_build_dir
                .as_ref()
                .map(|directory| directory.join(&file_name))
                .filter(|path| path.is_file())
            {
                return Ok(local);
            }
            return Err(format!(
                "This build records no checksum for {file_name}, so it cannot install Ferrum on \
                 a remote host. Use a release build, or run `pnpm run ferrum:build --target \
                 {target}` for a development build."
            ));
        };
        let cached = self
            .cache_dir
            .join("ferrum")
            .join(&self.pin.commit)
            .join(&file_name);
        if cached.is_file() && verify(&cached, expected).is_ok() {
            return Ok(cached);
        }
        let parent = cached.parent().expect("the cache path has a parent");
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
        let partial = cached.with_extension("part");
        let url = format!("{RELEASES_URL}/download/{}/{file_name}", self.release_tag);
        download(&url, &partial)?;
        verify(&partial, expected)?;
        std::fs::rename(&partial, &cached)
            .map_err(|error| format!("move {}: {error}", cached.display()))?;
        Ok(cached)
    }
}

/// Fetches `url` into `path` with the app's HTTP client.
pub fn http_download(url: &str, path: &Path) -> Result<(), String> {
    let client = crate::commands::window::http_client()?;
    let url = url.to_string();
    let path_label = path.display().to_string();
    tauri::async_runtime::block_on(async move {
        let mut response = client
            .get(&url)
            .send()
            .await
            .map_err(|error| format!("download {url}: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("download {url}: HTTP {}", response.status()));
        }
        let mut file =
            std::fs::File::create(path).map_err(|error| format!("write {path_label}: {error}"))?;
        let copied = async {
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| format!("download {url}: {error}"))?
            {
                file.write_all(&chunk)
                    .map_err(|error| format!("write {path_label}: {error}"))?;
            }
            Ok(())
        }
        .await;
        if copied.is_err() {
            let _ = std::fs::remove_file(path);
        }
        copied
    })
}
