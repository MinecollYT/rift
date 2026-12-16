//! FTP and FTPS (explicit `AUTH TLS` and implicit) through `suppaftp` with
//! rustls. Certificates are checked as described in `tls`; a plain FTP
//! connection sends the password and all data in clear, which the UI
//! warns about before connecting.
//!
//! Passive mode only, with the NAT workaround on: the data connection goes
//! to the control connection's address, never to an address the server
//! names in its PASV reply (a hostile server could otherwise point it at
//! another host inside the user's network).
//!
//! An FTP session has one control connection that takes one command at a time,
//! and a new data connection for every listing and transfer. Listings come in
//! several formats: `MLSD` (machine readable) where the server has it, else
//! `LIST`, whose lines look like `ls -l` or like DOS `dir`. `parse_line` turns
//! them all into [`Entry`].

use std::sync::Arc;
use std::time::Duration;

use rustls::RootCertStore;
use suppaftp::list::{File, ListParser};
use suppaftp::tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream};
use suppaftp::tokio_rustls::TlsConnector;
use suppaftp::types::{FileType, Response};
use suppaftp::{FtpError, Status};
use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

use super::tls::{self, PinningVerifier};
use super::{
    Entry, EntryKind, FileTransfer, Progress, TransferError, checked, clean_server_text, copy,
    path, perms as accounts,
};
use crate::model::{Connection, PinMode, Protocol};
use crate::ssh::ConnectError;
use crate::ssh::tcp;

/// How the connection is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// `AUTH TLS` after the greeting; control and data encrypted.
    Explicit,
    /// TLS from the first byte.
    Implicit,
    /// Nothing encrypted.
    None,
}

/// Where and how to connect. Holds no password.
#[derive(Debug, Clone)]
pub struct FtpTarget {
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub username: String,
    /// Pinned certificate fingerprint (`Connection::tls_pin`).
    pub tls_pin: Option<String>,
    /// How `tls_pin` is used (setting `ftps_pin_mode`).
    pub pin_mode: PinMode,
    /// For the TCP connect, the TLS handshake and the login together.
    pub timeout: Duration,
    /// CA certificates to trust: Mozilla's, or a test's own.
    pub roots: Arc<RootCertStore>,
}

impl FtpTarget {
    /// Target for an FTP connection (`None` for the other protocols).
    /// `username` comes from the resolved login (or a prompt).
    pub fn from_connection(
        conn: &Connection,
        username: String,
        timeout: Duration,
        pin_mode: PinMode,
    ) -> Option<Self> {
        let security = match conn.protocol {
            Protocol::Ssh | Protocol::Sftp | Protocol::Rdp => return None,
            Protocol::Ftps => Security::Explicit,
            Protocol::FtpsImplicit => Security::Implicit,
            Protocol::Ftp => Security::None,
        };
        Some(Self {
            host: conn.host.trim().to_string(),
            port: conn.port,
            security,
            username,
            tls_pin: conn.tls_pin.clone(),
            pin_mode,
            timeout,
            roots: tls::default_roots(),
        })
    }
}

/// A logged-in FTP connection.
pub struct FtpTransfer {
    ftp: AsyncRustlsFtpStream,
    /// Whether the server knows MLSD; `None` until the first listing.
    mlsd: Option<bool>,
}

impl std::fmt::Debug for FtpTransfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FtpTransfer")
    }
}

/// Connects, secures (unless plain FTP), logs in and switches to binary.
/// Certificate problems come back as `CertUntrusted` (ask, then retry with
/// the fingerprint pinned) or `CertMismatch` (blocked).
pub async fn connect(
    target: &FtpTarget,
    password: &Zeroizing<String>,
) -> Result<FtpTransfer, TransferError> {
    let timed_out =
        || TransferError::Connect(t_timeout(&target.host, target.timeout.as_secs().max(1)));
    tokio::time::timeout(target.timeout, connect_inner(target, password))
        .await
        .unwrap_or_else(|_| Err(timed_out()))
}

