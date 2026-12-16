//! File transfer backends: SFTP on an open SSH session and FTP / FTPS.
//!
//! The file panel (`ui::files`) drives it.
//! Everything here is async and runs on the shared tokio runtime
//! (`ssh::runtime`), never on the UI thread and never at startup.
//!
//! [`FileTransfer`] is what both backends offer. The parts every panel
//! action needs on top of it live here once: progress, cancel, the
//! `.rift-part` temp file and the path checks of [`download`] and
//! [`upload`]. Names the server sends are untrusted (see [`path`]).

pub mod edit;
pub mod ftp;
pub mod listing;
pub mod path;
pub mod perms;
pub mod remote;
pub mod sftp;
pub mod tls;

#[cfg(test)]
mod bench;
#[cfg(test)]
pub(crate) mod tests;

use std::fmt;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use rust_i18n::t;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Chunk size of [`copy`]. Progress and cancel are checked once per chunk.
/// Bigger than one SFTP packet so each chunk fills several requests.
const CHUNK: usize = 256 * 1024;

/// Suffix of a file that is still being downloaded or uploaded. It gets its
/// real name only when all data is there.
pub const PART_SUFFIX: &str = ".rift-part";

/// What a directory entry is. Listings and `lstat` report a link as
/// `Symlink`; [`FileTransfer::stat`] over SFTP follows it to its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    Other,
}

/// One directory entry. `name` comes from the server: display it, but pass
/// it through [`path::local_target`] before it touches the local disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    /// Size in bytes as the server reports it, 0 if it does not.
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// POSIX permission bits (`0o755`), when the server reports them.
    pub perms: Option<u32>,
    /// Owner and group as numbers (SFTP) and names (FTP listings), when
    /// the server reports them. Names are server text: display only.
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub owner: Option<String>,
    pub group: Option<String>,
}

/// Why a transfer action failed. Never carries a password.
#[derive(Debug)]
pub enum TransferError {
    /// The user stopped the transfer.
    Cancelled,
    /// A server-supplied name that is not safe as a local file name.
    UnsafeName(String),
    /// A remote path with CR, LF or NUL, or a name that is not one segment.
    BadRemotePath(String),
    /// The download target exists already; nothing was overwritten.
    LocalExists(PathBuf),
    /// Downloads and uploads are for files, not folders.
    NotAFile(String),
    /// Reading or writing on this PC failed.
    Local(io::Error),
    /// The server refused the request; its own message, cleaned.
    Remote(String),
    /// TCP connect, DNS or timeout before the server answered.
    Connect(String),
    /// User name or password rejected.
    Login,
    /// The server refused the SFTP subsystem (or the session is gone).
    SftpUnavailable,
    /// FTPS certificate not trusted and not pinned: ask the user, then
    /// connect again with `fingerprint` as the pin.
    CertUntrusted { fingerprint: String, reason: String },
    /// FTPS certificate is not trusted and differs from the pinned one.
    /// Blocks like a changed SSH host key; there is no "connect anyway".
    CertMismatch { pinned: String, presented: String },
    /// TLS failed for another reason (no common version, server refused AUTH TLS).
    Tls(String),
    /// The FTP server's listing of this folder does not say which entries
    /// are links, so a recursive delete is refused.
    NoTypeInfo(String),
}

impl TransferError {
    /// Translated text for the UI.
    pub fn message(&self) -> String {
        match self {
            Self::Cancelled => t!("transfer.err.cancelled").into(),
            Self::UnsafeName(n) => t!("transfer.err.unsafe_name", name = n).into(),
            Self::BadRemotePath(p) => t!("transfer.err.bad_remote_path", path = p).into(),
            Self::LocalExists(p) => t!("transfer.err.local_exists", path = p.display()).into(),
            Self::NotAFile(p) => t!("transfer.err.not_a_file", path = p).into(),
            Self::Local(e) => t!("transfer.err.local", error = e).into(),
            Self::Remote(e) => t!("transfer.err.remote", error = e).into(),
            Self::Connect(e) => t!("transfer.err.connect", error = e).into(),
            Self::Login => t!("transfer.err.login").into(),
            Self::SftpUnavailable => t!("transfer.err.sftp_unavailable").into(),
            Self::CertUntrusted { reason, .. } => {
                t!("transfer.err.cert_untrusted", reason = reason).into()
            }
            Self::CertMismatch { .. } => t!("transfer.err.cert_mismatch").into(),
            Self::Tls(e) => t!("transfer.err.tls", error = e).into(),
            Self::NoTypeInfo(p) => t!("transfer.err.no_type_info", path = p).into(),
        }
    }
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for TransferError {}

impl From<io::Error> for TransferError {
    fn from(e: io::Error) -> Self {
        Self::Local(e)
    }
}

/// Longest server message that is shown, in characters.
const MAX_SERVER_TEXT: usize = 300;

/// Server text made safe to show: control characters become spaces and
/// anything past [`MAX_SERVER_TEXT`] is cut off.
pub(crate) fn clean_server_text(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_SERVER_TEXT)
        .collect();
    cleaned.trim().to_string()
}

