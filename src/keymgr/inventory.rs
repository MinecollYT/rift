//! The key list: keys in `~/.ssh`, keys the profile's identities use and
//! keys in a running agent, merged by public key. Only public parts are
//! read; nothing is decrypted (unencrypted PEM keys are parsed once to
//! derive their public half). Runs when the page opens, never at startup.

use std::path::{Path, PathBuf};

use russh::keys::ssh_key::PublicKey;
use uuid::Uuid;

use super::{PrivateFormat, detect, is_encrypted, ppk};
use crate::model::{Auth, Identity, KeySource};

/// Larger files in `~/.ssh` are not keys.
const MAX_FILE: u64 = 64 * 1024;

/// What a key file on disk holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileKind {
    Private {
        format: PrivateFormat,
        encrypted: bool,
    },
    /// Only a `.pub` (no private key next to it).
    PublicOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyFile {
    pub path: PathBuf,
    pub kind: FileKind,
}

/// One key in the list.
#[derive(Debug, Clone)]
pub struct KeyEntry {
    pub public: PublicKey,
    pub files: Vec<KeyFile>,
    /// In a running agent (OpenSSH agent or Pageant).
    pub in_agent: bool,
    /// Identities that log in with this key (id, name).
    pub used_by: Vec<(Uuid, String)>,
}

impl KeyEntry {
    /// The first private key file, if any.
    pub fn private_file(&self) -> Option<&KeyFile> {
        self.files
            .iter()
            .find(|f| matches!(f.kind, FileKind::Private { .. }))
    }

    /// Short name: comment, else the first file name, else the fingerprint.
    pub fn title(&self) -> String {
        let c = self.public.comment().as_str_lossy().trim();
        if !c.is_empty() {
            return c.to_string();
        }
        if let Some(f) = self.files.first() {
            return f.path.file_name().map_or_else(
                || f.path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
        }
        self.public
            .fingerprint(russh::keys::ssh_key::HashAlg::Sha256)
            .to_string()
    }
}

/// Rift may open `path`: local, or network paths allowed by the user
/// (`Settings::allow_network_key_paths`). See `platform::netpath`.
pub fn path_ok(path: &Path, allow_network: bool) -> bool {
    allow_network || !crate::platform::netpath::reaches_network(path)
}

/// Reads one key file: private (OpenSSH, PPK, PEM) or `.pub`. `None` if it
/// is no key or its public half is not readable without the passphrase.
pub fn read_file(path: &Path, allow_network: bool) -> Option<(PublicKey, FileKind)> {
    if !path_ok(path, allow_network) {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let text = zeroize::Zeroizing::new(std::fs::read_to_string(path).ok()?);
    let trimmed = text.trim();
    if let Ok(k) = PublicKey::from_openssh(trimmed) {
        return Some((k, FileKind::PublicOnly));
    }
    let format = detect(trimmed)?;
    let encrypted = is_encrypted(trimmed);
    let public = match format {
        PrivateFormat::OpenSsh => {
            let k = russh::keys::ssh_key::PrivateKey::from_openssh(
                trimmed.replace("\r\n", "\n").as_bytes(),
            )
            .ok()?;
            k.public_key().clone()
        }
        PrivateFormat::PpkV2 | PrivateFormat::PpkV3 => ppk::read_public(trimmed).ok()?.0,
        PrivateFormat::Pem if !encrypted => super::load_private(trimmed, None)
            .ok()?
            .public_key()
            .clone(),
        // Encrypted PEM: the public half needs the `.pub`.
        PrivateFormat::Pem => {
            let p = super::files::pub_path(path);
            // Checked on its own: it can be a link to a share.
            if !path_ok(&p, allow_network) {
                return None;
            }
            let pubtext = std::fs::read_to_string(p).ok()?;
            PublicKey::from_openssh(pubtext.trim()).ok()?
        }
    };
    Some((public, FileKind::Private { format, encrypted }))
}

/// Key files in `dir` (not recursive). Skips OpenSSH's other files.
pub fn scan_dir(dir: &Path, allow_network: bool) -> Vec<(PathBuf, PublicKey, FileKind)> {
    const SKIP: [&str; 6] = [
        "config",
        "known_hosts",
        "known_hosts.old",
        "authorized_keys",
        "authorized_keys2",
        "environment",
    ];
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            !SKIP.contains(&n.as_str()) && !n.ends_with(".rift-tmp") && !n.ends_with("-cert.pub")
        })
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|p| read_file(&p, allow_network).map(|(k, kind)| (p, k, kind)))
        .collect()
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .replace('/', "\\")
        .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
}

