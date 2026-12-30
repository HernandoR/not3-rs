//! The SSH environment group: host discovery, connecting to the pinned Ferrum on a host, the
//! password and host-key prompts a sign-in needs, and the few HTTP requests the UI sends through
//! the forward before it opens its own connection.

use crate::commands::blocking;
use crate::remote::port_forwards::PortForwards;
use crate::remote::ssh::{DiscoveredHost, HostKeyTrustRequest, PasswordRequest, SshTarget};
use crate::remote::{EnsureHooks, SshBootstrap, SshEnvironments};
use serde::Serialize;
use specta::Type;
use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, EventTarget, Manager, State};

pub const PROMPT_EVENT: &str = "ssh-password-prompt";
pub const PROMPT_SETTLED_EVENT: &str = "ssh-password-prompt-settled";
pub const HOST_KEY_PROMPT_EVENT: &str = "ssh-host-key-prompt";
pub const HOST_KEY_PROMPT_SETTLED_EVENT: &str = "ssh-host-key-prompt-settled";
const PROMPT_TIMEOUT: Duration = Duration::from_secs(180);

/// A prompt the UI shows (`DesktopSshPasswordPromptRequest`).
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PasswordPromptEvent {
    pub request_id: String,
    pub destination: String,
    pub username: Option<String>,
    pub prompt: String,
    pub expires_at: String,
}

/// A changed host key the UI asks about (`DesktopSshHostKeyPromptRequest`).
#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyPromptEvent {
    pub request_id: String,
    pub destination: String,
    pub key_type: String,
    pub fingerprint: String,
    pub known_hosts_file: String,
    pub expires_at: String,
}

/// Prompts of one kind waiting for the user. An answer lives only in memory, for the session
/// that asked.
pub struct PendingPrompts<A> {
    pending: Mutex<HashMap<String, mpsc::Sender<Option<A>>>>,
    expired: &'static str,
}

/// The password or one-time code prompts.
pub type SshPasswordPrompts = PendingPrompts<String>;
/// The changed-host-key prompts; the answer is whether the user trusts the new key.
pub type SshHostKeyPrompts = PendingPrompts<bool>;

impl SshPasswordPrompts {
    pub fn passwords() -> Self {
        Self::new("SSH password prompt expired. Try connecting again.")
    }
}

impl SshHostKeyPrompts {
    pub fn host_keys() -> Self {
        Self::new("SSH host key prompt expired. Try connecting again.")
    }
}

impl<A> PendingPrompts<A> {
    fn new(expired: &'static str) -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            expired,
        }
    }

    /// Shows a prompt with a new request id and its expiry time, and waits for the answer;
    /// `None` when the user cancels or it expires.
    pub fn ask(&self, show: impl FnOnce(String, String)) -> Option<A> {
        let request_id = crate::utils::random_hex(16);
        let (sender, receiver) = mpsc::channel();
        self.lock().insert(request_id.clone(), sender);
        let expires_at = chrono::Utc::now()
            + chrono::Duration::from_std(PROMPT_TIMEOUT).expect("a short timeout");
        show(
            request_id.clone(),
            expires_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        );
        let answer = receiver.recv_timeout(PROMPT_TIMEOUT).ok().flatten();
        self.lock().remove(&request_id);
        answer
    }

    pub fn resolve(&self, request_id: &str, answer: Option<A>) -> Result<(), String> {
        let sender = self
            .lock()
            .remove(request_id)
            .ok_or_else(|| self.expired.to_string())?;
        let _ = sender.send(answer);
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, mpsc::Sender<Option<A>>>> {
        self.pending.lock().expect("ssh prompts lock")
    }
}

fn emit_to_main<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    let target = EventTarget::webview(crate::snapshot::MAIN_WEBVIEW);
    if let Err(error) = app.emit_to(target, event, payload) {
        log::warn!("Could not send {event} to the main webview: {error}");
    }
}

/// Shows one prompt in the main window and tells it when the prompt is settled.
fn ask_in_main<A, E: Serialize + Clone>(
    app: &AppHandle,
    prompts: &PendingPrompts<A>,
    (event, settled_event): (&str, &str),
    payload: impl FnOnce(String, String) -> E,
) -> Option<A> {
    let mut asked = String::new();
    let answer = prompts.ask(|request_id, expires_at| {
        asked.clone_from(&request_id);
        crate::commands::window::reveal_main_window(app);
        emit_to_main(app, event, payload(request_id, expires_at));
    });
    emit_to_main(app, settled_event, asked);
    answer
}

fn prompt_user(app: &AppHandle, request: PasswordRequest) -> Option<String> {
    ask_in_main(
        app,
        &app.state::<SshPasswordPrompts>(),
        (PROMPT_EVENT, PROMPT_SETTLED_EVENT),
        |request_id, expires_at| PasswordPromptEvent {
            request_id,
            destination: request.destination,
            username: request.username,
            prompt: request.prompt,
            expires_at,
        },
    )
}

