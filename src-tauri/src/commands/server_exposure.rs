//! The server exposure group: the local Ferrum can be reached from the network (bound to private
//! IPv4 addresses on a fixed port) and through Tailscale Serve. A change is saved in the shell's
//! `tauri-desktop-settings.json` and takes effect when the sidecar restarts with the matching
//! flags. Pairing another device needs nothing here: the UI asks Ferrum for a pairing token over
//! its owner bearer session.

#[cfg(test)]
mod tests;

use crate::commands::blocking;
use crate::commands::local_environment::{start_sidecar, LocalEnvironment};
use crate::sidecar::{SidecarConfig, SidecarState};
use crate::snapshot::SnapshotState;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::ffi::OsString;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

pub const DESKTOP_SETTINGS_FILE: &str = "tauri-desktop-settings.json";
const DEFAULT_TAILSCALE_SERVE_PORT: u16 = 443;
/// `tailscale status` has been measured at up to 2.6 s on Windows.
const TAILSCALE_STATUS_TIMEOUT: Duration = Duration::from_millis(3500);
/// Bridges and VM adapters only reach this machine; a LAN address on another interface wins.
const HOST_ONLY_INTERFACE_PREFIXES: [&str; 16] = [
    "utun",
    "ipsec",
    "ppp",
    "tun",
    "tap",
    "wg",
    "docker",
    "br-",
    "veth",
    "virbr",
    "vmnet",
    "vboxnet",
    "VirtualBox",
    "VMware",
    "bridge",
    "tailscale",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum ExposureMode {
    #[default]
    LocalOnly,
    NetworkAccessible,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ExposureSettings {
    server_exposure_mode: ExposureMode,
    /// Older settings grant no listeners until the user chooses addresses.
    selected_private_hosts: Vec<Ipv4Addr>,
    /// The port an exposed server keeps, so the address other devices saved stays valid.
    port: Option<u16>,
    tailscale_serve_enabled: bool,
    tailscale_serve_port: u16,
    /// Whether the shell runs its own server; off stays off across launches.
    local_environment_enabled: bool,
}

impl Default for ExposureSettings {
    fn default() -> Self {
        Self {
            server_exposure_mode: ExposureMode::LocalOnly,
            selected_private_hosts: Vec::new(),
            port: None,
            tailscale_serve_enabled: false,
            tailscale_serve_port: DEFAULT_TAILSCALE_SERVE_PORT,
            local_environment_enabled: true,
        }
    }
}

/// How the next sidecar runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidecarExposure {
    selected_private_hosts: Vec<Ipv4Addr>,
    pub exposed: bool,
    pub port: Option<u16>,
    pub tailscale_serve_port: Option<u16>,
}

impl SidecarExposure {
    fn of(settings: &ExposureSettings) -> Self {
        let exposed = settings.server_exposure_mode == ExposureMode::NetworkAccessible;
        Self {
            exposed,
            selected_private_hosts: settings.selected_private_hosts.clone(),
            port: settings.port.filter(|_| exposed),
            tailscale_serve_port: settings
                .tailscale_serve_enabled
                .then_some(settings.tailscale_serve_port),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ServerExposureState {
    pub mode: ExposureMode,
    pub endpoint_url: Option<String>,
    pub advertised_host: Option<String>,
    pub tailscale_serve_enabled: bool,
    pub tailscale_serve_port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct PrivateNetworkHosts {
    pub available: Vec<String>,
    pub selected: Vec<String>,
}

/// One address of one network interface.
#[derive(Clone, Debug)]
pub struct NetworkInterface {
    pub name: String,
    pub address: IpAddr,
    pub loopback: bool,
}

/// This machine's interface addresses.
pub fn network_interfaces() -> Vec<NetworkInterface> {
    match if_addrs::get_if_addrs() {
        Ok(interfaces) => interfaces
            .into_iter()
            .map(|interface| NetworkInterface {
                loopback: interface.is_loopback(),
                address: interface.ip(),
                name: interface.name,
            })
            .collect(),
        Err(error) => {
            log::warn!("Could not list the network interfaces: {error}");
            Vec::new()
        }
    }
}

/// Tailscale's addresses are in the shared 100.64.0.0/10 range.
fn is_tailscale_ipv4(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    first == 100 && (64..128).contains(&second)
}

fn lan_ipv4(interface: &NetworkInterface) -> Option<Ipv4Addr> {
    match interface.address {
        IpAddr::V4(address) if !interface.loopback && address.is_private() => Some(address),
        _ => None,
    }
}

fn is_host_only(name: &str) -> bool {
    HOST_ONLY_INTERFACE_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Every LAN address, the preferred one first.
fn lan_addresses(interfaces: &[NetworkInterface]) -> Vec<Ipv4Addr> {
    let mut addresses: Vec<(bool, Ipv4Addr)> = interfaces
        .iter()
        .filter_map(|interface| Some((is_host_only(&interface.name), lan_ipv4(interface)?)))
        .collect();
    addresses.sort_by_key(|(host_only, _)| *host_only);
    let mut unique = Vec::new();
    for (_, address) in addresses {
        if !unique.contains(&address) {
            unique.push(address);
        }
    }
    unique
}

fn available_private_hosts() -> Vec<Ipv4Addr> {
    private_hosts(&network_interfaces(), || {
        Tailscale::locate(search_path())?.status()
    })
}

/// A shared CGNAT address alone does not establish that the interface belongs to Tailscale.
fn private_hosts(
    interfaces: &[NetworkInterface],
    status: impl FnOnce() -> Option<TailscaleStatus>,
) -> Vec<Ipv4Addr> {
    let mut hosts = lan_addresses(interfaces);
    let has_shared_address = interfaces.iter().any(
        |interface| matches!(interface.address, IpAddr::V4(address) if is_tailscale_ipv4(address)),
    );
    let tailscale = has_shared_address.then(status).flatten();
    for interface in interfaces {
        let IpAddr::V4(address) = interface.address else {
            continue;
        };
        if !interface.loopback
            && is_tailscale_ipv4(address)
            && (interface.name.to_ascii_lowercase().starts_with("tailscale")
                || tailscale
                    .as_ref()
                    .is_some_and(|status| status.ipv4.contains(&address)))
            && !hosts.contains(&address)
        {
            hosts.push(address);
        }
    }
    hosts
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    Core,
    PrivateNetwork,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EndpointProvider {
    pub id: String,
    pub label: String,
    pub kind: ProviderKind,
    pub is_addon: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum Reachability {
    Loopback,
    Lan,
    PrivateNetwork,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum HostedHttpsCompatibility {
    MixedContentBlocked,
    RequiresConfiguration,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopCompatibility {
    Compatible,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EndpointCompatibility {
    pub hosted_https_app: HostedHttpsCompatibility,
    pub desktop_app: DesktopCompatibility,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum EndpointSource {
    DesktopCore,
    DesktopAddon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum EndpointStatus {
    Available,
    Unavailable,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisedEndpoint {
    pub id: String,
    pub label: String,
    pub provider: EndpointProvider,
    pub http_base_url: String,
    pub ws_base_url: String,
    pub reachability: Reachability,
    pub compatibility: EndpointCompatibility,
    pub source: EndpointSource,
    pub status: EndpointStatus,
    pub is_default: bool,
    pub description: String,
}

/// The endpoint ids are the fork's, which the UI keys its saved preferences by.
struct EndpointBuilder {
    port: u16,
}

impl EndpointBuilder {
    fn desktop() -> EndpointProvider {
        EndpointProvider {
            id: "desktop-core".to_string(),
            label: "Desktop".to_string(),
            kind: ProviderKind::Core,
            is_addon: false,
        }
    }

    fn tailscale() -> EndpointProvider {
        EndpointProvider {
            id: "tailscale".to_string(),
            label: "Tailscale".to_string(),
            kind: ProviderKind::PrivateNetwork,
            is_addon: true,
        }
    }

    fn http(
        &self,
        id_prefix: &str,
        label: &str,
        host: IpAddr,
        reachability: Reachability,
    ) -> AdvertisedEndpoint {
        let http_base_url = format!("http://{host}:{}/", self.port);
        let (provider, source, description) = match reachability {
            Reachability::Loopback => (
                Self::desktop(),
                EndpointSource::DesktopCore,
                "Loopback endpoint for this desktop app.",
            ),
            Reachability::Lan => (
                Self::desktop(),
                EndpointSource::DesktopCore,
                "Reachable from devices on the same network.",
            ),
            Reachability::PrivateNetwork => (
                Self::tailscale(),
                EndpointSource::DesktopAddon,
                "Reachable from devices on the same Tailnet.",
            ),
        };
        let id = match reachability {
            Reachability::Loopback => format!("{id_prefix}:{}", self.port),
            _ => format!("{id_prefix}:{}", http_base_url.trim_end_matches('/')),
        };
        AdvertisedEndpoint {
            id,
            label: label.to_string(),
            provider,
            ws_base_url: format!("ws://{host}:{}/", self.port),
            http_base_url,
            reachability,
            compatibility: EndpointCompatibility {
                hosted_https_app: HostedHttpsCompatibility::MixedContentBlocked,
                desktop_app: DesktopCompatibility::Compatible,
            },
            source,
            status: EndpointStatus::Available,
            is_default: false,
            description: description.to_string(),
        }
    }

    /// The MagicDNS name over HTTPS. Whether Serve answers on it is not probed.
    fn magic_dns(dns_name: &str, serve_port: u16, serve_enabled: bool) -> AdvertisedEndpoint {
        let authority = if serve_port == DEFAULT_TAILSCALE_SERVE_PORT {
            dns_name.to_string()
        } else {
            format!("{dns_name}:{serve_port}")
        };
        let http_base_url = format!("https://{authority}/");
        let (status, hosted_https_app, description) = if serve_enabled {
            (
                EndpointStatus::Unknown,
                HostedHttpsCompatibility::Unknown,
                "HTTPS endpoint served by Tailscale Serve.",
            )
        } else {
            (
                EndpointStatus::Unavailable,
                HostedHttpsCompatibility::RequiresConfiguration,
                "MagicDNS hostname. Configure Tailscale Serve for HTTPS access.",
            )
        };
        AdvertisedEndpoint {
            id: format!("tailscale-magicdns:{http_base_url}"),
            label: "Tailscale HTTPS".to_string(),
            provider: Self::tailscale(),
            ws_base_url: format!("wss://{authority}/"),
            http_base_url,
            reachability: Reachability::PrivateNetwork,
            compatibility: EndpointCompatibility {
                hosted_https_app,
                desktop_app: DesktopCompatibility::Compatible,
            },
            source: EndpointSource::DesktopAddon,
            status,
            is_default: false,
            description: description.to_string(),
        }
    }
}

/// What `tailscale status --json` says about this machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TailscaleStatus {
    pub dns_name: Option<String>,
    pub ipv4: Vec<Ipv4Addr>,
}

/// The `tailscale` command line, when it is installed.
pub struct Tailscale {
    binary: PathBuf,
}

impl Tailscale {
    /// Looks for the command in `search_path` (a `PATH` value).
    pub fn locate(search_path: Option<OsString>) -> Option<Self> {
        let name = if cfg!(windows) {
            "tailscale.exe"
        } else {
            "tailscale"
        };
        std::env::split_paths(&search_path?)
            .map(|directory| directory.join(name))
            .find(|candidate| candidate.is_file())
            .map(|binary| Self { binary })
    }

    /// `None` when the command fails, times out, or prints something else.
    pub fn status(&self) -> Option<TailscaleStatus> {
        let mut child = Command::new(&self.binary)
            .args(["status", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdout = child.stdout.take()?;
        let reader = std::thread::spawn(move || {
            let mut output = Vec::new();
            stdout.read_to_end(&mut output).map(|_| output)
        });
        let deadline = Instant::now() + TAILSCALE_STATUS_TIMEOUT;
        let exit = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let output = reader.join().ok()?.ok()?;
        if !exit?.success() {
            return None;
        }
        parse_tailscale_status(&output)
    }
}

fn parse_tailscale_status(output: &[u8]) -> Option<TailscaleStatus> {
    let status: serde_json::Value = serde_json::from_slice(output).ok()?;
    let own = status.get("Self")?;
    let dns_name = own
        .get("DNSName")
        .and_then(serde_json::Value::as_str)
        .map(|name| name.trim_end_matches('.').to_string())
        .filter(|name| !name.is_empty());
    let ipv4 = own
        .get("TailscaleIPs")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|address| address.as_str()?.parse::<Ipv4Addr>().ok())
        .filter(|address| is_tailscale_ipv4(*address))
        .collect();
    Some(TailscaleStatus { dns_name, ipv4 })
}

/// The `PATH` a terminal sees, where `tailscale` is usually installed; a GUI launch on macOS
/// inherits a shorter one.
fn search_path() -> Option<OsString> {
    static SEARCH_PATH: OnceLock<Option<OsString>> = OnceLock::new();
    SEARCH_PATH
        .get_or_init(|| {
            #[cfg(unix)]
            if let Some(path) = crate::sidecar::login_shell_path() {
                return Some(path);
            }
            std::env::var_os("PATH")
        })
        .clone()
}

pub struct ServerExposure {
    path: PathBuf,
    settings: Mutex<ExposureSettings>,
    /// Snapshot sent to Ferrum. New interfaces are not listeners until the next start.
    hosts: Arc<Mutex<Vec<Ipv4Addr>>>,
}

impl ServerExposure {
    pub fn open(userdata: &Path) -> Self {
        let path = userdata.join(DESKTOP_SETTINGS_FILE);
        let mut settings: ExposureSettings = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        settings
            .selected_private_hosts
            .retain(|address| address.is_private() || is_tailscale_ipv4(*address));
        settings.selected_private_hosts.sort_unstable();
        settings.selected_private_hosts.dedup();
        if settings.selected_private_hosts.is_empty() {
            settings.server_exposure_mode = ExposureMode::LocalOnly;
            settings.port = None;
        }
        Self {
            path,
            settings: Mutex::new(settings),
            hosts: Arc::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ExposureSettings> {
        self.settings.lock().expect("server exposure lock")
    }

    pub fn local_environment_enabled(&self) -> bool {
        self.lock().local_environment_enabled
    }

    /// Saves whether the shell runs its own server.
    pub fn set_local_environment_enabled(&self, enabled: bool) -> Result<(), String> {
        self.change(
            |settings| {
                settings.local_environment_enabled = enabled;
                Ok(())
            },
            |_| {},
        )
    }

    pub fn sidecar(&self) -> SidecarExposure {
        SidecarExposure::of(&self.lock())
    }

    fn network_hosts(&self, available: &[Ipv4Addr]) -> PrivateNetworkHosts {
        PrivateNetworkHosts {
            available: available.iter().map(Ipv4Addr::to_string).collect(),
            selected: self
                .lock()
                .selected_private_hosts
                .iter()
                .map(Ipv4Addr::to_string)
                .collect(),
        }
    }

    fn set_network_hosts(
        &self,
        hosts: Vec<String>,
        available: &[Ipv4Addr],
        restart: impl FnOnce(),
    ) -> Result<PrivateNetworkHosts, String> {
        let mut selected = hosts
            .into_iter()
            .map(|host| {
                host.parse::<Ipv4Addr>()
                    .map_err(|_| "Expected an IPv4 address".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        selected.sort_unstable();
        selected.dedup();
        self.change(
            |settings| {
                // Keep a saved address while offline, but never add one we cannot verify.
                for address in &selected {
                    if !available.contains(address)
                        && !settings.selected_private_hosts.contains(address)
                    {
                        return Err(format!("Private address is not available: {address}"));
                    }
                }
                settings.selected_private_hosts = selected;
                Ok(())
            },
            |exposure| {
                if exposure.exposed {
                    restart();
                }
            },
        )?;
        Ok(self.network_hosts(available))
    }

    pub fn configure_sidecar(&self, config: &mut SidecarConfig) {
        self.configure_sidecar_with(config, network_interfaces, || {
            Tailscale::locate(search_path())?.status()
        });
    }

    fn configure_sidecar_with(
        &self,
        config: &mut SidecarConfig,
        interfaces: impl Fn() -> Vec<NetworkInterface> + Send + 'static,
        status: impl Fn() -> Option<TailscaleStatus> + Send + 'static,
    ) {
        let exposure = self.sidecar();
        if let Some(port) = exposure.port {
            config.preferred_port = port;
        }
        config.tailscale_serve_port = exposure.tailscale_serve_port;
        let hosts = self.hosts.clone();
        if !exposure.exposed {
            hosts.lock().expect("private hosts lock").clear();
            config.private_hosts = None;
            return;
        }
        let selected = exposure.selected_private_hosts;
        // The settings screen can show the selected LAN address immediately after enabling access.
        let mut lan = lan_addresses(&interfaces());
        lan.retain(|address| selected.contains(address));
        *hosts.lock().expect("private hosts lock") = lan;
        // Recheck current interfaces on every start. Resolving Tailscale can take several
        // seconds, so do it on the supervisor thread only if a tailnet address was selected.
        config.private_hosts = Some(Box::new(move || {
            let interfaces = interfaces();
            let mut addresses = if selected.iter().copied().any(is_tailscale_ipv4) {
                private_hosts(&interfaces, &status)
            } else {
                lan_addresses(&interfaces)
            };
            addresses.retain(|address| selected.contains(address));
            hosts
                .lock()
                .expect("private hosts lock")
                .clone_from(&addresses);
            addresses
        }));
    }

    /// `port` is the port the server listens on now, if it runs.
    pub fn state(&self, port: Option<u16>) -> ServerExposureState {
        let settings = self.lock().clone();
        let exposed = settings.server_exposure_mode == ExposureMode::NetworkAccessible;
        let advertised_host = self
            .hosts
            .lock()
            .expect("private hosts lock")
            .first()
            .filter(|address| exposed && address.is_private())
            .map(Ipv4Addr::to_string);
        let endpoint_url = advertised_host
            .as_ref()
            .zip(port.or(settings.port))
            .map(|(host, port)| format!("http://{host}:{port}"));
        ServerExposureState {
            mode: settings.server_exposure_mode,
            endpoint_url,
            advertised_host,
            tailscale_serve_enabled: settings.tailscale_serve_enabled,
            tailscale_serve_port: settings.tailscale_serve_port,
        }
    }

    /// Saves `change` and, when it changed anything, restarts the sidecar with the new exposure.
    fn change(
        &self,
        change: impl FnOnce(&mut ExposureSettings) -> Result<(), String>,
        restart: impl FnOnce(SidecarExposure),
    ) -> Result<(), String> {
        let mut settings = self.lock();
        let mut next = settings.clone();
        change(&mut next)?;
        if next.server_exposure_mode == ExposureMode::NetworkAccessible
            && next.selected_private_hosts.is_empty()
        {
            return Err(
                "Select at least one private IP address or turn off network access.".into(),
            );
        }
        if next == *settings {
            return Ok(());
        }
        let contents = serde_json::to_vec_pretty(&next).map_err(|error| error.to_string())?;
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        crate::home::write_atomic(&self.path, &contents)
            .map_err(|error| format!("Could not save the network access settings: {error}"))?;
        let exposure = SidecarExposure::of(&next);
        *settings = next;
        drop(settings);
        restart(exposure);
        Ok(())
    }

    /// Exposing pins `port`, the port the server listens on now.
    pub fn set_mode(
        &self,
        mode: ExposureMode,
        port: Option<u16>,
        restart: impl FnOnce(SidecarExposure),
    ) -> Result<ServerExposureState, String> {
        self.change(
            |settings| {
                settings.server_exposure_mode = mode;
                settings.port = match mode {
                    ExposureMode::NetworkAccessible => port.or(settings.port),
                    ExposureMode::LocalOnly => None,
                };
                Ok(())
            },
            restart,
        )?;
        Ok(self.state(port))
    }

    /// Turning Serve on without the `tailscale` command changes nothing.
    pub fn set_tailscale_serve(
        &self,
        enabled: bool,
        port: Option<u16>,
        tailscale_installed: bool,
        restart: impl FnOnce(SidecarExposure),
    ) -> Result<(), String> {
        if enabled && !tailscale_installed {
            return Ok(());
        }
        self.change(
            |settings| {
                settings.tailscale_serve_enabled = enabled;
                if let Some(port) = port {
                    settings.tailscale_serve_port = port;
                }
                Ok(())
            },
            restart,
        )
    }

    /// Loopback always; selected private addresses while exposed; the
    /// MagicDNS name while exposed or served.
    pub fn advertised_endpoints(
        &self,
        port: u16,
        tailscale: Option<&TailscaleStatus>,
    ) -> Vec<AdvertisedEndpoint> {
        let settings = self.lock().clone();
        let exposed = settings.server_exposure_mode == ExposureMode::NetworkAccessible;
        let builder = EndpointBuilder { port };
        let mut endpoints = vec![builder.http(
            "desktop-loopback",
            "This machine",
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            Reachability::Loopback,
        )];
        if exposed {
            let hosts = self.hosts.lock().expect("private hosts lock");
            for (index, &address) in hosts.iter().enumerate() {
                let mut endpoint = if address.is_private() {
                    builder.http(
                        "desktop-lan",
                        "Local network",
                        IpAddr::V4(address),
                        Reachability::Lan,
                    )
                } else {
                    builder.http(
                        "tailscale-ip",
                        "Tailscale IP",
                        IpAddr::V4(address),
                        Reachability::PrivateNetwork,
                    )
                };
                endpoint.is_default = index == 0 && address.is_private();
                endpoints.push(endpoint);
            }
        }
        let dns_name = tailscale.and_then(|status| status.dns_name.as_deref());
        if let Some(dns_name) = dns_name.filter(|_| exposed || settings.tailscale_serve_enabled) {
            endpoints.push(EndpointBuilder::magic_dns(
                dns_name,
                settings.tailscale_serve_port,
                settings.tailscale_serve_enabled,
            ));
        }
        endpoints
    }

    /// Whether the endpoints need `tailscale status`, which can prompt for access on macOS.
    fn needs_tailscale(&self) -> bool {
        let settings = self.lock();
        settings.server_exposure_mode == ExposureMode::NetworkAccessible
            || settings.tailscale_serve_enabled
    }
}

/// The port of the local server, while it has one.
fn local_port(app: &AppHandle) -> Option<u16> {
    app.state::<SnapshotState>()
        .read(|snapshot| match snapshot.local_server {
            SidecarState::Starting { port, .. } | SidecarState::Ready { port } => Some(port),
            _ => None,
        })
}

/// Stops the local server and, while the local environment is on, starts it with the saved
/// exposure.
fn restart_local_server(app: &AppHandle) {
    let environment = app.state::<LocalEnvironment>();
    environment.stop();
    if app
        .state::<SnapshotState>()
        .read(|snapshot| snapshot.local_environment_enabled)
    {
        if let Some(server) = start_sidecar(app) {
            environment.running(server);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_server_exposure_state(app: AppHandle) -> Result<ServerExposureState, String> {
    blocking(move || {
        let app = &app;
        Ok(app.state::<ServerExposure>().state(local_port(app)))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_server_exposure_mode(
    app: AppHandle,
    mode: ExposureMode,
) -> Result<ServerExposureState, String> {
    blocking(move || {
        let app = &app;
        app.state::<ServerExposure>()
            .set_mode(mode, local_port(app), |_| restart_local_server(app))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_private_network_hosts(app: AppHandle) -> Result<PrivateNetworkHosts, String> {
    blocking(move || {
        Ok(app
            .state::<ServerExposure>()
            .network_hosts(&available_private_hosts()))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_private_network_hosts(
    app: AppHandle,
    hosts: Vec<String>,
) -> Result<PrivateNetworkHosts, String> {
    blocking(move || {
        app.state::<ServerExposure>()
            .set_network_hosts(hosts, &available_private_hosts(), || {
                restart_local_server(&app)
            })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_tailscale_serve_enabled(
    app: AppHandle,
    enabled: bool,
    port: Option<u16>,
) -> Result<ServerExposureState, String> {
    blocking(move || {
        let app = &app;
        let installed = Tailscale::locate(search_path()).is_some();
        let exposure = app.state::<ServerExposure>();
        exposure.set_tailscale_serve(enabled, port, installed, |_| restart_local_server(app))?;
        Ok(exposure.state(local_port(app)))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_advertised_endpoints(app: AppHandle) -> Result<Vec<AdvertisedEndpoint>, String> {
    blocking(move || {
        let app = &app;
        let exposure = app.state::<ServerExposure>();
        let Some(port) = local_port(app) else {
            return Ok(Vec::new());
        };
        let tailscale = exposure
            .needs_tailscale()
            .then(|| Tailscale::locate(search_path())?.status())
            .flatten();
        Ok(exposure.advertised_endpoints(port, tailscale.as_ref()))
    })
    .await
}
