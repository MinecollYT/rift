//! Integration tests against real server software in Docker: OpenSSH (also as
//! jump host, and with several login shells), vsftpd, xrdp. Opt-in: every test
//! is `#[ignore]` and named `docker_*`; `scripts/docker-tests.ps1` starts the
//! containers (`scripts/docker-tests/compose.yaml`), runs `cargo test --
//! --ignored docker_` and removes everything again. Normal `cargo test` never
//! needs Docker.
//!
//! The tests drive Rift's own connection code (sessions, SFTP, FTP, RDP,
//! key manager) exactly as the UI does, only without the UI. A [`Script`]
//! answers the questions a user would get, and [`Seen`] records what the
//! session reported. Tests run in parallel against the same containers, so
//! files on the servers get [`unique`] names.

mod ftp;
mod import;
mod keys;
mod rdp;
mod sftp;
mod shells;
mod ssh;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::Instant;
use zeroize::Zeroizing;

use crate::credentials::Resolved;
use crate::model::{Auth, Connection, Identity, KeySource, Login};
use crate::ssh::error::ConnectError;
use crate::ssh::session::{ConnectOptions, SessionEvent, SessionHandle, connect};

/// Main OpenSSH server (password + key, forwarding on; jump host).
pub const SSH_PORT: u16 = 22201;
/// Same container, key only, RSA only as rsa-sha2-256.
pub const SSH_KEYONLY_PORT: u16 = 22203;
/// OpenSSH with one user per login shell (`bash`, `zsh`, `fish`, `dash`).
pub const SHELLS_PORT: u16 = 22204;
/// Name of the jump target on the internal network (only `sshd` reaches it).
pub const TARGET_HOST: &str = "target";
/// The user most tests log in as.
pub const USER: &str = "tester";
pub const PASSWORD: &str = "test";
/// TCP echo service inside the `sshd` container (127.0.0.1 there).
pub const ECHO_PORT: u16 = 7777;

/// Compose project name, the prefix of all container names.
const PROJECT: &str = "rift-docker-tests";

/// Terminal size (columns, rows) the sessions ask for.
pub const PTY: (u16, u16) = (80, 24);

/// Container name of a compose service.
pub fn container(service: &str) -> String {
    format!("{PROJECT}-{service}-1")
}