/// The same timeout message as for SSH.
fn t_timeout(host: &str, secs: u64) -> String {
    rust_i18n::t!("ssh.err.timeout", host = host, secs = secs).into()
}

/// [`connect`] without the overall time limit.
async fn connect_inner(
    target: &FtpTarget,
    password: &Zeroizing<String>,
) -> Result<FtpTransfer, TransferError> {
    let host = target.host.as_str();
    let stream = tcp::connect(host, target.port, target.timeout)
        .await
        .map_err(|f| {
            TransferError::Connect(
                ConnectError::from_tcp(f, host, target.port, target.timeout).headline,
            )
        })?;
    // TLS name: the host without IPv6 brackets.
    let domain = host.trim_start_matches('[').trim_end_matches(']');
    // Kept to find out afterwards whether the certificate was the problem.
    let mut verifier = None;
    let opened = match target.security {
        Security::None => AsyncRustlsFtpStream::connect_with_stream(stream).await,
        Security::Explicit => {
            let (connector, v) = tls_connector(target)?;
            verifier = Some(v);
            match AsyncRustlsFtpStream::connect_with_stream(stream).await {
                Ok(ftp) => ftp.into_secure(connector, domain).await,
                Err(e) => Err(e),
            }
        }
        Security::Implicit => {
            let (connector, v) = tls_connector(target)?;
            verifier = Some(v);
            AsyncRustlsFtpStream::connect_secure_implicit_with_stream(stream, connector, domain)
                .await
        }
    };
    let mut ftp = opened.map_err(|e| handshake_error(e, verifier.as_deref(), target))?;
    ftp.set_passive_nat_workaround(true);
    match ftp.login(target.username.as_str(), password.as_str()).await {
        Ok(()) => {}
        Err(FtpError::UnexpectedResponse(r)) if r.status == Status::NotLoggedIn => {
            return Err(TransferError::Login);
        }
        Err(e) => return Err(remote(e)),
    }
    if target.security == Security::Implicit {
        protect_data(&mut ftp).await?;
    }
    ftp.transfer_type(FileType::Binary).await.map_err(remote)?;
    Ok(FtpTransfer { ftp, mlsd: None })
}

/// TLS settings for `target`, with the verifier that can say afterwards
/// which certificate it refused and why.
fn tls_connector(
    target: &FtpTarget,
) -> Result<(AsyncRustlsConnector, Arc<PinningVerifier>), TransferError> {
    let (config, verifier) = tls::client_config(
        target.roots.clone(),
        target.tls_pin.clone(),
        target.pin_mode,
    )
    .map_err(|e| TransferError::Tls(e.to_string()))?;
    Ok((
        AsyncRustlsConnector::from(TlsConnector::from(config)),
        verifier,
    ))
}

/// Implicit FTPS: asks for encrypted data connections (`PBSZ 0`, `PROT P`).
/// suppaftp sends these only after `AUTH TLS`, yet it wraps every data
/// connection in TLS either way; without them the server sends the data in
/// clear (the handshake then fails) or refuses with 522.
async fn protect_data(ftp: &mut AsyncRustlsFtpStream) -> Result<(), TransferError> {
    for cmd in ["PBSZ 0", "PROT P"] {
        ftp.custom_command(cmd, &[Status::CommandOk])
            .await
            .map_err(|e| match e {
                FtpError::UnexpectedResponse(r) => TransferError::Tls(reply_text(&r)),
                other => remote(other),
            })?;
    }
    Ok(())
}

