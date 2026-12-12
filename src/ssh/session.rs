//! One SSH session: TCP connect, host key check, authentication, PTY shell.
//!
//! `connect` spawns the session on the current tokio runtime and returns at
//! once. The UI drives it through `SessionHandle` (input, resize, close) and
//! reacts to `SessionEvent`s (prompts, output, end). Every session ends with
//! exactly one `Closed` event.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::{self, Handle};
use russh::keys::PublicKeyOrCertificate;
use russh::{ChannelMsg, Disconnect};
use rust_i18n::t;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use super::auth::AuthFallback;
use super::known_hosts::{self, HostKeyStatus};
use super::{auth, tcp};
use crate::credentials::Resolved;
use crate::model::{Connection, Settings};

/// What the session reports to the UI.
#[derive(Debug)]
pub enum SessionEvent {
    /// Unknown host key (`status` is `Unknown`): ask the user. `true` trusts the
    /// key, adds it to known_hosts and continues; `false` or a dropped sender
    /// ends the session.
    HostKey {
        #[allow(
            dead_code,
            reason = "always Unknown today; kept for the event's readers"
        )]
        status: HostKeyStatus,
        fingerprint: String,
        reply: oneshot::Sender<bool>,
    },
    /// Host key changed (`Mismatch`) or `Revoked`: show the warning. Nothing can
    /// be answered, the connection is already refused and `Closed` follows.
    HostKeyBlocked {
        status: HostKeyStatus,
        fingerprint: String,
    },
    /// Server password needed. `None` cancels. `reason`: why a key or agent
    /// login fell back to the password.
    NeedPassword {
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
        reason: Option<AuthFallback>,
    },
    /// Passphrase for the private key needed. `None` cancels.
    NeedPassphrase {
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
    },
    /// The login has no user name. `None` cancels.
    NeedUsername {
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
    },
    /// Logged in, shell open.
    Connected,
    /// Bytes from the remote shell (stdout and stderr).
    Output(Vec<u8>),
    /// The session is over; translated reason for the user.
    Closed { reason: String },
}

/// Settings for `connect` that do not belong to the connection itself.
#[derive(Debug, Clone)]
pub struct ConnectOptions {
    /// Limit for the TCP connect and for the SSH handshake (time spent
    /// waiting on the host key prompt does not count).
    pub connect_timeout: Duration,
    /// known_hosts file to check and extend.
    pub known_hosts: PathBuf,
    /// Keep decrypted private keys in memory for later connects
    /// (`Settings::remember_unlocked_keys`, see `key_cache`).
    pub remember_unlocked_keys: bool,
}

impl ConnectOptions {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            connect_timeout: Duration::from_secs(u64::from(settings.connect_timeout_secs.max(1))),
            known_hosts: crate::platform::known_hosts_path(),
            remember_unlocked_keys: settings.remember_unlocked_keys,
        }
    }
}

enum Command {
    Write(Vec<u8>),
    Resize(u16, u16),
    Close,
}

/// Control side of a running session. Cheap to clone; when the last clone is
/// dropped the session disconnects.
#[derive(Debug, Clone)]
pub struct SessionHandle {
    tx: mpsc::UnboundedSender<Command>,
}

impl std::fmt::Debug for Command {
    // Never print input bytes: they can contain typed passwords.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Write(b) => write!(f, "Write({} bytes)", b.len()),
            Self::Resize(c, r) => write!(f, "Resize({c}x{r})"),
            Self::Close => f.write_str("Close"),
        }
    }
}

impl SessionHandle {
    /// Sends input to the remote shell. Ignored before `Connected`.
    pub fn write(&self, bytes: Vec<u8>) {
        let _ = self.tx.send(Command::Write(bytes));
    }

    /// Terminal size changed (columns, rows).
    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.tx.send(Command::Resize(cols, rows));
    }

    /// Ends the session; a `Closed` event follows.
    pub fn close(&self) {
        let _ = self.tx.send(Command::Close);
    }
}

