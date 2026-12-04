//! Provider sign-in on this computer. The UI hands over ChatGPT's authorization URL; the shell
//! listens on the loopback port its `redirect_uri` names, opens the URL in the browser, and
//! returns the callback URL. The code in it goes on to the environment, which holds the PKCE
//! verifier and stores the tokens. Nothing here logs or keeps the callback.

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Url};

/// How long a sign-in waits for the browser.
pub const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_URL_BYTES: usize = 16_384;
const INVALID_REQUEST: &str = "Invalid ChatGPT sign-in request.";
const FOREIGN_CALLBACK: &str = "This redirect URL does not belong to the current sign-in.";
const RETURN_PAGE: &str = "<!doctype html><html><head><meta name=\"viewport\" \
    content=\"width=device-width,initial-scale=1\"><meta name=\"color-scheme\" \
    content=\"light dark\"><title>Not3 Code</title><style>body{font-family:system-ui;\
    display:grid;place-items:center;min-height:90vh;margin:0}main{max-width:360px;padding:32px}\
    h1{font-size:24px}p{line-height:1.6;opacity:.7}</style></head><body><main><h1>Return to \
    Not3 Code</h1><p>Your sign-in response has been received. Not3 Code is finishing the \
    connection. You can close this tab.</p></main></body></html>";

/// A ChatGPT PKCE authorization request this app may open.
#[derive(Clone, Debug)]
pub struct AuthorizationRequest {
    pub authorization_url: String,
    pub redirect_uri: Url,
    pub state: String,
}

fn is_word(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// The one non-empty value of `key`.
fn single(url: &Url, key: &str) -> Result<String, String> {
    let mut values = url.query_pairs().filter(|(name, _)| name == key);
    match (values.next(), values.next()) {
        (Some((_, value)), None) if !value.is_empty() => Ok(value.into_owned()),
        _ => Err(INVALID_REQUEST.to_string()),
    }
}

/// Checks the request as the fork's `codexAuthorizationRequest` does.
pub fn codex_authorization_request(value: &str) -> Result<AuthorizationRequest, String> {
    let invalid = || INVALID_REQUEST.to_string();
    let url = Url::parse(value).map_err(|_| invalid())?;
    if value.len() > MAX_URL_BYTES
        || url.origin().ascii_serialization() != "https://auth.openai.com"
        || url.path() != "/api/accounts/authorize"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    let redirect = single(&url, "redirect_uri")?;
    let state = single(&url, "state")?;
    let port = redirect
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.strip_suffix("/auth/callback"))
        .filter(|port| !port.starts_with('0') && port.len() <= 5)
        .and_then(|port| port.parse::<u16>().ok());
    let challenge = single(&url, "code_challenge")?;
    let client_id = single(&url, "client_id")?;
    let client_ok = client_id == "dynamic_agent_client"
        || client_id
            .strip_prefix("oaiapp_")
            .is_some_and(|rest| !rest.is_empty() && is_word(rest));
    if port.is_none()
        || !(16..=128).contains(&state.len())
        || !is_word(&state)
        || single(&url, "response_type")? != "code"
        || single(&url, "code_challenge_method")? != "S256"
        || challenge.len() != 43
        || !is_word(&challenge)
        || !client_ok
    {
        return Err(invalid());
    }
    Ok(AuthorizationRequest {
        authorization_url: url.to_string(),
        redirect_uri: Url::parse(&redirect).map_err(|_| invalid())?,
        state,
    })
}

/// Checks a callback as the fork's `codexCallbackUrl` does: the redirect's own address, its
/// one state, and one code or one error.
pub fn codex_callback_url(value: &str, request: &AuthorizationRequest) -> Result<String, String> {
    let foreign = || FOREIGN_CALLBACK.to_string();
    let callback = Url::parse(value.trim()).map_err(|_| foreign())?;
    let values = |key: &str| -> Vec<String> {
        callback
            .query_pairs()
            .filter(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
            .collect()
    };
    let (states, codes, errors) = (values("state"), values("code"), values("error"));
    let clients = values("client_id");
    let answers = (codes.len() == 1 && !codes[0].is_empty() && errors.is_empty())
        || (errors.len() == 1 && !errors[0].is_empty() && codes.is_empty());
    let client_ok = match clients.as_slice() {
        [] => true,
        [client] => client
            .strip_prefix("oaiapp_")
            .is_some_and(|rest| !rest.is_empty() && is_word(rest)),
        _ => false,
    };
    if value.len() > MAX_URL_BYTES
        || callback.origin() != request.redirect_uri.origin()
        || callback.path() != request.redirect_uri.path()
        || !callback.username().is_empty()
        || callback.password().is_some()
        || callback.fragment().is_some()
        || states != [request.state.as_str()]
        || !answers
        || !client_ok
    {
        return Err(foreign());
    }
    Ok(callback.to_string())
}

/// Turns the callback URL into the address the browser is sent on to, for a handoff.
pub type Destination<'a> = &'a dyn Fn(&str) -> Result<String, String>;

/// Reads the request head; `None` when it is not one.
fn read_request_target(stream: &mut TcpStream) -> Option<(String, String)> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut head = Vec::new();
    let mut buffer = [0u8; 2048];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 || head.len() > MAX_URL_BYTES + 4096 {
            return None;
        }
        head.extend_from_slice(&buffer[..read]);
    }
    let head = String::from_utf8(head).ok()?;
    let mut line = head.lines().next()?.split(' ');
    Some((line.next()?.to_string(), line.next()?.to_string()))
}

