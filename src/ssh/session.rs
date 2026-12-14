//! One SSH session: TCP connect, host key check, authentication, PTY shell.
//!
//! `connect` spawns the session on the current tokio runtime and returns at
//! once. The UI drives it through `SessionHandle` (input, resize, close) and
//! reacts to `SessionEvent`s (prompts, output, end). Every session ends with
//! exactly one `Closed` event.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use russh::client::{self, Handle};
use russh::keys::PublicKeyOrCertificate;
use russh::{ChannelMsg, Disconnect};
use rust_i18n::t;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use super::agent_forward::AgentForward;
use super::auth::AuthFallback;
use super::error::{ConnectError, ErrorKind, duration_text};
use super::forward::{self, Remote};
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
    /// The next hop of a jump host chain starts (only sent when the
    /// connection has jump hosts, once per hop, the target last). Prompts
    /// up to the next `HopStarted` belong to this hop. `host`: `host:port`,
    /// `user`: its configured user name (empty: asked).
    HopStarted { host: String, user: String },
    /// Logged in, shell open.
    Connected,
    /// A port forward could not start; the session goes on.
    ForwardFailed { reason: ConnectError },
    /// Bytes from the remote shell (stdout and stderr).
    Output(Vec<u8>),
    /// The session is over; why, for the user.
    Closed { reason: ConnectError },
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
    /// `Settings::allow_network_key_paths`.
    pub allow_network_key_paths: bool,
    /// Agent that forwarded agent channels go to: `None` = the OpenSSH
    /// pipe, then Pageant; `Some` = only this named pipe (tests).
    pub agent_pipe: Option<String>,
}

impl ConnectOptions {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            connect_timeout: Duration::from_secs(u64::from(settings.connect_timeout_secs.max(1))),
            known_hosts: crate::platform::known_hosts_path(),
            remember_unlocked_keys: settings.remember_unlocked_keys,
            allow_network_key_paths: settings.allow_network_key_paths,
            agent_pipe: None,
        }
    }
}

pub(crate) enum Command {
    Write(Vec<u8>),
    Resize(u16, u16),
    Exec(String, oneshot::Sender<Result<String, ExecError>>),
    /// Like `Exec`, with bytes for the command's stdin (then EOF).
    ExecInput(String, Vec<u8>, oneshot::Sender<Result<String, ExecError>>),
    Sftp(oneshot::Sender<Result<SftpChannel, ExecError>>),
    Close,
}

/// Byte stream of an SFTP subsystem channel (see [`SessionHandle::sftp`]).
pub type SftpChannel = russh::ChannelStream<client::Msg>;

/// Why a one-off command (`SessionHandle::exec`) gave no output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecError {
    /// The session is not (or no longer) connected.
    NotConnected,
    /// The server refused the extra channel or the exec request.
    Refused,
    /// No answer within [`EXEC_TIMEOUT`].
    Timeout,
    /// The command failed: exit status and the first line of its stderr.
    Exit(u32, String),
}

/// Limit for one `exec` (channel open, run, output).
pub const EXEC_TIMEOUT: Duration = Duration::from_secs(15);
/// Output of one `exec` beyond this is dropped.
const MAX_EXEC_OUTPUT: usize = 256 * 1024;

