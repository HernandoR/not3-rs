//! Tauri application library entry point.
//!
//! This module serves as the main entry point for the Tauri application.
//! Command implementations are organized in the `commands` module. The local
//! Ferrum server is checked by `home` and run by `sidecar`.

mod bindings;
pub mod brand;
#[cfg(test)]
mod capabilities_test;
mod commands;
mod credentials;
mod deep_link;
mod home;
mod import;
mod init_script;
#[cfg(target_os = "macos")]
mod mac_input;
mod menu;
mod preview;
mod quit_shortcut;
mod remote;
mod sidecar;
mod snapshot;
#[cfg(desktop)]
mod tray;
mod utils;
mod window_controls;

use commands::app_activation::AppActivation;
use commands::client_settings::ClientSettings;
use commands::connection_catalog::ConnectionCatalog;
use commands::local_environment::LocalEnvironment;
use commands::notification_badge::{MainWindowBadge, NotificationBadge};
use commands::web_links::WebLinks;
use commands::window::local_auth::{self, LocalEnvironmentAuth};
use import::{ElectronProfile, LegacyImport};
use snapshot::{AppBranding, BridgeSnapshot, SnapshotState, MAIN_WEBVIEW};
use std::collections::BTreeMap;
use tauri::webview::PageLoadEvent;
use tauri::{Manager, RunEvent, WebviewWindowBuilder, WindowEvent};

/// The answer to give when `ssh` started this executable as its askpass helper.
pub fn ssh_askpass_reply() -> Option<String> {
    remote::ssh::askpass_reply(|name| std::env::var(name).ok())
}

/// Every state the shell keeps for the bridge commands. Imports Electron Not3's client state
/// first, so the snapshot starts from it; returns the web storage the main window has to merge.
fn manage_bridge_state(
    app: &tauri::App,
) -> Result<Option<BTreeMap<String, String>>, Box<dyn std::error::Error>> {
    let userdata = app
        .path()
        .home_dir()?
        .join(brand::HOME_DIR_NAME)
        .join("userdata");
    let client = commands::window::http_client()?;
    let auth = LocalEnvironmentAuth::new(local_auth::exchange_with_ferrum(client));
    let client_settings = ClientSettings::new(&userdata);
    let catalog = ConnectionCatalog::open(&userdata);
    let electron = ElectronProfile::new(&userdata, &app.path().config_dir()?);
    let (legacy_import, legacy_local_storage) =
        LegacyImport::run(&electron, &userdata, &client_settings, &catalog);
    let exposure = commands::server_exposure::ServerExposure::open(&userdata);
    let mut snapshot = BridgeSnapshot::new(AppBranding::for_build(tauri::is_dev()));
    let saved = client_settings.get().ok().flatten();
    snapshot.language = saved.as_ref().and_then(commands::client_settings::language);
    snapshot.local_environment_enabled = exposure.local_environment_enabled();
    app.manage(SnapshotState::new(snapshot));
    app.manage(quit_shortcut::Shortcut::new(saved.as_ref()));
    app.manage(client_settings);
    app.manage(catalog);
    app.manage(legacy_import);
    app.manage(
        commands::updates::AppUpdates::new(
            &app.package_info().version.to_string(),
            commands::updates::availability(app),
        )
        .saved_at(userdata.join(commands::updates::UPDATE_CHANNEL_FILE)),
    );
    app.manage(exposure);
    let artifacts = || -> tauri::Result<remote::artifacts::Artifacts> {
        Ok(remote::artifacts::Artifacts {
            pin: remote::artifacts::Pin::bundled(),
            cache_dir: app.path().app_cache_dir()?,
            release_tag: format!("v{}", app.package_info().version),
            // A development build may push a host-specific Ferrum built with `pnpm run ferrum:build`.
            local_build_dir: cfg!(debug_assertions).then(|| {
                std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/binaries"))
            }),
        })
    };
    app.manage(remote::SshEnvironments::new(
        remote::ssh::SshClient::system(),
        userdata.clone(),
        artifacts()?,
    ));
    app.manage(remote::port_forwards::PortForwards::default());
    app.manage(remote::wsl::WslBackend::new(
        remote::wsl::WslClient::system(),
        remote::wsl::installed(),
        userdata.clone(),
        artifacts()?,
    ));
    app.manage(commands::ssh_environment::SshPasswordPrompts::passwords());
    app.manage(commands::ssh_environment::SshHostKeyPrompts::host_keys());
    app.manage(commands::provider_auth::ProviderAuthCallbacks::default());
    app.manage(LocalEnvironment::new(userdata, auth));
    app.manage(commands::file_copy::CopiedFiles::default());
    app.manage(commands::thread_window::ThreadWindows::default());
    app.manage(NotificationBadge::default());
    app.manage(WebLinks::default());
    app.manage(AppActivation::default());
    app.manage(menu::ContextMenus::default());
    app.manage(commands::cli_command::CliCommands::default());
    app.manage(preview::webview::AppPreview::new(
        preview::webview::TauriHost::new(app.handle().clone()),
    ));
    Ok(legacy_local_storage)
}

