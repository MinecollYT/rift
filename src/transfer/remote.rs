//! One type over both backends, so the file panel drives SFTP and FTP the
//! same way, plus the panel actions built from [`FileTransfer`] calls
//! (recursive delete, permissions and owners, the server's accounts).
//!
//! Everything recursive here follows one rule: never walk through a symlink.
//! A link to `/` inside a folder that the user deletes must cost the link, not
//! the server. SFTP can ask whether something is a link; FTP cannot, so its
//! recursive delete has a more careful variant ([`remove_tree_typed`]).

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use rust_i18n::t;
use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

use super::ftp::{self, FtpTarget, FtpTransfer};
use super::perms::{self, Accounts, PermState, Recurse};
use super::sftp::{self, SftpTransfer};
use super::{Entry, EntryKind, FileTransfer, Progress, TransferError, path};
use crate::ssh::SessionHandle;

/// How long closing an FTP connection waits for the answer to `QUIT`.
const QUIT_TIMEOUT: Duration = Duration::from_secs(3);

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
    /// Opens one more connection. Transfers get their own, so the panel can
    /// go on listing folders meanwhile.
    pub async fn open(&self) -> Result<Remote, TransferError> {
        match self {
            Self::Sftp(session) => sftp::open(session).await.map(Remote::Sftp),
            Self::Ftp { target, password } => ftp::connect(target, password).await.map(Remote::Ftp),
        }
    }

    /// Owner and group changes and recursive changes: SFTP only (FTP has
    /// no chown, and its listings cannot be trusted to show links).
    pub fn is_sftp(&self) -> bool {
        matches!(self, Self::Sftp(_))
    }

    /// The SSH session, for `getent` when the account files are unreadable.
    pub fn session(&self) -> Option<&SessionHandle> {
        match self {
            Self::Sftp(s) => Some(s),
            Self::Ftp { .. } => None,
        }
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

    /// Applies `change` to `target` (as `listed`, the panel's entry) and,
    /// with [`AttrChange::recurse`], to what is inside a folder. Links are
    /// never changed or followed; entries that changed between listing and
    /// change are skipped (see [`SftpTransfer::set_attrs_checked`]).
    pub async fn apply_attrs(
        &mut self,
        target: &str,
        listed: &Entry,
        change: &AttrChange,
    ) -> Result<Applied, TransferError> {
        match self {
            Self::Sftp(s) => apply_attrs_sftp(s, target, change).await,
            Self::Ftp(f) => apply_attrs_ftp(f, target, listed, change).await,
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

    /// Ends the connection; for SFTP only its channel.
    pub async fn close(self) {
        match self {
            Self::Sftp(s) => s.close().await,
            Self::Ftp(f) => {
                // A server that hangs on QUIT must not keep the task around.
                let _ = tokio::time::timeout(QUIT_TIMEOUT, f.quit()).await;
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

/// A change from the permissions dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttrChange {
    /// New permission bits (mixed bits stay); `None`: unchanged.
    pub perms: Option<PermState>,
    /// New owner / group; `None`: unchanged.
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    /// Also inside the selected folders.
    pub recurse: Option<Recurse>,
}

/// The change keeps some bits as they were, but the server never said how
/// they were.
fn unknown_perms(path: &str) -> TransferError {
    TransferError::Remote(t!("files.perms_unknown", path = path).into())
}

/// What a permissions change did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Applied {
    /// Entries that now have the new permissions or owner. Entries that had
    /// them already are not counted.
    pub changed: usize,
    /// Entries that were no longer what the listing showed (a link
    /// swapped in, replaced files): left alone, never followed.
    pub skipped: usize,
}

impl Applied {
    const NOTHING: Self = Self {
        changed: 0,
        skipped: 0,
    };
    const CHANGED_ONE: Self = Self {
        changed: 1,
        skipped: 0,
    };
    const SKIPPED_ONE: Self = Self {
        changed: 0,
        skipped: 1,
    };
}

impl std::ops::AddAssign for Applied {
    fn add_assign(&mut self, o: Self) {
        self.changed += o.changed;
        self.skipped += o.skipped;
    }
}

/// [`Remote::apply_attrs`] over SFTP: the entry itself and, with a
/// recursion rule, everything inside it.
async fn apply_attrs_sftp(
    s: &mut SftpTransfer,
    target: &str,
    change: &AttrChange,
) -> Result<Applied, TransferError> {
    // Asked again instead of trusting the panel's listing, which may be
    // minutes old.
    let e = s.lstat(target).await?;
    if e.kind == EntryKind::Symlink {
        return Ok(Applied::NOTHING);
    }
    let (mut n, now) = apply_one(s, target, &e, change, None).await?;
    if e.kind == EntryKind::Dir
        && n.skipped == 0
        && let Some(rule) = change.recurse
    {
        n += Box::pin(apply_tree(s, target.to_string(), &now, change, rule, 0)).await?;
    }
    Ok(n)
}

/// [`Remote::apply_attrs`] over FTP: the permissions of the one entry, with
/// `SITE CHMOD`. There is no `lstat`, so whether the entry is a link and
/// which bits it had comes from the panel's listing.
async fn apply_attrs_ftp(
    f: &mut FtpTransfer,
    target: &str,
    listed: &Entry,
    change: &AttrChange,
) -> Result<Applied, TransferError> {
    if change.uid.is_some() || change.gid.is_some() || change.recurse.is_some() {
        return Err(TransferError::Remote(t!("files.ftp_no_owner").into()));
    }
    let Some(state) = &change.perms else {
        return Ok(Applied::NOTHING);
    };
    if listed.kind == EntryKind::Symlink {
        return Ok(Applied::NOTHING);
    }
    let mode = match listed.perms {
        Some(old) => state.apply(old),
        // Without the old bits only a change that decides every bit works.
        None if state.mixed == 0 => state.on,
        None => return Err(unknown_perms(target)),
    };
    if listed.perms == Some(mode) {
        return Ok(Applied::NOTHING);
    }
    f.chmod(target, mode).await?;
    Ok(Applied::CHANGED_ONE)
}

/// Changes one entry. `e` is the entry as listed, `inside` the recursion
/// rule for something inside a selected folder (`None`: the selected entry
/// itself). Also returns the entry as it should be now, which
/// [`apply_tree`] compares with the server before it enters a folder.
async fn apply_one(
    s: &mut SftpTransfer,
    path: &str,
    e: &Entry,
    change: &AttrChange,
    inside: Option<Recurse>,
) -> Result<(Applied, Entry), TransferError> {
    let same = || Ok((Applied::NOTHING, e.clone()));
    if let Some(rule) = inside
        && !rule.touches(e.kind)
    {
        return same();
    }
    // The new mode, or `None` when the entry has it already.
    let mut mode = None;
    if let Some(state) = &change.perms {
        mode = match (e.perms, inside) {
            (Some(old), Some(rule)) => rule.apply(state, e.kind, old),
            (Some(old), None) => Some(state.apply(old)),
            (None, _) if state.mixed == 0 => Some(state.on),
            (None, _) => return Err(unknown_perms(path)),
        }
        .filter(|m| e.perms != Some(*m));
    }
    // SFTP sets user and group together, so the one that stays has to be sent
    // along and must be known.
    let mut owner = None;
    if change.uid.is_some() || change.gid.is_some() {
        let (Some(uid), Some(gid)) = (change.uid.or(e.uid), change.gid.or(e.gid)) else {
            return Err(TransferError::Remote(
                t!("files.owner_unknown", path = path).into(),
            ));
        };
        owner = ((Some(uid), Some(gid)) != (e.uid, e.gid)).then_some((uid, gid));
    }
    if mode.is_none() && owner.is_none() {
        return same();
    }
    if !s.set_attrs_checked(path, e, mode, owner).await? {
        return Ok((Applied::SKIPPED_ONE, e.clone()));
    }
    // What the server should report from now on.
    let mut now = e.clone();
    now.perms = mode.or(now.perms);
    if let Some((uid, gid)) = owner {
        (now.uid, now.gid) = (Some(uid), Some(gid));
    }
    Ok((Applied::CHANGED_ONE, now))
}

/// Changes what is inside `dir`, depth first; `dir` itself is done already and
/// should look like `listed` now. SFTP listings report links as links,
/// and every folder is checked again (`lstat`) right before it is listed,
/// so the walk never enters a link, also not one swapped in meanwhile.
async fn apply_tree(
    s: &mut SftpTransfer,
    dir: String,
    listed: &Entry,
    change: &AttrChange,
    rule: Recurse,
    depth: usize,
) -> Result<Applied, TransferError> {
    if depth > MAX_DEPTH {
        return Err(too_deep(&dir));
    }
    let now = s.lstat(&dir).await?;
    if !perms::same_object(listed, &now) {
        return Ok(Applied::SKIPPED_ONE);
    }
    let mut n = Applied::NOTHING;
    for e in s.list(&dir).await? {
        let child = path::remote_join(&dir, &e.name)
            .ok_or_else(|| TransferError::BadRemotePath(e.name.clone()))?;
        let (done, now) = apply_one(s, &child, &e, change, Some(rule)).await?;
        n += done;
        // A skipped folder is not entered: it is not what was listed.
        if e.kind == EntryKind::Dir && done.skipped == 0 {
            n += Box::pin(apply_tree(s, child, &now, change, rule, depth + 1)).await?;
        }
    }
    Ok(n)
}

/// Users and groups of the server: `/etc/passwd` and `/etc/group` over
/// SFTP, else `getent` on the SSH session. Empty when neither works (the
/// dialog then takes numbers).
pub async fn load_accounts(remote: &mut Remote, session: Option<&SessionHandle>) -> Accounts {
    let mut acc = Accounts::default();
    if let Remote::Sftp(s) = remote {
        if let Some(text) = read_capped(s, "/etc/passwd").await {
            acc.users = perms::parse_passwd(&text);
        }
        if let Some(text) = read_capped(s, "/etc/group").await {
            acc.groups = perms::parse_group(&text);
        }
    }
    if let Some(ssh) = session {
        if acc.users.is_empty()
            && let Ok(Ok(out)) = ssh.exec("getent passwd".into()).await
        {
            acc.users = perms::parse_passwd(out.as_bytes());
        }
        if acc.groups.is_empty()
            && let Ok(Ok(out)) = ssh.exec("getent group".into()).await
        {
            acc.groups = perms::parse_group(out.as_bytes());
        }
    }
    acc
}

/// Up to [`perms::ACCOUNTS_CAP`] bytes of a remote file; the transfer
/// stops there. `None` when it cannot be read.
async fn read_capped<T: FileTransfer>(t: &mut T, path: &str) -> Option<Vec<u8>> {
    let mut sink = Capped(Vec::new());
    let cancel = super::Cancel::default();
    let mut progress = Progress {
        total: None,
        cancel: &cancel,
        on_progress: &mut |_, _| {},
    };
    match t.read_into(path, &mut sink, &mut progress).await {
        Ok(_) => Some(sink.0),
        // Stopped by the cap: what fits is used.
        Err(_) if sink.0.len() >= perms::ACCOUNTS_CAP => Some(sink.0),
        Err(_) => None,
    }
}

/// Keeps the first [`perms::ACCOUNTS_CAP`] bytes, then refuses more.
struct Capped(Vec<u8>);

impl AsyncWrite for Capped {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let room = perms::ACCOUNTS_CAP - self.0.len();
        if room == 0 {
            return Poll::Ready(Err(std::io::Error::other("account file too large")));
        }
        let n = buf.len().min(room);
        self.0.extend_from_slice(&buf[..n]);
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// Deepest folder level a recursive delete or permission change goes into (a
/// server reporting a loop cannot keep it going forever).
const MAX_DEPTH: usize = 64;

/// Error for a folder below [`MAX_DEPTH`]; the action stops there.
fn too_deep(dir: &str) -> TransferError {
    TransferError::Remote(format!("{dir}: too deep"))
}

/// Deletes the folder `dir` with everything inside, for SFTP: its `list`
/// reports links as links, so they are removed like files.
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

/// A listing that also says whether every entry's kind is known. A trait so
/// that the tests can run the FTP delete against a fake server.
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
    // What `target` is stands in the listing of its parent folder.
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

/// Deletes the folder `dir` with everything inside, for [`remove_tree_typed`].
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
        /// Whether listings claim to know every entry's kind.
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

        /// Where listing `dir` really leads.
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
                    uid: None,
                    gid: None,
                    owner: None,
                    group: None,
                })
                .collect();
            Ok((entries, self.typed))
        }
    }

    /// Adds `/`, so that entries at the top have a parent to be listed in.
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