/// SSH channel receive window (see `log_in`).
const SSH_WINDOW: u32 = 8 * 1024 * 1024;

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
            Self::Exec(..) => f.write_str("Exec"),
            Self::ExecInput(..) => f.write_str("ExecInput"),
            Self::Sftp(_) => f.write_str("Sftp"),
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

    /// Runs `command` on an extra channel of this connection (no PTY, no
    /// new login) and returns its stdout. Several can run at once; the
    /// terminal channel is not touched.
    pub fn exec(&self, command: String) -> oneshot::Receiver<Result<String, ExecError>> {
        let (tx, rx) = oneshot::channel();
        if let Err(mpsc::error::SendError(Command::Exec(_, tx))) =
            self.tx.send(Command::Exec(command, tx))
        {
            let _ = tx.send(Err(ExecError::NotConnected));
        }
        rx
    }

    /// [`exec`](Self::exec) with `input` sent to the command's stdin,
    /// followed by EOF. For data that must not be part of the command line.
    pub fn exec_input(
        &self,
        command: String,
        input: Vec<u8>,
    ) -> oneshot::Receiver<Result<String, ExecError>> {
        let (tx, rx) = oneshot::channel();
        if let Err(mpsc::error::SendError(Command::ExecInput(_, _, tx))) =
            self.tx.send(Command::ExecInput(command, input, tx))
        {
            let _ = tx.send(Err(ExecError::NotConnected));
        }
        rx
    }

    /// Opens an SFTP subsystem channel on this connection (no new login,
    /// the terminal is not touched). `crate::transfer::sftp` speaks the
    /// protocol on the returned stream.
    pub fn sftp(&self) -> oneshot::Receiver<Result<SftpChannel, ExecError>> {
        let (tx, rx) = oneshot::channel();
        if let Err(mpsc::error::SendError(Command::Sftp(tx))) = self.tx.send(Command::Sftp(tx)) {
            let _ = tx.send(Err(ExecError::NotConnected));
        }
        rx
    }

    /// Ends the session; a `Closed` event follows.
    pub fn close(&self) {
        let _ = self.tx.send(Command::Close);
    }
}

/// A jump host on the way to the target: its connection and login.
#[derive(Debug, Clone)]
pub struct Hop {
    pub conn: Connection,
    pub login: Resolved,
}

/// Starts a session to `conn` with a PTY of `size` (columns, rows).
/// Must be called inside a tokio runtime; the session runs as a tokio task.
#[allow(dead_code, reason = "the app always goes through connect_via")]
pub async fn connect(
    conn: Connection,
    login: Resolved,
    size: (u16, u16),
    opts: ConnectOptions,
) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
    connect_via(Vec::new(), conn, login, size, opts).await
}

/// Like [`connect`], tunnelled through `jumps` (the one connected to
/// directly first). Every hop gets its own host key check and login.
pub async fn connect_via(
    jumps: Vec<Hop>,
    conn: Connection,
    login: Resolved,
    size: (u16, u16),
    opts: ConnectOptions,
) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
    let (ev_tx, ev_rx) = mpsc::channel(256);
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let (host, port) = (conn.host.trim().to_string(), conn.port);
        let mut reason = run(jumps, conn, login, size, opts, &ev_tx, cmd_rx).await;
        if reason.is_failure() {
            reason = finish(reason, &host, port);
        }
        let _ = ev_tx.send(SessionEvent::Closed { reason }).await;
    });
    (SessionHandle { tx: cmd_tx }, ev_rx)
}

/// A handle whose commands go to `rx` instead of an SSH session (local
/// shells on a ConPTY, see `crate::local::pty`).
pub(crate) fn custom_handle() -> (SessionHandle, mpsc::UnboundedReceiver<Command>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (SessionHandle { tx }, rx)
}

/// A session that cannot start (`reason`: e.g. a jump host cycle). Its
/// only event is `Closed`; needs no runtime.
pub fn failed(
    reason: ConnectError,
    host: &str,
    port: u16,
) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
    let (ev_tx, ev_rx) = mpsc::channel(1);
    let (cmd_tx, _) = mpsc::unbounded_channel();
    let reason = finish(reason, host.trim(), port);
    let _ = ev_tx.try_send(SessionEvent::Closed { reason });
    (SessionHandle { tx: cmd_tx }, ev_rx)
}

/// Target and Rift version in the details of a failure.
fn finish(reason: ConnectError, host: &str, port: u16) -> ConnectError {
    with_target(reason, host, port).detail(t!("ssh.detail.rift"), env!("CARGO_PKG_VERSION"))
}

/// Puts host name and port first unless the details already name the host.
fn with_target(e: ConnectError, host: &str, port: u16) -> ConnectError {
    let named = [t!("ssh.detail.host"), t!("ssh.detail.host_name")];
    if e.details.iter().any(|(l, _)| named.iter().any(|n| n == l)) {
        return e;
    }
    e.context(t!("ssh.detail.port"), port)
        .context(t!("ssh.detail.host_name"), host)
}

