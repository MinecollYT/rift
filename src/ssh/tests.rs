//! Session tests against an in-process russh server on 127.0.0.1.
//!
//! Lives inside the crate (not `tests/`) because Rift is a binary crate
//! without a library target, and the tests need `secrets` and the model.
//!
//! A typical test starts a [`TestServer`] with `start`, `start_with` or
//! `serve`, makes a fresh known_hosts with `env`, connects and then lets
//! `pump` answer the prompts from a [`Script`] until something it waits for
//! was [`Seen`].

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::ssh_key::{Algorithm, LineEnding, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Server as _, Session};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout};
use zeroize::Zeroizing;

use super::auth::{AgentOutcome, AuthFallback, Tried};
use super::error::{ConnectError, ErrorKind};
use super::known_hosts::{self, HostKeyStatus};
use super::session::{ConnectOptions, ExecError, Hop, SessionEvent, connect, connect_via};
use crate::credentials::Resolved;
use crate::model::{
    Auth as LoginAuth, Connection, Forward, ForwardKind, Identity, KeySource, Login,
};
use crate::secrets::{self, SecretKind};

/// The password the test server accepts, whatever the user name.
const PASSWORD: &str = "test";
const USER: &str = "tester";

/// What the server observed.
#[derive(Clone, Default)]
struct Probe {
    /// Login attempts of every method, `none` included.
    auth_calls: Arc<AtomicUsize>,
    /// Everything typed into the shell.
    received: Arc<Mutex<Vec<u8>>>,
    /// Terminal size (columns, rows) of the latest PTY request.
    pty: Arc<Mutex<Option<(u32, u32)>>>,
    /// Public key algorithms of every publickey offer, in order.
    offered: Arc<Mutex<Vec<String>>>,
    /// User name of every password attempt.
    password_users: Arc<Mutex<Vec<String>>>,
    /// Destination of every `direct-tcpip` channel request, in order.
    direct: Arc<Mutex<Vec<(String, u32)>>>,
    /// `auth-agent-req@openssh.com` requests from the client.
    agent_requests: Arc<AtomicUsize>,
    /// Every agent channel the server opened: the agent's answer to
    /// REQUEST_IDENTITIES, `None` when the client refused the channel.
    agent_answers: Arc<Mutex<Vec<Option<Vec<u8>>>>>,
}

impl Probe {
    fn received(&self) -> String {
        String::from_utf8_lossy(&self.received.lock().unwrap()).into_owned()
    }
}

/// A server whose shell echoes its input. The fields switch on the special
/// cases that single tests need.
#[derive(Clone, Default)]
struct TestServer {
    probe: Probe,
    /// Public key accepted for publickey auth.
    client_key: Option<PublicKey>,
    /// Close the channel right after the shell starts.
    drop_on_shell: bool,
    /// Like `PasswordAuthentication no`: the password only via keyboard-interactive.
    kbd_only: bool,
    /// Sent right in the shell request, before the reply.
    greeting: Option<&'static str>,
    refuse_pty: bool,
    /// Floods data in the shell request and never replies.
    flood: bool,
    /// Never answers the shell request.
    silent_shell: bool,
    /// Like OpenSSH < 7.2: does not know rsa-sha2-512.
    reject_rsa_sha512: bool,
    /// Input `B` makes the shell send this many bytes of `yes`-like output
    /// (throughput timing); other input is echoed.
    bulk: usize,
    /// Channels of this client that carry forwarded TCP (not echoed).
    tunnels: Arc<Mutex<std::collections::HashSet<ChannelId>>>,
    /// Serves the `sftp` subsystem over this folder.
    sftp_root: Option<PathBuf>,
    /// Open channels, kept for a subsystem request (only with `sftp_root`).
    channels: Arc<Mutex<std::collections::HashMap<ChannelId, Channel<Msg>>>>,
    /// Channels running SFTP: their data is not echoed.
    sftp_channels: Arc<Mutex<Vec<ChannelId>>>,
    /// Opens an agent channel unasked (shell or `direct-tcpip` request),
    /// like a hostile server would.
    push_agent: bool,
}

impl server::Server for TestServer {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        Self {
            tunnels: Default::default(),
            ..self.clone()
        }
    }
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_none(&mut self, _: &str) -> Result<Auth, Self::Error> {
        self.probe.auth_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Auth::reject())
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.probe.auth_calls.fetch_add(1, Ordering::SeqCst);
        self.probe.password_users.lock().unwrap().push(user.into());
        if self.kbd_only {
            return Ok(Auth::Reject {
                proceed_with_methods: Some(MethodSet::from(
                    &[MethodKind::PublicKey, MethodKind::KeyboardInteractive][..],
                )),
                partial_success: false,
            });
        }
        Ok(if password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        self.probe.auth_calls.fetch_add(1, Ordering::SeqCst);
        Ok(match response {
            None => Auth::Partial {
                name: "".into(),
                instructions: "".into(),
                prompts: vec![("Password: ".into(), false)].into(),
            },
            Some(mut r) => {
                if r.next().as_deref() == Some(PASSWORD.as_bytes()) {
                    Auth::Accept
                } else {
                    Auth::reject()
                }
            }
        })
    }

    async fn auth_publickey_offered(
        &mut self,
        _: &str,
        offer: server::PublicKeyOffer<'_>,
    ) -> Result<Auth, Self::Error> {
        self.probe.auth_calls.fetch_add(1, Ordering::SeqCst);
        self.probe
            .offered
            .lock()
            .unwrap()
            .push(offer.algorithm.to_string());
        if self.reject_rsa_sha512
            && *offer.algorithm
                == (Algorithm::Rsa {
                    hash: Some(russh::keys::ssh_key::HashAlg::Sha512),
                })
        {
            return Ok(Auth::reject());
        }
        Ok(self.key_verdict(offer.public_key))
    }

    async fn auth_publickey(
        &mut self,
        _: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.probe.auth_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.key_verdict(key.public_key))
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.sftp_root.is_some() {
            self.channels.lock().unwrap().insert(channel.id(), channel);
        }
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let ch = self.channels.lock().unwrap().remove(&channel);
        match (name, ch, &self.sftp_root) {
            ("sftp", Some(ch), Some(root)) => {
                self.sftp_channels.lock().unwrap().push(channel);
                session.channel_success(channel)?;
                let handler = crate::transfer::tests::FsSftp::new(root, false);
                russh_sftp::server::run(ch.into_stream(), handler).await;
            }
            _ => session.channel_failure(channel)?,
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        *self.probe.pty.lock().unwrap() = Some((cols, rows));
        if self.refuse_pty {
            session.channel_failure(channel)?;
            return Ok(());
        }
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.flood {
            for _ in 0..64 {
                session.data(channel, vec![b'x'; 64 * 1024])?;
            }
            return Ok(());
        }
        if self.silent_shell {
            return Ok(());
        }
        if self.push_agent {
            self.ask_agent(session.handle(), 1);
        }
        if let Some(g) = self.greeting {
            session.data(channel, g.as_bytes().to_vec())?;
        }
        session.channel_success(channel)?;
        if self.drop_on_shell {
            session.close(channel)?;
        }
        Ok(())
    }

    /// `fail` writes to stderr and exits 3, anything else prints
    /// `ran <command>`.
    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        match data {
            b"fail" => {
                session.extended_data(channel, 1, b"boom\n".to_vec())?;
                session.exit_status_request(channel, 3)?;
            }
            cmd => {
                let mut out = b"ran ".to_vec();
                out.extend_from_slice(cmd);
                session.data(channel, out)?;
                session.exit_status_request(channel, 0)?;
            }
        }
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }

    /// Like OpenSSH: connects to the destination, refuses the channel when
    /// that fails.
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.probe
            .direct
            .lock()
            .unwrap()
            .push((host.to_string(), port));
        if self.push_agent {
            self.ask_agent(session.handle(), 1);
        }
        let Ok(mut sock) = TcpStream::connect((host, port as u16)).await else {
            return Ok(());
        };
        self.tunnels.lock().unwrap().insert(channel.id());
        reply.accept().await;
        tokio::spawn(async move {
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
        });
        Ok(())
    }

    /// Listens on the requested address and hands every connection to the
    /// client as a `forwarded-tcpip` channel.
    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        let Ok(listener) = TcpListener::bind((address, *port as u16)).await else {
            return Ok(false);
        };
        let bound = listener.local_addr().unwrap().port();
        *port = u32::from(bound);
        let (handle, address, tunnels) =
            (session.handle(), address.to_string(), self.tunnels.clone());
        tokio::spawn(async move {
            while let Ok((mut sock, peer)) = listener.accept().await {
                let (handle, address, tunnels) = (handle.clone(), address.clone(), tunnels.clone());
                tokio::spawn(async move {
                    let opened = handle
                        .channel_open_forwarded_tcpip(
                            address,
                            u32::from(bound),
                            peer.ip().to_string(),
                            u32::from(peer.port()),
                        )
                        .await;
                    if let Ok(ch) = opened {
                        tunnels.lock().unwrap().insert(ch.id());
                        let mut stream = ch.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
                    }
                });
            }
        });
        Ok(true)
    }

    /// Agent forwarding asked for: uses it twice (two agent channels).
    async fn agent_request(
        &mut self,
        _: ChannelId,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        self.probe.agent_requests.fetch_add(1, Ordering::SeqCst);
        self.ask_agent(session.handle(), 2);
        Ok(true)
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.tunnels.lock().unwrap().contains(&channel)
            || self.sftp_channels.lock().unwrap().contains(&channel)
        {
            return Ok(());
        }
        if self.bulk > 0 && data == b"B" {
            let (handle, total) = (session.handle(), self.bulk);
            tokio::spawn(async move {
                let chunk = b"y\r\n".repeat(32 * 1024 / 3);
                let mut sent = 0;
                while sent < total {
                    let n = chunk.len().min(total - sent);
                    if handle.data(channel, chunk[..n].to_vec()).await.is_err() {
                        break;
                    }
                    sent += n;
                }
            });
            return Ok(());
        }
        self.probe.received.lock().unwrap().extend_from_slice(data);
        session.data(channel, data.to_vec())?;
        Ok(())
    }
}

impl TestServer {
    /// Opens `times` agent channels to the client, one after the other, and
    /// asks each for the identities (`Probe::agent_answers`).
    fn ask_agent(&self, handle: server::Handle, times: usize) {
        let (tunnels, answers) = (self.tunnels.clone(), self.probe.agent_answers.clone());
        tokio::spawn(async move {
            for _ in 0..times {
                let answer = async {
                    let ch = handle.channel_open_agent().await.ok()?;
                    tunnels.lock().unwrap().insert(ch.id());
                    let mut s = ch.into_stream();
                    s.write_all(&[0, 0, 0, 1, 11]).await.ok()?;
                    let mut len = [0u8; 4];
                    s.read_exact(&mut len).await.ok()?;
                    let mut body = vec![0; u32::from_be_bytes(len) as usize];
                    s.read_exact(&mut body).await.ok()?;
                    Some(body)
                }
                .await;
                answers.lock().unwrap().push(answer);
            }
        });
    }