/// Merges files, identities and agent keys into one list by public key.
/// `files` from [`scan_dir`]; identity key files are read here (local paths
/// passing [`path_ok`] only). A `.pub` next to a private file of the same key is folded into it.
pub fn build(
    files: Vec<(PathBuf, PublicKey, FileKind)>,
    identities: &[Identity],
    agent: &[PublicKey],
    allow_network: bool,
) -> Vec<KeyEntry> {
    let mut out: Vec<KeyEntry> = Vec::new();
    fn entry<'a>(out: &'a mut Vec<KeyEntry>, k: &PublicKey) -> &'a mut KeyEntry {
        if let Some(i) = out.iter().position(|e| e.public.key_data() == k.key_data()) {
            // Prefer a comment from wherever one exists.
            if out[i].public.comment().is_empty() && !k.comment().is_empty() {
                out[i].public.set_comment(k.comment().as_str_lossy());
            }
            return &mut out[i];
        }
        out.push(KeyEntry {
            public: k.clone(),
            files: Vec::new(),
            in_agent: false,
            used_by: Vec::new(),
        });
        out.last_mut().expect("just pushed")
    }
    let add_file = |out: &mut Vec<KeyEntry>, path: PathBuf, k: &PublicKey, kind: FileKind| {
        let e = entry(out, k);
        if !e.files.iter().any(|f| same_path(&f.path, &path)) {
            e.files.push(KeyFile { path, kind });
        }
    };
    for (path, k, kind) in files {
        add_file(&mut out, path, &k, kind);
    }
    for ident in identities {
        let login = &ident.login;
        let mut key = login
            .public_key
            .as_deref()
            .and_then(|l| PublicKey::from_openssh(l.trim()).ok());
        if let Auth::Key {
            source: KeySource::File { path },
            ..
        } = &login.auth
        {
            let known = out
                .iter()
                .find(|e| e.files.iter().any(|f| same_path(&f.path, path)))
                .map(|e| e.public.clone());
            if let Some(k) = known {
                key = Some(k);
            } else if let Some((k, kind)) = read_file(path, allow_network) {
                add_file(&mut out, path.clone(), &k, kind);
                key = Some(k);
            }
        }
        if matches!(login.auth, Auth::Password { .. }) {
            continue;
        }
        if let Some(k) = key {
            let e = entry(&mut out, &k);
            if !e.used_by.iter().any(|(id, _)| *id == ident.id) {
                e.used_by.push((ident.id, ident.name.clone()));
            }
        }
    }
    for k in agent {
        entry(&mut out, k).in_agent = true;
    }
    // A .pub that sits next to its private key is not listed on its own.
    for e in &mut out {
        let privs: Vec<PathBuf> = e
            .files
            .iter()
            .filter(|f| matches!(f.kind, FileKind::Private { .. }))
            .map(|f| super::files::pub_path(&f.path))
            .collect();
        e.files.retain(|f| {
            !(f.kind == FileKind::PublicOnly && privs.iter().any(|p| same_path(p, &f.path)))
        });
    }
    out
}

/// Adds a decrypted key to the Windows OpenSSH agent (not Pageant: it has
/// no add request).
pub async fn add_to_agent(key: &russh::keys::ssh_key::PrivateKey) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        use russh::keys::agent::client::AgentClient;
        let mut client = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent"),
        )
        .await
        .map_err(|_| anyhow::anyhow!("agent did not answer"))??;
        client.add_identity(key, &[]).await?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = key;
        anyhow::bail!("no agent")
    }
}