/// Maps a failed greeting / TLS setup. A certificate the verifier refused
/// wins over the generic error text.
fn handshake_error(
    e: FtpError,
    verifier: Option<&PinningVerifier>,
    target: &FtpTarget,
) -> TransferError {
    if let Some(r) = verifier.and_then(PinningVerifier::rejected) {
        return match &target.tls_pin {
            Some(pinned) => TransferError::CertMismatch {
                pinned: pinned.clone(),
                presented: r.fingerprint,
            },
            None => TransferError::CertUntrusted {
                fingerprint: r.fingerprint,
                reason: r.reason,
            },
        };
    }
    match e {
        FtpError::SecureError(s) => TransferError::Tls(clean_server_text(&s)),
        // AUTH TLS refused: the server has no FTPS.
        FtpError::UnexpectedResponse(r) if target.security == Security::Explicit => {
            TransferError::Tls(reply_text(&r))
        }
        other => remote(other),
    }
}

/// The text of a server reply, made safe to show.
fn reply_text(r: &Response) -> String {
    clean_server_text(&String::from_utf8_lossy(&r.body))
}

/// Maps a failed command. A lost connection becomes `Connect`, everything
/// else `Remote` with the server's (or suppaftp's) own words.
fn remote(e: FtpError) -> TransferError {
    match e {
        FtpError::UnexpectedResponse(r) => TransferError::Remote(reply_text(&r)),
        FtpError::ConnectionError(io) => TransferError::Connect(clean_server_text(&io.to_string())),
        other => TransferError::Remote(clean_server_text(&other.to_string())),
    }
}

/// The `rwxrwxrwx` bits of a listing line. Setuid, setgid and sticky are not
/// reported by suppaftp. Only meaningful when the line had permissions at all,
/// which the caller knows (DOS listings and MLSD without `unix.mode` do not).
fn perms(f: &File) -> u32 {
    use suppaftp::list::PosixPexQuery as Who;
    let mut bits = 0;
    for (shift, who) in [(6, Who::Owner), (3, Who::Group), (0, Who::Others)] {
        let rwx = u32::from(f.can_read(who)) << 2
            | u32::from(f.can_write(who)) << 1
            | u32::from(f.can_execute(who));
        bits |= rwx << shift;
    }
    bits
}

/// A parsed line as an entry, without permissions, owner and group names:
/// `parse_line` adds them when the line really had them.
fn entry(f: &File) -> Entry {
    let kind = if f.is_directory() {
        EntryKind::Dir
    } else if f.is_symlink() {
        EntryKind::Symlink
    } else if f.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    };
    Entry {
        name: f.name().to_string(),
        kind,
        size: f.size() as u64,
        modified: Some(f.modified()),
        perms: None,
        uid: f.uid(),
        gid: f.gid(),
        owner: None,
        group: None,
    }
}

/// A user or group name from a listing: shown only, so anything that is
/// not a plain short name is dropped.
fn listed_name(s: &str) -> Option<String> {
    accounts::is_plain_name(s).then(|| s.to_string())
}

/// Owner and group named in a listing line: the `unix.owner` /
/// `unix.group` facts of MLSD, or columns 3 and 4 of a Unix `LIST` line
/// (`drwxr-xr-x 2 user group 4096 ...`). Lines without a group column
/// give the owner only.
fn owner_group(line: &str, mlsx: bool) -> (Option<String>, Option<String>) {
    if mlsx {
        let facts = line.split_once(' ').map_or("", |(f, _)| f);
        let fact = |key: &str| {
            facts.split(';').find_map(|f| {
                let (k, v) = f.split_once('=')?;
                k.eq_ignore_ascii_case(key)
                    .then(|| listed_name(v))
                    .flatten()
            })
        };
        return (fact("unix.owner"), fact("unix.group"));
    }
    // `ls -l`: mode (at least 10 characters), link count, owner, group, size.
    // Where the size stands tells whether there is a group column.
    let cols: Vec<&str> = line.split_whitespace().take(6).collect();
    let numeric = |s: &&str| s.bytes().all(|b| b.is_ascii_digit());
    if cols.len() < 5 || cols[0].len() < 10 || !cols.get(1).is_some_and(numeric) {
        return (None, None);
    }
    if cols.get(4).is_some_and(numeric) {
        (listed_name(cols[2]), listed_name(cols[3]))
    } else if cols.get(3).is_some_and(numeric) {
        (listed_name(cols[2]), None)
    } else {
        (None, None)
    }
}

