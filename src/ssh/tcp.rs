//! TCP connect with happy eyeballs (RFC 8305): resolve the host, then race
//! the addresses with a short stagger so a dead IPv6 (or IPv4) path does not
//! hold up the other family.

use std::collections::VecDeque;
use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::task::JoinSet;

/// Delay before the next address is tried while earlier attempts are still
/// pending (RFC 8305 "Connection Attempt Delay", recommended 250 ms).
pub(super) const STAGGER: Duration = Duration::from_millis(250);

/// Resolves `host` and connects to the first address that answers.
/// The caller wraps this in the connect timeout.
pub(super) async fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port)).await?.collect();
    race(addrs, STAGGER).await
}

/// Starts one attempt, then the next after `stagger` or as soon as one
/// fails. The first success wins; the other attempts are aborted. If all
/// fail, the first error is returned.
pub(super) async fn race(addrs: Vec<SocketAddr>, stagger: Duration) -> io::Result<TcpStream> {
    let mut queue = interleave(addrs);
    let mut attempts = JoinSet::new();
    let mut first_err: Option<io::Error> = None;
    loop {
        if attempts.is_empty() {
            match queue.pop_front() {
                Some(a) => {
                    attempts.spawn(TcpStream::connect(a));
                }
                None => {
                    return Err(first_err.unwrap_or_else(|| {
                        io::Error::new(io::ErrorKind::NotFound, "host name has no address")
                    }));
                }
            }
        }
        tokio::select! {
            Some(done) = attempts.join_next() => match done {
                // Dropping `attempts` aborts the losers.
                Ok(Ok(stream)) => return Ok(stream),
                Ok(Err(e)) => {
                    first_err.get_or_insert(e);
                    if let Some(a) = queue.pop_front() {
                        attempts.spawn(TcpStream::connect(a));
                    }
                }
                Err(_) => {}
            },
            () = tokio::time::sleep(stagger), if !queue.is_empty() => {
                if let Some(a) = queue.pop_front() {
                    attempts.spawn(TcpStream::connect(a));
                }
            }
        }
    }
}

/// Alternates address families, starting with the family the resolver put
/// first (RFC 8305 section 4).
fn interleave(addrs: Vec<SocketAddr>) -> VecDeque<SocketAddr> {
    let first_v6 = addrs.first().is_some_and(SocketAddr::is_ipv6);
    let (mut first, mut other): (VecDeque<_>, VecDeque<_>) =
        addrs.into_iter().partition(|a| a.is_ipv6() == first_v6);
    let mut out = VecDeque::with_capacity(first.len() + other.len());
    loop {
        match (first.pop_front(), other.pop_front()) {
            (None, None) => return out,
            (a, b) => out.extend(a.into_iter().chain(b)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tokio::net::TcpListener;

    /// A loopback port nothing listens on.
    async fn closed(ip: &str) -> SocketAddr {
        let l = TcpListener::bind((ip, 0)).await.unwrap();
        l.local_addr().unwrap()
    }

    #[test]
    fn interleaves_families_starting_with_the_first() {
        let a: Vec<SocketAddr> = ["[::1]:1", "[::2]:1", "[::3]:1", "1.1.1.1:1", "2.2.2.2:1"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        let got: Vec<String> = interleave(a).iter().map(ToString::to_string).collect();
        assert_eq!(
            got,
            ["[::1]:1", "1.1.1.1:1", "[::2]:1", "2.2.2.2:1", "[::3]:1"]
        );
        let b: Vec<SocketAddr> = ["1.1.1.1:1", "[::1]:1"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        assert_eq!(interleave(b)[0].to_string(), "1.1.1.1:1");
    }

    /// `localhost` -> `::1` first while sshd listens on IPv4 only. A refused
    /// connect takes ~2 s on Windows (SYN retries); the race must not wait.
    #[tokio::test(flavor = "multi_thread")]
    async fn closed_v6_and_open_v4_connects_fast() {
        let open = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let v4 = open.local_addr().unwrap();
        let v6 = closed("::1").await;
        let started = Instant::now();
        let s = race(vec![v6, v4], STAGGER).await.unwrap();
        assert_eq!(s.peer_addr().unwrap(), v4);
        assert!(
            started.elapsed() < Duration::from_millis(1000),
            "took {:?}",
            started.elapsed()
        );
    }

    /// A blackholed first address (never answers) must not block the next.
    #[tokio::test(flavor = "multi_thread")]
    async fn stalled_first_attempt_starts_the_next_after_the_stagger() {
        let open = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let v4 = open.local_addr().unwrap();
        // TEST-NET-1 (RFC 5737): not routed, the SYN goes nowhere or fails.
        let dead: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let started = Instant::now();
        let s = race(vec![dead, v4], Duration::from_millis(100))
            .await
            .unwrap();
        assert_eq!(s.peer_addr().unwrap(), v4);
        assert!(started.elapsed() < Duration::from_millis(1000));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn all_failing_returns_the_first_error() {
        let a = closed("::1").await;
        let b = closed("127.0.0.1").await;
        let started = Instant::now();
        let err = race(vec![a, b], STAGGER).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ConnectionRefused);
        // Both run in parallel: one SYN retry cycle, not two.
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[tokio::test]
    async fn no_address_is_an_error() {
        assert!(race(Vec::new(), STAGGER).await.is_err());
    }
}
