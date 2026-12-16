//! "Copy public key to server" (ssh-copy-id) over an open SSH session.
//!
//! SFTP first: create `~/.ssh` (0700) if missing, read `authorized_keys`,
//! append the key only if the same key (any options or comment) is not in
//! it yet, new file 0600, group/other write bits removed. On a server
//! without SFTP a fixed `sh` script does the same; the key only travels on
//! stdin, so nothing from the key or its comment ends up in a command line.
//!
//! [`install`] is the entry point and picks the way.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use russh::keys::ssh_key::PublicKey;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncSeekExt as _, AsyncWrite, AsyncWriteExt as _};

use crate::ssh::SessionHandle;

/// `authorized_keys` larger than this (in bytes) is not read and not
/// changed.
pub(crate) const MAX_AUTHORIZED_KEYS: usize = 1024 * 1024;

/// What installing a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    Added,
    /// The key was in `authorized_keys` before; no line was added.
    AlreadyThere,
}

/// Why a key could not be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyError {
    /// SFTP, or the shell on a server without SFTP, did not work; the reason.
    Failed(String),
    /// The session is gone.
    NotConnected,
}

impl std::fmt::Display for CopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopyError::Failed(e) => f.write_str(e),
            CopyError::NotConnected => f.write_str("not connected"),
        }
    }
}

/// Base64 of the key blob, the part that identifies a key in a line.
fn blob_b64(key: &PublicKey) -> String {
    B64.encode(key.to_bytes().unwrap_or_default())
}

/// The line to append: `type base64 comment`, one line, no control chars.
pub fn authorized_line(key: &PublicKey) -> String {
    let comment = super::clean_comment(key.comment().as_str_lossy());
    let base = format!("{} {}", key.algorithm().as_str(), blob_b64(key));
    if comment.is_empty() {
        base
    } else {
        format!("{base} {comment}")
    }
}

/// `text` (an authorized_keys file) already holds `key`, with or without
/// options and whatever comment.
pub fn contains_key(text: &str, key: &PublicKey) -> bool {
    let blob = blob_b64(key);
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .any(|l| l.split_ascii_whitespace().any(|w| w == blob))
}

/// What to append to `existing` so it ends with `line` on its own line.
pub fn append_text(existing: &str, line: &str) -> String {
    let sep = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{sep}{line}\n")
}

/// An error with its text cleaned, because parts of it may come from the
/// server.
fn failed(e: impl std::fmt::Display) -> CopyError {
    CopyError::Failed(crate::transfer::clean_server_text(&e.to_string()))
}

/// Installs `key` over an SFTP stream (an SSH channel; a pipe in tests).
pub async fn install_sftp<S>(stream: S, key: &PublicKey) -> Result<Installed, CopyError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let sftp = SftpSession::new(stream).await.map_err(failed)?;
    let result = install_on(&sftp, key).await;
    let _ = sftp.close().await;
    result
}

/// The SFTP steps: folder, existing file, append, mode of a new file.
async fn install_on(sftp: &SftpSession, key: &PublicKey) -> Result<Installed, CopyError> {
    let home = sftp.canonicalize(".").await.map_err(failed)?.to_string();
    let home = home.trim_end_matches('/');
    let dir = format!("{home}/.ssh");
    let file = format!("{dir}/authorized_keys");

    // The folder, with a mode that sshd accepts.
    match sftp.metadata(dir.as_str()).await {
        Ok(m) if m.is_dir() => strip_group_other_write(sftp, &dir, &m).await,
        Ok(_) => return Err(CopyError::Failed(format!("{dir} is not a folder"))),
        Err(_) => {
            sftp.create_dir(dir.as_str()).await.map_err(failed)?;
            set_mode(sftp, &dir, 0o700).await;
        }
    }

    // What is in the file: its length in bytes and its text. The length is
    // kept apart, because replacing invalid UTF-8 changes that of the text.
    let existing = match sftp.metadata(file.as_str()).await {
        Ok(m) => {
            strip_group_other_write(sftp, &file, &m).await;
            let bytes = read_capped(sftp, &file).await?;
            Some((
                bytes.len() as u64,
                String::from_utf8_lossy(&bytes).into_owned(),
            ))
        }
        Err(_) => None,
    };
    if existing.as_ref().is_some_and(|(_, t)| contains_key(t, key)) {
        return Ok(Installed::AlreadyThere);
    }

    let (end, text) = existing.as_ref().map_or((0, ""), |(n, t)| (*n, t.as_str()));
    let add = append_text(text, &authorized_line(key));
    let mut f = sftp
        .open_with_flags(
            file.as_str(),
            OpenFlags::WRITE | OpenFlags::APPEND | OpenFlags::CREATE,
        )
        .await
        .map_err(failed)?;
    // Servers that ignore the append flag still write at the end.
    f.seek(std::io::SeekFrom::Start(end))
        .await
        .map_err(failed)?;
    f.write_all(add.as_bytes()).await.map_err(failed)?;
    f.shutdown().await.map_err(failed)?;
    if existing.is_none() {
        set_mode(sftp, &file, 0o600).await;
    }
    Ok(Installed::Added)
}

