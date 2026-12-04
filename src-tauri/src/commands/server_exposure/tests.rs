use super::*;
use crate::sidecar::SidecarConfig;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

fn interface(name: &str, address: [u8; 4]) -> NetworkInterface {
    let address = Ipv4Addr::from(address);
    NetworkInterface {
        name: name.to_string(),
        address: IpAddr::V4(address),
        loopback: address.is_loopback(),
    }
}

fn two_lan_interfaces() -> Vec<NetworkInterface> {
    vec![
        interface("lo", [127, 0, 0, 1]),
        interface("eth0", [192, 168, 1, 20]),
        interface("wlan0", [10, 0, 0, 7]),
    ]
}

#[test]
fn lan_mode_restarts_the_sidecar_on_every_interface_with_its_port_pinned() {
    let userdata = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    let mut restarted = None;

    let state = exposure
        .set_mode(
            ExposureMode::NetworkAccessible,
            Some(41234),
            &two_lan_interfaces(),
            |sidecar| restarted = Some(sidecar),
        )
        .unwrap();

    assert_eq!(state.mode, ExposureMode::NetworkAccessible);
    assert_eq!(
        state.endpoint_url.as_deref(),
        Some("http://192.168.1.20:41234")
    );
    let mut config = SidecarConfig::new(PathBuf::from("ferrum"), PathBuf::from("/home/me/.not3"));
    restarted.expect("the sidecar restarts").apply(&mut config);
    let arguments: Vec<String> = config
        .arguments()
        .into_iter()
        .map(|argument| argument.into_string().unwrap())
        .collect();
    assert!(
        arguments
            .windows(2)
            .any(|pair| pair == ["--host", "0.0.0.0"]),
        "{arguments:?}"
    );
    assert!(config.exposed);
    assert_eq!(config.preferred_port, 41234);
    let reopened = ServerExposure::open(userdata.path());
    assert_eq!(reopened.sidecar(), exposure.sidecar());
}

#[test]
fn advertises_every_non_loopback_ipv4_address() {
    let userdata = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    exposure
        .set_mode(
            ExposureMode::NetworkAccessible,
            Some(3773),
            &two_lan_interfaces(),
            |_| {},
        )
        .unwrap();

    let endpoints = exposure.advertised_endpoints(3773, &two_lan_interfaces(), None);

    let lan: Vec<&str> = endpoints
        .iter()
        .filter(|endpoint| endpoint.reachability == Reachability::Lan)
        .map(|endpoint| endpoint.http_base_url.as_str())
        .collect();
    assert_eq!(lan, ["http://192.168.1.20:3773/", "http://10.0.0.7:3773/"]);
    assert!(endpoints
        .iter()
        .all(|endpoint| !endpoint.http_base_url.contains("127.0.0.1")
            || endpoint.reachability == Reachability::Loopback));
}

#[test]
fn tailscale_serve_without_a_tailscale_binary_is_unavailable_not_an_error() {
    let userdata = tempfile::tempdir().unwrap();
    let empty_path = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    let tailscale = Tailscale::locate(Some(empty_path.path().as_os_str().to_os_string()));
    assert!(tailscale.is_none());

    exposure
        .set_tailscale_serve(true, Some(8443), tailscale.is_some(), |_| {
            panic!("nothing to restart for")
        })
        .expect("an unavailable state, not an error");

    assert!(!exposure.state(None, &[]).tailscale_serve_enabled);
    assert_eq!(exposure.sidecar().tailscale_serve_port, None);
}

#[test]
fn the_local_environment_flag_round_trips_through_the_settings_file() {
    let userdata = tempfile::tempdir().unwrap();
    assert!(ServerExposure::open(userdata.path()).local_environment_enabled());

    ServerExposure::open(userdata.path())
        .set_local_environment_enabled(false)
        .unwrap();
    assert!(!ServerExposure::open(userdata.path()).local_environment_enabled());

    ServerExposure::open(userdata.path())
        .set_local_environment_enabled(true)
        .unwrap();
    assert!(ServerExposure::open(userdata.path()).local_environment_enabled());
}

#[test]
fn a_corrupt_settings_file_leaves_the_local_environment_on() {
    let userdata = tempfile::tempdir().unwrap();
    std::fs::write(userdata.path().join(DESKTOP_SETTINGS_FILE), "{not json").unwrap();
    assert!(ServerExposure::open(userdata.path()).local_environment_enabled());
}

#[test]
fn changing_exposure_keeps_a_disabled_local_environment() {
    let userdata = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    exposure.set_local_environment_enabled(false).unwrap();
    exposure
        .set_mode(
            ExposureMode::NetworkAccessible,
            Some(41234),
            &two_lan_interfaces(),
            |_| {},
        )
        .unwrap();
    assert!(!ServerExposure::open(userdata.path()).local_environment_enabled());
}