fn respond(stream: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &str) {
    let mut response = format!(
        "HTTP/1.1 {status}\r\ncache-control: no-store\r\nreferrer-policy: no-referrer\r\n\
         x-content-type-options: nosniff\r\nconnection: close\r\ncontent-length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    response.push_str(body);
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

/// Answers one browser request; the callback URL when it is this sign-in's.
fn answer(
    mut stream: TcpStream,
    request: &AuthorizationRequest,
    destination: Option<Destination<'_>>,
) -> Option<String> {
    let _ = stream.set_nonblocking(false);
    let accepted = read_request_target(&mut stream).and_then(|(method, target)| {
        if method != "GET" {
            return None;
        }
        let url = request.redirect_uri.join(&target).ok()?;
        let callback = codex_callback_url(url.as_str(), request).ok()?;
        let location = match destination {
            Some(destination) => Some(destination(&callback).ok()?),
            None => None,
        };
        Some((callback, location))
    });
    match accepted {
        Some((callback, Some(location))) => {
            respond(&mut stream, "303 See Other", &[("location", &location)], "");
            Some(callback)
        }
        Some((callback, None)) => {
            respond(
                &mut stream,
                "200 OK",
                &[
                    ("content-type", "text/html; charset=utf-8"),
                    (
                        "content-security-policy",
                        "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
                    ),
                ],
                RETURN_PAGE,
            );
            Some(callback)
        }
        None => {
            respond(
                &mut stream,
                "400 Bad Request",
                &[("content-type", "text/plain; charset=utf-8")],
                "This response does not belong to the active sign-in.",
            );
            None
        }
    }
}

/// The sign-ins waiting for their callback, by state.
#[derive(Default)]
pub struct ProviderAuthCallbacks {
    flows: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

/// Forgets a sign-in when it ends, however it ends.
struct Registered<'a> {
    flows: &'a Mutex<HashMap<String, Arc<AtomicBool>>>,
    state: String,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        self.flows
            .lock()
            .expect("provider auth lock")
            .remove(&self.state);
    }
}

impl ProviderAuthCallbacks {
    /// Listens on the redirect port, opens the browser, and waits for this sign-in's callback.
    pub fn receive(
        &self,
        request: &AuthorizationRequest,
        open_browser: &dyn Fn(&str) -> bool,
        destination: Option<Destination<'_>>,
        timeout: Duration,
    ) -> Result<String, String> {
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut flows = self.flows.lock().expect("provider auth lock");
            if flows.contains_key(&request.state) {
                return Err("This sign-in is already open on this computer.".to_string());
            }
            flows.insert(request.state.clone(), Arc::clone(&cancelled));
        }
        let _registered = Registered {
            flows: &self.flows,
            state: request.state.clone(),
        };
        let port = request.redirect_uri.port().unwrap_or(80);
        let listener = TcpListener::bind(("127.0.0.1", port))
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .map_err(|_| {
                "The ChatGPT callback port is in use on this computer. Close the other sign-in \
                 and try again, or paste the redirect URL."
                    .to_string()
            })?;
        if !open_browser(&request.authorization_url) {
            return Err("Could not open your sign-in browser.".to_string());
        }
        let deadline = Instant::now() + timeout;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err("Sign-in cancelled on this computer.".to_string());
            }
            if Instant::now() > deadline {
                return Err("Sign-in expired. Try again.".to_string());
            }
            match listener.accept() {
                Ok((stream, _)) => {
                    if let Some(callback) = answer(stream, request, destination) {
                        return Ok(callback);
                    }
                    log::info!("Dropped a sign-in callback that belongs to no open sign-in");
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(format!("The sign-in listener failed: {error}")),
            }
        }
    }

    pub fn cancel(&self, state: &str) {
        if let Some(cancelled) = self.flows.lock().expect("provider auth lock").get(state) {
            cancelled.store(true, Ordering::SeqCst);
        }
    }
}

/// Opens the sign-in page in the user's browser.
pub fn open_browser(app: &AppHandle, url: &str) -> bool {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(url, None::<&str>).is_ok()
}

/// Receives ChatGPT's callback on this computer for a sign-in the UI started, then brings the
/// window back.
#[tauri::command]
#[specta::specta]
pub async fn receive_provider_auth_callback(
    app: AppHandle,
    authorization_url: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let request = codex_authorization_request(&authorization_url)?;
        let callback = app.state::<ProviderAuthCallbacks>().receive(
            &request,
            &|url| open_browser(&app, url),
            None,
            CALLBACK_TIMEOUT,
        );
        crate::commands::window::reveal_main_window(&app);
        callback
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub fn cancel_provider_auth_callback(
    callbacks: tauri::State<'_, ProviderAuthCallbacks>,
    authorization_url: String,
) -> Result<(), String> {
    let request = codex_authorization_request(&authorization_url)?;
    callbacks.cancel(&request.state);
    Ok(())
}