/// MLSD / MLST line made readable for suppaftp, plus whether it carried a
/// `type` fact. A link reported as `type=OS.unix=symlink` / `slink` (which
/// suppaftp would drop) or by the link bits of a long `unix.mode` becomes
/// `type=link`; a long `unix.mode` keeps only its permission digits.
///
/// Such a line is `fact=value;fact=value; name` (RFC 3659 7.2). The name may
/// contain anything, also `; `, so only the first separator counts.
fn normalize_mlsx(line: &str) -> (String, bool) {
    let (facts, name) = if let Some(name) = line.strip_prefix(' ') {
        ("", name)
    } else if let Some(end) = line.find("; ") {
        (&line[..end], &line[end + 2..])
    } else {
        return (line.to_string(), false);
    };
    let mut typed = false;
    let mut link = false;
    let mut out: Vec<String> = Vec::new();
    for fact in facts.split(';').filter(|f| !f.is_empty()) {
        let Some((key, value)) = fact.split_once('=') else {
            out.push(fact.to_string());
            continue;
        };
        match key.to_ascii_lowercase().as_str() {
            "type" => {
                typed = true;
                let v = value.to_ascii_lowercase();
                if v == "link" || v.starts_with("os.unix=symlink") || v.starts_with("os.unix=slink")
                {
                    link = true;
                } else {
                    out.push(fact.to_string());
                }
            }
            "unix.mode" => {
                let Ok(mode) = u32::from_str_radix(value, 8) else {
                    continue;
                };
                // File type bits of a Unix mode: S_IFMT and S_IFLNK.
                if mode & 0o170000 == 0o120000 {
                    link = true;
                }
                out.push(format!("unix.mode={:04o}", mode & 0o7777));
            }
            _ => out.push(fact.to_string()),
        }
    }
    if link {
        // The link wins over any other type fact.
        out.retain(|f| !f.to_ascii_lowercase().starts_with("type="));
        out.insert(0, "type=link".into());
    }
    (format!("{}; {name}", out.join(";")), typed)
}

/// One listing line as an entry and whether its kind is known (a `type`
/// fact or a Unix `LIST` line; DOS lines say nothing about links). `None`
/// for unparseable lines, `.`, `..` and names that are not one segment.
fn parse_line(line: &str, mlsx: bool) -> Option<(Entry, bool)> {
    let (file, has_perms, typed) = if mlsx {
        let (norm, typed) = normalize_mlsx(line);
        let f = ListParser::parse_mlsd(&norm).ok()?;
        (f, norm.to_ascii_lowercase().contains("unix.mode="), typed)
    } else {
        match ListParser::parse_posix(line) {
            Ok(f) => (f, true, true),
            Err(_) => (ListParser::parse_dos(line).ok()?, false, false),
        }
    };
    let mut e = entry(&file);
    if has_perms {
        e.perms = Some(perms(&file));
    }
    if typed || mlsx {
        (e.owner, e.group) = owner_group(line, mlsx);
    }
    path::is_segment(&e.name).then_some((e, typed))
}

/// "425 Can't open data connection": often transient (a busy passive
/// port, a server still tearing down the last transfer).
fn no_data_connection(e: &FtpError) -> bool {
    matches!(e, FtpError::UnexpectedResponse(r) if r.status == Status::CannotOpenDataConnection)
}

/// How often a command is repeated after a 425, and the pause before the
/// first repeat (the second one waits twice as long).
const DATA_RETRIES: u32 = 2;
const DATA_RETRY_PAUSE: Duration = Duration::from_millis(100);

