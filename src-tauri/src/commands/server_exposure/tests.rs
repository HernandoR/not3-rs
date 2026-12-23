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

fn select_while_local(
    exposure: &ServerExposure,
    available: &[Ipv4Addr],
    hosts: &[&str],
) -> PrivateNetworkHosts {
    exposure
        .set_network_hosts(
            hosts.iter().map(|address| (*address).to_string()).collect(),
            available,
            || panic!("the local-only server should not restart"),
        )
        .unwrap()
}

#[test]
fn a_legacy_exposed_server_waits_for_explicit_selection_and_only_restarts_on_change() {
    let userdata = tempfile::tempdir().unwrap();
    let path = userdata.path().join(DESKTOP_SETTINGS_FILE);
    std::fs::write(
        &path,
        r#"{"serverExposureMode":"network-accessible","port":41234}"#,
    )
    .unwrap();
    let exposure = ServerExposure::open(userdata.path());
    let available = lan_addresses(&two_lan_interfaces());
    let state = exposure.network_hosts(&available);
    assert_eq!(state.available, ["192.168.1.20", "10.0.0.7"]);
    assert!(state.selected.is_empty());
    let mut config = SidecarConfig::new("ferrum".into(), userdata.path().into());
    exposure.configure_sidecar_with(&mut config, two_lan_interfaces, || None);
    assert!(config.private_hosts.is_none());
    assert_eq!(exposure.state(None).mode, ExposureMode::LocalOnly);
    assert_eq!(exposure.sidecar().port, None);
    assert!(exposure
        .set_mode(ExposureMode::NetworkAccessible, Some(41234), |_| panic!(
            "no selection"
        ))
        .is_err());
    let state = select_while_local(&exposure, &available, &["10.0.0.7", "10.0.0.7"]);
    exposure
        .set_mode(ExposureMode::NetworkAccessible, Some(41234), |_| {
            exposure.configure_sidecar_with(&mut config, two_lan_interfaces, || None);
        })
        .unwrap();
    assert_eq!(config.preferred_port, 41234);
    assert_eq!(state.selected, ["10.0.0.7"]);
    assert_eq!(config.private_hosts.as_ref().unwrap()(), [available[1]]);
    assert_eq!(
        exposure.state(Some(41234)).advertised_host.as_deref(),
        Some("10.0.0.7")
    );
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        saved["selectedPrivateHosts"],
        serde_json::json!(["10.0.0.7"])
    );
    assert_eq!(
        ServerExposure::open(userdata.path()).network_hosts(&available),
        state
    );
    exposure
        .set_network_hosts(state.selected, &available, || panic!("already selected"))
        .unwrap();
    assert!(exposure
        .set_network_hosts(vec![], &available, || panic!("still enabled"))
        .is_err());
    assert_eq!(exposure.network_hosts(&available).selected, ["10.0.0.7"]);
    exposure
        .set_network_hosts(vec!["192.168.1.20".into()], &available, || {
            exposure.configure_sidecar_with(&mut config, two_lan_interfaces, || None);
        })
        .unwrap();
    assert_eq!(config.private_hosts.as_ref().unwrap()(), [available[0]]);
    exposure
        .set_mode(ExposureMode::LocalOnly, Some(41234), |_| {
            exposure.configure_sidecar_with(&mut config, two_lan_interfaces, || None);
        })
        .unwrap();
    assert!(select_while_local(&exposure, &available, &[])
        .selected
        .is_empty());
    assert_eq!(exposure.advertised_endpoints(41234, None).len(), 1);
}

#[test]
fn invalid_or_unavailable_addresses_cannot_be_added_even_alongside_valid_ones() {
    let userdata = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    let available = lan_addresses(&two_lan_interfaces());
    for invalid in [
        "bad",
        "0.0.0.0",
        "::",
        "::1",
        "127.0.0.1",
        "8.8.8.8",
        "100.64.0.2",
        "10.0.0.8",
    ] {
        assert!(
            exposure
                .set_network_hosts(
                    vec!["10.0.0.7".into(), invalid.into()],
                    &available,
                    || panic!("invalid settings")
                )
                .is_err(),
            "{invalid}"
        );
    }
    assert!(exposure.network_hosts(&available).selected.is_empty());
    assert!(!userdata.path().join(DESKTOP_SETTINGS_FILE).exists());
}