    fn key_verdict(&self, key: &PublicKey) -> Auth {
        match &self.client_key {
            Some(k) if k.key_data() == key.key_data() => Auth::Accept,
            _ => Auth::reject(),
        }
    }
}

/// A started server.
struct Running {
    port: u16,
    host_key: PublicKey,
    probe: Probe,
}

/// Server with a fresh Ed25519 host key. It accepts the password login and,
/// if given, `client_key`.
async fn start(client_key: Option<PublicKey>, drop_on_shell: bool) -> Running {
    let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    start_with(vec![host], client_key, drop_on_shell, false).await
}

/// Server with these host keys; `Running::host_key` is the first one.
async fn start_with(
    keys: Vec<PrivateKey>,
    client_key: Option<PublicKey>,
    drop_on_shell: bool,
    kbd_only: bool,
) -> Running {
    let srv = TestServer {
        client_key,
        drop_on_shell,
        kbd_only,
        ..Default::default()
    };
    serve(keys, srv, |_| {}).await
}

/// Runs `srv` with these host keys; `tweak` adjusts the server config.
async fn serve(
    keys: Vec<PrivateKey>,
    mut srv: TestServer,
    tweak: impl FnOnce(&mut server::Config),
) -> Running {
    let host_key = keys[0].public_key().clone();
    let mut cfg = server::Config {
        keys,
        auth_rejection_time: Duration::from_millis(1),
        auth_rejection_time_initial: Some(Duration::from_millis(1)),
        ..Default::default()
    };
    tweak(&mut cfg);
    let cfg = Arc::new(cfg);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let probe = srv.probe.clone();
    tokio::spawn(async move {
        let _ = srv.run_on_socket(cfg, &listener).await;
    });
    Running {
        port,
        host_key,
        probe,
    }
}

/// A fresh Ed25519 host key.
fn ed_host() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
}

/// The client's surroundings: its own known_hosts in a temp folder, which is
/// deleted with the struct.
struct Env {
    _dir: tempfile::TempDir,
    known_hosts: PathBuf,
}

/// Fresh known_hosts in a temp dir; `trust` pre-registers a key for the port.
fn env(port: u16, trust: Option<&PublicKey>) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = dir.path().join("known_hosts");
    if let Some(k) = trust {
        known_hosts::add(&known_hosts, "127.0.0.1", port, k).unwrap();
    }
    Env {
        _dir: dir,
        known_hosts,
    }
}

/// Options that use only `env`, never the settings or files of this PC.
fn opts(env: &Env) -> ConnectOptions {
    ConnectOptions {
        connect_timeout: Duration::from_secs(5),
        known_hosts: env.known_hosts.clone(),
        remember_unlocked_keys: false,
        allow_network_key_paths: false,
        agent_pipe: None,
    }
}

/// Password login as `USER`, nothing saved.
fn pw() -> Resolved {
    Resolved {
        owner: uuid::Uuid::new_v4(),
        login: Login {
            username: USER.into(),
            ..Login::default()
        },
    }
}

/// The login of identity `id`.
fn with(id: &Identity) -> Resolved {
    Resolved {
        owner: id.id,
        login: id.login.clone(),
    }
}

/// Key login as `USER`.
fn key_login(source: KeySource) -> Login {
    Login {
        username: USER.into(),
        auth: LoginAuth::Key {
            source,
            save_passphrase: false,
        },
        public_key: None,
    }
}

/// A connection to a test server, without keepalives.
fn conn(port: u16) -> Connection {
    Connection {
        host: "127.0.0.1".into(),
        port,
        keepalive_secs: 0,
        ..Default::default()
    }
}

/// How to answer prompts. `None` cancels the prompt.
#[derive(Default)]
struct Script {
    trust_host: bool,
    password: Option<&'static str>,
    passphrase: Option<&'static str>,
    username: Option<&'static str>,
}

/// What happened in a session so far.
#[derive(Default, Debug)]
struct Seen {
    host_key_prompts: Vec<HostKeyStatus>,
    blocked: Vec<HostKeyStatus>,
    password_prompts: usize,
    /// `reason` of every password prompt.
    fallbacks: Vec<Option<AuthFallback>>,
    passphrase_prompts: usize,
    username_prompts: usize,
    connected: bool,
    output: Vec<u8>,
    closed: Option<ConnectError>,
    /// `host:port` of every `HopStarted`.
    hops: Vec<String>,
    forward_errors: Vec<ConnectError>,
}

impl Seen {
    fn output(&self) -> String {
        String::from_utf8_lossy(&self.output).into_owned()
    }
}

/// Handles one event; returns false once `Closed` arrived.
fn answer(ev: SessionEvent, script: &Script, seen: &mut Seen) -> bool {
    match ev {
        SessionEvent::HostKey { status, reply, .. } => {
            seen.host_key_prompts.push(status);
            let _ = reply.send(script.trust_host);
        }
        SessionEvent::HostKeyBlocked { status, .. } => seen.blocked.push(status),
        SessionEvent::NeedPassword { reply, reason } => {
            seen.password_prompts += 1;
            seen.fallbacks.push(reason);
            let _ = reply.send(script.password.map(|p| Zeroizing::new(p.to_string())));
        }
        SessionEvent::NeedPassphrase { reply } => {
            seen.passphrase_prompts += 1;
            let _ = reply.send(script.passphrase.map(|p| Zeroizing::new(p.to_string())));
        }
        SessionEvent::NeedUsername { reply } => {
            seen.username_prompts += 1;
            let _ = reply.send(script.username.map(|u| Zeroizing::new(u.to_string())));
        }
        SessionEvent::HopStarted { host, .. } => seen.hops.push(host),
        SessionEvent::ForwardFailed { reason } => seen.forward_errors.push(reason),
        SessionEvent::Connected => seen.connected = true,
        SessionEvent::Output(b) => seen.output.extend(b),
        SessionEvent::Closed { reason } => {
            seen.closed = Some(reason);
            return false;
        }
    }
    true
}

/// Pumps events until `done` holds or the session closes. Panics after 10 s.
async fn pump(
    rx: &mut mpsc::Receiver<SessionEvent>,
    script: &Script,
    seen: &mut Seen,
    done: impl Fn(&Seen) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(seen) && seen.closed.is_none() {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out, seen so far: {seen:?}"))
            .expect("event channel ended without Closed");
        answer(ev, script, seen);
    }
}

/// Trusts the host and types the right password.
fn password_script() -> Script {
    Script {
        trust_host: true,
        password: Some(PASSWORD),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn password_auth_opens_pty_and_echoes() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (h, mut rx) = connect(conn(srv.port), pw(), (100, 30), opts(&env)).await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 1);
    assert!(seen.host_key_prompts.is_empty(), "known host must not ask");
    assert_eq!(*srv.probe.pty.lock().unwrap(), Some((100, 30)));

    h.write(b"hi".to_vec());
    pump(&mut rx, &script, &mut seen, |s| s.output().contains("hi")).await;
    assert!(seen.output().contains("hi"), "{seen:?}");

    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
    assert!(seen.closed.is_some());
}

/// Extra exec channels run next to the shell, which keeps working.
#[tokio::test(flavor = "multi_thread")]
async fn exec_runs_beside_the_shell() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    // Before the login there is nothing to run on.
    assert_eq!(
        h.exec("early".into()).await.unwrap(),
        Err(ExecError::NotConnected)
    );
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;

    let (a, b) = (h.exec("uptime".into()), h.exec("fail".into()));
    assert_eq!(a.await.unwrap(), Ok("ran uptime".into()));
    assert_eq!(b.await.unwrap(), Err(ExecError::Exit(3, "boom".into())));

    h.write(b"still here".to_vec());
    pump(&mut rx, &script, &mut seen, |s| {
        s.output().contains("still here")
    })
    .await;
    assert!(seen.output().contains("still here"), "{seen:?}");

    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
    assert_eq!(
        h.exec("late".into()).await.unwrap(),
        Err(ExecError::NotConnected)
    );
}

