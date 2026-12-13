//! Network and password tools (no UI): port scan, ping, DNS lookup,
//! password generator. All network work runs on the shared tokio runtime
//! (`ssh::runtime`), created on first use, never at startup.

pub mod dns;
pub mod passgen;
pub mod ping;
pub mod ports;

use std::net::SocketAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// `[settings.tools]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    /// Port scan: connects at the same time.
    pub scan_concurrency: u16,
    /// Port scan: connect timeout per port.
    pub scan_timeout_ms: u32,
    /// Reachability dots in the sidebar. Off by default.
    pub reachability: bool,
    /// Seconds between two reachability rounds.
    pub reachability_secs: u32,
    /// Seconds after which a copied password is cleared from the clipboard;
    /// 0 = never.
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
    pub fn concurrency(&self) -> usize {
        self.scan_concurrency.clamp(1, 1024) as usize
    }

    pub fn scan_timeout(&self) -> Duration {
        Duration::from_millis(self.scan_timeout_ms.clamp(50, 30_000) as u64)
    }

    pub fn reach_interval(&self) -> Duration {
        Duration::from_secs(self.reachability_secs.clamp(10, 3600) as u64)
    }
}

/// Resolves `host` (name or literal address) with the system resolver.
pub async fn resolve(host: &str) -> std::io::Result<Vec<SocketAddr>> {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse() {
        return Ok(vec![SocketAddr::new(ip, 0)]);
    }
    Ok(tokio::net::lookup_host((host, 0)).await?.collect())
}

/// Outcome of one TCP connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// Connected after this long.
    Open(Duration),
    /// Actively refused (RST).
    Closed,
    /// No answer in time, or unreachable.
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