/// Runs the whole session and returns the reason it ended.
async fn run(
    jumps: Vec<Hop>,
    conn: Connection,
    login: Resolved,
    mut size: (u16, u16),
    opts: ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
    mut cmds: mpsc::UnboundedReceiver<Command>,
) -> ConnectError {
    // Remote forwards the target's server accepted (filled by `forward::run`).
    let remote = Arc::new(Remote::default());
    // SFTP connections: login only, no PTY, shell, forwards or agent.
    let files_only = conn.protocol.is_sftp();
    // Agent forwarding, only when the user turned it on (target only).
    let agent = (conn.forward_agent && !files_only)
        .then(|| AgentForward::new(opts.agent_pipe.clone(), events.clone()));
    // Connect and log in, while still honouring Close and remembering resizes.
    let established = {
        let setup = establish(&jumps, &conn, &login, size, &opts, events, &remote, &agent);
        tokio::pin!(setup);
        loop {
            tokio::select! {
                r = &mut setup => break r,
                cmd = cmds.recv() => match cmd {
                    None | Some(Command::Close) => return ConnectError::by_user(),
                    Some(Command::Resize(c, r)) => size = (c, r),
                    // Nothing to type into yet.
                    Some(Command::Write(_)) => {}
                    Some(Command::Exec(_, reply)) | Some(Command::ExecInput(_, _, reply)) => {
                        let _ = reply.send(Err(ExecError::NotConnected));
                    }
                    Some(Command::Sftp(reply)) => {
                        let _ = reply.send(Err(ExecError::NotConnected));
                    }
                },
            }
        }
    };
    let (handle, mut channel, opened_size, early, chain) = match established {
        Ok(v) => v,
        Err(reason) => return reason,
    };
    // Shared with running `exec` tasks and the forwards.
    let handle = Arc::new(handle);
    let hang_up = async |handle: &Handle<ClientHandler>| {
        disconnect(handle).await;
        for jump in chain.iter().rev() {
            disconnect(jump).await;
        }
    };

    if events.send(SessionEvent::Connected).await.is_err() {
        hang_up(&handle).await;
        return ConnectError::by_user();
    }
    if !early.is_empty() && events.send(SessionEvent::Output(early)).await.is_err() {
        hang_up(&handle).await;
        return ConnectError::by_user();
    }
    // Aborted when the session ends: closes every listener and connection.
    let forwards = (!conn.forwards.is_empty() && !files_only).then(|| {
        AbortOnDrop(tokio::spawn(forward::run(
            handle.clone(),
            conn.forwards.clone(),
            remote.clone(),
            events.clone(),
            opts.connect_timeout,
        )))
    });
    // Aborted with the session, so a late notice never follows `Closed`.
    let _agent_probe = agent.clone().map(|a| AbortOnDrop(tokio::spawn(a.probe())));
    if let Some(channel) = &channel {
        if size != opened_size {
            let _ = channel
                .window_change(u32::from(size.0), u32::from(size.1), 0, 0)
                .await;
        }
        if !conn.startup_command.trim().is_empty() {
            let line = format!("{}\n", conn.startup_command.trim_end());
            if let Err(e) = channel.data(line.as_bytes()).await {
                drop(forwards);
                hang_up(&handle).await;
                return ConnectError::lost(&e);
            }
        }
    }

    let since = Instant::now();
    let mut exit_status = None;
    // Without a shell channel nothing reports a dropped connection: look.
    let mut alive = tokio::time::interval(LIVENESS_CHECK);
    let reason = loop {
        tokio::select! {
            _ = alive.tick(), if channel.is_none() => {
                if handle.is_closed() {
                    break ConnectError::new(ErrorKind::ConnectionLost, t!("ssh.err.lost"))
                        .hint(t!("ssh.hint.lost"))
                        .detail(t!("ssh.detail.connected_for"), duration_text(since.elapsed()));
                }
            }
            msg = shell_msg(&mut channel) => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if events.send(SessionEvent::Output(data.to_vec())).await.is_err() {
                        break ConnectError::by_user();
                    }
                }
                Some(ChannelMsg::ExitStatus { exit_status: s }) => exit_status = Some(s),
                Some(ChannelMsg::Close) => {
                    let e = ConnectError::new(ErrorKind::ClosedByServer, t!("ssh.err.closed_by_server"));
                    break match exit_status {
                        Some(s) => e.detail(t!("ssh.detail.exit_status"), s),
                        None => e,
                    }
                    .detail(t!("ssh.detail.connected_for"), duration_text(since.elapsed()));
                }
                // The connection ended without the channel being closed.
                None => {
                    break ConnectError::new(ErrorKind::ConnectionLost, t!("ssh.err.lost"))
                        .hint(t!("ssh.hint.lost"))
                        .detail(t!("ssh.detail.error"), t!("ssh.detail.no_close"))
                        .detail(t!("ssh.detail.connected_for"), duration_text(since.elapsed()));
                }
                Some(_) => {}
            },
            cmd = cmds.recv() => match cmd {
                Some(Command::Write(bytes)) => {
                    let Some(channel) = &channel else { continue };
                    if let Err(e) = channel.data(&bytes[..]).await {
                        break ConnectError::lost(&e)
                            .detail(t!("ssh.detail.connected_for"), duration_text(since.elapsed()));
                    }
                }
                Some(Command::Resize(c, r)) => {
                    if let Some(channel) = &channel {
                        let _ = channel.window_change(u32::from(c), u32::from(r), 0, 0).await;
                    }
                }
                Some(Command::Exec(command, reply)) => {
                    let handle = handle.clone();
                    tokio::spawn(async move {
                        let _ = reply.send(exec_once(&handle, command, Vec::new()).await);
                    });
                }
                Some(Command::ExecInput(command, input, reply)) => {
                    let handle = handle.clone();
                    tokio::spawn(async move {
                        let _ = reply.send(exec_once(&handle, command, input).await);
                    });
                }
                Some(Command::Sftp(reply)) => {
                    let handle = handle.clone();
                    tokio::spawn(async move {
                        let _ = reply.send(open_sftp(&handle).await);
                    });
                }
                None | Some(Command::Close) => break ConnectError::by_user(),
            },
        }
    };
    drop(forwards);
    hang_up(&handle).await;
    reason
}