/// Reads `path` in chunks, counting the bytes that really arrive (the
/// size the server reports is not trusted); more than
/// [`MAX_AUTHORIZED_KEYS`] aborts.
async fn read_capped(sftp: &SftpSession, path: &str) -> Result<Vec<u8>, CopyError> {
    let f = sftp.open(path).await.map_err(failed)?;
    let mut buf = Vec::new();
    let mut limited = f.take(MAX_AUTHORIZED_KEYS as u64 + 1);
    limited.read_to_end(&mut buf).await.map_err(failed)?;
    if buf.len() > MAX_AUTHORIZED_KEYS {
        return Err(CopyError::Failed(format!("{path} is too large")));
    }
    Ok(buf)
}

/// Sets the Unix permissions of `path`. An error is ignored: servers that do
/// not know Unix modes refuse this, and the key is installed all the same.
async fn set_mode(sftp: &SftpSession, path: &str, mode: u32) {
    let attrs = FileAttributes {
        permissions: Some(mode),
        ..FileAttributes::empty()
    };
    let _ = sftp.set_metadata(path, attrs).await;
}

/// Removes the write bits for group and others, if any are set: sshd's
/// StrictModes ignores `.ssh` files that others could change. `m` are the
/// current attributes of `path`.
async fn strip_group_other_write(sftp: &SftpSession, path: &str, m: &FileAttributes) {
    if let Some(p) = m.permissions
        && p & 0o022 != 0
    {
        set_mode(sftp, path, p & 0o7755).await;
    }
}

/// Shell fallback. Reads the key blob and the full line from stdin; no
/// value from the key is part of the command. Prints a marker so the
/// result is known even when the login shell prints banners.
pub const FALLBACK_COMMAND: &str = "exec sh -c 'umask 077; d=\"$HOME/.ssh\"; f=\"$d/authorized_keys\"; \
mkdir -p \"$d\" || exit 1; IFS= read -r b || exit 1; IFS= read -r k || exit 1; \
if [ -f \"$f\" ] && grep -qF -- \"$b\" \"$f\"; then echo RIFT-KEY-PRESENT; exit 0; fi; \
if [ -s \"$f\" ] && [ -n \"$(tail -c 1 \"$f\")\" ]; then echo >> \"$f\" || exit 1; fi; \
printf \"%s\\n\" \"$k\" >> \"$f\" || exit 1; chmod go-w \"$d\" \"$f\"; echo RIFT-KEY-ADDED'";

/// stdin for [`FALLBACK_COMMAND`].
pub fn fallback_input(key: &PublicKey) -> Vec<u8> {
    format!("{}\n{}\n", blob_b64(key), authorized_line(key)).into_bytes()
}

/// Reads the fallback's answer.
pub fn fallback_result(stdout: &str) -> Result<Installed, CopyError> {
    if stdout.contains("RIFT-KEY-ADDED") {
        Ok(Installed::Added)
    } else if stdout.contains("RIFT-KEY-PRESENT") {
        Ok(Installed::AlreadyThere)
    } else {
        Err(CopyError::Failed(
            "the server did not confirm the key".into(),
        ))
    }
}

/// Installs `key` on the server of an open session: over SFTP, or with the
/// shell if the server has no SFTP.
pub async fn install(session: &SessionHandle, key: &PublicKey) -> Result<Installed, CopyError> {
    match session.sftp().await {
        // Also final if it fails: a real SFTP error (permission denied, ...)
        // would fail the same way in the shell.
        Ok(Ok(channel)) => return install_sftp(channel, key).await,
        Ok(Err(crate::ssh::ExecError::NotConnected)) | Err(_) => {
            return Err(CopyError::NotConnected);
        }
        // No SFTP subsystem: go on with the shell.
        Ok(Err(_)) => {}
    }
    let rx = session.exec_input(FALLBACK_COMMAND.to_string(), fallback_input(key));
    match rx.await {
        Ok(Ok(out)) => fallback_result(&out),
        Ok(Err(crate::ssh::ExecError::NotConnected)) | Err(_) => Err(CopyError::NotConnected),
        Ok(Err(crate::ssh::ExecError::Exit(code, line))) => {
            Err(CopyError::Failed(format!("exit {code}: {line}")))
        }
        Ok(Err(e)) => Err(CopyError::Failed(format!("{e:?}"))),
    }
}