/// Runs a command that opens a data connection and repeats it after a 425.
/// `$e` is the whole `....await` expression; it is evaluated again for
/// every try.
macro_rules! with_data_retry {
    ($e:expr) => {{
        let mut tries = 0;
        loop {
            match $e {
                Err(e) if tries < DATA_RETRIES && no_data_connection(&e) => {
                    tries += 1;
                    tokio::time::sleep(DATA_RETRY_PAUSE * tries).await;
                }
                other => break other,
            }
        }
    }};
}

/// MLSD / LIST not understood by the server.
fn unsupported(e: &FtpError) -> bool {
    matches!(e, FtpError::UnexpectedResponse(r) if matches!(
        r.status,
        Status::CommandNotImplemented
            | Status::BadCommand
            | Status::NotImplemented
            | Status::NotImplementedParameter
    ))
}

impl FtpTransfer {
    /// Current folder after login (the start folder for the panel).
    pub async fn home(&mut self) -> Result<String, TransferError> {
        self.ftp.pwd().await.map_err(remote)
    }

    /// Sends `QUIT` and waits for the answer, however long it takes; the
    /// caller sets the limit.
    pub async fn quit(mut self) {
        let _ = self.ftp.quit().await;
    }

    /// `SITE CHMOD`: not every server has it; its refusal is passed on.
    pub async fn chmod(&mut self, path: &str, mode: u32) -> Result<(), TransferError> {
        let path = checked(path)?;
        self.ftp
            .site(format!("CHMOD {:o} {path}", mode & 0o7777))
            .await
            .map(|_| ())
            .map_err(remote)
    }

    /// Entries of `dir` and whether every one of them says what it is
    /// (file, folder or link). Without that, a link to a folder can look
    /// like a folder, so recursive delete refuses to go on.
    pub async fn list_typed(&mut self, dir: &str) -> Result<(Vec<Entry>, bool), TransferError> {
        let dir = checked(dir)?;
        // MLSD first. When the server does not know it, that is remembered
        // and the connection uses LIST from then on.
        let mut parsed = None;
        if self.mlsd != Some(false) {
            match with_data_retry!(self.ftp.mlsd(Some(dir)).await) {
                Ok(lines) => {
                    self.mlsd = Some(true);
                    parsed = Some((lines, true));
                }
                Err(e) if self.mlsd.is_none() && unsupported(&e) => self.mlsd = Some(false),
                Err(e) => return Err(remote(e)),
            }
        }
        let (lines, mlsx) = match parsed {
            Some(p) => p,
            None => (
                with_data_retry!(self.ftp.list(Some(dir)).await).map_err(remote)?,
                false,
            ),
        };
        let mut all_typed = true;
        let entries = lines
            .iter()
            .filter_map(|l| parse_line(l, mlsx))
            .map(|(e, typed)| {
                all_typed &= typed;
                e
            })
            .collect();
        Ok((entries, all_typed))
    }
}

impl FileTransfer for FtpTransfer {
    async fn list(&mut self, dir: &str) -> Result<Vec<Entry>, TransferError> {
        self.list_typed(dir).await.map(|(entries, _)| entries)
    }

    async fn stat(&mut self, path: &str) -> Result<Entry, TransferError> {
        let path = checked(path)?;
        match self.ftp.mlst(Some(path)).await {
            Ok(line) => {
                // If the cleaned-up line does not parse, try the original.
                let file = ListParser::parse_mlst(&normalize_mlsx(line.trim_start()).0)
                    .or_else(|_| ListParser::parse_mlst(&line))
                    .map_err(|_| TransferError::Remote(clean_server_text(&line)))?;
                Ok(entry(&file))
            }
            Err(e) if unsupported(&e) => {
                // No MLST: SIZE answers for files only.
                let size = self.ftp.size(path).await.map_err(remote)?;
                Ok(Entry {
                    name: path::remote_file_name(path).to_string(),
                    kind: EntryKind::File,
                    size: size as u64,
                    modified: None,
                    perms: None,
                    uid: None,
                    gid: None,
                    owner: None,
                    group: None,
                })
            }
            Err(e) => Err(remote(e)),
        }
    }