/// Output of a command in a container.
#[derive(Debug)]
#[allow(dead_code, reason = "shown through Debug when a check fails")]
pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `script` with `sh -c` in `service` as `user`, `stdin` piped in.
pub fn sh_as(service: &str, user: &str, script: &str, stdin: &[u8]) -> Out {
    use std::io::Write as _;
    let mut child = Command::new("docker")
        .args([
            "exec",
            "-i",
            "-u",
            user,
            &container(service),
            "sh",
            "-c",
            script,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("docker not on PATH");
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    Out {
        ok: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// [`sh_as`] as root, panicking on failure; returns stdout.
pub fn sh(service: &str, script: &str) -> String {
    let out = sh_as(service, "root", script, &[]);
    assert!(out.ok, "`{script}` in {service} failed: {out:?}");
    out.stdout
}

/// Serializes every change of `tester`'s authorized_keys (the tests run in
/// parallel; the key manager's install reads, extends and writes it).
pub static AUTHORIZED_KEYS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Appends an OpenSSH public key line to `tester`'s authorized_keys in
/// `service`.
pub async fn authorize(service: &str, line: &str) {
    let _g = AUTHORIZED_KEYS.lock().await;
    let out = sh_as(
        service,
        USER,
        "cat >> ~/.ssh/authorized_keys",
        format!("{}\n", line.trim()).as_bytes(),
    );
    assert!(out.ok, "{out:?}");
}

/// Unique name for files of one test run.
pub fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4().simple())
}

/// `type base64` of an OpenSSH public key line (no comment).
pub fn bare(line: &str) -> String {
    line.split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------- client side

/// A local port nothing listens on at the moment.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Connects to a forward on this PC. It may start to listen a moment after the
/// login, so this tries for up to 10 s.
pub async fn dial(port: u16) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match TcpStream::connect(("127.0.0.1", port)).await {
            Ok(s) => return s,
            Err(e) if Instant::now() > deadline => panic!("port {port}: {e}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

/// Fresh known_hosts in a temp dir.
pub struct Env {
    pub dir: tempfile::TempDir,
    pub known_hosts: PathBuf,
}

pub fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let known_hosts = dir.path().join("known_hosts");
    Env { dir, known_hosts }
}

/// Connect options with the files of `env` and everything optional off.
pub fn opts(env: &Env) -> ConnectOptions {
    ConnectOptions {
        connect_timeout: Duration::from_secs(10),
        known_hosts: env.known_hosts.clone(),
        remember_unlocked_keys: false,
        allow_network_key_paths: false,
        agent_pipe: None,
    }
}

/// A connection to `port` on this PC, where the containers publish theirs.
pub fn conn(port: u16) -> Connection {
    Connection {
        host: "127.0.0.1".into(),
        port,
        keepalive_secs: 0,
        ..Default::default()
    }
}

/// Password login as `user`, nothing saved (the prompt answers).
pub fn pw_as(user: &str) -> Resolved {
    Resolved {
        owner: uuid::Uuid::new_v4(),
        login: Login {
            username: user.into(),
            ..Login::default()
        },
    }
}

/// Password login as [`USER`].
pub fn pw() -> Resolved {
    pw_as(USER)
}

/// Key file login as `USER`.
pub fn key_file(path: PathBuf) -> Resolved {
    let id = Identity {
        login: Login {
            username: USER.into(),
            auth: Auth::Key {
                source: KeySource::File { path },
                save_passphrase: false,
            },
            public_key: None,
        },
        ..Default::default()
    };
    Resolved {
        owner: id.id,
        login: id.login,
    }
}

/// Answers the session's prompts.
#[derive(Default, Clone)]
pub struct Script {
    /// Answer to an unknown host key.
    pub trust_host: bool,
    /// `None` cancels the prompt.
    pub password: Option<&'static str>,
    pub passphrase: Option<&'static str>,
}

impl Script {
    /// Trusts the host and knows [`PASSWORD`].
    pub fn password() -> Self {
        Self {
            trust_host: true,
            password: Some(PASSWORD),
            ..Default::default()
        }
    }

    /// Trusts the host and knows no password.
    pub fn trusting() -> Self {
        Self {
            trust_host: true,
            ..Default::default()
        }
    }
}

/// What the session reported.
#[derive(Default, Debug)]
pub struct Seen {
    pub host_key_prompts: usize,
    /// Host keys that were refused without asking.
    pub blocked: usize,
    pub password_prompts: usize,
    /// Why a key or agent login fell back to the password, as the error
    /// panel shows it.
    pub fallbacks: Vec<ConnectError>,
    pub passphrase_prompts: usize,
    /// Hosts a connection through jump hosts went to, in order.
    pub hops: Vec<String>,
    pub connected: bool,
    pub output: Vec<u8>,
    pub forward_errors: Vec<ConnectError>,
    pub closed: Option<ConnectError>,
}

impl Seen {
    pub fn output(&self) -> String {
        String::from_utf8_lossy(&self.output).into_owned()
    }
}

/// Notes an event in `seen` and answers it if it is a question.
fn answer(ev: SessionEvent, script: &Script, seen: &mut Seen) {
    match ev {
        SessionEvent::HostKey { reply, .. } => {
            seen.host_key_prompts += 1;
            let _ = reply.send(script.trust_host);
        }
        SessionEvent::HostKeyBlocked { .. } => seen.blocked += 1,
        SessionEvent::NeedPassword { reply, reason } => {
            seen.password_prompts += 1;
            if let Some(r) = reason {
                seen.fallbacks.push(r.to_error());
            }
            let _ = reply.send(script.password.map(|p| Zeroizing::new(p.to_string())));
        }
        SessionEvent::NeedPassphrase { reply } => {
            seen.passphrase_prompts += 1;
            let _ = reply.send(script.passphrase.map(|p| Zeroizing::new(p.to_string())));
        }
        SessionEvent::NeedUsername { reply } => {
            let _ = reply.send(None);
        }
        SessionEvent::HopStarted { host, .. } => seen.hops.push(host),
        SessionEvent::ForwardFailed { reason } => seen.forward_errors.push(reason),
        SessionEvent::Connected => seen.connected = true,
        SessionEvent::Output(b) => seen.output.extend(b),
        SessionEvent::Closed { reason } => seen.closed = Some(reason),
    }
}

/// Pumps events until `done` holds or the session closes. Panics after 30 s.
pub async fn pump(
    rx: &mut mpsc::Receiver<SessionEvent>,
    script: &Script,
    seen: &mut Seen,
    done: impl Fn(&Seen) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(seen) && seen.closed.is_none() {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out, seen so far: {seen:?}"))
            .expect("event channel ended without Closed");
        answer(ev, script, seen);
    }
}

/// A logged-in session (panics with what happened otherwise).
pub struct Live {
    pub h: SessionHandle,
    pub rx: mpsc::Receiver<SessionEvent>,
    pub seen: Seen,
    pub script: Script,
}

impl Live {
    /// Closes the session and waits for `Closed`.
    pub async fn close(mut self) -> Seen {
        self.h.close();
        self.until(|_| false).await;
        self.seen
    }

    /// Handles events until `done` holds or the session closes.
    pub async fn until(&mut self, done: impl Fn(&Seen) -> bool) {
        pump(&mut self.rx, &self.script, &mut self.seen, done).await;
    }

    /// Runs `cmd` on an exec channel; panics on failure.
    pub async fn run(&self, cmd: &str) -> String {
        self.h
            .exec(cmd.into())
            .await
            .unwrap()
            .unwrap_or_else(|e| panic!("`{cmd}`: {e:?}"))
    }
}

/// What `connect` and `connect_via` return.
type Started = (SessionHandle, mpsc::Receiver<SessionEvent>);

/// Waits for a started session to log in, answering with `script`; it must.
pub async fn logged_in((h, rx): Started, script: Script) -> Live {
    let mut live = Live {
        h,
        rx,
        seen: Seen::default(),
        script,
    };
    live.until(|s| s.connected).await;
    assert!(live.seen.connected, "not connected: {:?}", live.seen);
    live
}

/// Waits for the end of a started session; returns what happened.
pub async fn ended((_h, mut rx): Started, script: &Script) -> Seen {
    let mut seen = Seen::default();
    pump(&mut rx, script, &mut seen, |_| false).await;
    seen
}

/// Connects `c` with `login`, answering with `script`; must log in.
pub async fn login(c: Connection, login: Resolved, env: &Env, script: Script) -> Live {
    logged_in(connect(c, login, PTY, opts(env)).await, script).await
}

/// Connects and waits for the end; returns what happened.
pub async fn closed(c: Connection, login: Resolved, env: &Env, script: &Script) -> Seen {
    ended(connect(c, login, PTY, opts(env)).await, script).await
}