/// Cancel, an expired prompt and a closed window all answer `false`.
fn ask_trust_host_key(app: &AppHandle, request: HostKeyTrustRequest) -> bool {
    ask_in_main(
        app,
        &app.state::<SshHostKeyPrompts>(),
        (HOST_KEY_PROMPT_EVENT, HOST_KEY_PROMPT_SETTLED_EVENT),
        |request_id, expires_at| HostKeyPromptEvent {
            request_id,
            destination: request.destination,
            key_type: request.key_type,
            fingerprint: request.fingerprint,
            known_hosts_file: request.known_hosts_file,
            expires_at,
        },
    ) == Some(true)
}

pub(crate) fn confirm_stop_electron(app: &AppHandle, host: &str) -> bool {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let brand = crate::brand::BRAND_NAME;
    app.dialog()
        .message(format!(
            "Electron {brand} runs its own server on {host}. Stop it and install the server this \
             app uses? Work running on that server stops."
        ))
        .title(format!("Stop Electron {brand}'s server on {host}?"))
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Stop and install".to_string(),
            "Cancel".to_string(),
        ))
        .blocking_show()
}

pub(crate) fn tell_backup(app: &AppHandle, host: &str, path: &str) {
    use tauri_plugin_dialog::DialogExt;
    app.dialog()
        .message(format!(
            "Before starting its server on {host}, {} copied the database there to {path}.",
            crate::brand::BRAND_NAME
        ))
        .title(format!("Database backed up on {host}"))
        .show(|_| {});
}

