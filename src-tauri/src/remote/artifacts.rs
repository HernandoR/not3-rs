//! The platform-specific Ferrum that remote installs push. It is downloaded once per pinned commit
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

/// Match the host's uname pair, independent of the desktop downloading the asset.
pub fn target_for_host(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("Linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
        ("Linux", "aarch64") => Some("aarch64-unknown-linux-musl"),
        ("Darwin", "arm64" | "aarch64") => Some("aarch64-apple-darwin"),
        ("Darwin", "x86_64") => Some("x86_64-apple-darwin"),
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

/// The release pin authenticates both the bytes in transit and the installed executable.
pub struct SfxAsset {
    pub url: String,
    pub sha256: String,
    pub sfx_sha256: String,
    cached: PathBuf,
}

impl SfxAsset {
    pub fn download(&self, download: Download<'_>) -> Result<PathBuf, String> {
        cached_download(self.cached.clone(), &self.url, &self.sfx_sha256, download)
    }
}

impl Artifacts {
    pub fn sfx_for(&self, os: &str, arch: &str) -> Option<SfxAsset> {
        let target = target_for_host(os, arch)?;
        let name = format!("ferrum-{target}.sfx");
        Some(SfxAsset {
            url: format!("{RELEASES_URL}/download/{}/{name}", self.release_tag),
            sha256: self.pin.sha256(target)?.to_owned(),
            sfx_sha256: self.pin.sha256(&format!("{target}.sfx"))?.to_owned(),
            cached: self
                .cache_dir
                .join("ferrum")
                .join(&self.pin.commit)
                .join(name),
        })
    }

    /// Original asset and its executable digest, for older releases and missing self-extractors.
    pub fn binary_for(
        &self,
        os: &str,
        arch: &str,
        download: Download<'_>,
    ) -> Result<(PathBuf, String), String> {
        let target = target_for_host(os, arch)
            .ok_or_else(|| format!("No Ferrum build exists for {os} on {arch}."))?;
        let file_name = format!("ferrum-{target}");
        let Some(expected) = self.pin.sha256(target) else {
            if let Some(local) = self
                .local_build_dir
                .as_ref()
                .map(|directory| directory.join(&file_name))
                .filter(|path| path.is_file())
            {
                let digest = sha256_of(&local)
                    .map_err(|error| format!("read {}: {error}", local.display()))?;
                return Ok((local, digest));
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
        let url = format!("{RELEASES_URL}/download/{}/{file_name}", self.release_tag);
        Ok((
            cached_download(cached, &url, expected, download)?,
            expected.to_owned(),
        ))
    }
}

fn cached_download(
    cached: PathBuf,
    url: &str,
    expected: &str,
    download: Download<'_>,
) -> Result<PathBuf, String> {
    if cached.is_file() && verify(&cached, expected).is_ok() {
        return Ok(cached);
    }
    let parent = cached.parent().expect("the cache path has a parent");
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("create {}: {error}", parent.display()))?;
    // Concurrent launches (different hosts or architectures) must not share partial files.
    let partial = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("create temporary download: {error}"))?
        .into_temp_path();
    download(url, &partial)?;
    verify(&partial, expected)?;
    partial
        .persist(&cached)
        .map_err(|error| format!("move {}: {error}", cached.display()))?;
    Ok(cached)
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