    async fn mkdir(&mut self, path: &str) -> Result<(), TransferError> {
        self.ftp.mkdir(checked(path)?).await.map_err(remote)
    }

    async fn rename(&mut self, from: &str, to: &str) -> Result<(), TransferError> {
        let (from, to) = (checked(from)?, checked(to)?);
        self.ftp.rename(from, to).await.map_err(remote)
    }

    async fn remove_file(&mut self, path: &str) -> Result<(), TransferError> {
        self.ftp.rm(checked(path)?).await.map_err(remote)
    }

    async fn remove_dir(&mut self, path: &str) -> Result<(), TransferError> {
        self.ftp.rmdir(checked(path)?).await.map_err(remote)
    }

    async fn read_into<W: AsyncWrite + Unpin + Send>(
        &mut self,
        path: &str,
        sink: &mut W,
        progress: &mut Progress<'_>,
    ) -> Result<u64, TransferError> {
        let path = checked(path)?;
        let mut stream = with_data_retry!(self.ftp.retr_as_stream(path).await).map_err(remote)?;
        match copy(&mut stream, sink, progress).await {
            Ok(n) => {
                stream.finish().await.map_err(remote)?;
                Ok(n)
            }
            Err(e) => {
                // Closing the data connection and reading the one reply
                // keeps the control channel in step; ABOR answers differ
                // between servers (one or two replies).
                let _ = stream.finish().await;
                Err(e.into_transfer(true))
            }
        }
    }