/// Starts a session to `conn` with a PTY of `size` (columns, rows).
/// Must be called inside a tokio runtime; the session runs as a tokio task.
pub async fn connect(
    conn: Connection,
    login: Resolved,
    size: (u16, u16),
    opts: ConnectOptions,
) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
    let (ev_tx, ev_rx) = mpsc::channel(256);
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let reason = run(conn, login, size, opts, &ev_tx, cmd_rx).await;
        let _ = ev_tx.send(SessionEvent::Closed { reason }).await;
    });
    (SessionHandle { tx: cmd_tx }, ev_rx)
}

/// Runs the whole session and returns the reason it ended.
async fn run(
    conn: Connection,
    login: Resolved,
    mut size: (u16, u16),
    opts: ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
    mut cmds: mpsc::UnboundedReceiver<Command>,
) -> String {
    // Connect and log in, while still honouring Close and remembering resizes.
    let established = {
        let setup = establish(&conn, &login, size, &opts, events);
        tokio::pin!(setup);
        loop {
            tokio::select! {
                r = &mut setup => break r,
                cmd = cmds.recv() => match cmd {
                    None | Some(Command::Close) => return t!("ssh.closed.by_user").to_string(),
                    Some(Command::Resize(c, r)) => size = (c, r),
                    // Nothing to type into yet.
                    Some(Command::Write(_)) => {}
                },
            }
        }
    };
    let (handle, mut channel, opened_size, early) = match established {
        Ok(v) => v,
        Err(reason) => return reason,
    };

    if events.send(SessionEvent::Connected).await.is_err() {
        disconnect(&handle).await;
        return t!("ssh.closed.by_user").to_string();
    }
    if !early.is_empty() && events.send(SessionEvent::Output(early)).await.is_err() {
        disconnect(&handle).await;
        return t!("ssh.closed.by_user").to_string();
    }
    if size != opened_size {
        let _ = channel
            .window_change(u32::from(size.0), u32::from(size.1), 0, 0)
            .await;
    }
    if !conn.startup_command.trim().is_empty() {
        let line = format!("{}\n", conn.startup_command.trim_end());
        if let Err(e) = channel.data(line.as_bytes()).await {
            disconnect(&handle).await;
            return lost(&e);
        }
    }

    let reason = loop {
        tokio::select! {
            msg = channel.wait() => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if events.send(SessionEvent::Output(data.to_vec())).await.is_err() {
                        break t!("ssh.closed.by_user").to_string();
                    }
                }
                Some(ChannelMsg::Close) | None => break t!("ssh.closed.remote").to_string(),
                Some(_) => {}
            },
            cmd = cmds.recv() => match cmd {
                Some(Command::Write(bytes)) => {
                    if let Err(e) = channel.data(&bytes[..]).await {
                        break lost(&e);
                    }
                }
                Some(Command::Resize(c, r)) => {
                    let _ = channel.window_change(u32::from(c), u32::from(r), 0, 0).await;
                }
                None | Some(Command::Close) => break t!("ssh.closed.by_user").to_string(),
            },
        }
    };
    disconnect(&handle).await;
    reason
}

async fn disconnect(handle: &Handle<ClientHandler>) {
    let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
}

pub(super) fn lost(e: &russh::Error) -> String {
    t!("ssh.closed.lost", error = e.to_string()).to_string()
}

type Established = (
    Handle<ClientHandler>,
    russh::Channel<client::Msg>,
    (u16, u16),
    // Shell output that arrived before the shell request was confirmed.
    Vec<u8>,
);

