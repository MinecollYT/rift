//! Why a session ended, as structured data for the UI: a short translated
//! headline, an optional hint and technical details (`label: value`).
//!
//! Nearly every place in `ssh` that gives up builds a [`ConnectError`]; the
//! terminal shows it as a notice, and [`ConnectError::report`] is the text the
//! user can copy. The bigger decisions live here: which TCP failure it was
//! ([`ConnectError::from_tcp`]) and what went wrong in the SSH handshake
//! (`ConnectError::handshake`).
//!
//! Details hold only non-secret data: host, port, user, paths, fingerprints,
//! algorithms, OS error codes and library messages. Never a password,
//! passphrase or private key.

use std::fmt;
use std::time::Duration;

use rust_i18n::t;

use super::tcp::{Attempt, Failure};

/// Longest line of server text shown in the details, in characters.
const MAX_BANNER_LINE: usize = 120;

/// What went wrong (or that nothing did: the first two kinds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The user disconnected. Not a failure.
    ClosedByUser,
    /// The server ended the session normally (shell exited). Not a failure.
    ClosedByServer,
    /// DNS: the host name does not resolve.
    HostNotFound,
    /// Every address refused the TCP connection.
    Refused,
    /// No address could be reached (network down, no route, firewall).
    Unreachable,
    /// Connect or handshake took longer than the connect timeout.
    Timeout,
    /// The port answers, but not with SSH 2.
    NotSsh,
    /// Client and server share no algorithm of some kind.
    NoCommonAlgorithm,
    /// The host key is not the one in known_hosts.
    HostKeyChanged,
    /// The host key is marked `@revoked` in known_hosts.
    HostKeyRevoked,
    /// The user did not trust an unknown host key.
    HostKeyRejected,
    /// The server only offered a host certificate; Rift cannot check the CA.
    HostCertUnsupported,
    /// known_hosts exists but cannot be read.
    KnownHostsError,
    /// Login refused for another reason (no usable method, unsupported prompt).
    AuthFailed,
    /// Password (or user name) rejected on every attempt.
    WrongPassword,
    /// The server refused the key and takes no password.
    KeyRefused,
    /// The passphrase for the private key was wrong on every attempt.
    WrongPassphrase,
    /// Key file missing, unreadable or in an unsupported format.
    KeyFile,
    /// Agent not running, without a matching key, or declined to sign.
    AgentUnavailable,
    /// The user cancelled a prompt (or Windows Hello).
    AuthCancelled,
    /// The connection broke (during the handshake, login or session).
    ConnectionLost,
    /// The server refused the session channel, PTY or shell.
    ShellRefused,
    /// Too much output before the shell was confirmed.
    TooMuchEarlyOutput,
    /// The server never confirmed PTY/shell.
    ShellTimeout,
    /// The jump host setting cannot be used (cycle, deleted jump host).
    JumpConfig,
    /// A jump host could not open the tunnel to the next hop.
    JumpTunnel,
    /// A port forward could not start. The session itself goes on.
    Forward,
}

/// A session's end reason with everything the warning shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    pub kind: ErrorKind,
    /// One translated sentence: what went wrong.
    pub headline: String,
    /// Translated advice: what to check.
    pub hint: Option<String>,
    /// Translated label, raw value.
    pub details: Vec<(String, String)>,
}

impl ConnectError {
    /// An error with a translated `headline`, without hint or details; the
    /// methods below add them.
    pub fn new(kind: ErrorKind, headline: impl Into<String>) -> Self {
        Self {
            kind,
            headline: headline.into(),
            hint: None,
            details: Vec::new(),
        }
    }

    /// Sets the advice shown under the headline.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Appends one detail line.
    pub fn detail(mut self, label: impl Into<String>, value: impl fmt::Display) -> Self {
        self.details.push((label.into(), value.to_string()));
        self
    }

    /// Appends several detail lines, already translated and formatted.
    pub fn details(mut self, pairs: impl IntoIterator<Item = (String, String)>) -> Self {
        self.details.extend(pairs);
        self
    }