#[test]
fn a_saved_tailnet_address_must_still_be_verified_on_each_launch() {
    let userdata = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    let address = Ipv4Addr::new(100, 64, 0, 7);
    select_while_local(&exposure, &[address], &["100.64.0.7"]);
    let available = lan_addresses(&two_lan_interfaces());
    let saved = select_while_local(&exposure, &available, &["100.64.0.7", "10.0.0.7"]);
    assert_eq!(saved.selected, ["10.0.0.7", "100.64.0.7"]);
    let mut config = SidecarConfig::new("ferrum".into(), userdata.path().into());
    let status = std::sync::atomic::AtomicBool::new(true);
    exposure
        .set_mode(ExposureMode::NetworkAccessible, Some(3773), |_| {
            exposure.configure_sidecar_with(
                &mut config,
                || {
                    let mut interfaces = two_lan_interfaces();
                    interfaces.push(interface("utun", [100, 64, 0, 7]));
                    interfaces
                },
                move || {
                    status
                        .swap(false, std::sync::atomic::Ordering::Relaxed)
                        .then(|| TailscaleStatus {
                            dns_name: None,
                            ipv4: vec![address],
                        })
                },
            );
        })
        .unwrap();
    let resolve = config.private_hosts.unwrap();
    assert_eq!(resolve(), [available[1], address]);
    assert_eq!(resolve(), [available[1]]);
    assert_eq!(exposure.advertised_endpoints(3773, None).len(), 2);
}

#[test]
fn lan_mode_uses_loopback_and_pins_the_port_with_private_hosts() {
    let userdata = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    let mut config = SidecarConfig::new(PathBuf::from("ferrum"), PathBuf::from("/home/me/.not3"));

    select_while_local(
        &exposure,
        &lan_addresses(&two_lan_interfaces()),
        &["192.168.1.20", "10.0.0.7"],
    );
    let state = exposure
        .set_mode(ExposureMode::NetworkAccessible, Some(41234), |_| {
            exposure.configure_sidecar_with(&mut config, two_lan_interfaces, || None)
        })
        .unwrap();

    assert_eq!(state.mode, ExposureMode::NetworkAccessible);
    assert_eq!(
        state.endpoint_url.as_deref(),
        Some("http://192.168.1.20:41234")
    );
    let arguments: Vec<String> = config
        .arguments()
        .into_iter()
        .map(|argument| argument.into_string().unwrap())
        .collect();
    assert!(
        arguments
            .windows(2)
            .any(|pair| pair == ["--host", "127.0.0.1"]),
        "{arguments:?}"
    );
    assert_eq!(
        config.private_hosts.unwrap()(),
        [Ipv4Addr::new(192, 168, 1, 20), Ipv4Addr::new(10, 0, 0, 7)]
    );
    assert_eq!(config.preferred_port, 41234);
    let reopened = ServerExposure::open(userdata.path());
    assert_eq!(reopened.sidecar(), exposure.sidecar());
}

