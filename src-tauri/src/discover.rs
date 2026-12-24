use std::collections::HashSet;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use anyhow::Context;
use mdns_sd::{
    instance_name_unescaped, ResolvedService, ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo,
};

const SERVICE_TYPE: &str = "_dakpad._tcp.local.";
const NAME_MAX_LEN: usize = 64;

/// A DakPad peer discovered on the local network.
pub struct Peer {
    pub name: String,
    pub addr: SocketAddr,
}

/// A running advertisement. Dropping it unregisters the service and
/// shuts the mDNS daemon down.
pub struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// Announces this device as `SERVICE_TYPE` on the local network.
/// Addresses are auto-detected.
pub fn advertise(name: &str, port: u16) -> anyhow::Result<Advertisement> {
    let daemon = ServiceDaemon::new().context("Failed to create mDNS daemon")?;
    let info = ServiceInfo::new(
        SERVICE_TYPE,
        name,
        &format!("{name}.local."),
        "",
        port,
        None,
    )
    .context("Invalid service info")?
    .enable_addr_auto();
    let fullname = info.get_fullname().to_string();
    daemon
        .register(info)
        .context("Failed to register service")?;
    Ok(Advertisement { daemon, fullname })
}

/// Browses `SERVICE_TYPE` for `timeout` and collects unique peers,
/// preferring IPv4 addresses. Shuts the daemon down when done.
pub fn browse(timeout: Duration) -> anyhow::Result<Vec<Peer>> {
    let daemon = ServiceDaemon::new().context("Failed to create mDNS daemon")?;
    let peers = browse_with(&daemon, timeout);
    let _ = daemon.shutdown();
    peers
}

fn browse_with(daemon: &ServiceDaemon, timeout: Duration) -> anyhow::Result<Vec<Peer>> {
    let receiver = daemon
        .browse(SERVICE_TYPE)
        .context("Failed to start browsing")?;
    let deadline = Instant::now() + timeout;
    let mut seen: HashSet<(String, SocketAddr)> = HashSet::new();
    let mut peers: Vec<Peer> = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match receiver.recv_timeout(remaining) {
            Ok(ServiceEvent::ServiceResolved(resolved)) => {
                let name = sanitize_name(&instance_name_unescaped(&resolved.fullname));
                if let Some(addr) = peer_addr(&resolved) {
                    if seen.insert((name.clone(), addr)) {
                        peers.push(Peer { name, addr });
                    }
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(peers)
}

/// Returns the address of a resolved service, preferring IPv4 over IPv6.
fn peer_addr(resolved: &ResolvedService) -> Option<SocketAddr> {
    let addresses = resolved.get_addresses();
    let chosen = addresses
        .iter()
        .find(|scoped| matches!(scoped, ScopedIp::V4(_)))
        .or_else(|| addresses.iter().next())?;
    Some(SocketAddr::new(chosen.to_ip_addr(), resolved.get_port()))
}

/// Strips control characters from an untrusted name and truncates it
/// to 64 characters.
fn sanitize_name(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !ch.is_control())
        .take(NAME_MAX_LEN)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_name_strips_control_chars_and_truncates() {
        assert_eq!(sanitize_name("dakpad"), "dakpad");
        assert_eq!(sanitize_name("dak\u{7}pad"), "dakpad");
        assert_eq!(sanitize_name("\u{0}\u{1b}\u{7f}\u{9f}x"), "x");
        assert_eq!(sanitize_name("다크패드"), "다크패드");
        let long = "a".repeat(100);
        assert_eq!(sanitize_name(&long).len(), NAME_MAX_LEN);
    }

    #[test]
    #[ignore]
    fn advertise_then_browse_roundtrip() {
        let advertisement = advertise("DakPadRoundtrip", 41_234).unwrap();
        // Give the daemon time to probe and announce the service.
        std::thread::sleep(Duration::from_secs(3));
        let peers = browse(Duration::from_secs(5)).unwrap();
        assert!(
            peers.iter().any(|peer| peer.name == "DakPadRoundtrip"),
            "advertised peer was not found in the browse results"
        );
        drop(advertisement);
    }
}