    /// Replaces the value of `label`, or adds it at the end.
    pub fn set(mut self, label: impl Into<String>, value: impl fmt::Display) -> Self {
        let (label, value) = (label.into(), value.to_string());
        match self.details.iter_mut().find(|(l, _)| *l == label) {
            Some(d) => d.1 = value,
            None => self.details.push((label, value)),
        }
        self
    }

    /// Adds `label: value` at the front unless a detail with that label exists.
    pub fn context(mut self, label: impl Into<String>, value: impl fmt::Display) -> Self {
        let label = label.into();
        if !self.details.iter().any(|(l, _)| *l == label) {
            self.details.insert(0, (label, value.to_string()));
        }
        self
    }

    /// The user disconnected.
    pub fn by_user() -> Self {
        Self::new(ErrorKind::ClosedByUser, t!("ssh.err.by_user"))
    }

    /// A broken connection (russh error), e.g. during login.
    pub fn lost(e: &russh::Error) -> Self {
        Self::new(ErrorKind::ConnectionLost, t!("ssh.err.lost"))
            .hint(t!("ssh.hint.lost"))
            .detail(t!("ssh.detail.error"), e)
    }

    /// Something worth a warning (not a normal end of the session).
    pub fn is_failure(&self) -> bool {
        !matches!(
            self.kind,
            ErrorKind::ClosedByUser | ErrorKind::ClosedByServer
        )
    }

    /// Whether editing the connection (host, port, login) may fix it.
    pub fn can_edit(&self) -> bool {
        use ErrorKind::*;
        matches!(
            self.kind,
            HostNotFound
                | Refused
                | Unreachable
                | Timeout
                | NotSsh
                | AuthFailed
                | WrongPassword
                | KeyRefused
                | WrongPassphrase
                | KeyFile
                | AgentUnavailable
                | JumpConfig
                | JumpTunnel
        )
    }