    async fn write_from<R: AsyncRead + Unpin + Send>(
        &mut self,
        path: &str,
        source: &mut R,
        progress: &mut Progress<'_>,
    ) -> Result<u64, TransferError> {
        let path = checked(path)?;
        let mut stream = with_data_retry!(self.ftp.put_with_stream(path).await).map_err(remote)?;
        match copy(source, &mut stream, progress).await {
            Ok(n) => {
                stream.finish().await.map_err(remote)?;
                Ok(n)
            }
            Err(e) => {
                // Same as in `read_into`.
                let _ = stream.finish().await;
                Err(e.into_transfer(false))
            }
        }
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn listing_lines_drop_dots_and_slashes() {
        let posix = "-rw-r--r--    1 0        0            1024 Jan 01 12:00 a.txt";
        assert_eq!(parse_line(posix, false).unwrap().0.name, "a.txt");
        assert_eq!(parse_line(posix, false).unwrap().0.size, 1024);
        let dir = "drwxr-xr-x    2 0        0            4096 Jan 01 12:00 sub";
        assert_eq!(parse_line(dir, false).unwrap().0.kind, EntryKind::Dir);
        for dots in [
            "drwxr-xr-x    2 0        0            4096 Jan 01 12:00 .",
            "drwxr-xr-x    2 0        0            4096 Jan 01 12:00 ..",
            "type=cdir;modify=20240101120000; .",
            "type=pdir;modify=20240101120000; ..",
        ] {
            assert!(parse_line(dots, dots.contains('=')).is_none(), "{dots}");
        }
        let (m, _) = parse_line("type=file;size=5;modify=20240101120000; x.bin", true).unwrap();
        assert_eq!(
            (m.name.as_str(), m.size, m.kind),
            ("x.bin", 5, EntryKind::File)
        );
        assert!(parse_line("garbage", false).is_none());
    }

    #[test]
    fn command_injection_paths_are_refused() {
        for bad in ["a\r\nDELE b", "a\nb", "a\0", ""] {
            assert!(matches!(checked(bad), Err(TransferError::BadRemotePath(_))));
        }
        assert!(checked("/a b/c").is_ok());
    }

    #[test]
    fn target_from_connection() {
        let mut c = Connection {
            host: " files.example ".into(),
            port: 2121,
            protocol: Protocol::FtpsImplicit,
            tls_pin: Some("AA".into()),
            ..Connection::default()
        };
        let secs = Duration::from_secs(3);
        let t = FtpTarget::from_connection(&c, "u".into(), secs, PinMode::Strict).unwrap();
        assert_eq!(t.host, "files.example");
        assert_eq!(t.security, Security::Implicit);
        assert_eq!(t.tls_pin.as_deref(), Some("AA"));
        assert_eq!(t.pin_mode, PinMode::Strict);
        c.protocol = Protocol::Ssh;
        assert!(FtpTarget::from_connection(&c, "u".into(), secs, PinMode::Lenient).is_none());
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    /// Kind of the entry in `line`, and whether the line really said so.
    fn kind(line: &str, mlsx: bool) -> Option<(EntryKind, bool)> {
        parse_line(line, mlsx).map(|(e, typed)| (e.kind, typed))
    }

    #[test]
    fn links_are_recognized_in_every_listing_style() {
        let m = "modify=20240101000000;size=7";
        for line in [
            format!("type=OS.unix=symlink;{m}; l"),
            format!("Type=OS.unix=slink:/etc;{m}; l"),
            format!("type=link;{m}; l"),
            format!("type=file;unix.mode=0120777;{m}; l"),
            format!("type=dir;UNIX.mode=120755;{m}; l"),
        ] {
            assert_eq!(
                kind(&line, true),
                Some((EntryKind::Symlink, true)),
                "{line}"
            );
        }
        assert_eq!(
            kind("lrwxrwxrwx 1 u g 4 Jan 1 2024 l -> /etc", false),
            Some((EntryKind::Symlink, true))
        );
    }

    #[test]
    fn owner_and_group_from_listings() {
        let og = |line: &str, mlsx| owner_group(line, mlsx);
        let some = |a: &str, b: &str| (Some(a.to_string()), Some(b.to_string()));
        assert_eq!(
            og(
                "drwxr-xr-x    2 www-data staff   4096 Jan 01 12:00 site",
                false
            ),
            some("www-data", "staff")
        );
        assert_eq!(
            og("-rw-r--r-- 1 alice 120 Jan 01 12:00 f", false),
            (Some("alice".into()), None)
        );
        assert_eq!(
            og(
                "type=file;size=3;UNIX.owner=bob;unix.group=dev; a.txt",
                true
            ),
            some("bob", "dev")
        );
        assert_eq!(og("type=file;size=3; a.txt", true), (None, None));
        assert_eq!(
            og("01-01-24  12:00PM       <DIR>  dir", false),
            (None, None)
        );
        // Odd names are not shown.
        assert_eq!(
            og("-rw-r--r-- 1 a\u{1b}b grp 1 Jan 01 12:00 f", false).0,
            None
        );
        let (e, _) = parse_line("-rw-r--r-- 1 1000 1000 12 Jan 01 12:00 f.txt", false).unwrap();
        assert_eq!((e.owner.as_deref(), e.uid), (Some("1000"), Some(1000)));
    }

    #[test]
    fn plain_entries_and_type_knowledge() {
        let m = "modify=20240101000000;size=7";
        assert_eq!(
            kind(&format!("type=dir;unix.mode=0755;{m}; d"), true),
            Some((EntryKind::Dir, true))
        );
        assert_eq!(
            kind(&format!("type=file;unix.mode=100644;{m}; f"), true),
            Some((EntryKind::File, true))
        );
        // No type fact: suppaftp guesses "file", but the kind is unknown.
        assert_eq!(
            kind(&format!("{m}; f"), true),
            Some((EntryKind::File, false))
        );
        assert_eq!(
            kind("drwxr-xr-x 2 u g 4096 Jan 1 2024 d", false),
            Some((EntryKind::Dir, true))
        );
        assert_eq!(
            kind("01-01-24  10:00AM       <DIR>          d", false),
            Some((EntryKind::Dir, false))
        );
        let (e, _) = parse_line(&format!("type=file;unix.mode=100640;{m}; f"), true).unwrap();
        assert_eq!(e.perms, Some(0o640));
    }
}
