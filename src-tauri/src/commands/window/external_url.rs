//! Which links `openExternal` hands to the OS: web and mail links, plus the exact editor and
//! app-launch link shapes the UI builds. Any other scheme names an arbitrary local handler.

use super::editors::REMOTE_EDITORS;
use tauri::Url;

pub fn safe_external_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let allowed = matches!(url.scheme(), "http" | "https" | "mailto")
        || is_app_launch_url(&url)
        || is_remote_editor_url(&url)
        || is_local_editor_file_url(&url);
    allowed.then_some(url)
}

fn has_no_credentials(url: &Url) -> bool {
    url.username().is_empty() && url.password().is_none()
}

/// The "use the app in another app" wizard opens Grok with a prompt and nothing else.
fn is_app_launch_url(url: &Url) -> bool {
    url.scheme() == "grokbot"
        && url.host_str() == Some("app")
        && url.path() == "/v1/prompt"
        && has_no_credentials(url)
        && url.fragment().is_none()
        && url.query_pairs().map(|(key, _)| key).eq(["text"])
}

fn is_remote_editor_url(url: &Url) -> bool {
    let scheme = url.scheme();
    if !REMOTE_EDITORS.iter().any(|editor| editor.scheme == scheme) || !has_no_credentials(url) {
        return false;
    }
    match scheme {
        "zed" => url.host_str() == Some("ssh") && is_zed_ssh_path(url.path()),
        "jetbrains" => {
            url.host_str() == Some("gateway")
                && url.path() == "/ssh/environment"
                && url
                    .query_pairs()
                    .any(|(key, value)| key == "h" && !value.is_empty())
        }
        _ => {
            url.host_str() == Some("vscode-remote")
                && url
                    .path()
                    .strip_prefix("/ssh-remote+")
                    .is_some_and(|rest| !rest.is_empty())
        }
    }
}

/// `/[user@]host/path`: no password and no port in the host part.
fn is_zed_ssh_path(path: &str) -> bool {
    let Some((authority, _)) = path.strip_prefix('/').and_then(|rest| rest.split_once('/')) else {
        return false;
    };
    let (user, host) = authority.split_once('@').unwrap_or(("x", authority));
    let plain = |part: &str| !part.is_empty() && !part.contains([':', '@']);
    plain(user) && plain(host)
}

fn is_local_editor_file_url(url: &Url) -> bool {
    REMOTE_EDITORS
        .iter()
        .any(|editor| editor.opens_local_files && editor.scheme == url.scheme())
        && url.host_str() == Some("file")
        && has_no_credentials(url)
        && url.path().len() > 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opens(raw: &str) -> bool {
        safe_external_url(raw).is_some()
    }

    #[test]
    fn refuses_schemes_other_than_web_and_mail() {
        assert!(opens("https://example.com/docs?q=1"));
        assert!(opens("http://localhost:3000/"));
        assert!(opens("mailto:team@example.com"));
        for refused in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "smb://server/share",
            "ftp://example.com/file",
            "not3code://open",
            "data:text/html,<script>alert(1)</script>",
            "not a url",
        ] {
            assert!(!opens(refused), "{refused} must not open");
        }
    }

    #[test]
    fn opens_only_the_editor_link_shapes_the_app_builds() {
        assert!(opens(
            "vscode://vscode-remote/ssh-remote+devbox/home/me/repo"
        ));
        assert!(opens("cursor://file/home/me/repo/src/main.rs:10:2"));
        assert!(opens("zed://ssh/me@devbox/home/me/repo"));
        assert!(opens("jetbrains://gateway/ssh/environment?h=devbox"));
        assert!(!opens("vscode://some.extension/run"));
        assert!(!opens("zed://ssh/me:secret@devbox/home"));
        assert!(!opens(
            "vscode://user:pass@vscode-remote/ssh-remote+devbox/x"
        ));
    }
}
