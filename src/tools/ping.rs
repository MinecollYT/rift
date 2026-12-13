//! Ping: TCP connect time (works without admin) and ICMP echo through the
//! Windows `IcmpSendEcho` API (IPv4; also without admin), plus statistics.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use super::{Probe, tcp_probe};

/// Running statistics of a ping series.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PingStats {
    pub sent: u32,
    pub received: u32,
    pub min: Option<Duration>,
    pub max: Option<Duration>,
    total: Duration,
}

impl PingStats {
    /// Adds one sample: `Some(rtt)` answered, `None` lost.
    pub fn add(&mut self, rtt: Option<Duration>) {
        self.sent += 1;
        if let Some(rtt) = rtt {
            self.received += 1;
            self.total += rtt;
            self.min = Some(self.min.map_or(rtt, |m| m.min(rtt)));
            self.max = Some(self.max.map_or(rtt, |m| m.max(rtt)));
        }
    }

    pub fn avg(&self) -> Option<Duration> {
        (self.received > 0).then(|| self.total / self.received)
    }

    /// Lost share in percent (0 with nothing sent).
    pub fn loss_percent(&self) -> f64 {
        if self.sent == 0 {
            return 0.0;
        }
        (self.sent - self.received) as f64 * 100.0 / self.sent as f64
    }
}

/// One ping result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Ok(Duration),
    /// Timeout, refused (TCP) or an ICMP error status.
    Lost(LostReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostReason {
    Timeout,
    /// TCP: the port refused (the host is up, the port is closed).
    Refused,
    /// ICMP: destination unreachable or other error status.
    Unreachable,
}

impl Reply {
    pub fn rtt(&self) -> Option<Duration> {
        match self {
            Reply::Ok(d) => Some(*d),
            Reply::Lost(_) => None,
        }
    }
}

/// TCP ping: time to connect to `addr`.
pub async fn tcp(addr: SocketAddr, timeout: Duration) -> Reply {
    match tcp_probe(addr, timeout).await {
        Probe::Open(d) => Reply::Ok(d),
        Probe::Closed => Reply::Lost(LostReason::Refused),
        Probe::Filtered => Reply::Lost(LostReason::Timeout),
    }
}

/// ICMP is not available for this address (IPv6 or not Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IcmpUnsupported;

/// ICMP echo to an IPv4 address. Blocking; run it off the UI thread
/// (`spawn_blocking`).
pub fn icmp(ip: IpAddr, timeout: Duration) -> Result<Reply, IcmpUnsupported> {
    match ip {
        IpAddr::V4(v4) => imp::echo(v4, timeout),
        IpAddr::V6(_) => Err(IcmpUnsupported),
    }
}

#[cfg(windows)]
mod imp {
    use std::net::Ipv4Addr;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho,
    };

    use super::{IcmpUnsupported, LostReason, Reply};

    /// IP_SUCCESS / IP_REQ_TIMED_OUT from ipexport.h.
    const IP_SUCCESS: u32 = 0;
    const IP_REQ_TIMED_OUT: u32 = 11010;

    pub fn echo(ip: Ipv4Addr, timeout: Duration) -> Result<Reply, IcmpUnsupported> {
        const PAYLOAD: &[u8; 32] = b"abcdefghijklmnopqrstuvwabcdefghi";
        // Reply struct + payload + 8 bytes for an ICMP error, as documented.
        let mut buf = [0u8; size_of::<ICMP_ECHO_REPLY>() + 32 + 8 + 16];
        // SAFETY: plain Win32 calls; the handle is closed below, the buffers
        // outlive the call and their sizes are passed along.
        unsafe {
            let handle = IcmpCreateFile();
            if handle == INVALID_HANDLE_VALUE {
                return Err(IcmpUnsupported);
            }
            let n = IcmpSendEcho(
                handle,
                // In network byte order, as the in_addr in memory.
                u32::from_ne_bytes(ip.octets()),
                PAYLOAD.as_ptr().cast(),
                PAYLOAD.len() as u16,
                std::ptr::null(),
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                timeout.as_millis().clamp(1, u32::MAX as u128) as u32,
            );
            IcmpCloseHandle(handle);
            if n == 0 {
                return Ok(Reply::Lost(LostReason::Timeout));
            }
            let reply: ICMP_ECHO_REPLY = std::ptr::read_unaligned(buf.as_ptr().cast());
            Ok(match reply.Status {
                IP_SUCCESS => Reply::Ok(Duration::from_millis(reply.RoundTripTime as u64)),
                IP_REQ_TIMED_OUT => Reply::Lost(LostReason::Timeout),
                _ => Reply::Lost(LostReason::Unreachable),
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{IcmpUnsupported, Reply};
    pub fn echo(_: std::net::Ipv4Addr, _: std::time::Duration) -> Result<Reply, IcmpUnsupported> {
        Err(IcmpUnsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn empty_stats() {
        let s = PingStats::default();
        assert_eq!(s.loss_percent(), 0.0);
        assert_eq!(s.avg(), None);
        assert_eq!(s.min, None);
    }

    #[test]
    fn min_avg_max_loss() {
        let mut s = PingStats::default();
        for r in [Some(ms(10)), None, Some(ms(30)), Some(ms(20)), None] {
            s.add(r);
        }
        assert_eq!((s.sent, s.received), (5, 3));
        assert_eq!(s.min, Some(ms(10)));
        assert_eq!(s.max, Some(ms(30)));
        assert_eq!(s.avg(), Some(ms(20)));
        assert!((s.loss_percent() - 40.0).abs() < 1e-9);
    }

    #[test]
    fn all_lost() {
        let mut s = PingStats::default();
        s.add(None);
        s.add(None);
        assert_eq!(s.loss_percent(), 100.0);
        assert_eq!(s.avg(), None);
    }

    #[test]
    fn icmp_v6_unsupported() {
        assert_eq!(icmp("::1".parse().unwrap(), ms(100)), Err(IcmpUnsupported));
    }

    #[cfg(windows)]
    #[test]
    fn icmp_loopback_answers() {
        let r = icmp("127.0.0.1".parse().unwrap(), ms(1000)).unwrap();
        assert!(matches!(r, Reply::Ok(_)), "{r:?}");
    }
}
