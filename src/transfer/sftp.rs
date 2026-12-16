//! SFTP through `russh-sftp` on a subsystem channel of an open SSH session
//! (`SessionHandle::sftp`): no second login, no second host key check.
//!
//! [`open`] gives the file panel a [`SftpTransfer`], which implements the
//! common [`FileTransfer`] calls. On top of those it can tell links from their
//! targets (`lstat`) and change owners, neither of which FTP has a command for.

use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::FileAttributes;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

use super::{
    Entry, EntryKind, FileTransfer, Progress, TransferError, checked, clean_server_text, copy, path,
};
use crate::ssh::SessionHandle;

/// An SFTP session.
pub struct SftpTransfer {
    session: SftpSession,
}

impl std::fmt::Debug for SftpTransfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SftpTransfer")
    }
}

/// Opens SFTP on `ssh`, a connected session.
pub async fn open(ssh: &SessionHandle) -> Result<SftpTransfer, TransferError> {
    let channel = ssh
        .sftp()
        .await
        .map_err(|_| TransferError::SftpUnavailable)?
        .map_err(|_| TransferError::SftpUnavailable)?;
    // A server that accepts the subsystem but never speaks SFTP would
    // leave the file panel at "Connecting" forever.
    tokio::time::timeout(
        crate::ssh::session::EXEC_TIMEOUT,
        SftpTransfer::over(channel),
    )
    .await
    .unwrap_or(Err(TransferError::SftpUnavailable))
}

/// Uploads: write requests in flight per file, and their size. Throughput
/// is at most `bytes in flight / round trip`; russh-sftp's defaults (16 x
/// 32 KiB = 512 KiB) cap an upload at ~10 MiB/s on a 30 ms link. 2 MiB is
/// what OpenSSH's channel window lets through anyway (its own `sftp`
/// client keeps 64 x 32 KiB in flight), and 64 KiB stays below every
/// server's limit (OpenSSH: 256 KiB; `limits@openssh.com` lowers it).
/// Downloads keep russh-sftp's 16 reads of up to 256 KiB (server limit).
const WRITES_IN_FLIGHT: usize = 32;
const WRITE_PACKET: u32 = 64 * 1024;

/// Per-request reply timeout. The clock starts when a request is sent, so
/// the last of the requests in flight waits for all bytes before it: 4 MiB
/// of reads take 16 s at 2 Mbit/s, beyond russh-sftp's 10 s default.
const REQUEST_TIMEOUT_SECS: u64 = 30;

/// The client settings above; everything else as russh-sftp has it.
fn config() -> russh_sftp::client::Config {
    russh_sftp::client::Config {
        max_concurrent_writes: WRITES_IN_FLIGHT,
        max_write_packet_len: WRITE_PACKET,
        request_timeout_secs: REQUEST_TIMEOUT_SECS,
        ..Default::default()
    }
}

/// A failed request, with the server's message made safe to show.
fn remote(e: SftpError) -> TransferError {
    TransferError::Remote(clean_server_text(&e.to_string()))
}

/// `attrs` as the server sent them for `name`. The mode holds the file type
/// and the permission bits; only the latter go into `perms`. SFTP version 3
/// has no separate owner names.
fn entry(name: String, attrs: &FileAttributes) -> Entry {
    let t = attrs.file_type();
    let kind = if t.is_dir() {
        EntryKind::Dir
    } else if t.is_symlink() {
        EntryKind::Symlink
    } else if t.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    };
    Entry {
        name,
        kind,
        size: attrs.len(),
        modified: attrs.modified().ok(),
        perms: attrs.permissions.map(|p| p & 0o7777),
        uid: attrs.uid,
        gid: attrs.gid,
        owner: None,
        group: None,
    }
}

