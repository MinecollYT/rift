//! Transfer tests: SFTP against a small temp-dir SFTP server (in memory over
//! a pipe, and over a real SSH session in `ssh::tests`), FTP and FTPS
//! against an in-process libunftp server on 127.0.0.1.

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use russh_sftp::protocol::{
    Attrs, Data, File as SftpFile, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode,
    Version,
};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

use super::ftp::{self, FtpTarget, Security};
use super::sftp::SftpTransfer;
use super::{Cancel, EntryKind, FileTransfer, PART_SUFFIX, TransferError, download, upload};
use crate::model::PinMode;

// ------------------------------------------------------------ SFTP server

/// Minimal SFTP server over a local folder. With `evil`, every listing also
/// carries names a hostile server could send.
pub(crate) struct FsSftp {
    root: PathBuf,
    files: HashMap<String, std::fs::File>,
    dirs: HashMap<String, Vec<SftpFile>>,
    next: u32,
    evil: bool,
    /// Every SETSTAT and FSETSTAT (path, attributes), recorded instead of
    /// applied.
    pub(crate) setstats: Arc<std::sync::Mutex<Vec<(String, FileAttributes)>>>,
    /// Server path of each open file handle.
    file_paths: HashMap<String, String>,
    /// Paths that become links to a root-owned file once their folder was
    /// listed (an attacker swapping them between listing and change).
    pub(crate) swap_on_list: Arc<std::sync::Mutex<Vec<String>>>,
    swapped: std::collections::HashSet<String>,
    /// Every folder listed (OPENDIR), in order.
    pub(crate) listed: Arc<std::sync::Mutex<Vec<String>>>,
    /// Permissions and owners set so far, shown by later stats.
    set: HashMap<String, FileAttributes>,
}

/// What a swapped path shows: `lstat` a link, `stat`/`fstat` the
/// root-owned file it points to.
fn swapped_attrs(link: bool) -> FileAttributes {
    let mut a = FileAttributes::empty();
    if link {
        a.set_symlink(true);
    } else {
        a.set_regular(true);
    }
    a.permissions = Some(a.permissions.unwrap_or(0) | 0o640);
    a.uid = Some(0);
    a.gid = Some(0);
    a.size = Some(999);
    a
}

pub(crate) const EVIL_NAMES: [&str; 5] = ["../../evil.txt", "..", ".", "a\\..\\b.txt", "/abs.txt"];

impl FsSftp {
    pub(crate) fn new(root: &Path, evil: bool) -> Self {
        Self {
            root: root.to_path_buf(),
            files: HashMap::new(),
            dirs: HashMap::new(),
            next: 0,
            evil,
            setstats: Arc::default(),
            file_paths: HashMap::new(),
            swap_on_list: Arc::default(),
            swapped: Default::default(),
            listed: Arc::default(),
            set: HashMap::new(),
        }
    }

    /// Server path to local path; the test server itself stays in `root`.
    fn local(&self, path: &str) -> Result<PathBuf, StatusCode> {
        let rel = path.trim_start_matches('/');
        if rel.split(['/', '\\']).any(|s| s == "..") {
            return Err(StatusCode::PermissionDenied);
        }
        Ok(if rel.is_empty() || rel == "." {
            self.root.clone()
        } else {
            self.root.join(rel)
        })
    }

    /// `attrs` of `path` with what SETSTAT changed on it.
    fn with_set(&self, path: &str, mut attrs: FileAttributes) -> FileAttributes {
        if let Some(set) = self.set.get(path) {
            if let Some(p) = set.permissions {
                let kind = attrs.permissions.unwrap_or(0) & !0o7777;
                attrs.permissions = Some(kind | p);
            }
            attrs.uid = set.uid.or(attrs.uid);
            attrs.gid = set.gid.or(attrs.gid);
        }
        attrs
    }

    /// Records a SETSTAT / FSETSTAT and keeps its values for later stats.
    fn record(&mut self, path: String, attrs: FileAttributes) {
        let e = self
            .set
            .entry(path.clone())
            .or_insert_with(FileAttributes::empty);
        e.permissions = attrs.permissions.or(e.permissions);
        e.uid = attrs.uid.or(e.uid);
        e.gid = attrs.gid.or(e.gid);
        self.setstats.lock().unwrap().push((path, attrs));
    }

    fn handle(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en-US".into(),
    }
}

