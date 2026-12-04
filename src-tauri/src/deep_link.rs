//! `not3code://` links the OS hands the app, routed by host.

#[cfg(test)]
mod tests;

use serde::Deserialize;
use tauri::Url;

pub const MAX_LINK_BYTES: usize = 8 * 1024;

/// A ChatGPT sign-in the hosted web app hands to this computer (`not3code://auth/codex`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Handoff {
    pub authorization_url: String,
    pub return_url: String,
    pub environment_id: String,
    pub instance_id: String,
    pub flow_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// `open?path=…`: a folder to open as a project.
    Open(Url),
    /// `new`, `threads/…` or `pair?…`, which the webview handles.
    App(String),
    CodexHandoff(Handoff),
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
        "auth" => codex_handoff(&url).map(Link::CodexHandoff),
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

/// Reads `auth/codex?request=…` as the fork's `readCodexAuthHandoff` does.
fn codex_handoff(url: &Url) -> Result<Handoff, String> {
    let invalid = || "it is not a valid ChatGPT sign-in handoff".to_string();
    let requests: Vec<String> = url
        .query_pairs()
        .filter(|(name, _)| name == "request")
        .map(|(_, value)| value.into_owned())
        .collect();
    if url.path() != "/codex"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || requests.len() != 1
    {
        return Err(invalid());
    }
    let handoff: Handoff = serde_json::from_str(&requests[0]).map_err(|_| invalid())?;
    let id =
        |value: &str, max: usize| !value.is_empty() && value.trim() == value && value.len() <= max;
    if handoff.authorization_url.len() > 16_384
        || handoff.return_url.len() > 4_096
        || !id(&handoff.environment_id, 256)
        || !id(&handoff.instance_id, 256)
        || !id(&handoff.flow_id, 128)
        || crate::commands::provider_auth::codex_authorization_request(&handoff.authorization_url)
            .is_err()
        || provider_auth_return_url(&handoff.return_url).is_none()
    {
        return Err(invalid());
    }
    Ok(handoff)
}

/// Where a sign-in may return to, without anything but the page and its selection; mirrors
/// `providerAuthReturnUrl` in `packages/shared`.
pub fn provider_auth_return_url(value: &str) -> Option<Url> {
    let mut url = Url::parse(value).ok()?;
    let host = url.host_str().unwrap_or("");
    let scheme = url.scheme();
    let desktop = ((scheme == crate::brand::URL_SCHEME || scheme == "t3code-dev")
        && host == "app"
        && url.port().is_none())
        || (scheme == "tauri" && host == "localhost" && url.port().is_none())
        || (scheme == "http" && host == "tauri.localhost" && url.port().is_none());
    let web = (scheme == "http" || scheme == "https")
        && (matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]")
            || url.origin().ascii_serialization() == "https://app.t3.codes");
    let path = url.path().to_string();
    if !url.username().is_empty()
        || url.password().is_some()
        || !(desktop || web)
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

/// `encodeURIComponent`'s set: everything but letters, digits and `-_.!~*'()`.
const COMPONENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Delivery<'a> {
    environment_id: &'a str,
    instance_id: &'a str,
    flow_id: &'a str,
    callback_url: &'a str,
    return_hash: String,
}

/// The handoff's return address with the callback in its fragment, which browsers never send
/// to a server; mirrors `codexAuthDeliveryUrl`.
pub fn delivery_url(handoff: &Handoff, callback_url: &str) -> Result<String, String> {
    let request =
        crate::commands::provider_auth::codex_authorization_request(&handoff.authorization_url)?;
    crate::commands::provider_auth::codex_callback_url(callback_url, &request)?;
    let mut destination = provider_auth_return_url(&handoff.return_url)
        .ok_or_else(|| "Invalid Not3 Code return address.".to_string())?;
    let delivery = Delivery {
        environment_id: &handoff.environment_id,
        instance_id: &handoff.instance_id,
        flow_id: &handoff.flow_id,
        callback_url,
        return_hash: destination
            .fragment()
            .map(|fragment| format!("#{fragment}"))
            .unwrap_or_default(),
    };
    let json = serde_json::to_string(&delivery).map_err(|error| error.to_string())?;
    let encoded = percent_encoding::utf8_percent_encode(&json, COMPONENT).to_string();
    destination.set_fragment(Some(&format!("codex-auth={encoded}")));
    Ok(destination.to_string())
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
        Ok(Link::CodexHandoff(handoff)) => start_handoff(app, handoff),
        Ok(Link::Resume(page)) => resume(app, &page),
        Err(reason) => log::warn!(
            "Ignored a link the OS handed the app ({} bytes): {reason}",
            url.as_str().len()
        ),
    }
}

/// Receives the hosted web app's sign-in here and sends the browser back to it with the code.
#[cfg(desktop)]
fn start_handoff(app: &tauri::AppHandle, handoff: Handoff) {
    use crate::commands::provider_auth::{
        codex_authorization_request, ProviderAuthCallbacks, CALLBACK_TIMEOUT,
    };
    use tauri::Manager;
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(request) = codex_authorization_request(&handoff.authorization_url) else {
            return;
        };
        let destination = |callback: &str| delivery_url(&handoff, callback);
        let received = app.state::<ProviderAuthCallbacks>().receive(
            &request,
            &|url| crate::commands::provider_auth::open_browser(&app, url),
            Some(&destination),
            CALLBACK_TIMEOUT,
        );
        if let Err(error) = received {
            log::warn!("Could not complete the hosted web app's ChatGPT sign-in: {error}");
        }
    });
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
