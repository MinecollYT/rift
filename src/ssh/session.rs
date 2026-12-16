//! One SSH session: TCP connect, host key check, authentication, PTY shell.
//!
//! [`connect_via`] spawns the session on the current tokio runtime and returns
//! at once. The UI drives it through [`SessionHandle`] (input, resize, close)
//! and reacts to [`SessionEvent`]s (prompts, output, end). Every session ends
//! with exactly one `Closed` event.
//!
//! The session task (`run`) has two phases:
//!
//! 1. `establish` connects through all jump hosts to the target. For every hop
//!    `log_in` does the SSH handshake, in which russh calls `ClientHandler`
//!    back to check the host key, and then the login (`auth`). On the target
//!    `open_shell` requests the terminal.
//! 2. `serve` passes shell output to the UI and input to the server until one
//!    side ends the session. Port forwards, one-off commands and SFTP run next
//!    to it as tasks of their own, on extra channels of the same connection.
//!
//! An SFTP connection is a session without a shell: it only logs in and then
//! waits for the file panel to open channels.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use russh::client::{self, Handle};
use russh::keys::PublicKeyOrCertificate;
use russh::keys::ssh_key::PublicKey;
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
        /// SHA256 fingerprint of the offered key, as OpenSSH prints it.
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
    /// The options the app connects with: everything from `settings`, and the
    /// user's own known_hosts file. A timeout of 0 s counts as 1 s.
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