/// `path` unchanged if it may be sent to a server, else `BadRemotePath`
/// (see [`path::remote_path_ok`]). Both backends pass every path through
/// this before it goes into a request.
fn checked(path: &str) -> Result<&str, TransferError> {
    if path::remote_path_ok(path) {
        Ok(path)
    } else {
        Err(TransferError::BadRemotePath(
            path.escape_debug().to_string(),
        ))
    }
}

/// Shared cancel flag: the panel keeps one clone, the running transfer
/// checks the other between chunks.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Stops the transfer at its next chunk. Cannot be taken back; every
    /// transfer gets a flag of its own.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Progress reporting and cancel for one copy. `on_progress` gets the bytes
/// done so far and the total, if known. It runs on the transfer's task after
/// every chunk, so it must not block.
pub struct Progress<'a> {
    pub total: Option<u64>,
    pub cancel: &'a Cancel,
    pub on_progress: &'a mut (dyn FnMut(u64, Option<u64>) + Send),
}

/// Why [`copy`] stopped early. Keeps apart which side failed, because only
/// the caller knows which of them is the server.
#[derive(Debug)]
pub enum CopyError {
    Cancelled,
    Read(io::Error),
    Write(io::Error),
}

impl CopyError {
    /// As a transfer error. `download`: the read side is the server (else
    /// the write side is).
    pub fn into_transfer(self, download: bool) -> TransferError {
        let remote = |e: io::Error| TransferError::Remote(clean_server_text(&e.to_string()));
        match (self, download) {
            (Self::Cancelled, _) => TransferError::Cancelled,
            (Self::Read(e), true) | (Self::Write(e), false) => remote(e),
            (Self::Read(e), false) | (Self::Write(e), true) => TransferError::Local(e),
        }
    }
}

/// Copies `from` into `to` chunk by chunk, reporting progress and stopping
/// with [`CopyError::Cancelled`] when asked. `to` is flushed at the end.
pub async fn copy<R, W>(
    from: &mut R,
    to: &mut W,
    progress: &mut Progress<'_>,
) -> Result<u64, CopyError>
where
    R: AsyncRead + Unpin + ?Sized,
    W: AsyncWrite + Unpin + ?Sized,
{
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    (progress.on_progress)(0, progress.total);
    loop {
        if progress.cancel.is_cancelled() {
            return Err(CopyError::Cancelled);
        }
        let n = from.read(&mut buf).await.map_err(CopyError::Read)?;
        if n == 0 {
            break;
        }
        to.write_all(&buf[..n]).await.map_err(CopyError::Write)?;
        done += n as u64;
        (progress.on_progress)(done, progress.total);
    }
    to.flush().await.map_err(CopyError::Write)?;
    Ok(done)
}

/// What SFTP and FTP both offer. Paths are server paths with `/`.
/// Implementations refuse paths with CR, LF or NUL.
pub trait FileTransfer: Send {
    /// Entries of `dir`, without `.` and `..`, in the server's order.
    fn list(&mut self, dir: &str)
    -> impl Future<Output = Result<Vec<Entry>, TransferError>> + Send;

    /// Kind, size and time of one file or folder.
    fn stat(&mut self, path: &str) -> impl Future<Output = Result<Entry, TransferError>> + Send;

    /// Creates a folder; its parent must exist.
    fn mkdir(&mut self, path: &str) -> impl Future<Output = Result<(), TransferError>> + Send;

    /// Renames or moves an entry. What happens when `to` exists depends on the
    /// server: SFTP version 3 refuses, an FTP server may replace it.
    fn rename(
        &mut self,
        from: &str,
        to: &str,
    ) -> impl Future<Output = Result<(), TransferError>> + Send;

    /// Removes a file, or a link without touching its target.
    fn remove_file(&mut self, path: &str)
    -> impl Future<Output = Result<(), TransferError>> + Send;

    /// Removes an empty folder.
    fn remove_dir(&mut self, path: &str) -> impl Future<Output = Result<(), TransferError>> + Send;

    /// Streams the remote file into `sink` (use [`copy`]). Returns the bytes.
    fn read_into<W: AsyncWrite + Unpin + Send>(
        &mut self,
        path: &str,
        sink: &mut W,
        progress: &mut Progress<'_>,
    ) -> impl Future<Output = Result<u64, TransferError>> + Send;

    /// Creates or truncates the remote file and streams `source` into it.
    fn write_from<R: AsyncRead + Unpin + Send>(
        &mut self,
        path: &str,
        source: &mut R,
        progress: &mut Progress<'_>,
    ) -> impl Future<Output = Result<u64, TransferError>> + Send;
}

