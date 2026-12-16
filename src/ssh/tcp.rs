//! TCP connect with happy eyeballs (RFC 8305): resolve the host, then race
//! the addresses with a short stagger so a dead IPv6 (or IPv4) path does not
//! hold up the other family.
//!
//! SSH and FTP both connect through [`connect`]; `error` turns a [`Failure`]
//! into the message for the user. [`Recorded`] keeps the first bytes of a
//! server for the SSH error details.

use std::collections::VecDeque;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::task::JoinSet;
use tokio::time::Instant;

/// Delay before the next address is tried while earlier attempts are still
/// pending (RFC 8305 "Connection Attempt Delay", recommended 250 ms).
pub(super) const STAGGER: Duration = Duration::from_millis(250);

/// One address tried. `error` is `None` while it has not failed, so after a
/// timeout it marks an address that never answered.
#[derive(Debug)]
pub(crate) struct Attempt {
    pub addr: SocketAddr,
    pub error: Option<io::Error>,
}

/// Why no TCP connection came up.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The name did not resolve (or resolved to nothing).
    Resolve(io::Error),
    /// Resolving took longer than the timeout.
    ResolveTimeout,
    /// Every address failed, or the timeout hit first (`timed_out`).
    Connect {
        attempts: Vec<Attempt>,
        timed_out: bool,
    },
}

/// Resolves `host` and connects to the first address that answers, all
/// within `timeout`. On failure every address tried is reported.
pub(crate) async fn connect(
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<TcpStream, Failure> {
    let deadline = Instant::now() + timeout;
    let addrs: Vec<SocketAddr> =
        match tokio::time::timeout_at(deadline, tokio::net::lookup_host((host, port))).await {
            Err(_) => return Err(Failure::ResolveTimeout),
            Ok(Err(e)) => return Err(Failure::Resolve(e)),
            Ok(Ok(a)) => a.collect(),
        };
    if addrs.is_empty() {
        return Err(Failure::Resolve(io::Error::new(
            io::ErrorKind::NotFound,
            "host name has no address",
        )));
    }
    // Lives outside the race, so the attempts survive when the timeout drops
    // the race half way.
    let mut log = Vec::new();
    let raced = tokio::time::timeout_at(deadline, race(addrs, STAGGER, &mut log)).await;
    match raced {
        Ok(Some(s)) => Ok(s),
        Ok(None) => Err(Failure::Connect {
            attempts: log,
            timed_out: false,
        }),
        Err(_) => Err(Failure::Connect {
            attempts: log,
            timed_out: true,
        }),
    }
}

/// Starts one attempt, then the next after `stagger` or as soon as one
/// fails. The first success wins; the other attempts are aborted. Every
/// started attempt goes into `log` (filled in as it fails), so the caller
/// still has it if it drops this future on timeout. `None`: all failed.
pub(super) async fn race(
    addrs: Vec<SocketAddr>,
    stagger: Duration,
    log: &mut Vec<Attempt>,
) -> Option<TcpStream> {
    let mut queue = interleave(addrs);
    type Set = JoinSet<(SocketAddr, io::Result<TcpStream>)>;
    /// Spawns the attempt for `a` and notes it in the log.
    fn start(a: SocketAddr, set: &mut Set, log: &mut Vec<Attempt>) {
        log.push(Attempt {
            addr: a,
            error: None,
        });
        set.spawn(async move { (a, TcpStream::connect(a).await) });
    }
    let mut attempts = Set::new();
    loop {
        // Nothing is running (at the start, or after the last one failed).
        if attempts.is_empty() {
            match queue.pop_front() {
                Some(a) => start(a, &mut attempts, log),
                None => return None,
            }
        }
        tokio::select! {
            Some(done) = attempts.join_next() => match done {
                // Dropping `attempts` aborts the losers.
                Ok((_, Ok(stream))) => return Some(stream),
                Ok((a, Err(e))) => {
                    if let Some(at) = log.iter_mut().find(|at| at.addr == a) {
                        at.error = Some(e);
                    }
                    if let Some(a) = queue.pop_front() {
                        start(a, &mut attempts, log);
                    }
                }
                // The task panicked or was aborted: nothing to learn from it.
                Err(_) => {}
            },
            () = tokio::time::sleep(stagger), if !queue.is_empty() => {
                if let Some(a) = queue.pop_front() {
                    start(a, &mut attempts, log);
                }
            }
        }
    }
}

/// Size of the start of the server's stream kept for error details (the
/// version line, or whatever a non-SSH service sends instead).
const BANNER_BYTES: usize = 256;

/// A stream that keeps a copy of the first [`BANNER_BYTES`] it reads and
/// otherwise passes everything through. russh consumes the stream, so this is
/// the only way to see afterwards what a server sent.
pub(super) struct Recorded<S> {
    inner: S,
    banner: Arc<Mutex<Vec<u8>>>,
    /// The copy is complete; later reads skip the lock.
    full: bool,
}

impl<S> Recorded<S> {
    /// The wrapped stream and the shared copy of its first bytes.
    pub(super) fn new(inner: S) -> (Self, Arc<Mutex<Vec<u8>>>) {
        let banner = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                inner,
                banner: banner.clone(),
                full: false,
            },
            banner,
        )
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Recorded<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let r = Pin::new(&mut self.inner).poll_read(cx, buf);
        if !self.full && buf.filled().len() > before {
            let mut b = self.banner.lock().unwrap_or_else(|e| e.into_inner());
            let room = BANNER_BYTES.saturating_sub(b.len());
            let new = &buf.filled()[before..];
            b.extend_from_slice(&new[..new.len().min(room)]);
            let full = b.len() >= BANNER_BYTES;
            drop(b);
            self.full = full;
        }
        r
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Recorded<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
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
        let s = race(vec![v6, v4], STAGGER, &mut Vec::new()).await.unwrap();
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
        let s = race(vec![dead, v4], Duration::from_millis(100), &mut Vec::new())
            .await
            .unwrap();
        assert_eq!(s.peer_addr().unwrap(), v4);
        assert!(started.elapsed() < Duration::from_millis(1000));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn all_failing_reports_every_address() {
        let a = closed("::1").await;
        let b = closed("127.0.0.1").await;
        let started = Instant::now();
        let mut log = Vec::new();
        assert!(race(vec![a, b], STAGGER, &mut log).await.is_none());
        assert_eq!(log.len(), 2);
        for at in &log {
            let kind = at.error.as_ref().map(io::Error::kind);
            assert_eq!(kind, Some(io::ErrorKind::ConnectionRefused), "{at:?}");
        }
        // Both run in parallel: one SYN retry cycle, not two.
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[tokio::test]
    async fn no_address_is_an_error() {
        assert!(race(Vec::new(), STAGGER, &mut Vec::new()).await.is_none());
    }

    #[tokio::test]
    async fn unknown_name_is_a_resolve_failure() {
        let r = connect("nonexistent.invalid", 22, Duration::from_secs(10)).await;
        assert!(matches!(r, Err(Failure::Resolve(_))), "{r:?}");
    }

    #[tokio::test]
    async fn recorded_keeps_the_first_bytes() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut a, b) = tokio::io::duplex(1024);
        let (mut rec, banner) = Recorded::new(b);
        a.write_all(&[b'x'; 300]).await.unwrap();
        let mut buf = vec![0; 300];
        rec.read_exact(&mut buf).await.unwrap();
        assert_eq!(banner.lock().unwrap().len(), BANNER_BYTES);
    }
}