/// `PasswordAuthentication no` + keyboard-interactive (FreeBSD default, PAM).
#[tokio::test(flavor = "multi_thread")]
async fn password_via_keyboard_interactive() {
    let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let srv = start_with(vec![host], None, false, true).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let script = Script {
        trust_host: true,
        password: Some(PASSWORD),
        ..Default::default()
    };
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_via_keyboard_interactive_fails() {
    let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let srv = start_with(vec![host], None, false, true).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let script = Script {
        trust_host: true,
        password: Some("wrong"),
        ..Default::default()
    };
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert_eq!(seen.password_prompts, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_password_is_used_without_prompt() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let c = conn(srv.port);
    let _cleanup = secrets::TestSecrets::default();
    _cleanup.own(c.id);
    secrets::put(c.id, SecretKind::Password, &Zeroizing::new(PASSWORD.into())).unwrap();
    // Own credentials: the secret lives under the connection id.
    let login = Resolved {
        owner: c.id,
        login: Login {
            username: USER.into(),
            auth: LoginAuth::Password { save: true },
            public_key: None,
        },
    };
    let (_h, mut rx) = connect(c, login, (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &Script::default(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 0);
}

/// An identity's saved password lives under the identity id and serves
/// every connection that uses it; the server sees the identity's user.
#[tokio::test(flavor = "multi_thread")]
async fn identity_password_is_used_for_its_connections() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let ident = Identity {
        login: Login {
            username: "deploy".into(),
            auth: LoginAuth::Password { save: true },
            public_key: None,
        },
        ..Default::default()
    };
    let _cleanup = secrets::TestSecrets::default();
    _cleanup.own(ident.id);
    secrets::put(
        ident.id,
        SecretKind::Password,
        &Zeroizing::new(PASSWORD.into()),
    )
    .unwrap();
    for _ in 0..2 {
        let c = conn(srv.port);
        let login = crate::credentials::resolve(
            &Connection {
                credentials: crate::model::Credentials::Identity { id: ident.id },
                ..c.clone()
            },
            std::slice::from_ref(&ident),
        );
        let (_h, mut rx) = connect(c, login, (80, 24), opts(&env)).await;
        let mut seen = Seen::default();
        pump(&mut rx, &Script::default(), &mut seen, |s| s.connected).await;
        assert!(seen.connected, "{seen:?}");
        assert_eq!(seen.password_prompts, 0);
    }
    let users = srv.probe.password_users.lock().unwrap().clone();
    assert_eq!(users, ["deploy", "deploy"]);
}

/// A login without user name asks for one before authenticating.
#[tokio::test(flavor = "multi_thread")]
async fn empty_username_is_asked() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let mut login = pw();
    login.login.username.clear();
    let (_h, mut rx) = connect(conn(srv.port), login, (80, 24), opts(&env)).await;
    let script = Script {
        username: Some(" alice "),
        ..password_script()
    };
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.username_prompts, 1);
    assert_eq!(*srv.probe.password_users.lock().unwrap(), ["alice"]);
}

/// A fresh key for the user to log in with.
fn client_key() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn key_file_auth() {
    let key = client_key();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let path = env._dir.path().join("id_ed25519");
    std::fs::write(&path, key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    let id = Identity {
        login: key_login(KeySource::File { path }),
        ..Default::default()
    };
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &Script::default(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn imported_key_auth() {
    let key = client_key();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = Identity {
        login: key_login(KeySource::Imported),
        ..Default::default()
    };
    let _cleanup = secrets::TestSecrets::default();
    _cleanup.own(id.id);
    secrets::put(
        id.id,
        SecretKind::PrivateKey,
        &key.to_openssh(LineEnding::LF).unwrap(),
    )
    .unwrap();
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &Script::default(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_key_asks_passphrase() {
    let key = client_key();
    let encrypted = key.encrypt(&mut rand::rng(), "s3cret").unwrap();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let path = env._dir.path().join("id_enc");
    std::fs::write(
        &path,
        encrypted.to_openssh(LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();
    let id = Identity {
        login: key_login(KeySource::File { path }),
        ..Default::default()
    };
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let script = Script {
        passphrase: Some("s3cret"),
        ..Default::default()
    };
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.passphrase_prompts, 1);
    assert_eq!(seen.password_prompts, 0);
}

/// Encrypted RSA keys in the formats `ssh-keygen -m PKCS8` / `-m PEM`
/// writes (PBES2 and legacy `Proc-Type: 4,ENCRYPTED`): the passphrase is
/// asked like for OpenSSH keys. Found against a real OpenSSH in Docker:
/// the PKCS#8 one used to fail as "format Rift cannot read" without
/// asking.
#[tokio::test(flavor = "multi_thread")]
async fn encrypted_pkcs8_and_pem_keys_ask_passphrase() {
    for name in ["rsa_pkcs8_encrypted", "rsa_pem_encrypted"] {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/keys");
        let public = std::fs::read_to_string(dir.join(format!("{name}.pub"))).unwrap();
        let public = PublicKey::from_openssh(public.trim()).unwrap();
        let srv = start(Some(public), false).await;
        let env = env(srv.port, Some(&srv.host_key));
        let id = Identity {
            login: key_login(KeySource::File {
                path: dir.join(name),
            }),
            ..Default::default()
        };
        // Wrong first, then right: asked again, then in.
        let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
        let mut seen = Seen::default();
        let wrong = Script {
            passphrase: Some("wrong"),
            ..Default::default()
        };
        pump(&mut rx, &wrong, &mut seen, |s| s.passphrase_prompts == 1).await;
        assert_eq!(seen.passphrase_prompts, 1, "{name}: {seen:?}");
        let right = Script {
            passphrase: Some("rift-test"),
            ..Default::default()
        };
        pump(&mut rx, &right, &mut seen, |s| s.connected).await;
        assert!(seen.connected, "{name}: {seen:?}");
        assert_eq!(seen.passphrase_prompts, 2, "{name}");
        assert_eq!(seen.password_prompts, 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelled_passphrase_closes() {
    let key = client_key();
    let encrypted = key.encrypt(&mut rand::rng(), "s3cret").unwrap();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let path = env._dir.path().join("id_enc");
    std::fs::write(
        &path,
        encrypted.to_openssh(LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();
    let id = Identity {
        login: key_login(KeySource::File { path }),
        ..Default::default()
    };
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &Script::default(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert_eq!(seen.passphrase_prompts, 1);
    assert_eq!(seen.closed.unwrap().kind, ErrorKind::AuthCancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_host_asks_and_add_on_accept() {
    let srv = start(None, false).await;
    let env = env(srv.port, None);
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.host_key_prompts, vec![HostKeyStatus::Unknown]);
    assert_eq!(
        known_hosts::check(&env.known_hosts, "127.0.0.1", srv.port, &srv.host_key).unwrap(),
        HostKeyStatus::Known
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_host_rejected_is_not_added() {
    let srv = start(None, false).await;
    let env = env(srv.port, None);
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let script = Script {
        trust_host: false,
        password: Some(PASSWORD),
        ..Default::default()
    };
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert_eq!(seen.host_key_prompts.len(), 1);
    assert_eq!(srv.probe.auth_calls.load(Ordering::SeqCst), 0);
    assert!(!env.known_hosts.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn mismatch_never_reaches_auth() {
    let srv = start(None, false).await;
    let other = client_key().public_key().clone();
    let env = env(srv.port, Some(&other));
    let before = std::fs::read(&env.known_hosts).unwrap();
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert!(seen.host_key_prompts.is_empty(), "mismatch must not ask");
    assert!(matches!(
        seen.blocked.as_slice(),
        [HostKeyStatus::Mismatch { .. }]
    ));
    assert_eq!(seen.password_prompts, 0);
    assert_eq!(srv.probe.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(std::fs::read(&env.known_hosts).unwrap(), before);
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::HostKeyChanged, "{reason:?}");
    // known_hosts::add may write a header comment first.
    let key_line = String::from_utf8_lossy(&before)
        .lines()
        .position(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|i| (i + 1).to_string())
        .unwrap();
    let details = reason.details_text();
    assert!(
        details.contains(&known_hosts::fingerprint(&srv.host_key)),
        "{details}"
    );
    assert!(
        details.contains(&known_hosts::fingerprint(&other)),
        "{details}"
    );
    assert!(
        details.contains(&env.known_hosts.display().to_string()),
        "{details}"
    );
    assert!(
        reason
            .details
            .iter()
            .any(|(l, v)| *l == rust_i18n::t!("ssh.detail.lines") && *v == key_line),
        "{details}"
    );
}

fn ecdsa_key() -> PrivateKey {
    let alg = Algorithm::Ecdsa {
        curve: russh::keys::ssh_key::EcdsaCurve::NistP256,
    };
    PrivateKey::random(&mut rand::rng(), alg).unwrap()
}

/// known_hosts written by OpenSSH before 8.5 holds only the ECDSA key; the
/// server also offers Ed25519 (which russh prefers). Must connect, not block.
#[tokio::test(flavor = "multi_thread")]
async fn stored_key_type_is_negotiated_first() {
    let ecdsa = ecdsa_key();
    let ed = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let stored = ecdsa.public_key().clone();
    let srv = start_with(vec![ed, ecdsa], None, false, false).await;
    let env = env(srv.port, Some(&stored));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert!(seen.blocked.is_empty() && seen.host_key_prompts.is_empty());
}

/// A host stored as ECDSA that now only offers Ed25519 changed its key.
#[tokio::test(flavor = "multi_thread")]
async fn changed_key_type_still_blocks() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(ecdsa_key().public_key()));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert!(matches!(
        seen.blocked.as_slice(),
        [HostKeyStatus::Mismatch { .. }]
    ));
    assert_eq!(srv.probe.auth_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn revoked_never_reaches_auth() {
    let srv = start(None, false).await;
    let env = env(srv.port, None);
    std::fs::write(
        &env.known_hosts,
        format!("@revoked * {}\n", srv.host_key.to_openssh().unwrap()),
    )
    .unwrap();
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert!(matches!(
        seen.blocked.as_slice(),
        [HostKeyStatus::Revoked { .. }]
    ));
    assert_eq!(srv.probe.auth_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_command_is_sent_after_login() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let mut c = conn(srv.port);
    c.startup_command = "tmux attach".into();
    let (_h, mut rx) = connect(c, pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| {
        s.output().contains("tmux attach\n")
    })
    .await;
    assert_eq!(srv.probe.received(), "tmux attach\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_host_closes_within_timeout() {
    // Bind and release a port so nothing listens on it.
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    };
    let env = env(port, None);
    let started = Instant::now();
    let (_h, mut rx) = connect(conn(port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert!(started.elapsed() < Duration::from_secs(10));
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::Refused, "{reason:?}");
    let details = reason.details_text();
    assert!(details.contains("127.0.0.1 (IPv4)"), "{details}");
    assert!(details.contains(&port.to_string()), "{details}");
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_server_times_out() {
    // Accepts TCP but never speaks SSH.
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let _keep = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = l.accept().await {
            held.push(s);
        }
    });
    let env = env(port, None);
    let mut o = opts(&env);
    o.connect_timeout = Duration::from_secs(1);
    let started = Instant::now();
    let (_h, mut rx) = connect(conn(port), pw(), (80, 24), o).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::Timeout, "{reason:?}");
    assert!(reason.details_text().contains("1 s"), "{reason:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn server_drop_emits_closed() {
    let srv = start(None, true).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(seen.connected, "{seen:?}");
    assert!(seen.closed.is_some());
}

/// TCP relay that counts client-to-server bytes.
async fn counting_proxy(target: u16) -> (u16, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let up = Arc::new(AtomicUsize::new(0));
    let counter = up.clone();
    tokio::spawn(async move {
        let Ok((client, _)) = l.accept().await else {
            return;
        };
        let server = TcpStream::connect(("127.0.0.1", target)).await.unwrap();
        let (mut cr, mut cw) = client.into_split();
        let (mut sr, mut sw) = server.into_split();
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut sr, &mut cw).await;
        });
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match cr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    counter.fetch_add(n, Ordering::SeqCst);
                    if sw.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    (port, up)
}

/// Client bytes sent within `window` while the session sits idle.
async fn idle_upload(keepalive_secs: u32, window: Duration) -> usize {
    let srv = start(None, false).await;
    let (port, up) = counting_proxy(srv.port).await;
    let env = env(port, Some(&srv.host_key));
    let mut c = conn(port);
    c.keepalive_secs = keepalive_secs;
    let (_h, mut rx) = connect(c, pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    // Let the login traffic settle, then watch the idle link.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = up.load(Ordering::SeqCst);
    tokio::time::sleep(window).await;
    up.load(Ordering::SeqCst) - before
}

#[tokio::test(flavor = "multi_thread")]
async fn keepalive_sent() {
    let window = Duration::from_millis(2700);
    let (with, without) = tokio::join!(idle_upload(1, window), idle_upload(0, window));
    assert!(with > 0, "no keepalive within 3 s");
    // Control: without keepalive the idle link stays silent, so the bytes
    // above really are keepalive requests.
    assert_eq!(without, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_receiver_and_handle_ends_session() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    drop(h);
    // Closed still arrives after the last handle is gone.
    let ev = timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Some(SessionEvent::Closed { reason }) => break Some(reason),
                Some(_) => continue,
                None => break None,
            }
        }
    })
    .await
    .unwrap();
    assert!(ev.is_some());
}

/// `localhost` resolves to `::1` first; the server listens on IPv4 only.
/// Sequential attempts used to cost ~2 s here (Windows SYN retries).
#[tokio::test(flavor = "multi_thread")]
async fn localhost_name_with_ipv4_only_server_connects_fast() {
    let srv = start(None, false).await;
    let env = env(srv.port, None);
    known_hosts::add(&env.known_hosts, "localhost", srv.port, &srv.host_key).unwrap();
    let mut c = conn(srv.port);
    c.host = "localhost".into();
    let started = Instant::now();
    let (_h, mut rx) = connect(c, pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "took {:?}",
        started.elapsed()
    );
}

/// Every address refused: a proper `Closed` reason, within the timeout.
#[tokio::test(flavor = "multi_thread")]
async fn all_addresses_refused_closes_with_reason() {
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    };
    let env = env(port, None);
    let mut c = conn(port);
    c.host = "localhost".into();
    let started = Instant::now();
    let (_h, mut rx) = connect(c, pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::Refused, "{reason:?}");
    assert!(reason.report().contains("localhost"), "{reason:?}");
    assert!(started.elapsed() < opts(&env).connect_timeout + Duration::from_secs(1));
}

/// pty-req and shell are pipelined; output sent before the shell reply
/// must reach the terminal.
#[tokio::test(flavor = "multi_thread")]
async fn output_before_shell_reply_is_kept() {
    let srv = serve(
        vec![ed_host()],
        TestServer {
            greeting: Some("motd-line"),
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| {
        s.output().contains("motd-line")
    })
    .await;
    assert!(seen.connected, "{seen:?}");
    assert!(seen.output().contains("motd-line"), "{seen:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn flood_before_shell_reply_closes() {
    let srv = serve(
        vec![ed_host()],
        TestServer {
            flood: true,
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected, "{seen:?}");
    assert!(seen.output().is_empty());
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::TooMuchEarlyOutput, "{reason:?}");
    assert!(reason.details_text().contains("1 MiB"), "{reason:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn unconfirmed_shell_times_out() {
    let srv = serve(
        vec![ed_host()],
        TestServer {
            silent_shell: true,
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let mut o = opts(&env);
    o.connect_timeout = Duration::from_secs(1);
    let started = Instant::now();
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), o).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected, "{seen:?}");
    assert!(seen.closed.is_some());
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_pty_closes() {
    let srv = serve(
        vec![ed_host()],
        TestServer {
            refuse_pty: true,
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::ShellRefused, "{reason:?}");
    assert!(reason.details_text().contains("pty-req"), "{reason:?}");
}

/// The RSA key from `testdata`; generating one is slow.
fn rsa_key() -> PrivateKey {
    russh::keys::decode_secret_key(include_str!("../../testdata/keys/rsa_pkcs1.pem"), None).unwrap()
}

/// Writes `key` unencrypted to `name` in the folder of `env`; returns an
/// identity that logs in with the file.
fn key_file(env: &Env, name: &str, key: &PrivateKey) -> Identity {
    let path = env._dir.path().join(name);
    std::fs::write(&path, key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    Identity {
        login: key_login(KeySource::File { path }),
        ..Default::default()
    }
}

/// RSA keys go out as rsa-sha2-512 at once, without waiting for EXT_INFO.
#[tokio::test(flavor = "multi_thread")]
async fn rsa_key_offers_sha512_first() {
    let key = rsa_key();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = key_file(&env, "id_rsa", &key);
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &Script::default(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(*srv.probe.offered.lock().unwrap(), ["rsa-sha2-512"]);
}

/// A server without rsa-sha2-512 (OpenSSH < 7.2 style, announces only
/// rsa-sha2-256): one refused attempt, then the server's hash.
#[tokio::test(flavor = "multi_thread")]
async fn rsa_falls_back_to_server_hash() {
    let key = rsa_key();
    let srv = serve(
        vec![ed_host()],
        TestServer {
            client_key: Some(key.public_key().clone()),
            reject_rsa_sha512: true,
            ..Default::default()
        },
        |cfg| {
            cfg.preferred.key = vec![
                Algorithm::Ed25519,
                Algorithm::Rsa {
                    hash: Some(russh::keys::ssh_key::HashAlg::Sha256),
                },
            ]
            .into();
        },
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = key_file(&env, "id_rsa", &key);
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &Script::default(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 0);
    assert_eq!(
        *srv.probe.offered.lock().unwrap(),
        ["rsa-sha2-512", "rsa-sha2-256"]
    );
}

#[test]
fn kex_order_fast_first_and_keeps_markers() {
    use super::session::KEX_ORDER;
    let names: Vec<&str> = KEX_ORDER.iter().map(|n| n.as_ref()).collect();
    assert_eq!(names[0], "mlkem768x25519-sha256");
    assert_eq!(names[1], "curve25519-sha256");
    let pos = |n: &str| names.iter().position(|x| *x == n).unwrap();
    assert!(pos("ecdh-sha2-nistp256") < pos("diffie-hellman-group14-sha256"));
    assert!(pos("diffie-hellman-group14-sha256") < pos("diffie-hellman-group18-sha512"));
    assert!(names.contains(&"kex-strict-c-v00@openssh.com"));
    assert!(names.contains(&"ext-info-c"));
    assert!(!names.iter().any(|n| n.ends_with("sha1")), "{names:?}");
}

/// Servers without curve25519 (FIPS mode) must still connect; ECDH was not
/// offered before.
#[tokio::test(flavor = "multi_thread")]
async fn server_with_only_ecdh_kex_connects() {
    for kex in [russh::kex::ECDH_SHA2_NISTP256, russh::kex::DH_G14_SHA256] {
        let srv = serve(vec![ed_host()], TestServer::default(), |cfg| {
            cfg.preferred.kex =
                vec![kex, russh::kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER].into();
        })
        .await;
        let env = env(srv.port, Some(&srv.host_key));
        let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
        let mut seen = Seen::default();
        pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
        assert!(seen.connected, "{kex:?}: {seen:?}");
    }
}

/// Key decryption (bcrypt) runs on the blocking pool: a single-threaded
/// runtime keeps ticking while an encrypted key is unlocked.
#[tokio::test(flavor = "current_thread")]
async fn key_decryption_does_not_block_the_runtime() {
    let key = client_key();
    let encrypted = key.encrypt(&mut rand::rng(), "s3cret").unwrap();
    let text = encrypted.to_openssh(LineEnding::LF).unwrap();
    let t = Instant::now();
    russh::keys::decode_secret_key(&text, Some("s3cret")).unwrap();
    let kdf = t.elapsed();

    // Baseline: the worst stall of the same polling loop while nothing blocks
    // it, so scheduler hiccups under parallel test load do not count.
    let mut jitter = Duration::ZERO;
    let idle_until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < idle_until {
        let t = Instant::now();
        tokio::time::sleep(Duration::from_millis(5)).await;
        jitter = jitter.max(t.elapsed().saturating_sub(Duration::from_millis(5)));
    }

    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let path = env._dir.path().join("id_enc");
    std::fs::write(&path, text.as_bytes()).unwrap();
    let id = Identity {
        login: key_login(KeySource::File { path }),
        ..Default::default()
    };
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let script = Script {
        passphrase: Some("s3cret"),
        ..Default::default()
    };
    let mut seen = Seen::default();
    let mut worst = Duration::ZERO;
    let deadline = Instant::now() + Duration::from_secs(30);
    while !seen.connected && seen.closed.is_none() && Instant::now() < deadline {
        let t = Instant::now();
        match timeout(Duration::from_millis(5), rx.recv()).await {
            Ok(Some(ev)) => {
                answer(ev, &script, &mut seen);
            }
            Ok(None) => break,
            Err(_) => worst = worst.max(t.elapsed().saturating_sub(Duration::from_millis(5))),
        }
    }
    assert!(seen.connected, "{seen:?}");
    assert!(
        worst < kdf / 2 + jitter * 4,
        "runtime stalled {worst:?} (idle jitter {jitter:?}) while the KDF takes {kdf:?}"
    );
}

/// Like [`key_file`], but encrypted with the passphrase `s3cret`.
fn encrypted_key_id(env: &Env, key: &PrivateKey) -> Identity {
    let encrypted = key.encrypt(&mut rand::rng(), "s3cret").unwrap();
    let path = env._dir.path().join("id_enc");
    std::fs::write(
        &path,
        encrypted.to_openssh(LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();
    Identity {
        login: key_login(KeySource::File { path }),
        ..Default::default()
    }
}

/// Logs in with `id` and returns how often the passphrase was asked.
async fn passphrase_prompts(srv: &Running, env: &Env, id: &Identity, remember: bool) -> usize {
    let mut o = opts(env);
    o.remember_unlocked_keys = remember;
    let (_h, mut rx) = connect(conn(srv.port), with(id), (80, 24), o).await;
    let script = Script {
        passphrase: Some("s3cret"),
        ..Default::default()
    };
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    seen.passphrase_prompts
}

#[tokio::test(flavor = "multi_thread")]
async fn key_cache_off_unlocks_every_time() {
    let key = client_key();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = encrypted_key_id(&env, &key);
    assert_eq!(passphrase_prompts(&srv, &env, &id, false).await, 1);
    assert_eq!(passphrase_prompts(&srv, &env, &id, false).await, 1);
    assert!(!super::key_cache::contains(id.id));
}

#[tokio::test(flavor = "multi_thread")]
async fn key_cache_on_reuses_until_turned_off() {
    let key = client_key();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = encrypted_key_id(&env, &key);
    assert_eq!(passphrase_prompts(&srv, &env, &id, true).await, 1);
    assert!(super::key_cache::contains(id.id));
    assert_eq!(passphrase_prompts(&srv, &env, &id, true).await, 0);

    // A changed key file is unlocked again, never served from the cache.
    let edited = encrypted_key_id(&env, &key);
    let edited = Identity {
        id: id.id,
        ..edited
    };
    assert_eq!(passphrase_prompts(&srv, &env, &edited, true).await, 1);

    super::key_cache::forget(id.id);
    assert!(!super::key_cache::contains(id.id));
    assert_eq!(passphrase_prompts(&srv, &env, &id, true).await, 1);

    super::key_cache::apply_setting(false);
    assert!(!super::key_cache::contains(id.id));
    assert_eq!(passphrase_prompts(&srv, &env, &id, true).await, 1);

    // Connecting with the setting off drops a leftover entry too.
    assert_eq!(passphrase_prompts(&srv, &env, &id, false).await, 1);
    assert!(!super::key_cache::contains(id.id));
}

/// TCP relay that delays every chunk by `one_way` in both directions.
async fn delay_proxy(target: u16, one_way: Duration) -> u16 {
    async fn pipe(
        mut r: tokio::net::tcp::OwnedReadHalf,
        mut w: tokio::net::tcp::OwnedWriteHalf,
        delay: Duration,
    ) {
        let (tx, mut rx) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 64 * 1024];
            while let Ok(n @ 1..) = r.read(&mut buf).await {
                let _ = tx.send((Instant::now() + delay, buf[..n].to_vec()));
            }
        });
        while let Some((due, data)) = rx.recv().await {
            tokio::time::sleep_until(due).await;
            if w.write_all(&data).await.is_err() {
                break;
            }
        }
        let _ = w.shutdown().await;
    }
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((client, _)) = l.accept().await {
            let _ = client.set_nodelay(true);
            let server = TcpStream::connect(("127.0.0.1", target)).await.unwrap();
            let _ = server.set_nodelay(true);
            let (cr, cw) = client.into_split();
            let (sr, sw) = server.into_split();
            tokio::spawn(pipe(cr, sw, one_way));
            tokio::spawn(pipe(sr, cw, one_way));
        }
    });
    port
}

/// Median time from `connect` to `Connected` over `runs` logins.
async fn login_time(
    host: &str,
    port: u16,
    host_key: &PublicKey,
    identity: Option<&Identity>,
    script: &Script,
    runs: usize,
) -> Duration {
    let mut times = Vec::new();
    for _ in 0..runs + 1 {
        let dir = tempfile::tempdir().unwrap();
        let kh = dir.path().join("known_hosts");
        known_hosts::add(&kh, host, port, host_key).unwrap();
        let o = ConnectOptions {
            connect_timeout: Duration::from_secs(10),
            known_hosts: kh,
            remember_unlocked_keys: false,
            allow_network_key_paths: false,
            agent_pipe: None,
        };
        let mut c = conn(port);
        c.host = host.into();
        let t = Instant::now();
        let (h, mut rx) = connect(c, identity.map_or_else(pw, with), (80, 24), o).await;
        let mut seen = Seen::default();
        pump(&mut rx, script, &mut seen, |s| s.connected).await;
        assert!(seen.connected, "{seen:?}");
        times.push(t.elapsed());
        h.close();
        pump(&mut rx, script, &mut seen, |_| false).await;
    }
    times.remove(0); // warm-up
    times.sort();
    times[times.len() / 2]
}

/// Not a regression test: prints the numbers for docs/benchmarks.md.
/// `cargo test --config 'profile.dev.package."*".opt-level=3' -- --ignored --nocapture connect_timing`
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "timing report, run by hand"]
async fn connect_timing() {
    let ed = client_key();
    let rsa = PrivateKey::from_openssh(include_str!("../../testdata/keys/rsa_pkcs1.pem"))
        .or_else(|_| {
            russh::keys::decode_secret_key(include_str!("../../testdata/keys/rsa_pkcs1.pem"), None)
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file_id = |name: &str, key: &PrivateKey, pass: Option<&str>| {
        let path = dir.path().join(name);
        let key = match pass {
            Some(p) => key.encrypt(&mut rand::rng(), p).unwrap(),
            None => key.clone(),
        };
        std::fs::write(&path, key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
        Identity {
            login: key_login(KeySource::File { path }),
            ..Default::default()
        }
    };
    let ed_id = file_id("ed", &ed, None);
    let rsa_id = file_id("rsa", &rsa, None);
    let enc_id = file_id("enc", &ed, Some("pw"));
    let key_script = Script {
        passphrase: Some("pw"),
        ..Default::default()
    };

    let pw_srv = start(None, false).await;
    let ed_srv = start(Some(ed.public_key().clone()), false).await;
    let rsa_srv = start(Some(rsa.public_key().clone()), false).await;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    for (label, delay, runs) in [
        ("localhost", Duration::ZERO, 20),
        ("50ms RTT", Duration::from_millis(25), 8),
    ] {
        let via = |p: u16| async move {
            if delay.is_zero() {
                p
            } else {
                delay_proxy(p, delay).await
            }
        };
        let (pp, ep, rp) = (
            via(pw_srv.port).await,
            via(ed_srv.port).await,
            via(rsa_srv.port).await,
        );
        let host = "127.0.0.1";
        let pw = login_time(host, pp, &pw_srv.host_key, None, &password_script(), runs).await;
        let e = login_time(host, ep, &ed_srv.host_key, Some(&ed_id), &key_script, runs).await;
        let r = login_time(
            host,
            rp,
            &rsa_srv.host_key,
            Some(&rsa_id),
            &key_script,
            runs,
        )
        .await;
        let enc = login_time(host, ep, &ed_srv.host_key, Some(&enc_id), &key_script, runs).await;
        println!(
            "TIMING {label}: password {:.1} ms, ed25519 {:.1} ms, rsa-2048 {:.1} ms, ed25519 encrypted {:.1} ms",
            ms(pw),
            ms(e),
            ms(r),
            ms(enc)
        );
    }

    // `localhost` resolves to ::1 first; the server listens on 127.0.0.1 only.
    let lh = login_time(
        "localhost",
        pw_srv.port,
        &pw_srv.host_key,
        None,
        &password_script(),
        3,
    )
    .await;
    println!(
        "TIMING localhost by name (IPv4-only server): {:.1} ms",
        ms(lh)
    );

    // Worker stall: two encrypted-key logins at once on this 2-worker runtime
    // while a 1 ms ticker measures how late it gets to run.
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ticker = {
        let stop = stop.clone();
        tokio::spawn(async move {
            let mut worst = Duration::ZERO;
            while !stop.load(Ordering::SeqCst) {
                let t = Instant::now();
                tokio::time::sleep(Duration::from_millis(1)).await;
                worst = worst.max(t.elapsed());
            }
            worst
        })
    };
    let (a, b) = tokio::join!(
        login_time(
            "127.0.0.1",
            ed_srv.port,
            &ed_srv.host_key,
            Some(&enc_id),
            &key_script,
            2
        ),
        login_time(
            "127.0.0.1",
            ed_srv.port,
            &ed_srv.host_key,
            Some(&enc_id),
            &key_script,
            2
        ),
    );
    stop.store(true, Ordering::SeqCst);
    let worst = ticker.await.unwrap();
    println!(
        "TIMING two parallel encrypted-key logins: {:.1} / {:.1} ms, worst 1 ms-tick latency {:.1} ms",
        ms(a),
        ms(b),
        ms(worst)
    );
}

fn sha256(key: &PrivateKey) -> String {
    key.public_key()
        .fingerprint(russh::keys::ssh_key::HashAlg::Sha256)
        .to_string()
}

/// A refused key falls back to the password and says why.
#[tokio::test(flavor = "multi_thread")]
async fn refused_key_prompt_carries_reason() {
    let key = client_key();
    let srv = start(Some(client_key().public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = key_file(&env, "id_ed25519", &key);
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    let why = seen.fallbacks[0].clone().expect("reason");
    assert!(matches!(why.tried, Tried::KeyFile(_)), "{why:?}");
    assert_eq!(why.key, Some(format!("ssh-ed25519 {}", sha256(&key))));
    assert!(why.remaining.iter().any(|m| m == "password"), "{why:?}");
    assert!(!why.partial_success);
    assert_eq!(why.user, USER);
    assert_eq!(why.host, format!("127.0.0.1:{}", srv.port));
    let e = why.to_error();
    assert_eq!(e.kind, ErrorKind::KeyRefused);
    assert!(e.details_text().contains(&sha256(&key)));
    assert!(e.hint.unwrap().contains("authorized_keys"));
}

/// An RSA refusal names the signature algorithm tried.
#[tokio::test(flavor = "multi_thread")]
async fn refused_rsa_key_names_hash() {
    let key = rsa_key();
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = key_file(&env, "id_rsa", &key);
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    let why = seen.fallbacks[0].clone().expect("reason");
    assert!(why.rsa_hash.is_some(), "{why:?}");
    assert!(why.key.unwrap().starts_with("ssh-rsa SHA256:"));
}

/// Agent login without a usable agent key: the prompt says the agent is
/// missing or has no matching key (whichever this machine has).
#[tokio::test(flavor = "multi_thread")]
async fn agent_without_key_prompt_carries_reason() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let wanted = client_key().public_key().to_openssh().unwrap();
    let login = Resolved {
        owner: uuid::Uuid::new_v4(),
        login: Login {
            username: USER.into(),
            auth: LoginAuth::Agent,
            public_key: Some(wanted),
        },
    };
    let (_h, mut rx) = connect(conn(srv.port), login, (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    let why = seen.fallbacks[0].clone().expect("reason");
    assert!(
        matches!(
            why.tried,
            Tried::Agent(AgentOutcome::NotRunning | AgentOutcome::NoMatchingKey)
        ),
        "{why:?}"
    );
    assert_eq!(why.key, None);
    let e = why.to_error();
    assert_eq!(e.kind, ErrorKind::AgentUnavailable);
    assert!(!e.report().contains("authorized_keys"));
}

/// No password left after the refusal: closes with the details.
#[tokio::test(flavor = "multi_thread")]
async fn refused_key_without_password_closes_with_details() {
    let key = client_key();
    let srv = serve(vec![ed_host()], TestServer::default(), |cfg| {
        cfg.methods = MethodSet::from(&[MethodKind::PublicKey][..]);
    })
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = key_file(&env, "id_ed25519", &key);
    let (_h, mut rx) = connect(conn(srv.port), with(&id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert_eq!(seen.password_prompts, 0);
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::KeyRefused, "{reason:?}");
    let closed = reason.report();
    assert!(closed.contains(&sha256(&key)), "{closed}");
    assert!(closed.contains("publickey"), "{closed}");
    assert!(closed.contains("authorized_keys"), "{closed}");
    assert!(!closed.contains("PRIVATE KEY"), "{closed}");
}

/// Runs a session to `c` with `login` and `script` until it closes.
async fn closed_with(c: Connection, login: Resolved, env: &Env, script: &Script) -> ConnectError {
    let (_h, mut rx) = connect(c, login, (80, 24), opts(env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, script, &mut seen, |_| false).await;
    assert!(!seen.connected, "{seen:?}");
    seen.closed.expect("closed")
}

/// A port that answers with `reply` and then closes (not an SSH server).
async fn fake_service(reply: &'static [u8]) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let _ = s.write_all(reply).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_host_name_is_host_not_found() {
    let env = env(22, None);
    let mut c = conn(22);
    c.host = "nonexistent.invalid".into();
    let reason = closed_with(c, pw(), &env, &password_script()).await;
    assert_eq!(reason.kind, ErrorKind::HostNotFound, "{reason:?}");
    assert!(reason.headline.contains("nonexistent.invalid"));
    assert!(reason.hint.is_some());
    assert!(reason.details_text().contains("nonexistent.invalid"));
}

#[tokio::test(flavor = "multi_thread")]
async fn http_port_is_not_ssh() {
    let port = fake_service(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n").await;
    let env = env(port, None);
    let reason = closed_with(conn(port), pw(), &env, &password_script()).await;
    assert_eq!(reason.kind, ErrorKind::NotSsh, "{reason:?}");
    assert!(
        reason.details_text().contains("HTTP/1.1 400 Bad Request"),
        "{reason:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn ssh1_server_is_a_protocol_mismatch() {
    let port = fake_service(b"SSH-1.5-OldServer\r\n").await;
    let env = env(port, None);
    let reason = closed_with(conn(port), pw(), &env, &password_script()).await;
    assert_eq!(reason.kind, ErrorKind::NotSsh, "{reason:?}");
    assert_eq!(reason.headline, rust_i18n::t!("ssh.err.ssh1"));
    assert!(
        reason.details_text().contains("SSH-1.5-OldServer"),
        "{reason:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_common_kex_lists_both_sides() {
    let srv = serve(vec![ed_host()], TestServer::default(), |cfg| {
        cfg.preferred.kex = std::borrow::Cow::Borrowed(&[russh::kex::DH_G1_SHA1]);
    })
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let reason = closed_with(conn(srv.port), pw(), &env, &password_script()).await;
    assert_eq!(reason.kind, ErrorKind::NoCommonAlgorithm, "{reason:?}");
    let details = reason.details_text();
    assert!(details.contains("diffie-hellman-group1-sha1"), "{details}");
    assert!(details.contains("curve25519-sha256"), "{details}");
    assert!(details.contains("SSH-2.0-"), "{details}");
}

#[tokio::test(flavor = "multi_thread")]
async fn revoked_key_has_details() {
    let srv = start(None, false).await;
    let env = env(srv.port, None);
    std::fs::write(
        &env.known_hosts,
        format!("@revoked * {}\n", srv.host_key.to_openssh().unwrap()),
    )
    .unwrap();
    let reason = closed_with(conn(srv.port), pw(), &env, &password_script()).await;
    assert_eq!(reason.kind, ErrorKind::HostKeyRevoked, "{reason:?}");
    let details = reason.details_text();
    assert!(
        details.contains(&known_hosts::fingerprint(&srv.host_key)),
        "{details}"
    );
    assert!(
        details.contains(&env.known_hosts.display().to_string()),
        "{details}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_counts_attempts_and_hides_it() {
    const SECRET: &str = "Hunter2-not-the-password";
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let script = Script {
        password: Some(SECRET),
        ..Default::default()
    };
    let reason = closed_with(conn(srv.port), pw(), &env, &script).await;
    assert_eq!(reason.kind, ErrorKind::WrongPassword, "{reason:?}");
    let report = reason.report();
    assert!(!report.contains(SECRET), "{report}");
    assert!(report.contains(USER), "{report}");
    assert!(
        reason
            .details
            .iter()
            .any(|(l, v)| *l == rust_i18n::t!("ssh.detail.attempts") && v == "3"),
        "{report}"
    );
}

/// An encrypted key file for `key` with `pass`, as identity of `USER`.
fn encrypted_file(env: &Env, key: &PrivateKey, pass: &str) -> Identity {
    let path = env._dir.path().join("id_enc_details");
    let enc = key.encrypt(&mut rand::rng(), pass).unwrap();
    std::fs::write(&path, enc.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    Identity {
        login: key_login(KeySource::File { path }),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_passphrase_hides_it() {
    const SECRET: &str = "Wr0ng-Passphrase-xyz";
    let key = client_key();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let id = encrypted_file(&env, &key, "right-one");
    let script = Script {
        passphrase: Some(SECRET),
        ..Default::default()
    };
    let reason = closed_with(conn(srv.port), with(&id), &env, &script).await;
    assert_eq!(reason.kind, ErrorKind::WrongPassphrase, "{reason:?}");
    let report = reason.report();
    assert!(!report.contains(SECRET), "{report}");
    assert!(!report.contains("right-one"), "{report}");
    assert!(!report.contains("PRIVATE KEY"), "{report}");
    assert!(report.contains("id_enc_details"), "{report}");
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_key_file_names_the_path() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let path = env._dir.path().join("no_such_key");
    let id = Identity {
        login: key_login(KeySource::File { path: path.clone() }),
        ..Default::default()
    };
    let reason = closed_with(conn(srv.port), with(&id), &env, &password_script()).await;
    assert_eq!(reason.kind, ErrorKind::KeyFile, "{reason:?}");
    assert_eq!(reason.headline, rust_i18n::t!("ssh.err.key_not_found"));
    assert!(reason.details_text().contains("no_such_key"), "{reason:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn ppk_and_public_keys_get_a_format_hint() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let cases = [
        (
            "id.ppk",
            "PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: none\nComment: x\nPublic-Lines: 2\nAAAA\nAAAA\nPrivate-Lines: 1\nBBBB-secret-material\nPrivate-MAC: 00\n".to_string(),
            "PuTTY",
            "ssh.hint.key_ppk",
        ),
        (
            "id.pub",
            client_key().public_key().to_openssh().unwrap(),
            "public key",
            "ssh.hint.key_public",
        ),
    ];
    for (name, text, format, hint) in cases {
        let path = env._dir.path().join(name);
        std::fs::write(&path, &text).unwrap();
        let id = Identity {
            login: key_login(KeySource::File { path }),
            ..Default::default()
        };
        let reason = closed_with(conn(srv.port), with(&id), &env, &password_script()).await;
        assert_eq!(reason.kind, ErrorKind::KeyFile, "{reason:?}");
        assert!(reason.details_text().contains(format), "{reason:?}");
        assert_eq!(reason.hint.as_deref(), Some(rust_i18n::t!(hint).as_ref()));
        assert!(!reason.report().contains("secret-material"), "{reason:?}");
    }
}

/// Agent login against a key-only server, no usable agent key: closes
/// with the agent reason instead of asking a useless password.
#[tokio::test(flavor = "multi_thread")]
async fn agent_without_key_on_key_only_server_closes() {
    let srv = serve(vec![ed_host()], TestServer::default(), |cfg| {
        cfg.methods = MethodSet::from(&[MethodKind::PublicKey][..]);
    })
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let login = Resolved {
        owner: uuid::Uuid::new_v4(),
        login: Login {
            username: USER.into(),
            auth: LoginAuth::Agent,
            public_key: Some(client_key().public_key().to_openssh().unwrap()),
        },
    };
    let (_h, mut rx) = connect(conn(srv.port), login, (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert_eq!(seen.password_prompts, 0);
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::AgentUnavailable, "{reason:?}");
    assert!(reason.details_text().contains("publickey"), "{reason:?}");
}

/// A stored agent key that is not a public key ends the login. No other key of
/// the agent is offered and no password is asked.
#[tokio::test(flavor = "multi_thread")]
async fn broken_agent_key_fails_closed() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let login = Resolved {
        owner: uuid::Uuid::new_v4(),
        login: Login {
            username: USER.into(),
            auth: LoginAuth::Agent,
            public_key: Some("ssh-ed25519 AAAA-broken".into()),
        },
    };
    let (_h, mut rx) = connect(conn(srv.port), login, (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(!seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 0);
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::AuthFailed, "{reason:?}");
    assert!(reason.can_edit());
    assert!(reason.hint.is_some(), "{reason:?}");
    assert!(!reason.report().contains("AAAA-broken"), "{reason:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn shell_timeout_names_the_request() {
    let srv = serve(
        vec![ed_host()],
        TestServer {
            silent_shell: true,
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let mut o = opts(&env);
    o.connect_timeout = Duration::from_secs(1);
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), o).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::ShellTimeout, "{reason:?}");
    assert!(reason.details_text().contains("shell"), "{reason:?}");
}

/// The server ends the session normally: not a failure.
#[tokio::test(flavor = "multi_thread")]
async fn server_close_is_not_a_failure() {
    let srv = start(None, true).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(seen.connected, "{seen:?}");
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::ClosedByServer, "{reason:?}");
    assert!(!reason.is_failure());
}

/// The TCP connection dies mid-session: lost, with the session's duration.
#[tokio::test(flavor = "multi_thread")]
async fn dropped_connection_is_lost() {
    let srv = start(None, false).await;
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (kill_tx, kill_rx) = tokio::sync::oneshot::channel::<()>();
    let target = srv.port;
    tokio::spawn(async move {
        let (client, _) = l.accept().await.unwrap();
        let server = TcpStream::connect(("127.0.0.1", target)).await.unwrap();
        let (mut cr, mut cw) = client.into_split();
        let (mut sr, mut sw) = server.into_split();
        let relay = async {
            tokio::join!(
                tokio::io::copy(&mut cr, &mut sw),
                tokio::io::copy(&mut sr, &mut cw)
            )
        };
        tokio::select! {
            _ = relay => {}
            _ = kill_rx => {}
        }
        // Dropping both halves resets the connection.
    });
    let env = env(port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(port), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    kill_tx.send(()).unwrap();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    let reason = seen.closed.expect("closed");
    assert_eq!(reason.kind, ErrorKind::ConnectionLost, "{reason:?}");
    assert!(
        reason
            .details
            .iter()
            .any(|(l, _)| *l == rust_i18n::t!("ssh.detail.connected_for")),
        "{reason:?}"
    );
}

/// Not a regression test: terminal data path numbers (throughput of server
/// output through session + VT parser, keystroke echo round trip).
/// `cargo test --release -- --ignored --nocapture data_path_timing`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "timing report, run by hand"]
async fn data_path_timing() {
    use crate::term::core::TermCore;
    const BULK: usize = 50 * 1024 * 1024;
    let srv = serve(
        vec![ed_host()],
        TestServer {
            bulk: BULK,
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let (h, mut rx) = connect(conn(srv.port), pw(), (120, 40), opts(&env)).await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;

    // Echo round trip: one key, wait for its echo.
    let mut rtts = Vec::new();
    for _ in 0..300 {
        let t = Instant::now();
        h.write(b"k".to_vec());
        loop {
            match rx.recv().await {
                Some(SessionEvent::Output(b)) if b.contains(&b'k') => break,
                Some(_) => {}
                None => panic!("closed"),
            }
        }
        rtts.push(t.elapsed());
    }
    rtts.sort();

    // Bulk: server output parsed by the terminal, as the view's pump does.
    let mut term = TermCore::new(120, 40, 10_000);
    let t = Instant::now();
    h.write(b"B".to_vec());
    let (mut got, mut events) = (0, 0usize);
    while got < BULK {
        match rx.recv().await {
            Some(SessionEvent::Output(b)) => {
                got += b.len();
                events += 1;
                term.feed(&b);
            }
            Some(_) => {}
            None => panic!("closed"),
        }
    }
    let secs = t.elapsed().as_secs_f64();
    println!(
        "TIMING echo rtt median {:.0} us, p95 {:.0} us; bulk {} MiB in {:.2} s = {:.0} MiB/s ({} events)",
        rtts[rtts.len() / 2].as_secs_f64() * 1e6,
        rtts[rtts.len() * 95 / 100].as_secs_f64() * 1e6,
        BULK >> 20,
        secs,
        (BULK >> 20) as f64 / secs,
        events
    );
}

/// A test server as jump host, with the password login.
fn hop(port: u16) -> Hop {
    Hop {
        conn: conn(port),
        login: pw(),
    }
}

/// Adds `srv`'s host key to the known_hosts of `env`.
fn trust(env: &Env, srv: &Running) {
    known_hosts::add(&env.known_hosts, "127.0.0.1", srv.port, &srv.host_key).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn jump_through_one_hop() {
    let jump = start(None, false).await;
    let target = start(None, false).await;
    let env = env(jump.port, Some(&jump.host_key));
    trust(&env, &target);
    let (h, mut rx) = connect_via(
        vec![hop(jump.port)],
        conn(target.port),
        pw(),
        (80, 24),
        opts(&env),
    )
    .await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    // One login per hop, each announced first.
    assert_eq!(seen.password_prompts, 2);
    assert_eq!(
        seen.hops,
        [
            format!("127.0.0.1:{}", jump.port),
            format!("127.0.0.1:{}", target.port)
        ]
    );
    assert_eq!(
        *jump.probe.direct.lock().unwrap(),
        [("127.0.0.1".to_string(), u32::from(target.port))]
    );
    // The shell runs on the target, not on the jump host.
    assert!(jump.probe.pty.lock().unwrap().is_none());
    assert_eq!(*target.probe.pty.lock().unwrap(), Some((80, 24)));

    h.write(b"via jump".to_vec());
    pump(&mut rx, &script, &mut seen, |s| {
        s.output().contains("via jump")
    })
    .await;
    assert!(target.probe.received().contains("via jump"), "{seen:?}");
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
    assert_eq!(seen.closed.unwrap().kind, ErrorKind::ClosedByUser);
}

#[tokio::test(flavor = "multi_thread")]
async fn jump_through_two_hops_asks_unknown_target_key() {
    let a = start(None, false).await;
    let b = start(None, false).await;
    let c = start(None, false).await;
    let env = env(a.port, Some(&a.host_key));
    trust(&env, &b);
    // `c` is unknown: asked once, then saved like any direct host.
    let (h, mut rx) = connect_via(
        vec![hop(a.port), hop(b.port)],
        conn(c.port),
        pw(),
        (80, 24),
        opts(&env),
    )
    .await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 3);
    assert_eq!(seen.hops.len(), 3);
    assert_eq!(seen.host_key_prompts, [HostKeyStatus::Unknown]);
    assert_eq!(
        known_hosts::check(&env.known_hosts, "127.0.0.1", c.port, &c.host_key).unwrap(),
        HostKeyStatus::Known
    );
    assert_eq!(
        *a.probe.direct.lock().unwrap(),
        [("127.0.0.1".to_string(), u32::from(b.port))]
    );
    assert_eq!(
        *b.probe.direct.lock().unwrap(),
        [("127.0.0.1".to_string(), u32::from(c.port))]
    );
    h.write(b"two hops".to_vec());
    pump(&mut rx, &script, &mut seen, |s| {
        s.output().contains("two hops")
    })
    .await;
    assert!(c.probe.received().contains("two hops"));
}

#[tokio::test(flavor = "multi_thread")]
async fn host_key_mismatch_on_jump_host_blocks() {
    let jump = start(None, false).await;
    let target = start(None, false).await;
    let other = client_key().public_key().clone();
    let env = env(jump.port, Some(&other));
    trust(&env, &target);
    let before = std::fs::read(&env.known_hosts).unwrap();
    let (_h, mut rx) = connect_via(
        vec![hop(jump.port)],
        conn(target.port),
        pw(),
        (80, 24),
        opts(&env),
    )
    .await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert!(seen.host_key_prompts.is_empty(), "mismatch must not ask");
    assert!(matches!(
        seen.blocked.as_slice(),
        [HostKeyStatus::Mismatch { .. }]
    ));
    assert_eq!(seen.password_prompts, 0);
    assert_eq!(jump.probe.auth_calls.load(Ordering::SeqCst), 0);
    // Nothing reached the target.
    assert!(jump.probe.direct.lock().unwrap().is_empty());
    assert_eq!(target.probe.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(std::fs::read(&env.known_hosts).unwrap(), before);
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::HostKeyChanged, "{reason:?}");
    let jump_label = rust_i18n::t!("jump.detail.jump_host");
    assert!(
        reason
            .details
            .iter()
            .any(|(l, v)| *l == jump_label && *v == format!("127.0.0.1:{}", jump.port)),
        "{}",
        reason.details_text()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn host_key_mismatch_on_target_behind_jump_blocks() {
    let jump = start(None, false).await;
    let target = start(None, false).await;
    let env = env(jump.port, Some(&jump.host_key));
    let other = client_key().public_key().clone();
    known_hosts::add(&env.known_hosts, "127.0.0.1", target.port, &other).unwrap();
    let (_h, mut rx) = connect_via(
        vec![hop(jump.port)],
        conn(target.port),
        pw(),
        (80, 24),
        opts(&env),
    )
    .await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert!(matches!(
        seen.blocked.as_slice(),
        [HostKeyStatus::Mismatch { .. }]
    ));
    // Only the jump host's login happened.
    assert_eq!(seen.password_prompts, 1);
    assert_eq!(target.probe.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(seen.closed.unwrap().kind, ErrorKind::HostKeyChanged);
}

/// A port nothing listens on.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_next_hop_is_a_tunnel_error() {
    let jump = start(None, false).await;
    let env = env(jump.port, Some(&jump.host_key));
    let dead = free_port();
    let (_h, mut rx) =
        connect_via(vec![hop(jump.port)], conn(dead), pw(), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::JumpTunnel, "{reason:?}");
    assert!(reason.can_edit());
}

/// Plain TCP echo service on 127.0.0.1.
async fn echo_service() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = sock.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

/// Connects to a forward that starts shortly after `Connected`.
async fn dial(port: u16) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match TcpStream::connect(("127.0.0.1", port)).await {
            Ok(s) => return s,
            Err(e) if Instant::now() > deadline => panic!("port {port}: {e}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
}

/// Sends `msg` and expects it back.
async fn round_trip(s: &mut TcpStream, msg: &[u8]) {
    s.write_all(msg).await.unwrap();
    let mut back = vec![0; msg.len()];
    timeout(Duration::from_secs(5), s.read_exact(&mut back))
        .await
        .expect("echo timed out")
        .unwrap();
    assert_eq!(back, msg);
}

/// Connects to `srv` with `forwards`; returns once logged in.
async fn with_forwards(
    srv: &Running,
    env: &Env,
    forwards: Vec<Forward>,
) -> (super::SessionHandle, mpsc::Receiver<SessionEvent>, Seen) {
    let mut c = conn(srv.port);
    c.forwards = forwards;
    let (h, mut rx) = connect(c, pw(), (80, 24), opts(env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    (h, rx, seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn local_forward_end_to_end() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let echo = echo_service().await;
    let local = free_port();
    let fwd = Forward {
        bind_port: local,
        host: "127.0.0.1".into(),
        port: echo,
        ..Forward::default()
    };
    let (h, mut rx, mut seen) = with_forwards(&srv, &env, vec![fwd]).await;
    let mut s = dial(local).await;
    round_trip(&mut s, b"through -L").await;
    // A second connection at the same time.
    let mut s2 = dial(local).await;
    round_trip(&mut s2, b"second").await;
    round_trip(&mut s, b"still there").await;
    assert_eq!(
        *srv.probe.direct.lock().unwrap(),
        [
            ("127.0.0.1".to_string(), u32::from(echo)),
            ("127.0.0.1".to_string(), u32::from(echo))
        ]
    );
    // The shell is unaffected.
    h.write(b"shell".to_vec());
    pump(&mut rx, &password_script(), &mut seen, |s| {
        s.output().contains("shell")
    })
    .await;
    assert!(seen.forward_errors.is_empty(), "{seen:?}");

    // Forwards stop with the session.
    h.close();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while TcpStream::connect(("127.0.0.1", local)).await.is_ok() {
        assert!(Instant::now() < deadline, "listener still open");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// SOCKS5 CONNECT to `addr` (`atyp`, address bytes) on proxy `port`.
async fn socks_connect(port: u16, atyp: u8, addr: &[u8], to: u16) -> (TcpStream, u8) {
    let mut s = dial(port).await;
    s.write_all(&[5, 1, 0]).await.unwrap();
    let mut choice = [0; 2];
    s.read_exact(&mut choice).await.unwrap();
    assert_eq!(choice, [5, 0]);
    let mut req = vec![5, 1, 0, atyp];
    req.extend_from_slice(addr);
    req.extend_from_slice(&to.to_be_bytes());
    s.write_all(&req).await.unwrap();
    let mut reply = [0; 10];
    timeout(Duration::from_secs(5), s.read_exact(&mut reply))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply[0], 5);
    (s, reply[1])
}

#[tokio::test(flavor = "multi_thread")]
async fn dynamic_forward_socks5_end_to_end() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let echo = echo_service().await;
    let proxy = free_port();
    let fwd = Forward {
        kind: ForwardKind::Dynamic,
        bind_port: proxy,
        ..Forward::default()
    };
    let (_h, _rx, _seen) = with_forwards(&srv, &env, vec![fwd]).await;
    let (mut s, code) = socks_connect(proxy, 1, &[127, 0, 0, 1], echo).await;
    assert_eq!(code, 0);
    round_trip(&mut s, b"through -D").await;
    let mut name = vec![9u8];
    name.extend_from_slice(b"127.0.0.1");
    let (mut s, code) = socks_connect(proxy, 3, &name, echo).await;
    assert_eq!(code, 0);
    round_trip(&mut s, b"by name").await;
    // Nothing listens there: the server refuses, the client hears so.
    let (_, code) = socks_connect(proxy, 1, &[127, 0, 0, 1], free_port()).await;
    assert_eq!(code, 5);
    let direct = srv.probe.direct.lock().unwrap();
    assert_eq!(direct.len(), 3);
    assert_eq!(direct[0], ("127.0.0.1".to_string(), u32::from(echo)));
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_forward_end_to_end() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let echo = echo_service().await;
    let remote = free_port();
    let fwd = Forward {
        kind: ForwardKind::Remote,
        bind_port: remote,
        host: "127.0.0.1".into(),
        port: echo,
        ..Forward::default()
    };
    let (_h, _rx, seen) = with_forwards(&srv, &env, vec![fwd]).await;
    assert!(seen.forward_errors.is_empty());
    let mut s = dial(remote).await;
    round_trip(&mut s, b"through -R").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forward_bind_error_is_reported_and_session_goes_on() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = taken.local_addr().unwrap().port();
    let busy = Forward {
        bind_port: port,
        host: "127.0.0.1".into(),
        port: 1,
        ..Forward::default()
    };
    // Non-loopback without the explicit permission is never bound.
    let public_port = free_port();
    let public = Forward {
        kind: ForwardKind::Dynamic,
        bind_address: "0.0.0.0".into(),
        bind_port: public_port,
        ..Forward::default()
    };
    let (h, mut rx, mut seen) = with_forwards(&srv, &env, vec![busy, public]).await;
    pump(&mut rx, &password_script(), &mut seen, |s| {
        s.forward_errors.len() == 2
    })
    .await;
    let kinds: Vec<_> = seen.forward_errors.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [ErrorKind::Forward, ErrorKind::Forward]);
    let texts: Vec<_> = seen.forward_errors.iter().map(|e| e.report()).collect();
    assert!(texts[0].contains(&format!("127.0.0.1:{port}")), "{texts:?}");
    assert!(texts[1].contains("0.0.0.0"), "{texts:?}");
    assert!(
        TcpStream::connect(("127.0.0.1", public_port))
            .await
            .is_err(),
        "public forward must not listen"
    );
    // The shell still works.
    h.write(b"alive".to_vec());
    pump(&mut rx, &password_script(), &mut seen, |s| {
        s.output().contains("alive")
    })
    .await;
    assert!(seen.closed.is_none());
}

/// SFTP runs on an extra channel of the open session, next to the shell.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_opens_on_the_session() {
    use crate::transfer::{self, FileTransfer as _};
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("hello.txt"), b"hi there").unwrap();
    let srv = serve(
        vec![ed_host()],
        TestServer {
            sftp_root: Some(root.path().to_path_buf()),
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let (h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    // Before the login there is no channel to open.
    assert!(matches!(
        transfer::sftp::open(&h).await,
        Err(transfer::TransferError::SftpUnavailable)
    ));
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;

    let mut sftp = transfer::sftp::open(&h).await.unwrap();
    let names: Vec<String> = sftp
        .list("/")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["hello.txt"]);
    let dl = tempfile::tempdir().unwrap();
    let got = transfer::download(
        &mut sftp,
        "/hello.txt",
        dl.path(),
        &transfer::Cancel::default(),
        &mut |_, _| {},
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(got).unwrap(), b"hi there");

    // The shell still works.
    h.write(b"still here".to_vec());
    pump(&mut rx, &script, &mut seen, |s| {
        s.output().contains("still here")
    })
    .await;
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
}

/// An SFTP connection logs in without a PTY or shell, never sends the
/// startup command, and serves SFTP channels on the session.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_protocol_opens_no_shell() {
    use crate::transfer::{self, FileTransfer as _};
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("a.txt"), b"x").unwrap();
    let srv = serve(
        vec![ed_host()],
        TestServer {
            sftp_root: Some(root.path().to_path_buf()),
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let mut c = conn(srv.port);
    c.protocol = crate::model::Protocol::Sftp;
    c.startup_command = "echo nope".into();
    c.forward_agent = true;
    let (h, mut rx) = connect(c, pw(), (80, 24), opts(&env)).await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    let mut sftp = transfer::sftp::open(&h).await.unwrap();
    let names: Vec<String> = sftp
        .list("/")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["a.txt"]);
    assert_eq!(*srv.probe.pty.lock().unwrap(), None, "no PTY for SFTP");
    assert_eq!(srv.probe.agent_requests.load(Ordering::SeqCst), 0);
    assert!(srv.probe.received().is_empty(), "{}", srv.probe.received());
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
    assert!(seen.closed.is_some());
}

/// A server without the subsystem refuses it cleanly.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_refused_without_subsystem() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(matches!(
        crate::transfer::sftp::open(&h).await,
        Err(crate::transfer::TransferError::SftpUnavailable)
    ));
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
}

/// What the fake agent received: the body of every request, in order.
#[cfg(windows)]
struct FakeAgent {
    pipe: String,
    requests: Arc<Mutex<Vec<Vec<u8>>>>,
}

/// An SSH agent on a fresh named pipe: answers REQUEST_IDENTITIES with no
/// keys, `session-bind` with SUCCESS, anything else with FAILURE.
#[cfg(windows)]
fn fake_agent() -> FakeAgent {
    use tokio::net::windows::named_pipe::ServerOptions;
    let pipe = format!(r"\\.\pipe\rift-test-agent-{}", uuid::Uuid::new_v4());
    let requests: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&pipe)
        .unwrap();
    let (name, seen) = (pipe.clone(), requests.clone());
    tokio::spawn(async move {
        while server.connect().await.is_ok() {
            let Ok(next) = ServerOptions::new().create(&name) else {
                return;
            };
            let mut io = std::mem::replace(&mut server, next);
            let seen = seen.clone();
            tokio::spawn(async move {
                loop {
                    let mut len = [0u8; 4];
                    if io.read_exact(&mut len).await.is_err() {
                        return;
                    }
                    let mut body = vec![0; u32::from_be_bytes(len) as usize];
                    if body.is_empty() || io.read_exact(&mut body).await.is_err() {
                        return;
                    }
                    let reply: &[u8] = match body[0] {
                        11 => &[12, 0, 0, 0, 0],
                        27 => &[6],
                        _ => &[5],
                    };
                    seen.lock().unwrap().push(body);
                    let mut out = (reply.len() as u32).to_be_bytes().to_vec();
                    out.extend_from_slice(reply);
                    if io.write_all(&out).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    FakeAgent { pipe, requests }
}

/// Waits until `done` holds; panics after 10 s.
async fn wait_until(done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// IDENTITIES_ANSWER without keys, as the fake agent sends it.
const NO_KEYS: [u8; 5] = [12, 0, 0, 0, 0];

/// The server's agent channels reach the local agent unchanged, each on
/// its own agent connection bound to the session as forwarded.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn agent_forwarding_relays_to_local_agent() {
    let agent = fake_agent();
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let mut c = conn(srv.port);
    c.forward_agent = true;
    let mut o = opts(&env);
    o.agent_pipe = Some(agent.pipe.clone());
    let (h, mut rx) = connect(c, pw(), (80, 24), o).await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(srv.probe.agent_requests.load(Ordering::SeqCst), 1);
    wait_until(|| srv.probe.agent_answers.lock().unwrap().len() == 2).await;
    assert_eq!(
        *srv.probe.agent_answers.lock().unwrap(),
        [Some(NO_KEYS.to_vec()), Some(NO_KEYS.to_vec())]
    );
    let requests = agent.requests.lock().unwrap().clone();
    let binds: Vec<&Vec<u8>> = requests.iter().filter(|r| r[0] == 27).collect();
    assert_eq!(binds.len(), 2, "one session-bind per channel");
    for b in binds {
        let name = b"session-bind@openssh.com";
        assert!(b.windows(name.len()).any(|w| w == name));
        assert_eq!(b.last(), Some(&1), "bound as forwarding");
    }
    assert_eq!(requests.iter().filter(|r| r == &&vec![11u8]).count(), 2);
    assert!(seen.forward_errors.is_empty(), "{seen:?}");
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
}

/// Without the setting the agent is never offered, and an agent channel
/// the server opens anyway is refused (russh would accept it).
#[tokio::test(flavor = "multi_thread")]
async fn agent_channels_refused_without_forwarding() {
    let srv = serve(
        vec![ed_host()],
        TestServer {
            push_agent: true,
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let env = env(srv.port, Some(&srv.host_key));
    let (h, mut rx) = connect(conn(srv.port), pw(), (80, 24), opts(&env)).await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    wait_until(|| srv.probe.agent_answers.lock().unwrap().len() == 1).await;
    assert_eq!(*srv.probe.agent_answers.lock().unwrap(), [None]);
    assert_eq!(srv.probe.agent_requests.load(Ordering::SeqCst), 0);
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
    assert_eq!(seen.closed.unwrap().kind, ErrorKind::ClosedByUser);
}

/// No local agent: channels are refused, one notice, the session goes on.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn agent_forwarding_without_agent_notices_once() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let mut c = conn(srv.port);
    c.forward_agent = true;
    let mut o = opts(&env);
    o.agent_pipe = Some(format!(r"\\.\pipe\rift-test-none-{}", uuid::Uuid::new_v4()));
    let (h, mut rx) = connect(c, pw(), (80, 24), o).await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    wait_until(|| srv.probe.agent_answers.lock().unwrap().len() == 2).await;
    assert_eq!(*srv.probe.agent_answers.lock().unwrap(), [None, None]);
    pump(&mut rx, &script, &mut seen, |s| {
        !s.forward_errors.is_empty()
    })
    .await;
    h.write(b"still here".to_vec());
    pump(&mut rx, &script, &mut seen, |s| {
        s.output().contains("still here")
    })
    .await;
    assert_eq!(seen.forward_errors.len(), 1, "{seen:?}");
    assert_eq!(seen.forward_errors[0].kind, ErrorKind::Forward);
    assert!(seen.closed.is_none(), "{seen:?}");
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
}

/// Forwarding reaches the target only: the jump host is never asked and
/// its own agent channel is refused.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn agent_forwarding_skips_jump_hosts() {
    let agent = fake_agent();
    let jump = serve(
        vec![ed_host()],
        TestServer {
            push_agent: true,
            ..Default::default()
        },
        |_| {},
    )
    .await;
    let target = start(None, false).await;
    let env = env(jump.port, Some(&jump.host_key));
    trust(&env, &target);
    let mut hop = hop(jump.port);
    // Even with the setting on the jump host's own connection.
    hop.conn.forward_agent = true;
    let mut c = conn(target.port);
    c.forward_agent = true;
    let mut o = opts(&env);
    o.agent_pipe = Some(agent.pipe.clone());
    let (h, mut rx) = connect_via(vec![hop], c, pw(), (80, 24), o).await;
    let script = password_script();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    wait_until(|| {
        jump.probe.agent_answers.lock().unwrap().len() == 1
            && target.probe.agent_answers.lock().unwrap().len() == 2
    })
    .await;
    assert_eq!(*jump.probe.agent_answers.lock().unwrap(), [None]);
    assert_eq!(jump.probe.agent_requests.load(Ordering::SeqCst), 0);
    assert_eq!(target.probe.agent_requests.load(Ordering::SeqCst), 1);
    assert_eq!(
        *target.probe.agent_answers.lock().unwrap(),
        [Some(NO_KEYS.to_vec()), Some(NO_KEYS.to_vec())]
    );
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
}