/// Reads the middle-click paste setting off the main thread; it can take a moment.
fn detect_primary_paste(app: &tauri::App) {
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        let enabled = commands::window::primary_paste_enabled();
        handle
            .state::<SnapshotState>()
            .update(&handle, |snapshot| snapshot.primary_paste_enabled = enabled);
    });
}

/// The main window comes from `tauri.conf.json` (where `create` is off) so it can receive the
/// bridge's initialization script; preview webviews never do.
fn create_main_window(
    app: &tauri::App,
    legacy_local_storage: Option<&BTreeMap<String, String>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == MAIN_WEBVIEW)
        .ok_or("tauri.conf.json declares no main window")?
        .clone();
    let dev_url = if tauri::is_dev() {
        app.config().build.dev_url.clone()
    } else {
        None
    };
    let snapshot = app.state::<SnapshotState>().get();
    let script = init_script::script(
        &snapshot,
        init_script::allowed_origins(dev_url.as_ref()),
        legacy_local_storage,
    );
    let builder =
        WebviewWindowBuilder::from_config(app.handle(), &config)?.initialization_script(script);
    // The web UI draws its own title bar on macOS, as it did under Electron. The traffic lights
    // only need to sit roughly where the header goes: `window_controls` measures where AppKit
    // really put them, and the header row centers itself on that measurement. `y` sets how tall
    // the header row comes out (about 52px on current macOS), not whether it lines up.
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(16.0, 24.0));
    let window = builder.build()?;
    #[cfg(target_os = "macos")]
    mac_input::install(&window)?;
    // The menu bar stays hidden; the accelerators stay.
    if !cfg!(target_os = "macos") {
        window.hide_menu()?;
    }
    Ok(())
}

fn stop_local_sidecar(app: &tauri::AppHandle) {
    if let Some(environment) = app.try_state::<LocalEnvironment>() {
        environment.stop();
    }
}

/// Ends every user-requested SSH port forward.
fn close_port_forwards(app: &tauri::AppHandle) {
    if let Some(forwards) = app.try_state::<remote::port_forwards::PortForwards>() {
        forwards.close_all();
    }
}

/// Ends every SSH session and forward; the servers keep running on their hosts.
fn close_ssh_sessions(app: &tauri::AppHandle) {
    if let Some(remote) = app.try_state::<remote::SshEnvironments>() {
        remote.close_all();
    }
}

/// Stops the server this app started in WSL, as the Windows one stops.
fn stop_wsl_backend(app: &tauri::AppHandle) {
    if let Some(backend) = app.try_state::<remote::wsl::WslBackend>() {
        backend.stop();
    }
}

fn clear_notification_badge(app: &tauri::AppHandle) {
    if let Some(badge) = app.try_state::<NotificationBadge>() {
        badge.clear(&MainWindowBadge(app));
    }
}

