//! Maps a path picked on Windows to the one a local backend sees: the primary backend runs on
//! Windows itself, a WSL backend inside its distro.

/// A local backend the bridge snapshot lists.
pub struct LocalBackend<'a> {
    pub id: &'a str,
    pub running_distro: Option<&'a str>,
}

/// `windows_to_wsl(distro, path)` asks the distro, whose automount root is configurable.
pub fn to_local_backend_path(
    backends: &[LocalBackend<'_>],
    backend_id: &str,
    windows_path: &str,
    windows_to_wsl: impl FnOnce(&str, &str) -> Option<String>,
) -> Option<String> {
    let backend = backends.iter().find(|backend| backend.id == backend_id)?;
    let Some(running_distro) = backend.running_distro else {
        return Some(windows_path.to_string());
    };
    let unc = parse_wsl_unc(windows_path);
    if let Some((distro, _)) = &unc {
        if !distro.eq_ignore_ascii_case(running_distro) {
            return None;
        }
    }
    match unc {
        Some((_, rest)) => Some(format!(
            "/{}",
            rest.split('\\')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("/")
        )),
        None => windows_to_wsl(running_distro, windows_path),
    }
}

/// `\\wsl.localhost\<distro>\<rest>` or `\\wsl$\<distro>\<rest>`: the distro and the rest.
fn parse_wsl_unc(windows_path: &str) -> Option<(&str, &str)> {
    let path = windows_path.trim();
    let after_slashes = path.strip_prefix("\\\\")?;
    let (host, rest) = after_slashes.split_once('\\')?;
    if !host.eq_ignore_ascii_case("wsl.localhost") && !host.eq_ignore_ascii_case("wsl$") {
        return None;
    }
    let (distro, rest) = rest.split_once('\\').unwrap_or((rest, ""));
    is_distro_name(distro).then_some((distro, rest))
}

/// Letters, digits, `_`, `.` and `-`, with inner spaces; `.` and `..` are path segments.
fn is_distro_name(name: &str) -> bool {
    let edge = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
    let (Some(first), Some(last)) = (name.chars().next(), name.chars().last()) else {
        return false;
    };
    name != "."
        && name != ".."
        && edge(first)
        && edge(last)
        && name.chars().all(|c| edge(c) || c == ' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACKENDS: [LocalBackend<'static>; 2] = [
        LocalBackend {
            id: "primary",
            running_distro: None,
        },
        LocalBackend {
            id: "wsl:default",
            running_distro: Some("Ubuntu"),
        },
    ];

    fn convert(backend_id: &str, path: &str) -> Option<String> {
        to_local_backend_path(&BACKENDS, backend_id, path, |distro, windows_path| {
            (distro == "Ubuntu" && windows_path == r"C:\Users\me\project")
                .then(|| "/drives/c/Users/me/project".to_string())
        })
    }

    #[test]
    fn converts_paths_through_wslpath_only_for_backends_running_in_wsl() {
        let project = r"C:\Users\me\project";
        assert_eq!(convert("primary", project).as_deref(), Some(project));
        assert_eq!(
            convert("wsl:default", project).as_deref(),
            Some("/drives/c/Users/me/project")
        );
        assert_eq!(convert("wsl:missing", project), None);
        assert_eq!(
            convert("wsl:default", r"\\wsl.localhost\ubuntu\home\me\repo").as_deref(),
            Some("/home/me/repo")
        );
        assert_eq!(convert("wsl:default", r"\\wsl$\Debian\home\me\repo"), None);
        assert_eq!(
            convert("primary", r"\\wsl$\Debian\home\me\repo").as_deref(),
            Some(r"\\wsl$\Debian\home\me\repo")
        );
    }
}