/// What a [`SessionHandle`] asks its session to do. The same commands drive
/// the local shells (see [`custom_handle`]).
pub(crate) enum Command {
    /// Input for the shell.
    Write(Vec<u8>),
    /// New terminal size in columns and rows.
    Resize(u16, u16),
    /// Run a command on a channel of its own and answer with its stdout.
    Exec(String, oneshot::Sender<Result<String, ExecError>>),
    /// Like `Exec`, with bytes for the command's stdin (then EOF).
    ExecInput(String, Vec<u8>, oneshot::Sender<Result<String, ExecError>>),
    /// Open an SFTP subsystem channel.
    Sftp(oneshot::Sender<Result<SftpChannel, ExecError>>),
    /// End the session.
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

/// Limit for one `exec`: once for opening the channel and once more for the
/// command with its output. Also limits the start of SFTP.
pub const EXEC_TIMEOUT: Duration = Duration::from_secs(15);
/// Output of one `exec` beyond this many bytes is dropped.
const MAX_EXEC_OUTPUT: usize = 256 * 1024;
/// Bytes of stderr kept from one `exec`; only its first line is shown.
const MAX_EXEC_STDERR: usize = 4096;
/// Longest stderr line passed on to the user, in characters.
const MAX_STDERR_LINE: usize = 200;

/// Receive window of every SSH channel: how many bytes the server may send
/// before we acknowledge them, so a download runs at most at window / round
/// trip. russh's default of 2 MiB caps an SFTP download at ~65 MiB/s on a
/// 30 ms link.
const SSH_WINDOW: u32 = 8 * 1024 * 1024;

/// Unanswered keepalives after which russh gives the connection up.
const KEEPALIVE_MAX: usize = 3;

/// Events waiting for the UI. When it falls behind, the session stops reading
/// from the server until there is room again, instead of piling up output.
const EVENT_QUEUE: usize = 256;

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
    let (ev_tx, ev_rx) = mpsc::channel(EVENT_QUEUE);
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

/// Runs the whole session and returns the reason it ended. `size` is the
/// terminal size in columns and rows when the tab was opened.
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
    let opened_size = size;
    let established = {
        let setup = establish(&jumps, &conn, &login, size, &opts, events, &remote, &agent);
        tokio::pin!(setup);
        loop {
            tokio::select! {
                r = &mut setup => break r,
                cmd = cmds.recv() => match cmd {
                    // Dropping `setup` closes whatever it had opened.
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
    let Established {
        target,
        mut shell,
        early,
        jumps: chain,
    } = match established {
        Ok(v) => v,
        Err(reason) => return reason,
    };
    // Shared with running `exec` tasks and the forwards.
    let handle = Arc::new(target);

    // A closed event channel means the tab is gone: nobody to connect for.
    if events.send(SessionEvent::Connected).await.is_err() {
        hang_up(&handle, &chain).await;
        return ConnectError::by_user();
    }
    if !early.is_empty() && events.send(SessionEvent::Output(early)).await.is_err() {
        hang_up(&handle, &chain).await;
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
    let prepared = match &shell {
        Some(channel) => {
            let resized = (size != opened_size).then_some(size);
            prepare_shell(channel, resized, &conn.startup_command).await
        }
        None => Ok(()),
    };
    let reason = match prepared {
        Ok(()) => serve(&handle, &mut shell, events, &mut cmds).await,
        Err(e) => ConnectError::lost(&e),
    };
    drop(forwards);
    hang_up(&handle, &chain).await;
    reason
}

/// What a fresh shell gets first: the new size, when the tab was resized while
/// connecting, then the connection's startup command, if it has one.
async fn prepare_shell(
    channel: &russh::Channel<client::Msg>,
    resized: Option<(u16, u16)>,
    startup_command: &str,
) -> Result<(), russh::Error> {
    if let Some((cols, rows)) = resized {
        let _ = channel
            .window_change(u32::from(cols), u32::from(rows), 0, 0)
            .await;
    }
    if !startup_command.trim().is_empty() {
        let line = format!("{}\n", startup_command.trim_end());
        channel.data(line.as_bytes()).await?;
    }
    Ok(())
}

/// The main loop of a connected session: shell output goes to the UI, input
/// and resizes go to the server, one-off commands and SFTP channels start as
/// tasks of their own. Returns why the session ended. `shell` is `None` for a
/// files-only session.
async fn serve(
    handle: &Arc<Handle<ClientHandler>>,
    shell: &mut Option<russh::Channel<client::Msg>>,
    events: &mpsc::Sender<SessionEvent>,
    cmds: &mut mpsc::UnboundedReceiver<Command>,
) -> ConnectError {
    let since = Instant::now();
    let connected_for = |e: ConnectError| {
        e.detail(
            t!("ssh.detail.connected_for"),
            duration_text(since.elapsed()),
        )
    };
    // The shell's exit status, if the server reports one before it closes
    // the channel.
    let mut exit_status = None;
    // Without a shell channel nothing reports a dropped connection: look.
    let mut alive = tokio::time::interval(LIVENESS_CHECK);
    loop {
        tokio::select! {
            _ = alive.tick(), if shell.is_none() => {
                if handle.is_closed() {
                    return connected_for(
                        ConnectError::new(ErrorKind::ConnectionLost, t!("ssh.err.lost"))
                            .hint(t!("ssh.hint.lost")),
                    );
                }
            }
            msg = shell_msg(shell) => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if events.send(SessionEvent::Output(data.to_vec())).await.is_err() {
                        return ConnectError::by_user();
                    }
                }
                Some(ChannelMsg::ExitStatus { exit_status: s }) => exit_status = Some(s),
                Some(ChannelMsg::Close) => {
                    let e = ConnectError::new(ErrorKind::ClosedByServer, t!("ssh.err.closed_by_server"));
                    return connected_for(match exit_status {
                        Some(s) => e.detail(t!("ssh.detail.exit_status"), s),
                        None => e,
                    });
                }
                // The connection ended without the channel being closed.
                None => {
                    return connected_for(
                        ConnectError::new(ErrorKind::ConnectionLost, t!("ssh.err.lost"))
                            .hint(t!("ssh.hint.lost"))
                            .detail(t!("ssh.detail.error"), t!("ssh.detail.no_close")),
                    );
                }
                Some(_) => {}
            },
            cmd = cmds.recv() => match cmd {
                Some(Command::Write(bytes)) => {
                    let Some(channel) = &*shell else { continue };
                    if let Err(e) = channel.data(&bytes[..]).await {
                        return connected_for(ConnectError::lost(&e));
                    }
                }
                Some(Command::Resize(c, r)) => {
                    if let Some(channel) = &*shell {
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
                // `None`: the last handle was dropped.
                None | Some(Command::Close) => return ConnectError::by_user(),
            },
        }
    }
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

/// Aborts a task when dropped, so it never outlives the session it serves.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Tells the server that the client is leaving. The connection may be dead
/// already, so errors are ignored.
async fn disconnect(handle: &Handle<ClientHandler>) {
    let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
}

/// Disconnects the target, then the jump hosts from the last one back to the
/// first, because each session runs through the one before it.
async fn hang_up(target: &Handle<ClientHandler>, jumps: &[Handle<ClientHandler>]) {
    disconnect(target).await;
    for jump in jumps.iter().rev() {
        disconnect(jump).await;
    }
}

/// Opens an extra session channel on the connection, for a command or SFTP.
async fn extra_channel(
    handle: &Handle<ClientHandler>,
) -> Result<russh::Channel<client::Msg>, ExecError> {
    match tokio::time::timeout(EXEC_TIMEOUT, handle.channel_open_session()).await {
        Ok(Ok(ch)) => Ok(ch),
        Ok(Err(_)) if handle.is_closed() => Err(ExecError::NotConnected),
        Ok(Err(_)) => Err(ExecError::Refused),
        Err(_) => Err(ExecError::Timeout),
    }
}

/// Opens a session channel, runs `command` (with `input` on stdin, if any)
/// and collects its stdout.
async fn exec_once(
    handle: &Handle<ClientHandler>,
    command: String,
    input: Vec<u8>,
) -> Result<String, ExecError> {
    let mut ch = extra_channel(handle).await?;
    let result = tokio::time::timeout(EXEC_TIMEOUT, run_exec(&mut ch, command, &input))
        .await
        .unwrap_or(Err(ExecError::Timeout));
    let _ = ch.close().await;
    result
}

/// Opens a session channel and starts the `sftp` subsystem on it.
async fn open_sftp(handle: &Handle<ClientHandler>) -> Result<SftpChannel, ExecError> {
    let mut ch = extra_channel(handle).await?;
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

/// Runs `command` on the fresh channel `ch`, sends `input` to its stdin and
/// collects its stdout. A non-zero exit status is only an error when the
/// command printed nothing; whatever it did print is returned as a success.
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
                let room = MAX_EXEC_STDERR.saturating_sub(err.len());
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
            let line = line.trim().chars().take(MAX_STDERR_LINE).collect();
            Err(ExecError::Exit(s, line))
        }
        _ => Ok(String::from_utf8_lossy(&out).into_owned()),
    }
}

/// A session that is logged in and ready to use.
struct Established {
    target: Handle<ClientHandler>,
    /// The shell; `None` for a files-only (SFTP) session.
    shell: Option<russh::Channel<client::Msg>>,
    /// Shell output that arrived before the shell request was confirmed.
    early: Vec<u8>,
    /// Jump host sessions the target is tunnelled through, first hop first.
    /// They must live as long as the target: dropping one ends its session
    /// and with it the tunnel.
    jumps: Vec<Handle<ClientHandler>>,
}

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

/// Connects and logs in to every hop in turn (TCP to the first, then a tunnel
/// through the one before), each with its own host key check and login; then
/// opens the shell on the target, unless the session is files-only. When a hop
/// fails, the ones already connected are disconnected again.
///
/// `size`: terminal size in columns and rows. `remote`: filled later by
/// `forward::run`, read by the target's handler. `agent`: forward the agent to
/// the target (never to a jump host).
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
    // First bytes of the latest hop's server; after the loop the target's.
    let mut server = Vec::new();
    for (i, (hop, hop_login)) in hops.enumerate() {
        let last = i == jumps.len();
        let (host, port) = (hop.host.trim(), hop.port);
        // Tells the user which host the next prompts belong to.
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
                // An error on a jump host names it, so it is not mistaken for
                // a problem with the target.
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
        return Ok(Established {
            target: handle,
            shell: None,
            early: Vec::new(),
            jumps: chain,
        });
    }
    match open_shell(&handle, size, agent.is_some(), opts.connect_timeout).await {
        Ok((ch, early)) => Ok(Established {
            target: handle,
            shell: Some(ch),
            early,
            jumps: chain,
        }),
        Err(reason) => {
            hang_up(&handle, &chain).await;
            Err(reason.with_server(&server))
        }
    }
}

/// Opens a session channel with a PTY of `size` (columns, rows) and a login
/// shell, all within `timeout`. Returns the channel and the output that came
/// before the server confirmed the shell.
async fn open_shell(
    handle: &Handle<ClientHandler>,
    size: (u16, u16),
    forward_agent: bool,
    timeout: Duration,
) -> Result<(russh::Channel<client::Msg>, Vec<u8>), ConnectError> {
    // The request a timeout belongs to, as an index into the names. Atomic
    // only because the future must stay `Send` while it borrows it.
    const STEPS: [&str; 3] = ["session", "pty-req", "shell"];
    let step = AtomicUsize::new(0);
    tokio::time::timeout(timeout, async {
        let mut ch = handle.channel_open_session().await.map_err(|e| {
            ConnectError::new(ErrorKind::ShellRefused, t!("ssh.err.shell_refused"))
                .hint(t!("ssh.hint.shell_refused"))
                .detail(t!("ssh.detail.request"), "session")
                .detail(t!("ssh.detail.error"), e)
        })?;
        step.store(1, Ordering::Relaxed);
        // Before pty-req, without a reply, as OpenSSH does.
        if forward_agent {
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
                .detail(t!("ssh.detail.timeout"), format!("{} s", timeout.as_secs())),
        )
    })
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
    // The last two arguments are the address the connection comes from
    // (RFC 4254 7.2). It starts in Rift itself, so there is no real one.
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

    let config = Arc::new(client_config(conn, &opts.known_hosts));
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

    // The handshake includes the host key check (`ClientHandler::verify`).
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
            // russh only says that the handshake failed. When the host key
            // check refused it, the real reason is in `shared`.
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

/// The russh configuration for one hop.
fn client_config(conn: &Connection, known_hosts: &Path) -> client::Config {
    let stored = known_hosts::stored_algorithms(known_hosts, conn.host.trim(), conn.port);
    client::Config {
        preferred: russh::Preferred {
            key: known_hosts::host_key_order(&stored, &russh::Preferred::DEFAULT.key).into(),
            kex: KEX_ORDER.into(),
            ..Default::default()
        },
        // 0 switches keepalives off.
        keepalive_interval: (conn.keepalive_secs > 0)
            .then(|| Duration::from_secs(u64::from(conn.keepalive_secs))),
        keepalive_max: KEEPALIVE_MAX,
        nodelay: true,
        window_size: SSH_WINDOW,
        ..Default::default()
    }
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

/// What russh calls back during a session, one per hop: the host key check in
/// the handshake, and channels the server opens on its own.
struct ClientHandler {
    /// Host and port as configured; known_hosts is searched for them.
    host: String,
    port: u16,
    /// Path of the known_hosts file.
    known_hosts: PathBuf,
    /// Event channel of the tab, for the host key prompt and warning.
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
                if !self.ask_trust(status, &fingerprint).await {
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
                let reason = self.blocked_reason(&status, &fingerprint, key);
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

    /// Asks the user whether to trust an unknown host key and waits for the
    /// answer, however long it takes. A closed tab counts as "no".
    async fn ask_trust(&self, status: HostKeyStatus, fingerprint: &str) -> bool {
        let (tx, rx) = oneshot::channel();
        self.shared.prompting.store(true, Ordering::SeqCst);
        let sent = self
            .events
            .send(SessionEvent::HostKey {
                status,
                fingerprint: fingerprint.to_string(),
                reply: tx,
            })
            .await
            .is_ok();
        let accepted = sent && rx.await.unwrap_or(false);
        self.shared.prompting.store(false, Ordering::SeqCst);
        accepted
    }

    /// The warning for a changed or revoked host key, with the fingerprints
    /// and the known_hosts lines involved, so the user can check them by hand.
    fn blocked_reason(
        &self,
        status: &HostKeyStatus,
        fingerprint: &str,
        key: &PublicKey,
    ) -> ConnectError {
        let mut reason = if let HostKeyStatus::Mismatch { stored } = status {
            let (label, value) = crate::ui::dialogs::stored_key_text(stored);
            ConnectError::new(ErrorKind::HostKeyChanged, t!("ssh.err.host_key_changed"))
                .hint(t!("ssh.hint.host_key_changed"))
                .detail(t!("ssh.detail.offered_key"), fingerprint)
                .detail(label, value)
        } else {
            ConnectError::new(ErrorKind::HostKeyRevoked, t!("ssh.err.host_key_revoked"))
                .hint(t!("ssh.hint.host_key_revoked"))
                .detail(t!("ssh.detail.offered_key"), fingerprint)
        };
        reason = reason
            .detail(t!("ssh.detail.key_type"), key.algorithm().as_str())
            .detail(t!("ssh.detail.known_hosts"), self.known_hosts.display());
        let lines = known_hosts::lines_for(&self.known_hosts, &self.host, self.port);
        if !lines.is_empty() {
            let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
            reason = reason.detail(t!("ssh.detail.lines"), lines.join(", "));
        }
        reason
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    /// Called during the handshake, before anything about the user is sent.
    /// `false` ends the handshake; the reason is kept for the `Closed` event.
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
