//! The network and password tools of the Tools tab, without any UI: port scan
//! ([`ports`]), ping ([`ping`]), DNS lookup ([`dns`]) and password generator
//! ([`passgen`]). `ui::tools` shows them, and the reachability dots in the
//! sidebar (`ui::reach`) use [`tcp_probe`] too.
//!
//! All network work runs on the tokio runtime that the SSH sessions use
//! (`ssh::runtime`). It is created on first use, never at startup.

pub mod dns;
pub mod passgen;
pub mod ping;
pub mod ports;

use std::net::SocketAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The `[settings.tools]` section of `config.toml`. The file can hold any
/// number, so read the values through the methods, which keep them in a sane
/// range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    /// Port scan: how many connects run at the same time.
    pub scan_concurrency: u16,
    /// Port scan: how long to wait for one port, in milliseconds.
    pub scan_timeout_ms: u32,
    /// Whether the sidebar shows if a host can be reached. Off by default.
    pub reachability: bool,
    /// Seconds between two checks of the same host.
    pub reachability_secs: u32,
    /// Seconds until a copied password is cleared from the clipboard, 0 for
    /// never.
    pub clipboard_clear_secs: u32,
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            scan_concurrency: 64,
            scan_timeout_ms: 3000,
            reachability: false,
            reachability_secs: 60,
            clipboard_clear_secs: 30,
        }
    }
}

impl ToolSettings {
    /// Connects at the same time, 1 to 1024.
    pub fn concurrency(&self) -> usize {
        self.scan_concurrency.clamp(1, 1024) as usize
    }

    /// Time limit per port, 50 ms to 30 s.
    pub fn scan_timeout(&self) -> Duration {
        Duration::from_millis(self.scan_timeout_ms.clamp(50, 30_000) as u64)
    }

    /// Time between two reachability checks, 10 s to 1 h.
    pub fn reach_interval(&self) -> Duration {
        Duration::from_secs(self.reachability_secs.clamp(10, 3600) as u64)
    }
}

/// Turns `host`, a name or an address (IPv6 also in brackets), into addresses
/// with the system resolver. The port in the result is always 0.
pub async fn resolve(host: &str) -> std::io::Result<Vec<SocketAddr>> {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse() {
        return Ok(vec![SocketAddr::new(ip, 0)]);
    }
    Ok(tokio::net::lookup_host((host, 0)).await?.collect())
}

/// What one TCP connect showed about a port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// Something listens there. The connect took this long.
    Open(Duration),
    /// The host refused the connect, so it is up but nothing listens on the
    /// port.
    Closed,
    /// No answer in time or no route, for example because a firewall drops the
    /// packets.
    Filtered,
}

/// One TCP connect to `addr`; the connection is closed right away.
///
/// Windows answers a refused connect (RST) by sending the SYN twice more,
/// so "closed" takes about 1 to 2 s; a shorter timeout reports it as
/// filtered. Capping the retransmissions (`TCP_MAXRTMS`) does not help: the
/// connect then fails with a timeout error, not "refused".
pub async fn tcp_probe(addr: SocketAddr, timeout: Duration) -> Probe {
    let start = std::time::Instant::now();
    match tokio::time::timeout(timeout, tokio::net::TcpStream::connect(addr)).await {
        Ok(Ok(_stream)) => Probe::Open(start.elapsed()),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => Probe::Closed,
        _ => Probe::Filtered,
    }
}
