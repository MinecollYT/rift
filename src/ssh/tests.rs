//! Session tests against an in-process russh server on 127.0.0.1.
//!
//! Lives inside the crate (not `tests/`) because Rift is a binary crate
//! without a library target, and the tests need `secrets` and the model.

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
use uuid::Uuid;
use zeroize::Zeroizing;

use super::known_hosts::{self, HostKeyStatus};
use super::session::{ConnectOptions, SessionEvent, connect};
use crate::model::{Connection, Identity, IdentityKind};
use crate::secrets::{self, SecretKind};

const PASSWORD: &str = "test";

// ---------------------------------------------------------------- server

/// What the server observed.
#[derive(Clone, Default)]
struct Probe {
    auth_calls: Arc<AtomicUsize>,
    received: Arc<Mutex<Vec<u8>>>,
    pty: Arc<Mutex<Option<(u32, u32)>>>,
}

impl Probe {
    fn received(&self) -> String {
        String::from_utf8_lossy(&self.received.lock().unwrap()).into_owned()
    }
}

#[derive(Clone)]
struct TestServer {
    probe: Probe,
    /// Public key accepted for publickey auth.
    client_key: Option<PublicKey>,
    /// Close the channel right after the shell starts.
    drop_on_shell: bool,
    /// Like `PasswordAuthentication no`: the password only via keyboard-interactive.
    kbd_only: bool,
}

impl server::Server for TestServer {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_none(&mut self, _: &str) -> Result<Auth, Self::Error> {
        self.probe.auth_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Auth::reject())
    }

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        self.probe.auth_calls.fetch_add(1, Ordering::SeqCst);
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
        _: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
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
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        if self.drop_on_shell {
            session.close(channel)?;
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.probe.received.lock().unwrap().extend_from_slice(data);
        session.data(channel, data.to_vec())?;
        Ok(())
    }
}

impl TestServer {
    fn key_verdict(&self, key: &PublicKey) -> Auth {
        match &self.client_key {
            Some(k) if k.key_data() == key.key_data() => Auth::Accept,
            _ => Auth::reject(),
        }
    }
}

struct Running {
    port: u16,
    host_key: PublicKey,
    probe: Probe,
}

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
    let host_key = keys[0].public_key().clone();
    let cfg = Arc::new(server::Config {
        keys,
        auth_rejection_time: Duration::from_millis(1),
        auth_rejection_time_initial: Some(Duration::from_millis(1)),
        ..Default::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let probe = Probe::default();
    let mut srv = TestServer {
        probe: probe.clone(),
        client_key,
        drop_on_shell,
        kbd_only,
    };
    tokio::spawn(async move {
        let _ = srv.run_on_socket(cfg, &listener).await;
    });
    Running {
        port,
        host_key,
        probe,
    }
}

// ---------------------------------------------------------------- client side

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

fn opts(env: &Env) -> ConnectOptions {
    ConnectOptions {
        connect_timeout: Duration::from_secs(5),
        known_hosts: env.known_hosts.clone(),
    }
}

fn conn(port: u16) -> Connection {
    Connection {
        host: "127.0.0.1".into(),
        port,
        user: "tester".into(),
        keepalive_secs: 0,
        ..Default::default()
    }
}

/// Answers prompts automatically and records what happened.
#[derive(Default)]
struct Script {
    trust_host: bool,
    password: Option<&'static str>,
    passphrase: Option<&'static str>,
}

#[derive(Default, Debug)]
struct Seen {
    host_key_prompts: Vec<HostKeyStatus>,
    blocked: Vec<HostKeyStatus>,
    password_prompts: usize,
    passphrase_prompts: usize,
    connected: bool,
    output: Vec<u8>,
    closed: Option<String>,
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
        SessionEvent::NeedPassword { reply } => {
            seen.password_prompts += 1;
            let _ = reply.send(script.password.map(|p| Zeroizing::new(p.to_string())));
        }
        SessionEvent::NeedPassphrase { reply } => {
            seen.passphrase_prompts += 1;
            let _ = reply.send(script.passphrase.map(|p| Zeroizing::new(p.to_string())));
        }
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

fn password_script() -> Script {
    Script {
        trust_host: true,
        password: Some(PASSWORD),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- tests

#[tokio::test(flavor = "multi_thread")]
async fn password_auth_opens_pty_and_echoes() {
    let srv = start(None, false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (h, mut rx) = connect(conn(srv.port), None, (100, 30), opts(&env)).await;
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

/// `PasswordAuthentication no` + keyboard-interactive (FreeBSD default, PAM).
#[tokio::test(flavor = "multi_thread")]
async fn password_via_keyboard_interactive() {
    let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let srv = start_with(vec![host], None, false, true).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let mut c = conn(srv.port);
    c.save_password = true;
    let _cleanup = SecretCleanup(c.id);
    secrets::put(c.id, SecretKind::Password, &Zeroizing::new(PASSWORD.into())).unwrap();
    let (_h, mut rx) = connect(c, None, (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &Script::default(), &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(seen.password_prompts, 0);
}

fn client_key() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
}

/// Deletes test secrets even if an assertion fails.
struct SecretCleanup(Uuid);
impl Drop for SecretCleanup {
    fn drop(&mut self) {
        for k in [
            SecretKind::PrivateKey,
            SecretKind::Passphrase,
            SecretKind::Password,
        ] {
            let _ = secrets::delete(self.0, k);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn key_file_auth() {
    let key = client_key();
    let srv = start(Some(key.public_key().clone()), false).await;
    let env = env(srv.port, Some(&srv.host_key));
    let path = env._dir.path().join("id_ed25519");
    std::fs::write(&path, key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    let id = Identity {
        kind: IdentityKind::File { path },
        ..Default::default()
    };
    let (_h, mut rx) = connect(conn(srv.port), Some(id), (80, 24), opts(&env)).await;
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
        kind: IdentityKind::Imported,
        ..Default::default()
    };
    let _cleanup = SecretCleanup(id.id);
    secrets::put(
        id.id,
        SecretKind::PrivateKey,
        &key.to_openssh(LineEnding::LF).unwrap(),
    )
    .unwrap();
    let (_h, mut rx) = connect(conn(srv.port), Some(id), (80, 24), opts(&env)).await;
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
        kind: IdentityKind::File { path },
        ..Default::default()
    };
    let (_h, mut rx) = connect(conn(srv.port), Some(id), (80, 24), opts(&env)).await;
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
        kind: IdentityKind::File { path },
        ..Default::default()
    };
    let (_h, mut rx) = connect(conn(srv.port), Some(id), (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &Script::default(), &mut seen, |_| false).await;
    assert!(!seen.connected);
    assert_eq!(seen.passphrase_prompts, 1);
    assert!(seen.closed.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_host_asks_and_add_on_accept() {
    let srv = start(None, false).await;
    let env = env(srv.port, None);
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(c, None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(conn(port), None, (80, 24), opts(&env)).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(seen.closed.is_some());
    assert!(!seen.connected);
    assert!(started.elapsed() < Duration::from_secs(10));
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
    let (_h, mut rx) = connect(conn(port), None, (80, 24), o).await;
    let mut seen = Seen::default();
    pump(&mut rx, &password_script(), &mut seen, |_| false).await;
    assert!(seen.closed.is_some());
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread")]
async fn server_drop_emits_closed() {
    let srv = start(None, true).await;
    let env = env(srv.port, Some(&srv.host_key));
    let (_h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
    let (_h, mut rx) = connect(c, None, (80, 24), opts(&env)).await;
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
    let (h, mut rx) = connect(conn(srv.port), None, (80, 24), opts(&env)).await;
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