/// Key exchange preference: hybrid post-quantum and curve25519 first, then
/// ECDH, then finite-field DH from the cheapest acceptable group up (8192-bit
/// group18 costs ~1 s). Only algorithms from OpenSSH's own default list; no
/// SHA-1 groups. The two markers at the end must stay: `ext-info-c` asks for
/// server-sig-algs, `kex-strict-c` is the Terrapin fix.
pub(super) const KEX_ORDER: &[russh::kex::Name] = &[
    russh::kex::MLKEM768X25519_SHA256,
    russh::kex::CURVE25519,
    russh::kex::CURVE25519_PRE_RFC_8731,
    russh::kex::ECDH_SHA2_NISTP256,
    russh::kex::ECDH_SHA2_NISTP384,
    russh::kex::ECDH_SHA2_NISTP521,
    russh::kex::DH_G14_SHA256,
    russh::kex::DH_G16_SHA512,
    russh::kex::DH_GEX_SHA256,
    russh::kex::DH_G18_SHA512,
    russh::kex::EXTENSION_SUPPORT_AS_CLIENT,
    russh::kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
];

/// TCP connect, handshake with host key check, authentication, PTY + shell.
async fn establish(
    conn: &Connection,
    login: &Resolved,
    size: (u16, u16),
    opts: &ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<Established, String> {
    let host = conn.host.trim();
    let stream =
        match tokio::time::timeout(opts.connect_timeout, tcp::connect(host, conn.port)).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                return Err(t!("ssh.closed.connect_failed", host = host, error = e).to_string());
            }
            Err(_) => return Err(t!("ssh.closed.timeout", host = host).to_string()),
        };
    let _ = stream.set_nodelay(true);

    let stored = known_hosts::stored_algorithms(&opts.known_hosts, host, conn.port);
    let config = Arc::new(client::Config {
        preferred: russh::Preferred {
            key: known_hosts::host_key_order(&stored, &russh::Preferred::DEFAULT.key).into(),
            kex: KEX_ORDER.into(),
            ..Default::default()
        },
        keepalive_interval: (conn.keepalive_secs > 0)
            .then(|| Duration::from_secs(u64::from(conn.keepalive_secs))),
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    });
    let shared = Arc::new(Shared::default());
    let handler = ClientHandler {
        host: host.to_string(),
        port: conn.port,
        known_hosts: opts.known_hosts.clone(),
        events: events.clone(),
        shared: shared.clone(),
    };

    let handshake = client::connect_stream(config, stream, handler);
    tokio::pin!(handshake);
    let result = loop {
        match tokio::time::timeout(opts.connect_timeout, &mut handshake).await {
            Ok(r) => break r,
            // The user is looking at the host key prompt: keep waiting.
            Err(_) if shared.prompting.load(Ordering::SeqCst) => continue,
            Err(_) => return Err(t!("ssh.closed.timeout", host = host).to_string()),
        }
    };
    let mut handle = match result {
        Ok(h) => h,
        Err(e) => {
            let reason = shared.reason.lock().unwrap().take();
            return Err(reason.unwrap_or_else(|| lost(&e)));
        }
    };

    if let Err(reason) = auth::authenticate(
        &mut handle,
        login,
        &format!("{host}:{}", conn.port),
        opts,
        events,
    )
    .await
    {
        disconnect(&handle).await;
        return Err(reason);
    }

    let opened = tokio::time::timeout(opts.connect_timeout, async {
        let mut ch = handle.channel_open_session().await.map_err(|e| lost(&e))?;
        // pty-req and shell go out back to back (as OpenSSH does): one round
        // trip less. Replies come in request order (RFC 4254 5.4), and any
        // Failure closes the session, so the counting below is enough.
        ch.request_pty(
            true,
            "xterm-256color",
            u32::from(size.0),
            u32::from(size.1),
            0,
            0,
            &[],
        )
        .await
        .map_err(|e| lost(&e))?;
        ch.request_shell(true).await.map_err(|e| lost(&e))?;
        let mut early = Vec::new();
        confirmed(&mut ch, &mut early).await?;
        confirmed(&mut ch, &mut early).await?;
        Ok::<_, String>((ch, early))
    })
    .await
    .unwrap_or_else(|_| Err(t!("ssh.closed.timeout", host = host).to_string()));
    match opened {
        Ok((ch, early)) => Ok((handle, ch, size, early)),
        Err(reason) => {
            disconnect(&handle).await;
            Err(reason)
        }
    }
}