fn io_code(e: std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn key(h: &russh_sftp::protocol::SftpHandle) -> String {
    String::from_utf8_lossy(h.as_ref()).into_owned()
}

impl russh_sftp::server::Handler for FsSftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.local(&filename)?;
        let file = std::fs::OpenOptions::new()
            .read(pflags.contains(OpenFlags::READ))
            .write(pflags.contains(OpenFlags::WRITE))
            .create(pflags.contains(OpenFlags::CREATE))
            .truncate(pflags.contains(OpenFlags::TRUNCATE))
            .open(path)
            .map_err(io_code)?;
        let h = self.handle("f");
        self.files.insert(h.clone(), file);
        self.file_paths.insert(h.clone(), filename);
        Ok(Handle {
            id,
            handle: h.into(),
        })
    }

    async fn close(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Status, Self::Error> {
        let h = key(&handle);
        self.files.remove(&h);
        self.file_paths.remove(&h);
        self.dirs.remove(&h);
        Ok(ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let f = self
            .files
            .get_mut(&key(&handle))
            .ok_or(StatusCode::Failure)?;
        f.seek(SeekFrom::Start(offset)).map_err(io_code)?;
        let mut data = vec![0; len.min(64 * 1024) as usize];
        let n = f.read(&mut data).map_err(io_code)?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(n);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let f = self
            .files
            .get_mut(&key(&handle))
            .ok_or(StatusCode::Failure)?;
        f.seek(SeekFrom::Start(offset)).map_err(io_code)?;
        f.write_all(&data).map_err(io_code)?;
        Ok(ok(id))
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let meta = std::fs::metadata(self.local(&path)?).map_err(io_code)?;
        Ok(Attrs {
            id,
            attrs: self.with_set(&path, FileAttributes::from(&meta)),
        })
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        if self.swapped.contains(&path) {
            return Ok(Attrs {
                id,
                attrs: swapped_attrs(true),
            });
        }
        self.stat(id, path).await
    }

    async fn fstat(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Attrs, Self::Error> {
        let h = key(&handle);
        let path = self.file_paths.get(&h).ok_or(StatusCode::Failure)?;
        if self.swapped.contains(path) {
            return Ok(Attrs {
                id,
                attrs: swapped_attrs(false),
            });
        }
        let meta = self
            .files
            .get(&h)
            .ok_or(StatusCode::Failure)?
            .metadata()
            .map_err(io_code)?;
        Ok(Attrs {
            id,
            attrs: self.with_set(path, FileAttributes::from(&meta)),
        })
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let path = self
            .file_paths
            .get(&key(&handle))
            .ok_or(StatusCode::Failure)?
            .clone();
        self.record(path, attrs);
        Ok(ok(id))
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        self.local(&path)?;
        self.record(path, attrs);
        Ok(ok(id))
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        self.listed.lock().unwrap().push(path.clone());
        let prefix = format!("{}/", path.trim_end_matches('/'));
        for p in self.swap_on_list.lock().unwrap().iter() {
            if p.strip_prefix(&prefix).is_some_and(|n| !n.contains('/')) {
                self.swapped.insert(p.clone());
            }
        }
        let dir = self.local(&path)?;
        let mut list = Vec::new();
        for e in std::fs::read_dir(dir).map_err(io_code)? {
            let e = e.map_err(io_code)?;
            let meta = e.metadata().map_err(io_code)?;
            let name = e.file_name().to_string_lossy().into_owned();
            let attrs = self.with_set(&format!("{prefix}{name}"), FileAttributes::from(&meta));
            list.push(SftpFile {
                filename: name,
                longname: String::new(),
                attrs,
            });
        }
        if self.evil {
            for name in EVIL_NAMES {
                let mut attrs = FileAttributes::empty();
                attrs.set_regular(true);
                attrs.size = Some(1);
                list.push(SftpFile {
                    filename: name.into(),
                    longname: String::new(),
                    attrs,
                });
            }
        }
        let h = self.handle("d");
        self.dirs.insert(h.clone(), list);
        Ok(Handle {
            id,
            handle: h.into(),
        })
    }

    async fn readdir(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<Name, Self::Error> {
        let files = self
            .dirs
            .get_mut(&key(&handle))
            .ok_or(StatusCode::Failure)?;
        if files.is_empty() {
            return Err(StatusCode::Eof);
        }
        Ok(Name {
            id,
            files: std::mem::take(files),
        })
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        std::fs::remove_file(self.local(&filename)?).map_err(io_code)?;
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _: FileAttributes,
    ) -> Result<Status, Self::Error> {
        std::fs::create_dir(self.local(&path)?).map_err(io_code)?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        std::fs::remove_dir(self.local(&path)?).map_err(io_code)?;
        Ok(ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        std::fs::rename(self.local(&oldpath)?, self.local(&newpath)?).map_err(io_code)?;
        Ok(ok(id))
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let p = if path == "." || path.is_empty() {
            "/".to_string()
        } else {
            path
        };
        Ok(Name {
            id,
            files: vec![SftpFile {
                filename: p,
                longname: String::new(),
                attrs: FileAttributes::empty(),
            }],
        })
    }
}

/// SFTP client and server over an in-memory pipe.
pub(crate) async fn sftp_pair(root: &Path, evil: bool) -> SftpTransfer {
    let (client, server) = tokio::io::duplex(256 * 1024);
    russh_sftp::server::run(server, FsSftp::new(root, evil)).await;
    SftpTransfer::over(client).await.unwrap()
}

// ------------------------------------------------------------ FTP server

const FTP_USER: &str = "alice";
const FTP_PASS: &str = "s3cret";

#[derive(Debug)]
struct PwAuth;

#[async_trait::async_trait]
impl unftp_core::auth::Authenticator for PwAuth {
    async fn authenticate(
        &self,
        username: &str,
        creds: &unftp_core::auth::Credentials,
    ) -> Result<unftp_core::auth::Principal, unftp_core::auth::AuthenticationError> {
        if username == FTP_USER && creds.password.as_deref() == Some(FTP_PASS) {
            Ok(unftp_core::auth::Principal {
                username: username.into(),
            })
        } else {
            Err(unftp_core::auth::AuthenticationError::BadPassword)
        }
    }
}

/// Certificates for 127.0.0.1: the CA (as a root store) and the server's
/// cert + key as PEM files in `dir`.
struct TestPki {
    roots: Arc<rustls::RootCertStore>,
    cert_file: PathBuf,
    key_file: PathBuf,
    /// Fingerprint of the server certificate.
    fingerprint: String,
}

fn pki(dir: &Path) -> TestPki {
    use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = CertifiedIssuer::self_signed(ca_params, KeyPair::generate().unwrap()).unwrap();
    let leaf_key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["127.0.0.1".to_string()])
        .unwrap()
        .signed_by(&leaf_key, &ca)
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.der().clone()).unwrap();
    let cert_file = dir.join("server.pem");
    let key_file = dir.join("server.key");
    std::fs::write(&cert_file, leaf.pem()).unwrap();
    std::fs::write(&key_file, leaf_key.serialize_pem()).unwrap();
    TestPki {
        roots: Arc::new(roots),
        cert_file,
        key_file,
        fingerprint: super::tls::fingerprint(leaf.der()),
    }
}

/// Passive data ports from the OS (port 0) instead of a fixed range.
/// libunftp tries only 9 random ports of its range and then answers PASV
/// with "425 No data connection established". On Windows, Hyper-V, WSL and
/// Docker reserve large blocks of the dynamic range (here 50000-50912 of
/// the old 50000-50999), so most PASV commands failed: the flaky tests.
#[derive(Debug)]
struct AnyFreePort;

#[async_trait::async_trait]
impl libunftp::options::Binder for AnyFreePort {
    async fn bind(
        &mut self,
        local_addr: std::net::IpAddr,
        _: std::ops::RangeInclusive<u16>,
    ) -> std::io::Result<tokio::net::TcpSocket> {
        let s = tokio::net::TcpSocket::new_v4()?;
        s.bind(std::net::SocketAddr::new(local_addr, 0))?;
        Ok(s)
    }
}

/// libunftp on 127.0.0.1 serving `root`; FTPS (explicit) when `tls` is set,
/// plain FTP allowed either way.
async fn ftp_server(root: &Path, tls: Option<&TestPki>) -> u16 {
    let root = root.to_path_buf();
    let mut builder = libunftp::ServerBuilder::with_authenticator(
        Box::new(move || unftp_sbe_fs::Filesystem::new(root.clone()).unwrap()),
        Arc::new(PwAuth),
    )
    .greeting("rift test")
    .binder(AnyFreePort);
    if let Some(p) = tls {
        builder = builder.ftps(p.cert_file.clone(), p.key_file.clone());
    }
    let server = builder.build().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(server.listen_with_listener(listener));
    port
}

fn target(port: u16, security: Security, roots: Arc<rustls::RootCertStore>) -> FtpTarget {
    FtpTarget {
        host: "127.0.0.1".into(),
        port,
        security,
        username: FTP_USER.into(),
        tls_pin: None,
        pin_mode: PinMode::Lenient,
        timeout: Duration::from_secs(10),
        roots,
    }
}

fn pass() -> Zeroizing<String> {
    Zeroizing::new(FTP_PASS.into())
}

/// Roots that trust none of the test certificates (an unrelated CA).
fn no_roots() -> Arc<rustls::RootCertStore> {
    let dir = tempfile::tempdir().unwrap();
    pki(dir.path()).roots
}

// ------------------------------------------------------------ shared checks

/// Upload, list, stat, rename, download, mkdir, delete on any backend.
/// `remote_root` is the folder on the server, `local` a local scratch dir.
async fn round_trip<T: FileTransfer>(t: &mut T, remote_root: &str, local: &Path) {
    let src = local.join("up.bin");
    let payload: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &payload).unwrap();
    let cancel = Cancel::default();
    let mut last = (0, None);
    let remote = upload(t, &src, remote_root, &cancel, &mut |d, total| {
        last = (d, total)
    })
    .await
    .unwrap();
    assert_eq!(last, (200_000, Some(200_000)));
    let dir = remote_root.trim_end_matches('/');
    assert_eq!(remote, format!("{dir}/up.bin"));

    let names: Vec<String> = t
        .list(remote_root)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(names.contains(&"up.bin".to_string()), "{names:?}");

    let st = t.stat(&remote).await.unwrap();
    assert_eq!((st.kind, st.size), (EntryKind::File, 200_000));

    let renamed = format!("{dir}/renamed.bin");
    t.rename(&remote, &renamed).await.unwrap();

    let dl = local.join("dl");
    std::fs::create_dir(&dl).unwrap();
    let got = download(t, &renamed, &dl, &cancel, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(got, dl.join("renamed.bin"));
    assert_eq!(std::fs::read(&got).unwrap(), payload);
    assert!(!dl.join(format!("renamed.bin{PART_SUFFIX}")).exists());

    // An existing local file is never overwritten.
    std::fs::write(&got, b"mine").unwrap();
    let again = download(t, &renamed, &dl, &cancel, &mut |_, _| {}).await;
    assert!(
        matches!(again, Err(TransferError::LocalExists(_))),
        "{again:?}"
    );
    assert_eq!(std::fs::read(&got).unwrap(), b"mine");

    let sub = format!("{dir}/sub");
    t.mkdir(&sub).await.unwrap();
    let listed = t.list(remote_root).await.unwrap();
    assert!(
        listed
            .iter()
            .any(|e| e.name == "sub" && e.kind == EntryKind::Dir),
        "{listed:?}"
    );
    t.remove_dir(&sub).await.unwrap();
    t.remove_file(&renamed).await.unwrap();
    let left: Vec<String> = t
        .list(remote_root)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A cancelled download leaves no file behind; a cancelled upload removes
/// the remote part.
async fn cancel_cleans_up<T: FileTransfer>(t: &mut T, remote_root: &str, local: &Path) {
    let src = local.join("big.bin");
    std::fs::write(&src, vec![7u8; 512 * 1024]).unwrap();
    let cancel = Cancel::default();
    let c = cancel.clone();
    let r = upload(t, &src, remote_root, &cancel, &mut |done, _| {
        if done > 0 {
            c.cancel();
        }
    })
    .await;
    assert!(matches!(r, Err(TransferError::Cancelled)), "{r:?}");
    let names: Vec<String> = t
        .list(remote_root)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(!names.contains(&"big.bin".to_string()), "{names:?}");

    // Put it there properly, then cancel the download.
    let ok = Cancel::default();
    let remote = upload(t, &src, remote_root, &ok, &mut |_, _| {})
        .await
        .unwrap();
    let dl = local.join("dl-cancel");
    std::fs::create_dir(&dl).unwrap();
    let cancel = Cancel::default();
    let c = cancel.clone();
    let r = download(t, &remote, &dl, &cancel, &mut |done, _| {
        if done > 0 {
            c.cancel();
        }
    })
    .await;
    assert!(matches!(r, Err(TransferError::Cancelled)), "{r:?}");
    assert_eq!(
        std::fs::read_dir(&dl).unwrap().count(),
        0,
        "nothing left behind"
    );

    // A cancelled upload over an existing file leaves that file as it was.
    std::fs::write(&src, vec![9u8; 1024 * 1024]).unwrap();
    let cancel = Cancel::default();
    let c = cancel.clone();
    let r = upload(t, &src, remote_root, &cancel, &mut |done, _| {
        if done > 0 {
            c.cancel();
        }
    })
    .await;
    assert!(matches!(r, Err(TransferError::Cancelled)), "{r:?}");
    let left = t.list(remote_root).await.unwrap();
    let old = left
        .iter()
        .find(|e| e.name == "big.bin")
        .expect("old file kept");
    assert_eq!(old.size, 512 * 1024);
    assert!(
        !left.iter().any(|e| e.name.ends_with(PART_SUFFIX)),
        "part removed"
    );
    t.remove_file(&remote).await.unwrap();
}

// ------------------------------------------------------------ SFTP tests

type SetStats = Arc<std::sync::Mutex<Vec<(String, FileAttributes)>>>;

/// [`sftp_pair`] that also hands out the server's SETSTAT record.
async fn sftp_pair_recording(root: &Path) -> (SftpTransfer, SetStats) {
    let (client, server) = tokio::io::duplex(256 * 1024);
    let fs = FsSftp::new(root, false);
    let calls = fs.setstats.clone();
    russh_sftp::server::run(server, fs).await;
    (SftpTransfer::over(client).await.unwrap(), calls)
}

/// Recursive permissions: folders get the bits, files keep their execute
/// bits (`X`), and owner changes keep the other id.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_recursive_permissions_and_owner() {
    use super::perms::{PermState, Recurse};
    use super::remote::{AttrChange, Remote};
    let root = tempfile::tempdir().unwrap();
    let site = root.path().join("site");
    std::fs::create_dir_all(site.join("sub")).unwrap();
    std::fs::write(site.join("a.txt"), b"a").unwrap();
    std::fs::write(site.join("sub").join("b.sh"), b"b").unwrap();
    let (t, calls) = sftp_pair_recording(root.path()).await;
    let mut r = Remote::Sftp(t);
    let listed = r.stat("/site").await.unwrap();
    let mut old = HashMap::new();
    for p in ["/site", "/site/a.txt", "/site/sub", "/site/sub/b.sh"] {
        let e = r.stat(p).await.unwrap();
        old.insert(p.to_string(), (e.perms.unwrap_or(0), e.uid, e.gid));
    }

    let change = AttrChange {
        perms: Some(PermState::exact(0o750)),
        recurse: Some(Recurse::default()),
        ..AttrChange::default()
    };
    r.apply_attrs("/site", &listed, &change).await.unwrap();
    let modes: HashMap<String, u32> = calls
        .lock()
        .unwrap()
        .drain(..)
        .map(|(p, a)| (p, a.permissions.unwrap()))
        .collect();
    for dir in ["/site", "/site/sub"] {
        if old[dir].0 != 0o750 {
            assert_eq!(modes[dir], 0o750, "{dir}");
        }
    }
    for file in ["/site/a.txt", "/site/sub/b.sh"] {
        let want = (0o750 & !0o111) | (old[file].0 & 0o111);
        assert_eq!(
            modes.get(file).copied().unwrap_or(old[file].0),
            want,
            "{file}"
        );
    }

    // Folders only: no file is touched.
    let dirs = AttrChange {
        perms: Some(PermState::exact(0o700)),
        recurse: Some(Recurse {
            files: false,
            ..Recurse::default()
        }),
        ..AttrChange::default()
    };
    r.apply_attrs("/site", &listed, &dirs).await.unwrap();
    assert!(
        calls
            .lock()
            .unwrap()
            .drain(..)
            .all(|(p, _)| !p.ends_with(".txt") && !p.ends_with(".sh"))
    );

    // Owner only: the group stays what it was.
    let own = AttrChange {
        uid: Some(4242),
        ..AttrChange::default()
    };
    let file = r.stat("/site/a.txt").await.unwrap();
    if file.uid.is_some() && file.gid.is_some() {
        r.apply_attrs("/site/a.txt", &file, &own).await.unwrap();
        let got = calls.lock().unwrap().drain(..).collect::<Vec<_>>();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].1.uid, got[0].1.gid), (Some(4242), file.gid));
        assert_eq!(got[0].1.permissions, None);
    }
}

