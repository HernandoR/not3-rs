//! Everything the app calls itself, mirrored from `packages/shared/src/brand.ts`.
//! A test keeps the two files, and the identity in `tauri.conf.json`, equal.

/// Product name shown to people.
pub const BRAND_NAME: &str = "Not3 Code";
/// The CLI executable and the command it installs.
pub const CLI_BIN_NAME: &str = "not3";
/// Desktop link scheme, as in `not3code://`.
pub const URL_SCHEME: &str = "not3code";
/// Data folder under the home directory.
pub const HOME_DIR_NAME: &str = ".not3";
/// Desktop app id (macOS bundle id, Windows AppUserModelID).
pub const APP_ID: &str = "io.github.hernandor.not3code";
/// Linux WM_CLASS and desktop-entry name.
pub const LINUX_DESKTOP_NAME: &str = "io.github.hernandor.Not3Code";
pub const REPOSITORY_URL: &str = "https://github.com/HernandoR/not3code";

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::Path;

    const MIRRORED: &[(&str, &str)] = &[
        ("BRAND_NAME", BRAND_NAME),
        ("CLI_BIN_NAME", CLI_BIN_NAME),
        ("URL_SCHEME", URL_SCHEME),
        ("HOME_DIR_NAME", HOME_DIR_NAME),
        ("APP_ID", APP_ID),
        ("LINUX_DESKTOP_NAME", LINUX_DESKTOP_NAME),
        ("REPOSITORY_URL", REPOSITORY_URL),
    ];

    /// The `export const NAME = "value";` lines of brand.ts.
    fn typescript_constants() -> BTreeMap<String, String> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packages/shared/src/brand.ts");
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        source
            .lines()
            .filter_map(|line| {
                let rest = line.trim().strip_prefix("export const ")?;
                let (name, value) = rest.split_once(" = ")?;
                let value = value.strip_suffix(';')?;
                let value: String = serde_json::from_str(value).ok()?;
                Some((name.to_string(), value))
            })
            .collect()
    }

    #[test]
    fn mirrors_the_typescript_brand() {
        let rust: BTreeMap<String, String> = MIRRORED
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        assert_eq!(rust, typescript_constants());
    }

    #[test]
    fn tauri_config_carries_the_brand() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
        let config: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("read tauri.conf.json"))
                .expect("parse tauri.conf.json");
        assert_eq!(config["productName"], BRAND_NAME);
        assert_eq!(config["identifier"], APP_ID);
        assert_eq!(
            config["plugins"]["deep-link"]["desktop"]["schemes"],
            serde_json::json!([URL_SCHEME])
        );
    }
}