/// How often a files-only session checks that its connection still lives.
const LIVENESS_CHECK: Duration = Duration::from_secs(1);

/// Next message of the shell channel; never resolves without one.
async fn shell_msg(channel: &mut Option<russh::Channel<client::Msg>>) -> Option<ChannelMsg> {
    match channel {
        Some(ch) => ch.wait().await,
        None => std::future::pending().await,
    }
}

/// Aborts a task when dropped.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn disconnect(handle: &Handle<ClientHandler>) {
    let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
}

/// Opens a session channel, runs `command` (with `input` on stdin, if any)
/// and collects its stdout.
async fn exec_once(
    handle: &Handle<ClientHandler>,
    command: String,
    input: Vec<u8>,
) -> Result<String, ExecError> {
    let mut ch = match tokio::time::timeout(EXEC_TIMEOUT, handle.channel_open_session()).await {
        Ok(Ok(ch)) => ch,
        Ok(Err(_)) if handle.is_closed() => return Err(ExecError::NotConnected),
        Ok(Err(_)) => return Err(ExecError::Refused),
        Err(_) => return Err(ExecError::Timeout),
    };
    let result = tokio::time::timeout(EXEC_TIMEOUT, run_exec(&mut ch, command, &input))
        .await
        .unwrap_or(Err(ExecError::Timeout));
    let _ = ch.close().await;
    result
}

/// Opens a session channel and starts the `sftp` subsystem on it.
async fn open_sftp(handle: &Handle<ClientHandler>) -> Result<SftpChannel, ExecError> {
    let mut ch = match tokio::time::timeout(EXEC_TIMEOUT, handle.channel_open_session()).await {
        Ok(Ok(ch)) => ch,
        Ok(Err(_)) if handle.is_closed() => return Err(ExecError::NotConnected),
        Ok(Err(_)) => return Err(ExecError::Refused),
        Err(_) => return Err(ExecError::Timeout),
    };
    let started = tokio::time::timeout(EXEC_TIMEOUT, async {
        ch.request_subsystem(true, "sftp")
            .await
            .map_err(|_| ExecError::Refused)?;
        loop {
            match ch.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Failure) | Some(ChannelMsg::Close) | None => {
                    return Err(ExecError::Refused);
                }
                Some(_) => {}
            }
        }
    })
    .await
    .unwrap_or(Err(ExecError::Timeout));
    match started {
        Ok(()) => Ok(ch.into_stream()),
        Err(e) => {
            let _ = ch.close().await;
            Err(e)
        }
    }
}

