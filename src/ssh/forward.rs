//! Port forwarding of a session: local (`-L`), remote (`-R`) and dynamic
//! (`-D`, a minimal SOCKS5 proxy: CONNECT only, no authentication).
//!
//! [`run`] starts every forward of a connection once the session is logged
//! in and keeps them going until its task is aborted (the session ends).
//! A forward that cannot start is reported as `SessionEvent::ForwardFailed`;
//! the session and the other forwards go on.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::{self, Handle};
use russh::{Channel, ChannelStream};
use rust_i18n::t;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use super::error::{ConnectError, ErrorKind};
use super::session::SessionEvent;
use crate::model::{Forward, ForwardKind};

/// Limit for a SOCKS client to send its request.
const SOCKS_TIMEOUT: Duration = Duration::from_secs(10);

/// Remote forwards the server accepted: (bound port, destination host,
/// destination port). Read by the session's handler when the server opens
/// a `forwarded-tcpip` channel.
#[derive(Debug, Default)]
pub(super) struct Remote {
    active: Mutex<Vec<(u32, String, u16)>>,
}

impl Remote {
    /// Where a connection to the server's `port` goes, if it is ours.
    pub(super) fn destination(&self, port: u32) -> Option<(String, u16)> {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(p, _, _)| *p == port)
            .map(|(_, h, p)| (h.clone(), *p))
    }

    fn add(&self, port: u32, host: String, to: u16) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((port, host, to));
    }
}

/// Connects a channel the server opened for a remote forward to `host:port`.
pub(super) async fn serve_remote(channel: Channel<client::Msg>, host: String, port: u16) {
    match TcpStream::connect((host.as_str(), port)).await {
        Ok(mut sock) => {
            let _ = sock.set_nodelay(true);
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
        }
        Err(_) => {
            let _ = channel.close().await;
        }
    }
}

/// Starts `forwards` on `handle` and serves them until aborted.
pub(super) async fn run<H: client::Handler + 'static>(
    handle: Arc<Handle<H>>,
    forwards: Vec<Forward>,
    remote: Arc<Remote>,
    events: mpsc::Sender<SessionEvent>,
    timeout: Duration,
) {
    let mut tasks = JoinSet::new();
    for f in forwards {
        let failed = |e: ConnectError| {
            let events = events.clone();
            async move {
                let _ = events.send(SessionEvent::ForwardFailed { reason: e }).await;
            }
        };
        if let Some(key) = f.problem() {
            failed(error(&f, t!(key))).await;
            continue;
        }
        match f.kind {
            ForwardKind::Local | ForwardKind::Dynamic => {
                match TcpListener::bind((f.bind(), f.bind_port)).await {
                    Ok(listener) => {
                        tasks.spawn(accept_loop(listener, handle.clone(), f));
                    }
                    Err(e) => {
                        failed(
                            error(&f, t!("forward.err.bind"))
                                .hint(t!("forward.hint.bind"))
                                .detail(t!("ssh.detail.error"), e),
                        )
                        .await
                    }
                }
            }
            ForwardKind::Remote => {
                let asked = handle.tcpip_forward(f.bind(), u32::from(f.bind_port));
                match tokio::time::timeout(timeout, asked).await {
                    Ok(Ok(port)) => {
                        // 0: the server kept the port that was asked for.
                        let port = if port == 0 {
                            u32::from(f.bind_port)
                        } else {
                            port
                        };
                        remote.add(port, f.host.trim().to_string(), f.port);
                    }
                    Ok(Err(e)) => {
                        failed(
                            error(&f, t!("forward.err.remote"))
                                .hint(t!("forward.hint.remote"))
                                .detail(t!("ssh.detail.error"), e),
                        )
                        .await
                    }
                    Err(_) => {
                        failed(error(&f, t!("forward.err.remote")).hint(t!("forward.hint.remote")))
                            .await
                    }
                }
            }
        }
    }
    while tasks.join_next().await.is_some() {}
    // Remote forwards live in the handler; stay until the session aborts us.
    std::future::pending::<()>().await;
}

/// A failed forward, named in the details.
fn error(f: &Forward, headline: impl Into<String>) -> ConnectError {
    ConnectError::new(ErrorKind::Forward, headline)
        .detail(t!("forward.detail.forward"), f.summary())
}

/// Accepts connections on a local or dynamic forward's listener.
async fn accept_loop<H: client::Handler + 'static>(
    listener: TcpListener,
    handle: Arc<Handle<H>>,
    f: Forward,
) {
    // Dropped with this task: ends every connection of the forward.
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((sock, peer)) => {
                    let _ = sock.set_nodelay(true);
                    let handle = handle.clone();
                    let f = f.clone();
                    conns.spawn(async move {
                        match f.kind {
                            ForwardKind::Dynamic => socks(sock, peer, &handle).await,
                            _ => local(sock, peer, &handle, f.host.trim(), f.port).await,
                        }
                    });
                }
                // Out of sockets or similar: do not spin.
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            },
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }
}

async fn open<H: client::Handler + 'static>(
    handle: &Handle<H>,
    host: &str,
    port: u16,
    peer: SocketAddr,
) -> Result<ChannelStream<client::Msg>, russh::Error> {
    let ch = handle
        .channel_open_direct_tcpip(
            host,
            u32::from(port),
            peer.ip().to_string(),
            u32::from(peer.port()),
        )
        .await?;
    Ok(ch.into_stream())
}

