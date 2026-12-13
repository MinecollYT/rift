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

    /// Deletes a file, a symlink (never what it points to) or a folder with
    /// everything inside. Stops at the first error.
    ///
    /// SFTP asks the server (`lstat`) whether something is a link. FTP has
    /// no `lstat`: the kind comes from the parent folder's listing, a
    /// folder is first tried with `DELE` (which removes a link, not its
    /// target), and without type information in a listing the delete is
    /// refused rather than risk walking through a link.
    pub async fn remove_tree(&mut self, target: &str) -> Result<(), TransferError> {
        match self {
            Self::Sftp(s) => {
                if s.lstat(target).await?.kind != EntryKind::Dir {
                    return s.remove_file(target).await;
                }
                Box::pin(remove_dir_all(s, target.to_string(), 0)).await
            }
            Self::Ftp(f) => remove_tree_typed(f, target).await,
        }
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

/// Deepest folder level a recursive delete goes into (a server reporting
/// a loop cannot keep it going forever).
const MAX_DEPTH: usize = 64;

fn too_deep(dir: &str) -> TransferError {
    TransferError::Remote(format!("{dir}: too deep"))
}

/// SFTP: `list` reports links as links (attributes are not followed).
async fn remove_dir_all<T: FileTransfer>(
    t: &mut T,
    dir: String,
    depth: usize,
) -> Result<(), TransferError> {
    if depth > MAX_DEPTH {
        return Err(too_deep(&dir));
    }
    for e in t.list(&dir).await? {
        let child = path::remote_join(&dir, &e.name)
            .ok_or_else(|| TransferError::BadRemotePath(e.name.clone()))?;
        if e.kind == EntryKind::Dir {
            Box::pin(remove_dir_all(t, child, depth + 1)).await?;
        } else {
            t.remove_file(&child).await?;
        }
    }
    t.remove_dir(&dir).await
}

/// A listing that also says whether every entry's kind is known.
pub trait ListTyped: FileTransfer {
    fn list_typed(
        &mut self,
        dir: &str,
    ) -> impl std::future::Future<Output = Result<(Vec<Entry>, bool), TransferError>> + Send;
}

impl ListTyped for FtpTransfer {
    async fn list_typed(&mut self, dir: &str) -> Result<(Vec<Entry>, bool), TransferError> {
        FtpTransfer::list_typed(self, dir).await
    }
}

/// Lists `dir`, refusing when the server does not say what entries are.
async fn typed<T: ListTyped>(t: &mut T, dir: &str) -> Result<Vec<Entry>, TransferError> {
    let (entries, all_typed) = t.list_typed(dir).await?;
    if all_typed {
        Ok(entries)
    } else {
        Err(TransferError::NoTypeInfo(dir.to_string()))
    }
}

/// Recursive delete for servers without `lstat` (FTP), see
/// [`Remote::remove_tree`].
pub async fn remove_tree_typed<T: ListTyped>(t: &mut T, target: &str) -> Result<(), TransferError> {
    let name = path::remote_file_name(target);
    let parent = path::remote_parent(target)
        .ok_or_else(|| TransferError::BadRemotePath(target.escape_debug().to_string()))?;
    let (entries, all_typed) = t.list_typed(&parent).await?;
    if !all_typed {
        // A file (or link) still goes with DELE; a folder is refused.
        return t
            .remove_file(target)
            .await
            .map_err(|_| TransferError::NoTypeInfo(target.to_string()));
    }
    let entry = entries
        .into_iter()
        .find(|e| e.name == name)
        .ok_or_else(|| TransferError::Remote(format!("{target}: not found")))?;
    if entry.kind != EntryKind::Dir {
        return t.remove_file(target).await;
    }
    Box::pin(remove_typed_dir(t, target.to_string(), 0)).await
}

async fn remove_typed_dir<T: ListTyped>(
    t: &mut T,
    dir: String,
    depth: usize,
) -> Result<(), TransferError> {
    if depth > MAX_DEPTH {
        return Err(too_deep(&dir));
    }
    // A link the server listed as a folder goes away here, as a link.
    if t.remove_file(&dir).await.is_ok() {
        return Ok(());
    }
    for e in typed(t, &dir).await? {
        let child = path::remote_join(&dir, &e.name)
            .ok_or_else(|| TransferError::BadRemotePath(e.name.clone()))?;
        if e.kind == EntryKind::Dir {
            Box::pin(remove_typed_dir(t, child, depth + 1)).await?;
        } else {
            t.remove_file(&child).await?;
        }
    }
    t.remove_dir(&dir).await
}

#[cfg(test)]
mod tests {
    //! A fake server whose listings follow links, like an FTP `MLSD` on a
    //! link to a folder does.

    use std::collections::BTreeMap;

    use super::*;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Node {
        File,
        Dir,
        /// Link to a folder; listing it lists the target.
        Link(&'static str),
    }

    struct Fake {
        nodes: BTreeMap<String, Node>,
        /// Report this kind for links in listings (a lying server: `Dir`).
        link_kind: EntryKind,
        typed: bool,
    }

    impl Fake {
        fn new(link_kind: EntryKind, typed: bool) -> Self {
            let mut nodes = BTreeMap::new();
            for (p, n) in [
                ("/data", Node::Dir),
                ("/data/precious.txt", Node::File),
                ("/data/sub", Node::Dir),
                ("/data/sub/x", Node::File),
                ("/top", Node::Dir),
                ("/top/a.txt", Node::File),
                ("/top/inner", Node::Dir),
                ("/top/inner/b.txt", Node::File),
                ("/top/link", Node::Link("/data")),
                ("/rootlink", Node::Link("/data")),
            ] {
                nodes.insert(p.to_string(), n);
            }
            Self {
                nodes,
                link_kind,
                typed,
            }
        }

        fn resolve(&self, dir: &str) -> String {
            match self.nodes.get(dir) {
                Some(Node::Link(to)) => (*to).to_string(),
                _ => dir.to_string(),
            }
        }

        fn has(&self, p: &str) -> bool {
            self.nodes.contains_key(p)
        }
    }

    fn gone() -> TransferError {
        TransferError::Remote("no such file".into())
    }

    impl FileTransfer for Fake {
        async fn list(&mut self, dir: &str) -> Result<Vec<Entry>, TransferError> {
            self.list_typed(dir).await.map(|(e, _)| e)
        }
        async fn stat(&mut self, _: &str) -> Result<Entry, TransferError> {
            Err(gone())
        }
        async fn mkdir(&mut self, _: &str) -> Result<(), TransferError> {
            Err(gone())
        }
        async fn rename(&mut self, _: &str, _: &str) -> Result<(), TransferError> {
            Err(gone())
        }
        /// `DELE`: files and links, never folders.
        async fn remove_file(&mut self, p: &str) -> Result<(), TransferError> {
            match self.nodes.get(p) {
                Some(Node::File | Node::Link(_)) => {
                    self.nodes.remove(p);
                    Ok(())
                }
                _ => Err(gone()),
            }
        }
        async fn remove_dir(&mut self, p: &str) -> Result<(), TransferError> {
            let prefix = format!("{p}/");
            if self.nodes.get(p) != Some(&Node::Dir)
                || self.nodes.keys().any(|k| k.starts_with(&prefix))
            {
                return Err(gone());
            }
            self.nodes.remove(p);
            Ok(())
        }
        async fn read_into<W: AsyncWrite + Unpin + Send>(
            &mut self,
            _: &str,
            _: &mut W,
            _: &mut Progress<'_>,
        ) -> Result<u64, TransferError> {
            Err(gone())
        }
        async fn write_from<R: AsyncRead + Unpin + Send>(
            &mut self,
            _: &str,
            _: &mut R,
            _: &mut Progress<'_>,
        ) -> Result<u64, TransferError> {
            Err(gone())
        }
    }

    impl ListTyped for Fake {
        async fn list_typed(&mut self, dir: &str) -> Result<(Vec<Entry>, bool), TransferError> {
            let real = self.resolve(dir);
            if self.nodes.get(&real) != Some(&Node::Dir) {
                return Err(gone());
            }
            let prefix = if real == "/" {
                "/".to_string()
            } else {
                format!("{real}/")
            };
            let entries = self
                .nodes
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix) && !k[prefix.len()..].contains('/'))
                .map(|(k, n)| Entry {
                    name: k[prefix.len()..].to_string(),
                    kind: match n {
                        Node::File => EntryKind::File,
                        Node::Dir => EntryKind::Dir,
                        Node::Link(_) => self.link_kind,
                    },
                    size: 0,
                    modified: None,
                    perms: None,
                })
                .collect();
            Ok((entries, self.typed))
        }
    }

    fn with_root(mut f: Fake) -> Fake {
        f.nodes.insert("/".into(), Node::Dir);
        f
    }

    #[tokio::test]
    async fn links_inside_a_folder_are_removed_not_followed() {
        for link_kind in [EntryKind::Symlink, EntryKind::Dir] {
            let mut f = with_root(Fake::new(link_kind, true));
            remove_tree_typed(&mut f, "/top").await.unwrap();
            assert!(!f.has("/top") && !f.has("/top/link"), "{link_kind:?}");
            assert!(
                f.has("/data/precious.txt") && f.has("/data/sub/x"),
                "{link_kind:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_link_as_target_is_removed_as_a_link() {
        for link_kind in [EntryKind::Symlink, EntryKind::Dir] {
            let mut f = with_root(Fake::new(link_kind, true));
            remove_tree_typed(&mut f, "/rootlink").await.unwrap();
            assert!(!f.has("/rootlink"));
            assert!(f.has("/data/precious.txt") && f.has("/data/sub/x"));
        }
    }

    #[tokio::test]
    async fn without_type_information_nothing_is_deleted() {
        let mut f = with_root(Fake::new(EntryKind::Dir, false));
        let before = f.nodes.len();
        assert!(matches!(
            remove_tree_typed(&mut f, "/top").await,
            Err(TransferError::NoTypeInfo(_))
        ));
        assert_eq!(f.nodes.len(), before);
        // Single files and links still go.
        remove_tree_typed(&mut f, "/top/a.txt").await.unwrap();
        remove_tree_typed(&mut f, "/rootlink").await.unwrap();
        assert!(f.has("/data/precious.txt") && !f.has("/rootlink"));
    }

    #[tokio::test]
    async fn files_and_missing_targets() {
        let mut f = with_root(Fake::new(EntryKind::Symlink, true));
        remove_tree_typed(&mut f, "/top/a.txt").await.unwrap();
        assert!(!f.has("/top/a.txt"));
        assert!(remove_tree_typed(&mut f, "/nope").await.is_err());
        assert!(remove_tree_typed(&mut f, "/").await.is_err());
    }
}