async fn run_exec(
    ch: &mut russh::Channel<client::Msg>,
    command: String,
    input: &[u8],
) -> Result<String, ExecError> {
    ch.exec(true, command)
        .await
        .map_err(|_| ExecError::Refused)?;
    if !input.is_empty() {
        ch.data(input).await.map_err(|_| ExecError::Refused)?;
        ch.eof().await.map_err(|_| ExecError::Refused)?;
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut status = None;
    loop {
        match ch.wait().await {
            Some(ChannelMsg::Data { data }) => {
                let room = MAX_EXEC_OUTPUT.saturating_sub(out.len());
                out.extend_from_slice(&data[..data.len().min(room)]);
            }
            Some(ChannelMsg::ExtendedData { data, .. }) => {
                let room = 4096usize.saturating_sub(err.len());
                err.extend_from_slice(&data[..data.len().min(room)]);
            }
            Some(ChannelMsg::ExitStatus { exit_status }) => status = Some(exit_status),
            Some(ChannelMsg::Failure) => return Err(ExecError::Refused),
            Some(ChannelMsg::Close) | None => break,
            Some(_) => {}
        }
    }
    match status {
        Some(s) if s != 0 && out.iter().all(u8::is_ascii_whitespace) => {
            let err = String::from_utf8_lossy(&err);
            let line = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            Err(ExecError::Exit(s, line.trim().chars().take(200).collect()))
        }
        _ => Ok(String::from_utf8_lossy(&out).into_owned()),
    }
}

type Established = (
    Handle<ClientHandler>,
    // The shell; `None` for a files-only (SFTP) session.
    Option<russh::Channel<client::Msg>>,
    (u16, u16),
    // Shell output that arrived before the shell request was confirmed.
    Vec<u8>,
    // Jump host sessions the target is tunnelled through, first hop first.
    Vec<Handle<ClientHandler>>,
);

/// A byte stream an SSH session runs on: TCP or a tunnel through a jump host.
trait Io: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Io for T {}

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

/// Every hop in turn (TCP to the first, then a tunnel through the one
/// before), each with its own host key check and login; then PTY + shell
/// on the target. `agent`: forward the agent to the target (never to a
/// jump host).
#[allow(clippy::too_many_arguments)]
async fn establish(
    jumps: &[Hop],
    conn: &Connection,
    login: &Resolved,
    size: (u16, u16),
    opts: &ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
    remote: &Arc<Remote>,
    agent: &Option<Arc<AgentForward>>,
) -> Result<Established, ConnectError> {
    let hops = jumps
        .iter()
        .map(|h| (&h.conn, &h.login))
        .chain(std::iter::once((conn, login)));
    let mut chain: Vec<Handle<ClientHandler>> = Vec::new();
    let mut server = Vec::new();
    for (i, (hop, hop_login)) in hops.enumerate() {
        let last = i == jumps.len();
        let (host, port) = (hop.host.trim(), hop.port);
        if !jumps.is_empty() {
            let _ = events
                .send(SessionEvent::HopStarted {
                    host: format!("{host}:{port}"),
                    user: hop_login.login.username.trim().to_string(),
                })
                .await;
        }
        let stream: Result<Box<dyn Io>, ConnectError> = match chain.last() {
            None => match tcp::connect(host, port, opts.connect_timeout).await {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    Ok(Box::new(s))
                }
                Err(f) => Err(ConnectError::from_tcp(f, host, port, opts.connect_timeout)),
            },
            Some(via) => tunnel(via, &jumps[i - 1].conn, host, port, opts)
                .await
                .map(|s| Box::new(s) as Box<dyn Io>),
        };
        // The target's handler serves remote forwards; a jump host has none.
        let forwards = if last {
            remote.clone()
        } else {
            Arc::new(Remote::default())
        };
        // Jump hosts only relay; they never see the agent.
        let hop_agent = if last { agent.clone() } else { None };
        let result = match stream {
            Ok(stream) => log_in(stream, hop, hop_login, opts, events, forwards, hop_agent).await,
            Err(e) => Err(e),
        };
        match result {
            Ok((handle, banner)) => {
                chain.push(handle);
                server = banner;
            }
            Err(e) => {
                for h in chain.iter().rev() {
                    disconnect(h).await;
                }
                return Err(if last {
                    e
                } else {
                    e.context(t!("jump.detail.jump_host"), format!("{host}:{port}"))
                });
            }
        }
    }
    let handle = chain.pop().expect("the target is always a hop");
    if conn.protocol.is_sftp() {
        // Files only: SFTP channels are opened on demand, no shell.
        return Ok((handle, None, size, Vec::new(), chain));
    }
    let hang_up = async |handle: &Handle<ClientHandler>| {
        disconnect(handle).await;
        for jump in chain.iter().rev() {
            disconnect(jump).await;
        }
    };

    // Which request a refusal or timeout belongs to.
    const STEPS: [&str; 3] = ["session", "pty-req", "shell"];
    let step = std::sync::atomic::AtomicUsize::new(0);
    let opened = tokio::time::timeout(opts.connect_timeout, async {
        let mut ch = handle.channel_open_session().await.map_err(|e| {
            ConnectError::new(ErrorKind::ShellRefused, t!("ssh.err.shell_refused"))
                .hint(t!("ssh.hint.shell_refused"))
                .detail(t!("ssh.detail.request"), "session")
                .detail(t!("ssh.detail.error"), e)
        })?;
        step.store(1, Ordering::Relaxed);
        // Before pty-req, without a reply, as OpenSSH does.
        if agent.is_some() {
            ch.agent_forward(false)
                .await
                .map_err(|e| ConnectError::lost(&e))?;
        }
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
        .map_err(|e| ConnectError::lost(&e))?;
        ch.request_shell(true)
            .await
            .map_err(|e| ConnectError::lost(&e))?;
        let mut early = Vec::new();
        confirmed(&mut ch, &mut early, "pty-req").await?;
        step.store(2, Ordering::Relaxed);
        confirmed(&mut ch, &mut early, "shell").await?;
        Ok::<_, ConnectError>((ch, early))
    })
    .await
    .unwrap_or_else(|_| {
        Err(
            ConnectError::new(ErrorKind::ShellTimeout, t!("ssh.err.shell_timeout"))
                .hint(t!("ssh.hint.shell_timeout"))
                .detail(
                    t!("ssh.detail.request"),
                    STEPS[step.load(Ordering::Relaxed)],
                )
                .detail(
                    t!("ssh.detail.timeout"),
                    format!("{} s", opts.connect_timeout.as_secs()),
                ),
        )
    });
    match opened {
        Ok((ch, early)) => Ok((handle, Some(ch), size, early, chain)),
        Err(reason) => {
            hang_up(&handle).await;
            Err(reason.with_server(&server))
        }
    }
}