    /// Technical details, one `label: value` per line.
    pub fn details_text(&self) -> String {
        self.details
            .iter()
            .map(|(l, v)| format!("{l}: {v}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Everything for the clipboard: headline, hint and details.
    pub fn report(&self) -> String {
        let mut out = self.headline.clone();
        if let Some(h) = &self.hint {
            out.push('\n');
            out.push_str(h);
        }
        if !self.details.is_empty() {
            out.push_str("\n\n");
            out.push_str(&self.details_text());
        }
        out
    }
}

impl ConnectError {
    /// No TCP connection: DNS, refused, unreachable or timed out, with
    /// every address the race tried. `timeout` is the limit that was used.
    /// FTP connects the same way and takes its message from here too.
    pub(crate) fn from_tcp(f: Failure, host: &str, port: u16, timeout: Duration) -> Self {
        let secs = timeout.as_secs();
        match f {
            Failure::Resolve(e) => Self::new(
                ErrorKind::HostNotFound,
                t!("ssh.err.host_not_found", host = host),
            )
            .hint(t!("ssh.hint.host_not_found"))
            .detail(t!("ssh.detail.host_name"), host)
            .detail(t!("ssh.detail.port"), port)
            .detail(t!("ssh.detail.error"), e),
            Failure::ResolveTimeout => Self::new(
                ErrorKind::Timeout,
                t!("ssh.err.resolve_timeout", host = host),
            )
            .hint(t!("ssh.hint.host_not_found"))
            .detail(t!("ssh.detail.host_name"), host)
            .detail(t!("ssh.detail.timeout"), format!("{secs} s")),
            Failure::Connect {
                attempts,
                timed_out,
            } => Self::no_address_answered(attempts, timed_out, host, port, secs),
        }
    }

    /// The name resolved, but no address took the connection. Lists every
    /// attempt with its own error.
    fn no_address_answered(
        attempts: Vec<Attempt>,
        timed_out: bool,
        host: &str,
        port: u16,
        secs: u64,
    ) -> Self {
        // "Refused" means the computer is there but the port is closed, which
        // is only certain when every address said so.
        let refused = attempts.iter().all(|a| {
            a.error
                .as_ref()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
        });
        let (kind, headline, hint) = if timed_out {
            (
                ErrorKind::Timeout,
                t!("ssh.err.timeout", host = host, secs = secs),
                t!("ssh.hint.timeout"),
            )
        } else if refused {
            (
                ErrorKind::Refused,
                t!("ssh.err.refused", host = host, port = port),
                t!("ssh.hint.refused"),
            )
        } else {
            (
                ErrorKind::Unreachable,
                t!("ssh.err.unreachable", host = host),
                t!("ssh.hint.unreachable"),
            )
        };
        let mut e = Self::new(kind, headline)
            .hint(hint)
            .detail(t!("ssh.detail.host_name"), host)
            .detail(t!("ssh.detail.port"), port);
        if timed_out {
            e = e.detail(t!("ssh.detail.timeout"), format!("{secs} s"));
        }
        for a in attempts {
            let family = if a.addr.is_ipv6() { "IPv6" } else { "IPv4" };
            let label = t!("ssh.detail.address", family = family, addr = a.addr.ip());
            let value = match a.error {
                Some(err) => err.to_string(),
                None => t!("ssh.detail.no_answer").to_string(),
            };
            e = e.detail(label, value);
        }
        e
    }

    /// The SSH handshake failed (`err`) or timed out (`None`). `banner`: the
    /// first bytes the server sent. They tell a wrong port (some other
    /// service answers), a server that only speaks SSH 1 and a silent or
    /// overloaded one apart, which russh's error alone does not.
    pub(super) fn handshake(
        err: Option<&russh::Error>,
        banner: &[u8],
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Self {
        let version = server_version(banner);
        // "SSH-1.99" is a server that speaks both versions (RFC 4253 5.1).
        let old_ssh = version
            .as_deref()
            .is_some_and(|v| v.starts_with("SSH-1.") && !v.starts_with("SSH-1.99"));
        let not_ssh = !banner.is_empty() && version.is_none();
        let received = || printable_banner(banner);
        let timeout_text = format!("{} s", timeout.as_secs());
        let e = match err {
            Some(russh::Error::NoCommonAlgo { kind, ours, theirs }) => {
                let what = match kind {
                    russh::AlgorithmKind::Kex => t!("ssh.detail.algo_kex"),
                    russh::AlgorithmKind::Key => t!("ssh.detail.algo_host_key"),
                    russh::AlgorithmKind::Cipher => t!("ssh.detail.algo_cipher"),
                    russh::AlgorithmKind::Mac => t!("ssh.detail.algo_mac"),
                    russh::AlgorithmKind::Compression => t!("ssh.detail.algo_compression"),
                };
                Self::new(
                    ErrorKind::NoCommonAlgorithm,
                    t!("ssh.err.no_common_algo", what = what),
                )
                .hint(t!("ssh.hint.no_common_algo"))
                .detail(t!("ssh.detail.algo_kind"), &what)
                .detail(t!("ssh.detail.algo_ours"), ours.join(", "))
                .detail(t!("ssh.detail.algo_theirs"), theirs.join(", "))
            }
            _ if old_ssh => {
                Self::new(ErrorKind::NotSsh, t!("ssh.err.ssh1")).hint(t!("ssh.hint.ssh1"))
            }
            _ if not_ssh => Self::new(
                ErrorKind::NotSsh,
                t!("ssh.err.not_ssh", host = host, port = port),
            )
            .hint(t!("ssh.hint.not_ssh"))
            .detail(t!("ssh.detail.received"), received()),
            Some(russh::Error::Version) => Self::new(
                ErrorKind::NotSsh,
                t!("ssh.err.not_ssh", host = host, port = port),
            )
            .hint(t!("ssh.hint.not_ssh")),
            None if banner.is_empty() => {
                Self::new(ErrorKind::Timeout, t!("ssh.err.no_greeting", host = host))
                    .hint(t!("ssh.hint.not_ssh"))
                    .detail(t!("ssh.detail.timeout"), &timeout_text)
            }
            None => Self::new(
                ErrorKind::Timeout,
                t!("ssh.err.handshake_timeout", host = host),
            )
            .hint(t!("ssh.hint.timeout"))
            .detail(t!("ssh.detail.timeout"), &timeout_text),
            Some(e) if banner.is_empty() => Self::new(
                ErrorKind::NotSsh,
                t!("ssh.err.closed_before_greeting", host = host),
            )
            .hint(t!("ssh.hint.closed_before_greeting"))
            .detail(t!("ssh.detail.error"), e),
            Some(e) => Self::new(ErrorKind::ConnectionLost, t!("ssh.err.handshake_failed"))
                .hint(t!("ssh.hint.lost"))
                .detail(t!("ssh.detail.error"), e),
        };
        e.context(t!("ssh.detail.port"), port)
            .context(t!("ssh.detail.host_name"), host)
            .with_server(banner)
    }

    /// Adds the server's SSH version line, if it sent one.
    pub(super) fn with_server(self, banner: &[u8]) -> Self {
        match server_version(banner) {
            Some(v) => self.set(t!("ssh.detail.server_version"), v),
            None => self,
        }
    }
}

/// Why the jump hosts of a connection cannot be used (loop, deleted host, too
/// many hops), for the tab. The session then never starts.
pub fn jump_error(e: &crate::model::JumpError) -> ConnectError {
    use crate::model::JumpError;
    let err = ConnectError::new(ErrorKind::JumpConfig, t!("jump.err.config"));
    match e {
        JumpError::Cycle(names) => err
            .hint(t!("jump.hint.cycle"))
            .detail(t!("jump.detail.cycle"), names.join(" -> ")),
        JumpError::Missing => err.hint(t!("jump.hint.missing")),
        JumpError::TooLong => err.hint(t!("jump.hint.too_long", max = crate::model::MAX_JUMPS)),
        JumpError::NotSsh(name) => err.hint(t!("jump.hint.not_ssh", name = name)),
    }
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.headline)
    }
}

/// `1 h 2 min 3 s`, `4 min 5 s`, `6 s`.
pub fn duration_text(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    match (h, m) {
        (0, 0) => format!("{s} s"),
        (0, _) => format!("{m} min {s} s"),
        _ => format!("{h} h {m} min {s} s"),
    }
}

/// Printable start of what a server sent, for "this is not SSH" details:
/// first line that is not blank, control characters replaced, shortened to
/// [`MAX_BANNER_LINE`].
pub fn printable_banner(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default();
    let mut out: String = line
        .chars()
        .map(|c| if c.is_control() { '.' } else { c })
        .take(MAX_BANNER_LINE)
        .collect();
    if line.chars().count() > MAX_BANNER_LINE {
        out.push_str("...");
    }
    out
}

/// The server's SSH version line (`SSH-2.0-OpenSSH_9.6`), if it sent one. A
/// server may send other lines before it (RFC 4253 4.2), so all are searched.
pub fn server_version(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .find(|l| l.starts_with("SSH-"))
        .map(|l| printable_banner(l.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_reads_well() {
        assert_eq!(duration_text(Duration::from_secs(5)), "5 s");
        assert_eq!(duration_text(Duration::from_secs(65)), "1 min 5 s");
        assert_eq!(duration_text(Duration::from_secs(3725)), "1 h 2 min 5 s");
    }

    #[test]
    fn banner_is_one_printable_line() {
        assert_eq!(
            printable_banner(b"\r\nHTTP/1.1 400 Bad\x07Request\r\nServer: x\r\n"),
            "HTTP/1.1 400 Bad.Request"
        );
        assert!(printable_banner(&[b'a'; 300]).ends_with("..."));
        assert_eq!(
            server_version(b"hello\r\nSSH-2.0-OpenSSH_9.6\r\n").as_deref(),
            Some("SSH-2.0-OpenSSH_9.6")
        );
        assert_eq!(server_version(b"HTTP/1.1 400"), None);
    }

    #[test]
    fn context_does_not_duplicate() {
        let e = ConnectError::new(ErrorKind::Timeout, "x")
            .detail("Host", "a")
            .context("Host", "b")
            .context("Port", 22);
        assert_eq!(e.details_text(), "Port: 22\nHost: a");
        assert!(e.is_failure() && e.can_edit());
        assert!(!ConnectError::by_user().is_failure());
    }
}
