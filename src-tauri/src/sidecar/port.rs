//! The port the sidecar listens on.

use super::FailureReason;
use std::net::{Ipv4Addr, TcpListener};

/// Network access pins the port even when there are currently no private interfaces.
/// Local-only servers may move to the next free loopback port.
pub(crate) fn choose(
    preferred: u16,
    private_hosts: Option<&[Ipv4Addr]>,
) -> Result<u16, FailureReason> {
    let last = if private_hosts.is_some() {
        preferred
    } else {
        u16::MAX
    };
    (preferred..=last)
        .find(|port| {
            std::iter::once(&Ipv4Addr::LOCALHOST)
                .chain(private_hosts.unwrap_or_default())
                .all(|host| TcpListener::bind((*host, *port)).is_ok())
        })
        .ok_or(FailureReason::PortConflict { port: preferred })
}
