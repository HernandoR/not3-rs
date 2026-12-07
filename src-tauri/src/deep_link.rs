//! `not3code://` links the OS hands the app, routed by host.

#[cfg(test)]
mod tests;

use tauri::Url;

pub const MAX_LINK_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// `open?path=…`: a folder to open as a project.
    Open(Url),
    /// `new`, `threads/…` or `pair?…`, which the webview handles.
    App(String),
    /// `app/settings…` or `app/welcome…`: the page to show, as a path with its query.
    Resume(String),
}

/// What the app does with a link it accepted.
pub fn classify(raw: &str) -> Result<Link, String> {
    if raw.len() > MAX_LINK_BYTES {
        return Err(format!("it is longer than {} KB", MAX_LINK_BYTES / 1024));
    }
    let url = Url::parse(raw).map_err(|_| "it is not a URL".to_string())?;
    if url.scheme() != crate::brand::URL_SCHEME {
        return Err(format!("its scheme is {}", url.scheme()));
    }
    match url.host_str().unwrap_or("") {
        "open" => crate::commands::app_activation::workspace_root(&url)
            .map(|_| Link::Open(url.clone()))
            .ok_or_else(|| "it names no folder".to_string()),
        "new" | "threads" | "pair" => Ok(Link::App(raw.to_string())),
        "app" => {
            let destination =
                provider_auth_return_url(raw).ok_or_else(|| "it names no page".to_string())?;
            Ok(Link::Resume(page_of(&destination)))
        }
        host => Err(format!("its host {host:?} is unknown")),
    }
}

/// The path, query and fragment of `url`.
fn page_of(url: &Url) -> String {
    let mut page = url.path().to_string();
    if let Some(query) = url.query() {
        page.push('?');
        page.push_str(query);
    }
    if let Some(fragment) = url.fragment() {
        page.push('#');
        page.push_str(fragment);
    }
    page
}

/// Where a sign-in may return to: a provider page of this app's own origins (the deep-link
/// origin or the webview's), without anything but the page and its selection; mirrors
/// `providerAuthReturnUrl` in `packages/shared`.
pub fn provider_auth_return_url(value: &str) -> Option<Url> {
    let mut url = Url::parse(value).ok()?;
    let host = url.host_str().unwrap_or("");
    let scheme = url.scheme();
    let desktop = url.port().is_none()
        && matches!(
            (scheme, host),
            (crate::brand::URL_SCHEME, "app")
                | ("tauri", "localhost")
                | ("http", "tauri.localhost")
        );
    let path = url.path().to_string();
    if !url.username().is_empty()
        || url.password().is_some()
        || !desktop
        || !(path == "/welcome" || path == "/settings" || path.starts_with("/settings/"))
    {
        return None;
    }
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| {
            path != "/welcome"
                && [
                    "machine",
                    "project",
                    "checkout",
                    "environmentId",
                    "instanceId",
                ]
                .contains(&name.as_ref())
        })
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    let agents = url
        .fragment()
        .and_then(|fragment| fragment.strip_prefix("agents:"));
    let keep_fragment = path == "/welcome"
        && agents.is_some_and(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        });
    if !keep_fragment {
        url.set_fragment(None);
    }
    Some(url)
}

/// `page` on the main webview's own origin: `tauri://localhost`, `http://tauri.localhost` on
/// Windows, or the dev server.
pub fn webview_target(current: &Url, page: &str) -> Option<Url> {
    if !page.starts_with('/') {
        return None;
    }
    let target = current.join(page).ok()?;
    let same_origin = target.scheme() == current.scheme()
        && target.host_str() == current.host_str()
        && target.port() == current.port();
    same_origin.then_some(target)
}

/// Routes a link the OS handed the app. A rejected link is logged by its reason only: a
/// sign-in link carries a request the log must not keep.
#[cfg(desktop)]
pub fn route(app: &tauri::AppHandle, url: &Url) {
    use crate::commands::app_activation::AppActivation;
    use crate::commands::web_links::WebLinks;
    use tauri::Manager;
    match classify(url.as_str()) {
        Ok(Link::Open(url)) => {
            app.state::<AppActivation>().receive(app, &url);
        }
        Ok(Link::App(link)) => app.state::<WebLinks>().receive(app, link),
        Ok(Link::Resume(page)) => resume(app, &page),
        Err(reason) => log::warn!(
            "Ignored a link the OS handed the app ({} bytes): {reason}",
            url.as_str().len()
        ),
    }
}

/// Shows a provider settings page in the main window, as a return from a sign-in.
#[cfg(desktop)]
fn resume(app: &tauri::AppHandle, page: &str) {
    let Some(webview) = crate::commands::window::main_webview(app) else {
        return;
    };
    let target = webview
        .url()
        .ok()
        .and_then(|current| webview_target(&current, page));
    match target {
        Some(target) => {
            if let Err(error) = webview.navigate(target) {
                log::warn!("Could not return to provider setup: {error}");
            }
            crate::commands::window::reveal_main_window(app);
        }
        None => log::warn!("Could not return to provider setup: the window has no page origin"),
    }
}