impl SftpTransfer {
    /// SFTP over any byte stream (an SSH channel; a pipe in tests).
    pub async fn over<S>(stream: S) -> Result<Self, TransferError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let session = SftpSession::new_with_config(stream, config())
            .await
            .map_err(|_| TransferError::SftpUnavailable)?;
        Ok(Self { session })
    }

    /// Absolute path of the login folder (the start folder for the panel).
    pub async fn home(&mut self) -> Result<String, TransferError> {
        self.session.canonicalize(".").await.map_err(remote)
    }

    /// Sets permissions and/or owner (`mode`, `owner` as uid and gid) of
    /// `path`, but only while it is still the object `expect` describes
    /// (see [`super::perms::same_object`]): checked with `lstat` right
    /// before, and for a file again on an open handle, whose attributes
    /// are then set (`FSETSTAT`), so a link swapped in meanwhile is never
    /// followed. Folders (no handle for them in SFTP v3) and unreadable
    /// files are set by path after the `lstat` check. `false`: the entry
    /// changed under us and was left alone.
    ///
    /// ponytail: `lsetstat@openssh.com` would also close the last window
    /// for folders, but russh-sftp's `SftpSession` exposes neither the
    /// server's extension list nor raw extended requests.
    pub async fn set_attrs_checked(
        &mut self,
        path: &str,
        expect: &Entry,
        mode: Option<u32>,
        owner: Option<(u32, u32)>,
    ) -> Result<bool, TransferError> {
        let path = checked(path)?;
        let attrs = FileAttributes {
            permissions: mode.map(|m| m & 0o7777),
            uid: owner.map(|o| o.0),
            gid: owner.map(|o| o.1),
            ..FileAttributes::empty()
        };
        let now = self.lstat(path).await?;
        if !super::perms::same_object(expect, &now) {
            return Ok(false);
        }
        // A file: open it, check again on the handle and change the handle.
        // From here on it does not matter what the path points to.
        if now.kind == EntryKind::File
            && let Ok(mut file) = self.session.open(path).await
        {
            let name = path::remote_file_name(path).to_string();
            let same = match file.metadata().await {
                Ok(m) => super::perms::same_object(expect, &entry(name, &m)),
                Err(_) => false,
            };
            let result = if same {
                file.set_metadata(attrs).await.map(|_| true).map_err(remote)
            } else {
                Ok(false)
            };
            let _ = file.shutdown().await;
            return result;
        }
        // A folder, or a file we may not read: by path.
        self.session
            .set_metadata(path, attrs)
            .await
            .map(|_| true)
            .map_err(remote)
    }

    /// Attributes of `path` itself: a symlink is reported as a symlink, not
    /// as what it points to.
    pub async fn lstat(&mut self, path: &str) -> Result<Entry, TransferError> {
        let path = checked(path)?;
        let attrs = self.session.symlink_metadata(path).await.map_err(remote)?;
        Ok(entry(path::remote_file_name(path).to_string(), &attrs))
    }

    /// Closes the channel. The SSH session it ran on stays open.
    pub async fn close(self) {
        let _ = self.session.close().await;
    }
}

impl FileTransfer for SftpTransfer {
    async fn list(&mut self, dir: &str) -> Result<Vec<Entry>, TransferError> {
        let dir = checked(dir)?;
        let entries = self.session.read_dir(dir).await.map_err(remote)?;
        Ok(entries
            .filter_map(|e| {
                let name = e.file_name();
                path::is_segment(&name).then(|| entry(name, &e.metadata()))
            })
            .collect())
    }

    async fn stat(&mut self, path: &str) -> Result<Entry, TransferError> {
        let path = checked(path)?;
        let attrs = self.session.metadata(path).await.map_err(remote)?;
        Ok(entry(path::remote_file_name(path).to_string(), &attrs))
    }

    async fn mkdir(&mut self, path: &str) -> Result<(), TransferError> {
        self.session
            .create_dir(checked(path)?)
            .await
            .map_err(remote)
    }

    async fn rename(&mut self, from: &str, to: &str) -> Result<(), TransferError> {
        let (from, to) = (checked(from)?, checked(to)?);
        self.session.rename(from, to).await.map_err(remote)
    }

    async fn remove_file(&mut self, path: &str) -> Result<(), TransferError> {
        self.session
            .remove_file(checked(path)?)
            .await
            .map_err(remote)
    }

    async fn remove_dir(&mut self, path: &str) -> Result<(), TransferError> {
        self.session
            .remove_dir(checked(path)?)
            .await
            .map_err(remote)
    }

    async fn read_into<W: AsyncWrite + Unpin + Send>(
        &mut self,
        path: &str,
        sink: &mut W,
        progress: &mut Progress<'_>,
    ) -> Result<u64, TransferError> {
        let mut file = self.session.open(checked(path)?).await.map_err(remote)?;
        let n = copy(&mut file, sink, progress)
            .await
            .map_err(|e| e.into_transfer(true))?;
        let _ = file.shutdown().await;
        Ok(n)
    }

    async fn write_from<R: AsyncRead + Unpin + Send>(
        &mut self,
        path: &str,
        source: &mut R,
        progress: &mut Progress<'_>,
    ) -> Result<u64, TransferError> {
        let mut file = self.session.create(checked(path)?).await.map_err(remote)?;
        let n = copy(source, &mut file, progress)
            .await
            .map_err(|e| e.into_transfer(false))?;
        // Closing the handle is where a server reports a failed write.
        file.shutdown()
            .await
            .map_err(|e| TransferError::Remote(clean_server_text(&e.to_string())))?;
        Ok(n)
    }
}