#[test]
fn advertises_only_the_private_hosts_sent_to_ferrum() {
    let userdata = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    let mut config = SidecarConfig::new("ferrum".into(), userdata.path().into());
    let mut interfaces = two_lan_interfaces();
    interfaces.extend([
        interface("eth0", [192, 168, 1, 20]),
        interface("eth1", [172, 31, 255, 1]),
        interface("wan", [8, 8, 8, 8]),
        interface("wan", [172, 32, 0, 1]),
        interface("wan", [169, 254, 1, 2]),
        interface("wan", [0; 4]),
        interface("carrier", [100, 64, 0, 1]),
        interface("Tailscale", [100, 64, 0, 2]),
        interface("utun1", [100, 64, 0, 2]),
        interface("utun2", [100, 64, 0, 3]),
        interface("tailscale0", [100, 128, 0, 1]),
        NetworkInterface {
            name: "wan".into(),
            address: "2001:db8::1".parse().unwrap(),
            loopback: false,
        },
    ]);
    let available = private_hosts(&interfaces, || {
        Some(TailscaleStatus {
            dns_name: None,
            ipv4: vec![Ipv4Addr::new(100, 64, 0, 3)],
        })
    });
    select_while_local(
        &exposure,
        &available,
        &[
            "192.168.1.20",
            "10.0.0.7",
            "172.31.255.1",
            "100.64.0.2",
            "100.64.0.3",
        ],
    );
    assert_eq!(available.len(), 5);
    exposure
        .set_mode(ExposureMode::NetworkAccessible, Some(3773), |_| {
            exposure.configure_sidecar_with(
                &mut config,
                move || interfaces.clone(),
                || {
                    Some(TailscaleStatus {
                        dns_name: None,
                        ipv4: vec![
                            Ipv4Addr::new(100, 64, 0, 2),
                            Ipv4Addr::new(100, 64, 0, 3),
                            Ipv4Addr::new(100, 64, 0, 4),
                        ],
                    })
                },
            );
        })
        .unwrap();
    let hosts = config.private_hosts.as_ref().unwrap()();
    assert_eq!(
        serde_json::to_value(&hosts).unwrap(),
        serde_json::json!([
            "192.168.1.20",
            "10.0.0.7",
            "172.31.255.1",
            "100.64.0.2",
            "100.64.0.3"
        ])
    );
    // A later status lookup must not add or remove direct listeners.
    let endpoints = exposure.advertised_endpoints(3773, None);
    assert_eq!(endpoints.len(), hosts.len() + 1);
    assert_eq!(endpoints[0].reachability, Reachability::Loopback);
    for (host, endpoint) in hosts.iter().zip(&endpoints[1..]) {
        assert_eq!(endpoint.http_base_url, format!("http://{host}:3773/"));
        assert_eq!(
            endpoint.reachability,
            if host.is_private() {
                Reachability::Lan
            } else {
                Reachability::PrivateNetwork
            }
        );
    }

    exposure
        .set_mode(ExposureMode::LocalOnly, Some(3773), |_| {
            exposure.configure_sidecar_with(
                &mut config,
                || panic!("no interfaces needed"),
                || panic!("no status needed"),
            );
        })
        .unwrap();
    assert!(config.private_hosts.is_none());
    assert_eq!(exposure.advertised_endpoints(3773, None).len(), 1);
    assert_eq!(exposure.state(Some(3773)).advertised_host, None);
}

#[test]
fn a_public_only_network_keeps_loopback_and_the_pinned_port() {
    let userdata = tempfile::tempdir().unwrap();
    let exposure = ServerExposure::open(userdata.path());
    let mut config = SidecarConfig::new("ferrum".into(), userdata.path().into());
    select_while_local(
        &exposure,
        &lan_addresses(&two_lan_interfaces()),
        &["10.0.0.7"],
    );
    let state = exposure
        .set_mode(ExposureMode::NetworkAccessible, Some(41234), |_| {
            exposure.configure_sidecar_with(
                &mut config,
                || vec![interface("wan", [8, 8, 8, 8])],
                || panic!("no status needed"),
            );
        })
        .unwrap();
    assert_eq!(config.preferred_port, 41234);
    assert!(config.private_hosts.unwrap()().is_empty());
    assert!(state.endpoint_url.is_none());
    assert_eq!(exposure.advertised_endpoints(41234, None).len(), 1);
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

    assert!(!exposure.state(None).tailscale_serve_enabled);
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
    select_while_local(
        &exposure,
        &lan_addresses(&two_lan_interfaces()),
        &["10.0.0.7"],
    );
    exposure.set_local_environment_enabled(false).unwrap();
    exposure
        .set_mode(ExposureMode::NetworkAccessible, Some(41234), |_| {})
        .unwrap();
    assert!(!ServerExposure::open(userdata.path()).local_environment_enabled());
}