#[tauri::command]
#[specta::specta]
pub async fn discover_ssh_hosts(app: AppHandle) -> Result<Vec<DiscoveredHost>, String> {
    let home = app.path().home_dir().map_err(|error| error.to_string())?;
    blocking(move || {
        let environments = app.state::<SshEnvironments>();
        Ok(environments.client()?.discover(&home))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_ssh_host(app: AppHandle, alias: String) -> Result<SshTarget, String> {
    if alias.trim().is_empty() {
        return Err("SSH host alias is required.".to_string());
    }
    blocking(move || {
        let environments = app.state::<SshEnvironments>();
        Ok(environments.client()?.resolve(&alias).target)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn ensure_ssh_environment(
    app: AppHandle,
    target: SshTarget,
    issue_pairing_token: bool,
    claim_tunnel: bool,
) -> Result<SshBootstrap, String> {
    let document = claim_tunnel.then(|| app.state::<SshEnvironments>().document());
    blocking(move || {
        let prompt = |request| prompt_user(&app, request);
        let trust_host_key = |request| ask_trust_host_key(&app, request);
        let confirm = |host: &str| confirm_stop_electron(&app, host);
        let backup = |host: &str, path: &str| tell_backup(&app, host, path);
        let outcome = app.state::<SshEnvironments>().ensure_session(
            &target,
            issue_pairing_token,
            document,
            &EnsureHooks {
                prompt: &prompt,
                trust_host_key: &trust_host_key,
                confirm_stop_electron: &confirm,
                download: &crate::remote::artifacts::http_download,
                backup_taken: &backup,
            },
        );
        let replaced = match &outcome {
            Ok((_, replaced)) | Err((_, replaced)) => replaced.clone(),
        };
        if let Some(replaced) = replaced {
            app.state::<PortForwards>().stop_for_ssh(
                &replaced,
                &crate::commands::preview::MainWebviewForwards(&app),
            );
        }
        outcome
            .map(|(bootstrap, _)| bootstrap)
            .map_err(|(error, _)| error)
    })
    .await
}

fn release_claim(app: &AppHandle, claim: &str) {
    if let Some(disconnected) = app.state::<SshEnvironments>().release_claim(claim) {
        app.state::<PortForwards>().stop_for_ssh(
            &disconnected,
            &crate::commands::preview::MainWebviewForwards(app),
        );
    }
}

pub(crate) fn on_reload(app: &AppHandle) {
    let claims = app.state::<SshEnvironments>().reload_document();
    if !claims.is_empty() {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            for claim in claims {
                release_claim(&app, &claim);
            }
        });
    }
}

#[tauri::command]
#[specta::specta]
pub async fn release_ssh_tunnel_claim(app: AppHandle, claim: String) -> Result<(), String> {
    blocking(move || {
        release_claim(&app, &claim);
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn disconnect_ssh_environment(app: AppHandle, target: SshTarget) -> Result<(), String> {
    blocking(move || {
        if let Some(disconnected) = app.state::<SshEnvironments>().disconnect_session(&target)? {
            app.state::<PortForwards>().stop_for_ssh(
                &disconnected,
                &crate::commands::preview::MainWebviewForwards(&app),
            );
        }
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub fn resolve_ssh_password_prompt(
    prompts: State<'_, SshPasswordPrompts>,
    request_id: String,
    password: Option<String>,
) -> Result<(), String> {
    prompts.resolve(&request_id, password)
}

#[tauri::command]
#[specta::specta]
pub fn resolve_ssh_host_key_prompt(
    prompts: State<'_, SshHostKeyPrompts>,
    request_id: String,
    trust: bool,
) -> Result<(), String> {
    prompts.resolve(&request_id, Some(trust))
}

/// The UI's requests through a forward reach only this machine's loopback.
fn loopback_base(http_base_url: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(http_base_url)
        .map_err(|_| "Invalid SSH forwarded http base URL.".to_string())?;
    match url.host_str() {
        Some("127.0.0.1" | "localhost" | "[::1]") => Ok(url),
        _ => Err("The SSH bridge only reaches loopback forwarded URLs.".to_string()),
    }
}

/// One request through the forward. A failure names the operation and, when the server
/// answered, its status as `[ssh_http:<status>]`, which the UI reads.
async fn forwarded(
    operation: &str,
    request: impl FnOnce(&reqwest::Client, reqwest::Url) -> reqwest::RequestBuilder,
    http_base_url: &str,
    path: &str,
) -> Result<serde_json::Value, String> {
    let failed = |status: Option<u16>| {
        let prefix = status
            .map(|status| format!("[ssh_http:{status}] "))
            .unwrap_or_default();
        format!("{prefix}SSH remote API request failed during {operation}.")
    };
    let url = loopback_base(http_base_url)?
        .join(path)
        .map_err(|_| failed(None))?;
    let client = crate::commands::window::loopback_http_client()?;
    let response = request(&client, url)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|error| {
            log::warn!("SSH {operation}: {error}");
            failed(None)
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(failed(Some(status.as_u16())));
    }
    response.json().await.map_err(|error| {
        log::warn!("SSH {operation}: {error}");
        failed(Some(status.as_u16()))
    })
}

#[tauri::command]
#[specta::specta]
pub async fn fetch_ssh_environment_descriptor(
    app: AppHandle,
    http_base_url: String,
) -> Result<serde_json::Value, String> {
    let descriptor = forwarded(
        "fetch-environment-descriptor",
        |client, url| client.get(url),
        &http_base_url,
        ".well-known/t3/environment",
    )
    .await?;
    if let Some(environment_id) = descriptor
        .get("environmentId")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        // A reconnect to this host can still hold its session lock during sign-in.
        let environment_id = environment_id.to_owned();
        blocking(move || {
            app.state::<SshEnvironments>()
                .record_environment_id(&http_base_url, &environment_id);
            Ok(())
        })
        .await?;
    }
    Ok(descriptor)
}

#[tauri::command]
#[specta::specta]
pub async fn bootstrap_ssh_bearer_session(
    http_base_url: String,
    credential: String,
) -> Result<serde_json::Value, String> {
    let label = format!("{} Desktop", crate::brand::BRAND_NAME);
    let form = [
        (
            "grant_type",
            "urn:ietf:params:oauth:grant-type:token-exchange".to_string(),
        ),
        ("subject_token", credential),
        (
            "subject_token_type",
            "urn:t3:params:oauth:token-type:environment-bootstrap".to_string(),
        ),
        (
            "requested_token_type",
            "urn:ietf:params:oauth:token-type:access_token".to_string(),
        ),
        ("client_label", label),
        ("client_device_type", "desktop".to_string()),
    ];
    forwarded(
        "bootstrap-bearer-session",
        |client, url| client.post(url).form(&form),
        &http_base_url,
        "oauth/token",
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn fetch_ssh_session_state(
    http_base_url: String,
    bearer_token: String,
) -> Result<serde_json::Value, String> {
    forwarded(
        "fetch-session-state",
        |client, url| client.get(url).bearer_auth(bearer_token),
        &http_base_url,
        "api/auth/session",
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_returns_what_the_user_answers_and_then_expires() {
        let prompts = std::sync::Arc::new(SshPasswordPrompts::passwords());
        let (shown, seen) = mpsc::channel();
        let asking = {
            let prompts = std::sync::Arc::clone(&prompts);
            std::thread::spawn(move || prompts.ask(|request_id, _| shown.send(request_id).unwrap()))
        };
        let request_id = seen.recv().unwrap();
        prompts
            .resolve(&request_id, Some("hunter2".to_string()))
            .unwrap();
        assert_eq!(asking.join().unwrap(), Some("hunter2".to_string()));
        assert!(prompts.resolve(&request_id, None).is_err());
    }

    #[test]
    fn requests_through_a_forward_reach_only_loopback() {
        assert!(loopback_base("http://127.0.0.1:4100/").is_ok());
        assert!(loopback_base("http://example.com/").is_err());
    }

    #[test]
    fn a_refused_request_names_the_operation_and_the_status() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            stream
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n")
                .unwrap();
        });
        let error = tauri::async_runtime::block_on(bootstrap_ssh_bearer_session(
            format!("http://127.0.0.1:{port}/"),
            "token".to_string(),
        ))
        .unwrap_err();
        assert_eq!(
            error,
            "[ssh_http:500] SSH remote API request failed during bootstrap-bearer-session."
        );
    }
}