/// A `direct-tcpip` channel from jump host `via` (connection `via_conn`)
/// to `host:port`, as a stream for the next hop's SSH session.
async fn tunnel(
    via: &Handle<ClientHandler>,
    via_conn: &Connection,
    host: &str,
    port: u16,
    opts: &ConnectOptions,
) -> Result<russh::ChannelStream<client::Msg>, ConnectError> {
    let jump = format!("{}:{}", via_conn.host.trim(), via_conn.port);
    let fail = || {
        ConnectError::new(
            ErrorKind::JumpTunnel,
            t!("jump.err.tunnel", jump = jump, host = host, port = port),
        )
        .hint(t!("jump.hint.tunnel"))
        .detail(t!("jump.detail.jump_host"), &jump)
        .detail(t!("ssh.detail.host_name"), host)
        .detail(t!("ssh.detail.port"), port)
    };
    let open = via.channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0);
    match tokio::time::timeout(opts.connect_timeout, open).await {
        Ok(Ok(ch)) => Ok(ch.into_stream()),
        Ok(Err(e)) => Err(fail().detail(t!("ssh.detail.error"), e)),
        Err(_) => Err(fail().detail(
            t!("ssh.detail.timeout"),
            format!("{} s", opts.connect_timeout.as_secs()),
        )),
    }
}