async fn local<H: client::Handler + 'static>(
    mut sock: TcpStream,
    peer: SocketAddr,
    handle: &Handle<H>,
    host: &str,
    port: u16,
) {
    if let Ok(mut stream) = open(handle, host, port, peer).await {
        let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
    }
}

async fn socks<H: client::Handler + 'static>(
    mut sock: TcpStream,
    peer: SocketAddr,
    handle: &Handle<H>,
) {
    let Ok(Ok((host, port))) = tokio::time::timeout(SOCKS_TIMEOUT, socks_request(&mut sock)).await
    else {
        return;
    };
    match open(handle, &host, port, peer).await {
        Ok(mut stream) => {
            if socks_reply(&mut sock, REP_OK).await.is_ok() {
                let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
            }
        }
        Err(_) => {
            let _ = socks_reply(&mut sock, REP_REFUSED).await;
        }
    }
}

const SOCKS_VERSION: u8 = 5;
const NO_AUTH: u8 = 0;
const NO_ACCEPTABLE_METHOD: u8 = 0xff;
const CMD_CONNECT: u8 = 1;
const REP_OK: u8 = 0;
const REP_REFUSED: u8 = 5;
const REP_CMD_UNSUPPORTED: u8 = 7;
const REP_ATYP_UNSUPPORTED: u8 = 8;

/// Reads a SOCKS5 greeting and CONNECT request (RFC 1928) and returns the
/// destination. Anything else (other versions, auth only, BIND, UDP) gets
/// the matching refusal and an error. The success reply is the caller's.
pub(super) async fn socks_request<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
) -> io::Result<(String, u16)> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
    let mut head = [0u8; 2];
    s.read_exact(&mut head).await?;
    if head[0] != SOCKS_VERSION {
        return Err(bad("not SOCKS5"));
    }
    let mut methods = vec![0u8; usize::from(head[1])];
    s.read_exact(&mut methods).await?;
    if !methods.contains(&NO_AUTH) {
        s.write_all(&[SOCKS_VERSION, NO_ACCEPTABLE_METHOD]).await?;
        return Err(bad("no acceptable auth method"));
    }
    s.write_all(&[SOCKS_VERSION, NO_AUTH]).await?;
    let mut req = [0u8; 4];
    s.read_exact(&mut req).await?;
    if req[0] != SOCKS_VERSION {
        return Err(bad("not SOCKS5"));
    }
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            s.read_exact(&mut a).await?;
            IpAddr::from(a).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            s.read_exact(&mut len).await?;
            let mut name = vec![0u8; usize::from(len[0])];
            s.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| bad("host name not UTF-8"))?
        }
        4 => {
            let mut a = [0u8; 16];
            s.read_exact(&mut a).await?;
            IpAddr::from(a).to_string()
        }
        _ => {
            socks_reply(s, REP_ATYP_UNSUPPORTED).await?;
            return Err(bad("address type"));
        }
    };
    let mut port = [0u8; 2];
    s.read_exact(&mut port).await?;
    if req[1] != CMD_CONNECT {
        socks_reply(s, REP_CMD_UNSUPPORTED).await?;
        return Err(bad("only CONNECT"));
    }
    Ok((host, u16::from_be_bytes(port)))
}

/// Reply with an empty IPv4 bound address (clients ignore it for CONNECT).
async fn socks_reply<S: AsyncWrite + Unpin>(s: &mut S, code: u8) -> io::Result<()> {
    s.write_all(&[SOCKS_VERSION, code, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn request(bytes: &[u8]) -> (io::Result<(String, u16)>, Vec<u8>) {
        let (mut client, mut server) = tokio::io::duplex(1024);
        client.write_all(bytes).await.unwrap();
        let r = socks_request(&mut server).await;
        drop(server);
        let mut answer = Vec::new();
        client.read_to_end(&mut answer).await.unwrap();
        (r, answer)
    }

    #[tokio::test]
    async fn socks_connect_ipv4_domain_ipv6() {
        let (r, a) = request(&[5, 1, 0, 5, 1, 0, 1, 10, 0, 0, 7, 0, 22]).await;
        assert_eq!(r.unwrap(), ("10.0.0.7".into(), 22));
        assert_eq!(a, [5, 0]);
        let mut dom = vec![5, 2, 2, 0, 5, 1, 0, 3, 9];
        dom.extend_from_slice(b"localhost");
        dom.extend_from_slice(&443u16.to_be_bytes());
        assert_eq!(request(&dom).await.0.unwrap(), ("localhost".into(), 443));
        let mut v6 = vec![5, 1, 0, 5, 1, 0, 4];
        v6.extend_from_slice(&[0; 15]);
        v6.extend_from_slice(&[1, 0, 80]);
        assert_eq!(request(&v6).await.0.unwrap(), ("::1".into(), 80));
    }

    #[tokio::test]
    async fn socks_refuses_auth_bind_and_other_versions() {
        // Only username/password offered.
        let (r, a) = request(&[5, 1, 2]).await;
        assert!(r.is_err());
        assert_eq!(a, [5, 0xff]);
        // BIND.
        let (r, a) = request(&[5, 1, 0, 5, 2, 0, 1, 1, 2, 3, 4, 0, 80]).await;
        assert!(r.is_err());
        assert_eq!(a, [5, 0, 5, 7, 0, 1, 0, 0, 0, 0, 0, 0]);
        // SOCKS4.
        let (r, a) = request(&[4, 1, 0, 80, 1, 2, 3, 4, 0]).await;
        assert!(r.is_err());
        assert!(a.is_empty());
    }
}
