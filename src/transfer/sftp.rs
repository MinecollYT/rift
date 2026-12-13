//! SFTP through `russh-sftp` on a subsystem channel of an open SSH session
//! (`SessionHandle::sftp`): no second login, no second host key check.

use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::FileAttributes;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

use super::{
    Entry, EntryKind, FileTransfer, Progress, TransferError, clean_server_text, copy, path,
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
    SftpTransfer::over(channel).await
}

fn remote(e: SftpError) -> TransferError {
    TransferError::Remote(clean_server_text(&e.to_string()))
}

fn checked(path: &str) -> Result<&str, TransferError> {
    if path::remote_path_ok(path) {
        Ok(path)
    } else {
        Err(TransferError::BadRemotePath(
            path.escape_debug().to_string(),
        ))
    }
}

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
        let session = SftpSession::new(stream)
            .await
            .map_err(|_| TransferError::SftpUnavailable)?;
        Ok(Self { session })
    }

    /// Absolute path of the login folder (the start folder for the panel).
    pub async fn home(&mut self) -> Result<String, TransferError> {
        self.session.canonicalize(".").await.map_err(remote)
    }

    /// Sets the permission bits of `path` (`chmod`).
    pub async fn chmod(&mut self, path: &str, mode: u32) -> Result<(), TransferError> {
        let attrs = FileAttributes {
            permissions: Some(mode & 0o7777),
            ..FileAttributes::empty()
        };
        self.session
            .set_metadata(checked(path)?, attrs)
            .await
            .map_err(remote)
    }

    /// Sets owner and group of `path` (`chown`). SFTP v3 sends both
    /// together, so the caller passes the current value of the one that
    /// does not change. Usually only root may do this; the server's
    /// refusal is passed on.
    pub async fn chown(&mut self, path: &str, uid: u32, gid: u32) -> Result<(), TransferError> {
        let attrs = FileAttributes {
            uid: Some(uid),
            gid: Some(gid),
            ..FileAttributes::empty()
        };
        self.session
            .set_metadata(checked(path)?, attrs)
            .await
            .map_err(remote)
    }

    /// Kind of `path` itself (a symlink stays a symlink).
    pub async fn lstat(&mut self, path: &str) -> Result<Entry, TransferError> {
        let path = checked(path)?;
        let attrs = self.session.symlink_metadata(path).await.map_err(remote)?;
        Ok(entry(path::remote_file_name(path).to_string(), &attrs))
    }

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
                let bad = name.is_empty() || name == "." || name == ".." || name.contains('/');
                (!bad).then(|| entry(name, &e.metadata()))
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