/// Application entry point. Sets up all plugins and initializes the app.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = bindings::generate_bindings();

    #[cfg(debug_assertions)]
    if let Err(error) = bindings::export_ts_bindings() {
        eprintln!("Could not export the TypeScript bindings: {error}");
    }

    let mut app_builder = tauri::Builder::default();

    // Single instance plugin must be registered FIRST: with its `deep-link` feature it
    // forwards a second launch's `not3code://` URL to the deep-link plugin of this one.
    #[cfg(desktop)]
    {
        app_builder = app_builder
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
                commands::window::reveal_main_window(app);
            }))
            .plugin(tauri_plugin_deep_link::init());
    }

    #[cfg(desktop)]
    {
        app_builder = app_builder.plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(tauri_plugin_window_state::StateFlags::all())
                .with_filter(|label| label == MAIN_WEBVIEW)
                .build(),
        );
    }

    #[cfg(desktop)]
    {
        app_builder = app_builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    app_builder = app_builder
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_notification::init())
        .plugin({
            #[allow(unused_mut)]
            let mut targets = vec![
                commands::feedback::log_target(),
                tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                #[cfg(target_os = "macos")]
                tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                    file_name: None,
                }),
            ];
            // Log to webview console — excluded on Linux where the WebKitGTK webview
            // doesn't exist during setup(), causing app.emit() to deadlock on the IPC socket.
            #[cfg(not(target_os = "linux"))]
            targets.push(tauri_plugin_log::Target::new(
                tauri_plugin_log::TargetKind::Webview,
            ));
            tauri_plugin_log::Builder::new()
                .level(if cfg!(debug_assertions) {
                    log::LevelFilter::Debug
                } else {
                    log::LevelFilter::Info
                })
                .targets(targets)
                .build()
        });

    app_builder
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_persisted_scope::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_os::init())
        .setup(|app| {
            log::info!("Application starting up");
            log::debug!(
                "App handle initialized for package: {}",
                app.package_info().name
            );
            let legacy_local_storage = manage_bridge_state(app)?;
            app.set_menu(menu::application_menu(app.handle())?)?;
            app.on_menu_event(menu::handle_menu_event);
            create_main_window(app, legacy_local_storage.as_ref())?;
            #[cfg(desktop)]
            {
                app.on_tray_icon_event(tray::clicked);
                if let Ok(Some(settings)) = app.state::<ClientSettings>().get() {
                    tray::configure(app.handle(), &settings);
                }
            }
            detect_primary_paste(app);
            commands::updates::start_discovery(app.handle());
            if app
                .state::<SnapshotState>()
                .read(|snapshot| snapshot.local_environment_enabled)
            {
                if let Some(server) = commands::local_environment::start_sidecar(app.handle()) {
                    app.state::<LocalEnvironment>().running(server);
                }
            }
            commands::wsl::reconcile_in_background(app.handle());
            #[cfg(desktop)]
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |event| {
                    for url in event.urls() {
                        deep_link::route(&handle, &url);
                    }
                });
                for url in app.deep_link().get_current()?.unwrap_or_default() {
                    deep_link::route(app.handle(), &url);
                }
            }

            Ok(())
        })
        .on_page_load(|webview, payload| {
            // A reloaded page listens again only once it says so.
            if webview.label() == MAIN_WEBVIEW && payload.event() == PageLoadEvent::Started {
                let app = webview.app_handle();
                commands::ssh_environment::on_reload(app);
                app.state::<WebLinks>().set_ready(app, false);
                app.state::<AppActivation>().set_ready(app, false);
            }
        })
        .on_window_event(|window, event| {
            if window.label() != MAIN_WEBVIEW {
                if matches!(event, WindowEvent::Destroyed) {
                    let windows = window.state::<commands::thread_window::ThreadWindows>();
                    if windows.remove(window.label()) {
                        windows.publish(window.app_handle());
                    }
                }
                return;
            }
            let app = window.app_handle();
            match event {
                WindowEvent::Destroyed => {
                    // A regular quit must not leave detached windows without a primary shell.
                    for label in app
                        .state::<commands::thread_window::ThreadWindows>()
                        .labels()
                    {
                        if let Some(child) = app.get_window(&label) {
                            let _ = child.close();
                        }
                    }
                }
                WindowEvent::Focused(true) => clear_notification_badge(app),
                WindowEvent::Focused(false) => quit_shortcut::cancel(app),
                WindowEvent::Resized(_) => {
                    let fullscreen = window.is_fullscreen().unwrap_or(false);
                    let snapshot = app.state::<SnapshotState>();
                    if snapshot.read(|snapshot| snapshot.window_fullscreen) != fullscreen {
                        snapshot.update(app, |snapshot| snapshot.window_fullscreen = fullscreen);
                    }
                    // Fullscreen and leaving it move the window buttons.
                    window_controls::refresh(window);
                }
                _ => {}
            }
        })
        .register_asynchronous_uri_scheme_protocol(
            preview::scheme::SCHEME,
            |context, request, responder| {
                let app = context.app_handle();
                let status = app.try_state::<preview::webview::AppPreview>().map_or(
                    preview::scheme::PickStatus::Forbidden,
                    |preview| {
                        preview::scheme::receive(
                            &preview,
                            context.webview_label(),
                            request.method().as_str(),
                            request.uri().path(),
                            request.body(),
                        )
                    },
                );
                let response = tauri::http::Response::builder()
                    .status(status.http_status())
                    .body(Vec::new())
                    .expect("an empty response builds");
                responder.respond(response);
            },
        )
        .invoke_handler(preview::only_application_webviews(builder.invoke_handler()))
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        // Only the macOS arms below use the app handle.
        .run(|app_handle, event| {
            match &event {
                // The dock or an available tray icon keeps the hidden window reachable.
                RunEvent::WindowEvent {
                    label,
                    event: WindowEvent::CloseRequested { api, .. },
                    ..
                } if label == MAIN_WEBVIEW => {
                    #[cfg(desktop)]
                    if cfg!(target_os = "macos") || tray::close_to_tray(app_handle) {
                        use tauri_plugin_window_state::{AppHandleExt, StateFlags};
                        if let Err(e) = app_handle.save_window_state(StateFlags::all()) {
                            log::warn!("Failed to save window state: {e}");
                        }

                        if let Some(window) = commands::window::main_window(app_handle) {
                            if window.hide().is_ok() {
                                api.prevent_close();
                                log::info!("Main window hidden");
                            }
                        }
                    }
                }

                #[cfg(target_os = "macos")]
                RunEvent::Reopen { .. } => {
                    if let Some(window) = commands::window::main_window(app_handle) {
                        if !window.is_visible().unwrap_or(true) {
                            let _ = window.show();

                            // The window-state plugin only auto-restores on app startup, not after
                            // a hide/show cycle. Without this the window can appear at stale coords.
                            use tauri_plugin_window_state::{StateFlags, WindowExt};
                            let _ = window.restore_state(StateFlags::all());

                            let _ = window.set_focus();
                            log::info!("Main window reopened from dock");
                        }
                    }
                }

                // Stop Ferrum on whichever comes first. RunEvent::Exit fires reliably before
                // the process exits, unlike ExitRequested which doesn't fire for Cmd+Q on
                // macOS (tauri-apps/tauri#9198).
                RunEvent::ExitRequested { .. } => {
                    clear_notification_badge(app_handle);
                    stop_local_sidecar(app_handle);
                    close_port_forwards(app_handle);
                    close_ssh_sessions(app_handle);
                    stop_wsl_backend(app_handle);
                }
                RunEvent::Exit => {
                    log::info!("Application exiting");
                    app_handle
                        .state::<commands::file_copy::CopiedFiles>()
                        .clear();
                    stop_local_sidecar(app_handle);
                    close_port_forwards(app_handle);
                    close_ssh_sessions(app_handle);
                    stop_wsl_backend(app_handle);
                }

                _ => {}
            }
        });
}