/// A file and a folder swapped for links between listing and change are
/// skipped: nothing is set on them or through them, and the walk never
/// lists the swapped folder.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_recursive_change_skips_links_swapped_in() {
    use super::perms::{PermState, Recurse};
    use super::remote::{AttrChange, Remote};
    let root = tempfile::tempdir().unwrap();
    let site = root.path().join("site");
    for d in ["sub", "sub2"] {
        std::fs::create_dir_all(site.join(d)).unwrap();
    }
    for f in ["a.txt", "b.txt", "sub/c.txt", "sub2/d.txt"] {
        std::fs::write(site.join(f), b"x").unwrap();
    }
    let (client, server) = tokio::io::duplex(256 * 1024);
    let fs = FsSftp::new(root.path(), false);
    let (calls, listed) = (fs.setstats.clone(), fs.listed.clone());
    *fs.swap_on_list.lock().unwrap() = vec!["/site/b.txt".into(), "/site/sub2".into()];
    russh_sftp::server::run(server, fs).await;
    let mut r = Remote::Sftp(SftpTransfer::over(client).await.unwrap());
    let listed_site = r.stat("/site").await.unwrap();
    let change = AttrChange {
        perms: Some(PermState::exact(0o777)),
        uid: Some(4242),
        gid: Some(4243),
        recurse: Some(Recurse {
            x_dirs_only: false,
            ..Recurse::default()
        }),
    };
    let done = r.apply_attrs("/site", &listed_site, &change).await.unwrap();
    let touched: Vec<String> = calls
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    for safe in ["/site", "/site/a.txt", "/site/sub", "/site/sub/c.txt"] {
        assert!(
            touched.iter().any(|p| p == safe),
            "{safe} not changed: {touched:?}"
        );
    }
    for swapped in ["/site/b.txt", "/site/sub2", "/site/sub2/d.txt"] {
        assert!(
            !touched.iter().any(|p| p == swapped),
            "{swapped} changed: {touched:?}"
        );
    }
    assert!(
        !listed.lock().unwrap().iter().any(|p| p == "/site/sub2"),
        "walked into a link"
    );
    assert_eq!(done.skipped, 2, "{done:?}");
}

