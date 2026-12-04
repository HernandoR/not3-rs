//! The port the sidecar listens on.

use super::FailureReason;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener};

/// A free port must be free on every address the server may later be exposed on.
const PROBE_HOSTS: [IpAddr; 3] = [
    IpAddr::V4(Ipv4Addr::LOCALHOST),
    IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    IpAddr::V6(Ipv6Addr::UNSPECIFIED),
];

/// An exposed server keeps its port, so a taken one is a conflict. Otherwise the first free
/// port from `preferred` up is used.
pub(crate) fn choose(preferred: u16, exposed: bool) -> Result<u16, FailureReason> {
    if exposed {
        return if is_free(preferred) {
            Ok(preferred)
        } else {
            Err(FailureReason::PortConflict { port: preferred })
        };
    }
    (preferred..=u16::MAX)
        .find(|port| is_free(*port))
        .ok_or(FailureReason::PortConflict { port: preferred })
}

/// Only a bound port counts as taken: a host without IPv6 refuses `::` for another reason.
fn is_free(port: u16) -> bool {
    PROBE_HOSTS
        .iter()
        .all(|host| match TcpListener::bind((*host, port)) {
            Ok(_) => true,
            Err(error) => error.kind() != ErrorKind::AddrInUse,
        })
}
