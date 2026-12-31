//! Tauri command handlers, one module per desktop bridge group.

pub mod app_activation;
pub mod bridge;
pub mod cli_command;
pub mod client_settings;
pub mod connection_catalog;
pub mod feedback;
pub mod file_copy;
pub mod file_drag;
pub mod legacy_local_storage;
pub mod local_environment;
pub mod notification_badge;
pub mod notifications;
pub mod preview;
pub mod provider_auth;
pub mod server_exposure;
pub mod ssh_environment;
pub mod thread_window;
pub mod updates;
pub mod web_links;
pub mod window;
pub mod wsl;

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
}