/// The account lists come from /etc/passwd and /etc/group over SFTP.
#[tokio::test(flavor = "multi_thread")]
async fn accounts_are_read_over_sftp() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("etc")).unwrap();
    std::fs::write(
        root.path().join("etc").join("passwd"),
        b"root:x:0:0:root:/root:/bin/sh\nwww:x:33:33::/var/www:/bin/false\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("etc").join("group"),
        b"root:x:0:\nweb:x:80:www\n",
    )
    .unwrap();
    let mut r = super::remote::Remote::Sftp(sftp_pair(root.path(), false).await);
    let acc = super::remote::load_accounts(&mut r, None).await;
    assert_eq!(acc.user_name(33), Some("www"));
    assert_eq!(acc.group_name(80), Some("web"));
    // No account files, no session: empty, the dialog takes numbers.
    let empty = tempfile::tempdir().unwrap();
    let mut r = super::remote::Remote::Sftp(sftp_pair(empty.path(), false).await);
    let acc = super::remote::load_accounts(&mut r, None).await;
    assert!(acc.users.is_empty() && acc.groups.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_list_upload_download_rename_delete() {
    let server = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut t = sftp_pair(server.path(), false).await;
    assert_eq!(t.home().await.unwrap(), "/");
    round_trip(&mut t, "/", local.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_cancel_cleans_up() {
    let server = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut t = sftp_pair(server.path(), false).await;
    cancel_cleans_up(&mut t, "/", local.path()).await;
}

/// Hostile names in a listing are dropped or refused, and a download never
/// writes outside the chosen folder.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_hostile_names_never_escape_the_download_folder() {
    let server = tempfile::tempdir().unwrap();
    std::fs::write(server.path().join("fine.txt"), b"ok").unwrap();
    let local = tempfile::tempdir().unwrap();
    let dl = local.path().join("dl");
    std::fs::create_dir(&dl).unwrap();
    let mut t = sftp_pair(server.path(), true).await;

    let names: Vec<String> = t
        .list("/")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(names.contains(&"fine.txt".to_string()));
    for gone in ["../../evil.txt", "..", ".", "/abs.txt"] {
        assert!(
            !names.contains(&gone.to_string()),
            "{gone} listed: {names:?}"
        );
    }
    // A backslash name survives the listing (it is one segment on the
    // server) but cannot become a local file.
    assert!(names.contains(&"a\\..\\b.txt".to_string()));

    let cancel = Cancel::default();
    for remote in ["/a\\..\\b.txt", "/x/..", "/CON", "/nul.txt", "/a:stream"] {
        let r = download(&mut t, remote, &dl, &cancel, &mut |_, _| {}).await;
        assert!(
            matches!(r, Err(TransferError::UnsafeName(_))),
            "{remote}: {r:?}"
        );
    }
    let r = download(&mut t, "/fine.txt\r\nDELE x", &dl, &cancel, &mut |_, _| {}).await;
    assert!(r.is_err());
    assert_eq!(std::fs::read_dir(&dl).unwrap().count(), 0);
    assert!(!local.path().join("evil.txt").exists());
    assert!(!local.path().join("b.txt").exists());
}

// ------------------------------------------------------------ FTP tests

#[tokio::test(flavor = "multi_thread")]
async fn ftp_plain_list_upload_download_rename_delete() {
    let server = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let port = ftp_server(server.path(), None).await;
    let mut t = ftp::connect(&target(port, Security::None, no_roots()), &pass())
        .await
        .unwrap();
    assert_eq!(t.home().await.unwrap(), "/");
    round_trip(&mut t, "/", local.path()).await;
    cancel_cleans_up(&mut t, "/", local.path()).await;
    t.quit().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ftp_wrong_password_is_login_error() {
    let server = tempfile::tempdir().unwrap();
    let port = ftp_server(server.path(), None).await;
    let r = ftp::connect(
        &target(port, Security::None, no_roots()),
        &Zeroizing::new("nope".into()),
    )
    .await;
    assert!(matches!(r, Err(TransferError::Login)), "{r:?}");
    // The message never echoes the password.
    assert!(!r.unwrap_err().to_string().contains("nope"));
}

#[tokio::test(flavor = "multi_thread")]
async fn ftps_explicit_with_trusted_ca() {
    let server = tempfile::tempdir().unwrap();
    let certs = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let pki = pki(certs.path());
    let port = ftp_server(server.path(), Some(&pki)).await;
    let mut t = ftp::connect(
        &target(port, Security::Explicit, pki.roots.clone()),
        &pass(),
    )
    .await
    .unwrap();
    round_trip(&mut t, "/", local.path()).await;
    t.quit().await;
}

/// Unknown certificate: refused with its fingerprint (the UI asks). Pinned:
/// accepted. A different pin: blocked, like a changed SSH host key.
#[tokio::test(flavor = "multi_thread")]
async fn ftps_untrusted_cert_pin_and_mismatch() {
    let server = tempfile::tempdir().unwrap();
    let certs = tempfile::tempdir().unwrap();
    let pki = pki(certs.path());
    let port = ftp_server(server.path(), Some(&pki)).await;

    let mut tgt = target(port, Security::Explicit, no_roots());
    let r = ftp::connect(&tgt, &pass()).await;
    let Err(TransferError::CertUntrusted { fingerprint, .. }) = r else {
        panic!("expected CertUntrusted, got {r:?}");
    };
    assert_eq!(fingerprint, pki.fingerprint);

    tgt.tls_pin = Some(fingerprint.to_lowercase());
    let mut t = ftp::connect(&tgt, &pass())
        .await
        .expect("pinned cert accepted");
    // Data connections use the same check.
    std::fs::write(server.path().join("p.txt"), b"pinned").unwrap();
    let names: Vec<String> = t
        .list("/")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["p.txt"]);
    t.quit().await;

    let other = "00:".repeat(31) + "00";
    tgt.tls_pin = Some(other.clone());
    let r = ftp::connect(&tgt, &pass()).await;
    match r {
        Err(TransferError::CertMismatch { pinned, presented }) => {
            assert_eq!(pinned, other);
            assert_eq!(presented, pki.fingerprint);
        }
        other => panic!("expected CertMismatch, got {other:?}"),
    }
}

/// Lenient (default): a pin only stands in for a failed CA check, so a
/// CA-valid certificate passes whatever is pinned. Strict: with a pin, only
/// the pinned certificate passes, CA-valid or not; without one, the normal
/// check and the trust question stay as they are.
#[tokio::test(flavor = "multi_thread")]
async fn ftps_strict_pin_mode_blocks_other_ca_valid_cert() {
    let server = tempfile::tempdir().unwrap();
    let certs = tempfile::tempdir().unwrap();
    let pki = pki(certs.path());
    let port = ftp_server(server.path(), Some(&pki)).await;
    let other = "00:".repeat(31) + "00";

    let mut tgt = target(port, Security::Explicit, pki.roots.clone());
    tgt.tls_pin = Some(other.clone());
    let t = ftp::connect(&tgt, &pass())
        .await
        .expect("lenient: CA-valid passes");
    t.quit().await;

    tgt.pin_mode = PinMode::Strict;
    match ftp::connect(&tgt, &pass()).await {
        Err(TransferError::CertMismatch { pinned, presented }) => {
            assert_eq!(pinned, other);
            assert_eq!(presented, pki.fingerprint);
        }
        r => panic!("expected CertMismatch, got {r:?}"),
    }

    tgt.tls_pin = Some(pki.fingerprint.to_lowercase());
    let mut t = ftp::connect(&tgt, &pass())
        .await
        .expect("strict: pin matches");
    // Data connections go through the same strict check.
    assert!(t.list("/").await.unwrap().is_empty());
    t.quit().await;

    tgt.tls_pin = None;
    let t = ftp::connect(&tgt, &pass())
        .await
        .expect("strict, no pin: CA check");
    t.quit().await;

    let mut untrusted = target(port, Security::Explicit, no_roots());
    untrusted.pin_mode = PinMode::Strict;
    let r = ftp::connect(&untrusted, &pass()).await;
    assert!(
        matches!(r, Err(TransferError::CertUntrusted { .. })),
        "{r:?}"
    );
}

/// A server without FTPS refuses AUTH TLS: a TLS error, never a silent
/// fallback to plain FTP.
#[tokio::test(flavor = "multi_thread")]
async fn ftps_against_plain_server_never_falls_back() {
    let server = tempfile::tempdir().unwrap();
    let port = ftp_server(server.path(), None).await;
    let r = ftp::connect(&target(port, Security::Explicit, no_roots()), &pass()).await;
    assert!(matches!(r, Err(TransferError::Tls(_))), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn ftp_unreachable_is_connect_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let r = ftp::connect(&target(port, Security::None, no_roots()), &pass()).await;
    assert!(matches!(r, Err(TransferError::Connect(_))), "{r:?}");
}

#[test]
fn error_messages_exist_in_locales() {
    let errors = [
        TransferError::Cancelled,
        TransferError::UnsafeName("x".into()),
        TransferError::BadRemotePath("x".into()),
        TransferError::LocalExists("x".into()),
        TransferError::NotAFile("x".into()),
        TransferError::NoTypeInfo("x".into()),
        TransferError::Local(std::io::Error::other("x")),
        TransferError::Remote("x".into()),
        TransferError::Connect("x".into()),
        TransferError::Login,
        TransferError::SftpUnavailable,
        TransferError::CertUntrusted {
            fingerprint: "f".into(),
            reason: "r".into(),
        },
        TransferError::CertMismatch {
            pinned: "a".into(),
            presented: "b".into(),
        },
        TransferError::Tls("x".into()),
    ];
    for e in errors {
        let m = e.message();
        assert!(!m.starts_with("transfer."), "missing locale key: {m}");
    }
}

// ------------------------------------------------------------ real server

/// Against vsftpd in Docker (`scripts/ftps-docker.ps1`, which builds and
/// starts the container, runs these with `--ignored ftps_docker` and
/// removes it). Port 21021: explicit FTPS and plain FTP, 21990: implicit
/// FTPS. `RIFT_FTPS_DOCKER_CA` names the PEM file of the container's test CA.
mod docker {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject as _;

    use super::*;

    const EXPLICIT_PORT: u16 = 21021;
    const IMPLICIT_PORT: u16 = 21990;

    /// Roots holding only the container's test CA.
    fn ca_roots() -> Arc<rustls::RootCertStore> {
        let path = std::env::var("RIFT_FTPS_DOCKER_CA")
            .expect("RIFT_FTPS_DOCKER_CA not set: run scripts/ftps-docker.ps1");
        let ca = CertificateDer::from_pem_file(&path).expect("CA PEM");
        let mut roots = rustls::RootCertStore::empty();
        roots.add(ca).unwrap();
        Arc::new(roots)
    }

    /// Full round trip in a fresh folder under the login folder.
    async fn round_trip_in(t: &mut ftp::FtpTransfer, name: &str) {
        let local = tempfile::tempdir().unwrap();
        let home = t.home().await.unwrap();
        let dir = crate::transfer::path::remote_join(&home, name).unwrap();
        let _ = t.remove_dir(&dir).await;
        t.mkdir(&dir).await.unwrap();
        round_trip(t, &dir, local.path()).await;
        cancel_cleans_up(t, &dir, local.path()).await;
        t.remove_dir(&dir).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs the Docker test server"]
    async fn ftps_docker_plain_ftp() {
        let tgt = target(EXPLICIT_PORT, Security::None, no_roots());
        let mut t = ftp::connect(&tgt, &pass()).await.unwrap();
        round_trip_in(&mut t, "plain").await;
        t.quit().await;
        let r = ftp::connect(&tgt, &Zeroizing::new("wrong".into())).await;
        assert!(matches!(r, Err(TransferError::Login)), "{r:?}");
    }

    /// Explicit and implicit FTPS: a CA-trusted certificate in both pin
    /// modes, and the trust-on-first-use flow for an untrusted one.
    async fn tls_checks(port: u16, security: Security, folder: &str) {
        let ca = ca_roots();
        let other = "00:".repeat(31) + "00";

        // CA-trusted, no pin: works, with the full round trip.
        let mut tgt = target(port, security, ca.clone());
        let mut t = ftp::connect(&tgt, &pass()).await.unwrap();
        round_trip_in(&mut t, folder).await;
        t.quit().await;

        // Untrusted: the fingerprint comes back to ask the user.
        let mut untrusted = target(port, security, no_roots());
        let r = ftp::connect(&untrusted, &pass()).await;
        let Err(TransferError::CertUntrusted { fingerprint, .. }) = r else {
            panic!("expected CertUntrusted, got {r:?}");
        };
        // Pinned: accepted in both modes, data connections included.
        for mode in [PinMode::Lenient, PinMode::Strict] {
            untrusted.tls_pin = Some(fingerprint.clone());
            untrusted.pin_mode = mode;
            let mut t = ftp::connect(&untrusted, &pass())
                .await
                .unwrap_or_else(|e| panic!("{mode:?}: {e:?}"));
            let home = t.home().await.unwrap();
            t.list(&home).await.unwrap();
            t.quit().await;
            // Another pin on an untrusted cert blocks in both modes.
            untrusted.tls_pin = Some(other.clone());
            let r = ftp::connect(&untrusted, &pass()).await;
            assert!(
                matches!(r, Err(TransferError::CertMismatch { .. })),
                "{mode:?}: {r:?}"
            );
        }

        // CA-trusted with another pin: lenient passes, strict blocks.
        tgt.tls_pin = Some(other.clone());
        let t = ftp::connect(&tgt, &pass()).await.expect("lenient");
        t.quit().await;
        tgt.pin_mode = PinMode::Strict;
        match ftp::connect(&tgt, &pass()).await {
            Err(TransferError::CertMismatch { pinned, presented }) => {
                assert_eq!(pinned, other);
                assert_eq!(presented, fingerprint);
            }
            r => panic!("strict: expected CertMismatch, got {r:?}"),
        }
        tgt.tls_pin = Some(fingerprint);
        let mut t = ftp::connect(&tgt, &pass())
            .await
            .expect("strict, pin matches");
        let home = t.home().await.unwrap();
        t.list(&home).await.unwrap();
        t.quit().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs the Docker test server"]
    async fn ftps_docker_explicit() {
        tls_checks(EXPLICIT_PORT, Security::Explicit, "explicit").await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs the Docker test server"]
    async fn ftps_docker_implicit() {
        tls_checks(IMPLICIT_PORT, Security::Implicit, "implicit").await;
    }
}

// ------------------------------------------------------------ file panel helpers

#[tokio::test(flavor = "multi_thread")]
async fn remove_tree_deletes_nested_folders() {
    for ftp_server_kind in [false, true] {
        let server = tempfile::tempdir().unwrap();
        let root = server.path();
        std::fs::create_dir_all(root.join("top/a/b")).unwrap();
        std::fs::write(root.join("top/a/b/f.txt"), "x").unwrap();
        std::fs::write(root.join("top/g.txt"), "y").unwrap();
        std::fs::write(root.join("keep.txt"), "z").unwrap();
        let mut r = if ftp_server_kind {
            let port = ftp_server(root, None).await;
            super::remote::Remote::Ftp(
                ftp::connect(&target(port, Security::None, no_roots()), &pass())
                    .await
                    .unwrap(),
            )
        } else {
            super::remote::Remote::Sftp(sftp_pair(root, false).await)
        };
        r.remove_tree("/top").await.unwrap();
        assert!(!root.join("top").exists(), "ftp={ftp_server_kind}");
        assert!(root.join("keep.txt").exists());
        r.remove_tree("/keep.txt").await.unwrap();
        assert!(!root.join("keep.txt").exists());
        assert!(r.remove_tree("/missing").await.is_err());
        r.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn download_to_and_upload_to_use_exact_paths() {
    let server = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    std::fs::write(server.path().join("we ird.txt"), "data").unwrap();
    let mut t = sftp_pair(server.path(), false).await;
    let cancel = Cancel::default();
    let target = local.path().join("copy.txt");
    super::download_to(&mut t, "/we ird.txt", &target, &cancel, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "data");
    // Never overwrites.
    assert!(matches!(
        super::download_to(&mut t, "/we ird.txt", &target, &cancel, &mut |_, _| {}).await,
        Err(TransferError::LocalExists(_))
    ));
    std::fs::write(&target, "edited").unwrap();
    super::upload_to(&mut t, &target, "/we ird.txt", &cancel, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(server.path().join("we ird.txt")).unwrap(),
        "edited"
    );
    assert!(!server.path().join("we ird.txt.rift-part").exists());
    for bad in ["", "/", "/a\nb"] {
        assert!(matches!(
            super::upload_to(&mut t, &target, bad, &cancel, &mut |_, _| {}).await,
            Err(TransferError::BadRemotePath(_))
        ));
    }
}
