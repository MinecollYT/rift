//! One type over both backends, so the file panel drives SFTP and FTP the
//! same way, plus the panel actions built from [`FileTransfer`] calls
//! (recursive delete).

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

use super::ftp::{self, FtpTarget, FtpTransfer};
use super::sftp::{self, SftpTransfer};
use super::{Entry, EntryKind, FileTransfer, Progress, TransferError, path};
use crate::ssh::SessionHandle;

/// A connected backend.
#[derive(Debug)]
pub enum Remote {
    Sftp(SftpTransfer),
    Ftp(FtpTransfer),
}

/// How to open (another) connection to the same place: a channel on the
/// SSH session, or a new FTP login with the password already given.
#[derive(Clone)]
pub enum Opener {
    Sftp(SessionHandle),
    Ftp {
        target: FtpTarget,
        password: Zeroizing<String>,
    },
}

impl std::fmt::Debug for Opener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never prints the password.
        match self {
            Self::Sftp(_) => f.write_str("Opener::Sftp"),
            Self::Ftp { target, .. } => write!(f, "Opener::Ftp({}:{})", target.host, target.port),
        }
    }
}

impl Opener {
    pub async fn open(&self) -> Result<Remote, TransferError> {
        match self {
            Self::Sftp(session) => sftp::open(session).await.map(Remote::Sftp),
            Self::Ftp { target, password } => ftp::connect(target, password).await.map(Remote::Ftp),
        }
    }

    /// Whether chmod is offered (SFTP only).
    pub fn can_chmod(&self) -> bool {
        matches!(self, Self::Sftp(_))
    }
}

impl Remote {
    /// The login folder: the panel's start folder.
    pub async fn home(&mut self) -> Result<String, TransferError> {
        match self {
            Self::Sftp(s) => s.home().await,
            Self::Ftp(f) => f.home().await,
        }
    }

    /// `chmod`; FTP has no portable way, so it is refused there.
    pub async fn chmod(&mut self, path: &str, mode: u32) -> Result<(), TransferError> {
        match self {
            Self::Sftp(s) => s.chmod(path, mode).await,
            Self::Ftp(_) => Err(TransferError::Remote("chmod".into())),
        }
    }

    /// Like `stat`, but a symlink is reported as a symlink (SFTP); FTP
    /// listings already report links as links.
    async fn lstat(&mut self, path: &str) -> Result<Entry, TransferError> {
        match self {
            Self::Sftp(s) => s.lstat(path).await,
            Self::Ftp(f) => f.stat(path).await,
        }
    }

    /// Deletes a file, a symlink (never what it points to) or a folder with
    /// everything inside. Stops at the first error. Depth is capped so a
    /// server that reports a loop cannot keep it going forever.
    pub async fn remove_tree(&mut self, target: &str) -> Result<(), TransferError> {
        let entry = self.lstat(target).await?;
        if entry.kind != EntryKind::Dir {
            return self.remove_file(target).await;
        }
        Box::pin(self.remove_dir_all(target.to_string(), 0)).await
    }

    async fn remove_dir_all(&mut self, dir: String, depth: usize) -> Result<(), TransferError> {
        const MAX_DEPTH: usize = 64;
        if depth > MAX_DEPTH {
            return Err(TransferError::Remote(format!("{dir}: too deep")));
        }
        for e in self.list(&dir).await? {
            let child = path::remote_join(&dir, &e.name)
                .ok_or_else(|| TransferError::BadRemotePath(e.name.clone()))?;
            if e.kind == EntryKind::Dir {
                Box::pin(self.remove_dir_all(child, depth + 1)).await?;
            } else {
                self.remove_file(&child).await?;
            }
        }
        self.remove_dir(&dir).await
    }

    pub async fn close(self) {
        match self {
            Self::Sftp(s) => s.close().await,
            Self::Ftp(f) => {
                // A server that hangs on QUIT must not keep the task around.
                let _ = tokio::time::timeout(Duration::from_secs(3), f.quit()).await;
            }
        }
    }
}

impl FileTransfer for Remote {
    async fn list(&mut self, dir: &str) -> Result<Vec<Entry>, TransferError> {
        match self {
            Self::Sftp(s) => s.list(dir).await,
            Self::Ftp(f) => f.list(dir).await,
        }
    }

    async fn stat(&mut self, path: &str) -> Result<Entry, TransferError> {
        match self {
            Self::Sftp(s) => s.stat(path).await,
            Self::Ftp(f) => f.stat(path).await,
        }
    }

    async fn mkdir(&mut self, path: &str) -> Result<(), TransferError> {
        match self {
            Self::Sftp(s) => s.mkdir(path).await,
            Self::Ftp(f) => f.mkdir(path).await,
        }
    }

    async fn rename(&mut self, from: &str, to: &str) -> Result<(), TransferError> {
        match self {
            Self::Sftp(s) => s.rename(from, to).await,
            Self::Ftp(f) => f.rename(from, to).await,
        }
    }

    async fn remove_file(&mut self, path: &str) -> Result<(), TransferError> {
        match self {
            Self::Sftp(s) => s.remove_file(path).await,
            Self::Ftp(f) => f.remove_file(path).await,
        }
    }

    async fn remove_dir(&mut self, path: &str) -> Result<(), TransferError> {
        match self {
            Self::Sftp(s) => s.remove_dir(path).await,
            Self::Ftp(f) => f.remove_dir(path).await,
        }
    }

    async fn read_into<W: AsyncWrite + Unpin + Send>(
        &mut self,
        path: &str,
        sink: &mut W,
        progress: &mut Progress<'_>,
    ) -> Result<u64, TransferError> {
        match self {
            Self::Sftp(s) => s.read_into(path, sink, progress).await,
            Self::Ftp(f) => f.read_into(path, sink, progress).await,
        }
    }

    async fn write_from<R: AsyncRead + Unpin + Send>(
        &mut self,
        path: &str,
        source: &mut R,
        progress: &mut Progress<'_>,
    ) -> Result<u64, TransferError> {
        match self {
            Self::Sftp(s) => s.write_from(path, source, progress).await,
            Self::Ftp(f) => f.write_from(path, source, progress).await,
        }
    }
}