/// Downloads the remote file `remote` into the local folder `dir` under its
/// own name and returns the local path. The name is checked with
/// [`path::local_target`]; an existing file is never overwritten. Data goes
/// to `<name>.rift-part` first and is renamed only when complete; on error
/// or cancel the part file is removed.
pub async fn download<T: FileTransfer>(
    t: &mut T,
    remote: &str,
    dir: &Path,
    cancel: &Cancel,
    on_progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
) -> Result<PathBuf, TransferError> {
    let name = path::remote_file_name(remote);
    let target =
        path::local_target(dir, name).ok_or_else(|| TransferError::UnsafeName(name.into()))?;
    download_to(t, remote, &target, cancel, on_progress).await
}

/// [`download`] into the exact local path `target`, which the caller made
/// safe (a checked name in a folder it owns). Same rules: never overwrites,
/// `<target>.rift-part` until complete, part file removed on error.
pub async fn download_to<T: FileTransfer>(
    t: &mut T,
    remote: &str,
    target: &Path,
    cancel: &Cancel,
    on_progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
) -> Result<PathBuf, TransferError> {
    let target = target.to_path_buf();
    // Refuse what cannot work before any data moves.
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(TransferError::UnsafeName(target.display().to_string()));
    };
    let name = name.to_string_lossy();
    if target.exists() {
        return Err(TransferError::LocalExists(target));
    }
    let entry = t.stat(remote).await?;
    if entry.kind == EntryKind::Dir {
        return Err(TransferError::NotAFile(remote.into()));
    }
    // `create_new` fails if the part file exists, so two downloads of the same
    // file never write into each other.
    let part = dir.join(format!("{name}{PART_SUFFIX}"));
    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .await?;
    let mut sink = tokio::io::BufWriter::new(file);
    let mut progress = Progress {
        total: Some(entry.size),
        cancel,
        on_progress,
    };
    let finished = match t.read_into(remote, &mut sink, &mut progress).await {
        Ok(_) => finish_download(sink, &part, &target).await,
        Err(e) => {
            // The file must be closed before it can be deleted below.
            drop(sink);
            Err(e)
        }
    };
    match finished {
        Ok(()) => Ok(target),
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            Err(e)
        }
    }
}

/// Last step of [`download_to`]: writes everything to disk, closes the part
/// file and gives it its final name. On an error the caller deletes `part`.
async fn finish_download(
    mut sink: tokio::io::BufWriter<tokio::fs::File>,
    part: &Path,
    target: &Path,
) -> Result<(), TransferError> {
    sink.flush().await?;
    sink.get_ref().sync_all().await?;
    drop(sink);
    // Checked a second time: the download may have taken minutes, and the
    // rename would replace a file that appeared meanwhile.
    if target.exists() {
        return Err(TransferError::LocalExists(target.to_path_buf()));
    }
    tokio::fs::rename(part, target).await?;
    Ok(())
}

/// Uploads the local file `local` into the remote folder `dir` under its own
/// name, replacing a remote file of that name (the panel asks first).
/// Returns the remote path. The data goes to `<name>.rift-part` first and
/// replaces the target only when complete, so a failed or cancelled upload
/// never touches an existing remote file; it removes only its own part file
/// (best effort).
#[cfg_attr(not(test), allow(dead_code, reason = "the panel uploads by full path"))]
pub async fn upload<T: FileTransfer>(
    t: &mut T,
    local: &Path,
    dir: &str,
    cancel: &Cancel,
    on_progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
) -> Result<String, TransferError> {
    let name = local
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| TransferError::UnsafeName(local.display().to_string()))?;
    let remote =
        path::remote_join(dir, name).ok_or_else(|| TransferError::BadRemotePath(name.into()))?;
    upload_to(t, local, &remote, cancel, on_progress).await
}

/// [`upload`] to the exact remote path `remote` (the edited file goes back
/// under its original name, whatever its local temp name is).
pub async fn upload_to<T: FileTransfer>(
    t: &mut T,
    local: &Path,
    remote: &str,
    cancel: &Cancel,
    on_progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
) -> Result<String, TransferError> {
    if !path::remote_path_ok(remote) || path::remote_file_name(remote).is_empty() {
        return Err(TransferError::BadRemotePath(
            remote.escape_debug().to_string(),
        ));
    }
    let remote = remote.to_string();
    let part = format!("{remote}{PART_SUFFIX}");
    let file = tokio::fs::File::open(local).await?;
    let meta = file.metadata().await?;
    if !meta.is_file() {
        return Err(TransferError::NotAFile(local.display().to_string()));
    }
    let mut source = tokio::io::BufReader::new(file);
    let mut progress = Progress {
        total: Some(meta.len()),
        cancel,
        on_progress,
    };
    if let Err(e) = t.write_from(&part, &mut source, &mut progress).await {
        let _ = t.remove_file(&part).await;
        return Err(e);
    }
    // SFTP v3 rename refuses an existing target: then replace it, now that
    // the new data is complete on the server.
    if t.rename(&part, &remote).await.is_err() {
        let _ = t.remove_file(&remote).await;
        // The old file may be gone already: keep the part file, it is the
        // only copy of the data on the server.
        t.rename(&part, &remote).await?;
    }
    Ok(remote)
}