/// Cap for output buffered before the shell is confirmed. Legit output
/// (motd, banner) is tiny; a hostile server must not exhaust memory here.
const MAX_EARLY_OUTPUT: usize = 1024 * 1024;

/// Waits for the server's answer to a channel request sent with want_reply.
/// Shell output arriving meanwhile is appended to `early`, not dropped.
async fn confirmed(
    ch: &mut russh::Channel<client::Msg>,
    early: &mut Vec<u8>,
) -> Result<(), String> {
    loop {
        match ch.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure) => return Err(t!("ssh.closed.shell_refused").to_string()),
            Some(ChannelMsg::Close) | None => return Err(t!("ssh.closed.remote").to_string()),
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                if early.len() + data.len() > MAX_EARLY_OUTPUT {
                    return Err(t!("ssh.closed.protocol_error").to_string());
                }
                early.extend_from_slice(&data);
            }
            Some(_) => {}
        }
    }
}

/// State the russh handler shares with `establish`.
#[derive(Default)]
struct Shared {
    /// Why the handshake was refused (host key), for the `Closed` event.
    reason: Mutex<Option<String>>,
    /// A host key prompt is open; the handshake timeout is suspended.
    prompting: AtomicBool,
}

struct ClientHandler {
    host: String,
    port: u16,
    known_hosts: PathBuf,
    events: mpsc::Sender<SessionEvent>,
    shared: Arc<Shared>,
}

impl ClientHandler {
    /// `Ok(())` if the key may be used. Only an `Unknown` key asks the user;
    /// a mismatch, revoked key or host certificate never reaches auth.
    async fn verify(&self, key: &PublicKeyOrCertificate) -> Result<(), String> {
        let key = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key,
            // Host certificates would need CA validation: not supported in v1.
            PublicKeyOrCertificate::Certificate(_) => {
                return Err(t!("ssh.closed.host_cert_unsupported").to_string());
            }
        };
        let fingerprint = known_hosts::fingerprint(key);
        let status = known_hosts::check(&self.known_hosts, &self.host, self.port, key)
            .map_err(|e| t!("ssh.closed.known_hosts_error", error = e).to_string())?;
        match status {
            HostKeyStatus::Known => Ok(()),
            HostKeyStatus::Unknown => {
                let (tx, rx) = oneshot::channel();
                self.shared.prompting.store(true, Ordering::SeqCst);
                let sent = self
                    .events
                    .send(SessionEvent::HostKey {
                        status,
                        fingerprint,
                        reply: tx,
                    })
                    .await
                    .is_ok();
                let accepted = sent && rx.await.unwrap_or(false);
                self.shared.prompting.store(false, Ordering::SeqCst);
                if !accepted {
                    return Err(t!("ssh.closed.host_key_rejected").to_string());
                }
                // Trusted for this session even if saving fails; it asks again next time.
                if let Err(e) = known_hosts::add(&self.known_hosts, &self.host, self.port, key) {
                    eprintln!("could not save host key to known_hosts: {e}");
                }
                Ok(())
            }
            HostKeyStatus::Mismatch { .. } | HostKeyStatus::Revoked { .. } => {
                let reason = if matches!(status, HostKeyStatus::Revoked { .. }) {
                    t!("ssh.closed.host_key_revoked")
                } else {
                    t!("ssh.closed.host_key_mismatch")
                };
                let _ = self
                    .events
                    .send(SessionEvent::HostKeyBlocked {
                        status,
                        fingerprint,
                    })
                    .await;
                Err(reason.to_string())
            }
        }
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        match self.verify(server_public_key).await {
            Ok(()) => Ok(true),
            Err(reason) => {
                *self.shared.reason.lock().unwrap() = Some(reason);
                Ok(false)
            }
        }
    }
}