/// Handshake with host key check and login of one hop on `stream`.
/// Returns the session and the server's first bytes (version line).
async fn log_in(
    stream: Box<dyn Io>,
    conn: &Connection,
    login: &Resolved,
    opts: &ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
    remote: Arc<Remote>,
    agent: Option<Arc<AgentForward>>,
) -> Result<(Handle<ClientHandler>, Vec<u8>), ConnectError> {
    let host = conn.host.trim();
    let port = conn.port;
    let (stream, banner) = tcp::Recorded::new(stream);
    let banner = move || banner.lock().unwrap_or_else(|e| e.into_inner()).clone();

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
        // Receive window per channel: how much the server may send before
        // we acknowledge it, so downloads run at most window / round trip.
        // russh's 2 MiB caps an SFTP download at ~65 MiB/s on a 30 ms link.
        window_size: SSH_WINDOW,
        ..Default::default()
    });
    let shared = Arc::new(Shared::default());
    let handler = ClientHandler {
        host: host.to_string(),
        port: conn.port,
        known_hosts: opts.known_hosts.clone(),
        events: events.clone(),
        shared: shared.clone(),
        remote,
        agent: agent.clone(),
    };

    let handshake = client::connect_stream(config, stream, handler);
    tokio::pin!(handshake);
    let result = loop {
        match tokio::time::timeout(opts.connect_timeout, &mut handshake).await {
            Ok(r) => break r,
            // The user is looking at the host key prompt: keep waiting.
            Err(_) if shared.prompting.load(Ordering::SeqCst) => continue,
            Err(_) => {
                return Err(ConnectError::handshake(
                    None,
                    &banner(),
                    host,
                    port,
                    opts.connect_timeout,
                ));
            }
        }
    };
    let mut handle = match result {
        Ok(h) => h,
        Err(e) => {
            let reason = shared.reason.lock().unwrap().take();
            return Err(reason.unwrap_or_else(|| {
                ConnectError::handshake(Some(&e), &banner(), host, port, opts.connect_timeout)
            }));
        }
    };
    let server = banner();
    if let Some(agent) = &agent {
        agent.bind(handle.agent_session_binding());
    }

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
        return Err(reason.with_server(&server));
    }
    Ok((handle, server))
}

/// Cap for output buffered before the shell is confirmed. Legit output
/// (motd, banner) is tiny; a hostile server must not exhaust memory here.
const MAX_EARLY_OUTPUT: usize = 1024 * 1024;

/// Waits for the server's answer to a channel request sent with want_reply.
/// Shell output arriving meanwhile is appended to `early`, not dropped.
/// `request`: its name (`pty-req`, `shell`), for the error details.
async fn confirmed(
    ch: &mut russh::Channel<client::Msg>,
    early: &mut Vec<u8>,
    request: &str,
) -> Result<(), ConnectError> {
    loop {
        match ch.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure) => {
                return Err(ConnectError::new(
                    ErrorKind::ShellRefused,
                    t!("ssh.err.shell_refused"),
                )
                .hint(t!("ssh.hint.shell_refused"))
                .detail(t!("ssh.detail.request"), request));
            }
            Some(ChannelMsg::Close) | None => {
                return Err(
                    ConnectError::new(ErrorKind::ShellRefused, t!("ssh.err.shell_closed"))
                        .hint(t!("ssh.hint.shell_refused"))
                        .detail(t!("ssh.detail.request"), request),
                );
            }
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                if early.len() + data.len() > MAX_EARLY_OUTPUT {
                    return Err(ConnectError::new(
                        ErrorKind::TooMuchEarlyOutput,
                        t!("ssh.err.early_output"),
                    )
                    .hint(t!("ssh.hint.early_output"))
                    .detail(t!("ssh.detail.request"), request)
                    .detail(t!("ssh.detail.limit"), "1 MiB"));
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
    reason: Mutex<Option<ConnectError>>,
    /// A host key prompt is open; the handshake timeout is suspended.
    prompting: AtomicBool,
}

struct ClientHandler {
    host: String,
    port: u16,
    known_hosts: PathBuf,
    events: mpsc::Sender<SessionEvent>,
    shared: Arc<Shared>,
    /// Remote forwards of this session (empty for a jump host).
    remote: Arc<Remote>,
    /// Agent forwarding; `None` (off, or a jump host) refuses agent channels.
    agent: Option<Arc<AgentForward>>,
}

impl ClientHandler {
    /// `Ok(())` if the key may be used. Only an `Unknown` key asks the user;
    /// a mismatch, revoked key or host certificate never reaches auth.
    async fn verify(&self, key: &PublicKeyOrCertificate) -> Result<(), ConnectError> {
        let file = || self.known_hosts.display().to_string();
        let key = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key,
            // Host certificates would need CA validation: not supported in v1.
            PublicKeyOrCertificate::Certificate(_) => {
                return Err(ConnectError::new(
                    ErrorKind::HostCertUnsupported,
                    t!("ssh.err.host_cert_unsupported"),
                )
                .hint(t!("ssh.hint.host_cert_unsupported")));
            }
        };
        let fingerprint = known_hosts::fingerprint(key);
        let status =
            known_hosts::check(&self.known_hosts, &self.host, self.port, key).map_err(|e| {
                ConnectError::new(ErrorKind::KnownHostsError, t!("ssh.err.known_hosts"))
                    .hint(t!("ssh.hint.known_hosts"))
                    .detail(t!("ssh.detail.known_hosts"), file())
                    .detail(t!("ssh.detail.error"), e)
            })?;
        match status {
            HostKeyStatus::Known => Ok(()),
            HostKeyStatus::Unknown => {
                let (tx, rx) = oneshot::channel();
                self.shared.prompting.store(true, Ordering::SeqCst);
                let sent = self
                    .events
                    .send(SessionEvent::HostKey {
                        status,
                        fingerprint: fingerprint.clone(),
                        reply: tx,
                    })
                    .await
                    .is_ok();
                let accepted = sent && rx.await.unwrap_or(false);
                self.shared.prompting.store(false, Ordering::SeqCst);
                if !accepted {
                    return Err(ConnectError::new(
                        ErrorKind::HostKeyRejected,
                        t!("ssh.err.host_key_rejected"),
                    )
                    .detail(t!("ssh.detail.offered_key"), fingerprint));
                }
                // Trusted for this session even if saving fails; it asks again next time.
                if let Err(e) = known_hosts::add(&self.known_hosts, &self.host, self.port, key) {
                    eprintln!("could not save host key to known_hosts: {e}");
                }
                Ok(())
            }
            HostKeyStatus::Mismatch { .. } | HostKeyStatus::Revoked { .. } => {
                let mut reason = if let HostKeyStatus::Mismatch { stored } = &status {
                    let (label, value) = crate::ui::dialogs::stored_key_text(stored);
                    ConnectError::new(ErrorKind::HostKeyChanged, t!("ssh.err.host_key_changed"))
                        .hint(t!("ssh.hint.host_key_changed"))
                        .detail(t!("ssh.detail.offered_key"), &fingerprint)
                        .detail(label, value)
                } else {
                    ConnectError::new(ErrorKind::HostKeyRevoked, t!("ssh.err.host_key_revoked"))
                        .hint(t!("ssh.hint.host_key_revoked"))
                        .detail(t!("ssh.detail.offered_key"), &fingerprint)
                };
                reason = reason
                    .detail(t!("ssh.detail.key_type"), key.algorithm().as_str())
                    .detail(t!("ssh.detail.known_hosts"), file());
                let lines = known_hosts::lines_for(&self.known_hosts, &self.host, self.port);
                if !lines.is_empty() {
                    let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
                    reason = reason.detail(t!("ssh.detail.lines"), lines.join(", "));
                }
                let _ = self
                    .events
                    .send(SessionEvent::HostKeyBlocked {
                        status,
                        fingerprint,
                    })
                    .await;
                Err(reason)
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

    /// A connection to one of our remote forwards: only ports this session
    /// asked for are accepted (dropping `reply` refuses the channel).
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if let Some((host, port)) = self.remote.destination(connected_port) {
            reply.accept().await;
            tokio::spawn(forward::serve_remote(channel, host, port));
        }
        Ok(())
    }

    /// The server wants the agent. russh accepts by default; here only a
    /// session with forwarding on does (dropping `reply` refuses).
    async fn server_channel_open_agent_forward(
        &mut self,
        channel: russh::Channel<client::Msg>,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if let Some(agent) = &self.agent {
            agent.clone().serve(channel, reply);
        }
        Ok(())
    }
}
