//! SSH keys for the login editor (`ui::auth_editor`): reading a key the user
//! picks or pastes, generating a new Ed25519 key, and finding the public key
//! of a key file. The key manager with all its formats is in `keymgr`.
//!
//! Uses the `ssh_key` re-export of russh so there is exactly one copy of the
//! crate in the tree. Private key material is wrapped in `Zeroizing`.

use std::path::Path;

use anyhow::{Context, Result, bail};
use russh::keys::ssh_key::{Algorithm, LineEnding, PrivateKey, PublicKey};
use russh::keys::{Error as KeyError, decode_secret_key};
use zeroize::Zeroizing;

use crate::keymgr::inventory::path_ok;

/// Result of importing a private key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedKey {
    /// Public key in OpenSSH one-line format. Empty if it cannot be derived
    /// without the passphrase (encrypted PEM/PKCS#8 keys).
    pub public_key: String,
    /// The private key needs a passphrase.
    pub encrypted: bool,
}

/// Parse a private key (OpenSSH, PKCS#1 or PKCS#8 PEM). Never stores anything.
pub fn import(pem_or_openssh: &str) -> Result<ImportedKey> {
    let text = Zeroizing::new(pem_or_openssh.trim().replace("\r\n", "\n"));
    // OpenSSH container: the public half is readable even when encrypted.
    if let Ok(key) = PrivateKey::from_openssh(text.as_str()) {
        return Ok(ImportedKey {
            public_key: key.public_key().to_openssh()?,
            encrypted: key.is_encrypted(),
        });
    }
    match decode_secret_key(text.as_str(), None) {
        Ok(key) => Ok(ImportedKey {
            public_key: key.public_key().to_openssh()?,
            encrypted: false,
        }),
        Err(KeyError::KeyIsEncrypted) => Ok(ImportedKey {
            public_key: String::new(),
            encrypted: true,
        }),
        Err(e) => bail!("not a valid private key: {e}"),
    }
}

/// Generate an Ed25519 key. Returns (private key in OpenSSH format, public key line).
pub fn generate_ed25519(comment: &str) -> (Zeroizing<String>, String) {
    let mut key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
        .expect("ed25519 key generation cannot fail");
    key.set_comment(comment);
    let private = key
        .to_openssh(LineEnding::LF)
        .expect("encoding a fresh key cannot fail");
    let public = key
        .public_key()
        .to_openssh()
        .expect("encoding a fresh public key cannot fail");
    (private, public)
}

/// Error of [`public_from_file`] for a path it must not open.
const NETWORK_PATH: &str = "the key file is on a network path";

/// The public key that belongs to the private key file `path`: from the `.pub`
/// file next to it if there is one, otherwise derived from the private key.
///
/// `allow_network` is `Settings::allow_network_key_paths`. Without it, a path
/// that leads to another computer is an error before any file is opened,
/// because opening it would send the user's Windows login to that computer. The
/// path may come from an imported profile. The check reads links on disk, so
/// call this off the UI thread.
pub fn public_from_file(path: &Path, allow_network: bool) -> Result<String> {
    if !path_ok(path, allow_network) {
        bail!(NETWORK_PATH);
    }
    let mut pub_name = path.as_os_str().to_owned();
    pub_name.push(".pub");
    // The `.pub` file can be a link to a share even if the key itself is local.
    // It is skipped then, like one that is missing.
    if path_ok(Path::new(&pub_name), allow_network)
        && let Ok(text) = std::fs::read_to_string(&pub_name)
        && let Ok(key) = PublicKey::from_openssh(text.trim())
    {
        return Ok(key.to_openssh()?);
    }
    let text = Zeroizing::new(
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?,
    );
    let imported = import(&text)?;
    if imported.public_key.is_empty() {
        bail!("public key cannot be derived from an encrypted key without its .pub file");
    }
    Ok(imported.public_key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = include_str!("../testdata/keys/ed25519_plain");
    const RSA: &str = include_str!("../testdata/keys/rsa_pkcs1.pem");
    const ENC: &str = include_str!("../testdata/keys/ed25519_encrypted");

    #[test]
    fn import_openssh_ed25519() {
        let k = import(PLAIN).unwrap();
        assert!(k.public_key.starts_with("ssh-ed25519 "));
        assert!(!k.encrypted);
    }

    #[test]
    fn import_pem_rsa() {
        let k = import(RSA).unwrap();
        assert!(k.public_key.starts_with("ssh-rsa "));
        assert!(!k.encrypted);
    }

    #[test]
    fn detects_encrypted() {
        let k = import(ENC).unwrap();
        assert!(k.encrypted);
        assert!(k.public_key.starts_with("ssh-ed25519 "));
    }

    #[test]
    fn rejects_garbage() {
        assert!(import("hello world").is_err());
        assert!(import("").is_err());
        assert!(
            import("-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----")
                .is_err()
        );
    }

    #[test]
    fn generated_key_roundtrips_through_import() {
        let (private, public) = generate_ed25519("me@rift");
        assert!(public.ends_with("me@rift"));
        let k = import(&private).unwrap();
        assert_eq!(k.public_key, public);
        assert!(!k.encrypted);
    }

    #[test]
    fn public_from_file_prefers_pub_and_derives() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("id");
        std::fs::write(&p, PLAIN).unwrap();
        let derived = public_from_file(&p, false).unwrap();
        assert!(derived.starts_with("ssh-ed25519 "));
        let (_, other_pub) = generate_ed25519("x");
        std::fs::write(dir.path().join("id.pub"), &other_pub).unwrap();
        assert_eq!(public_from_file(&p, false).unwrap(), other_pub);
    }

    /// `\\.\C:\...` counts as a network path but leads to a local file, so the
    /// test sees whether the file was read and contacts no other computer, not
    /// even if the check is missing.
    #[cfg(windows)]
    #[test]
    fn public_from_file_refuses_network_paths() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("id");
        std::fs::write(&p, PLAIN).unwrap();
        let device = std::path::PathBuf::from(format!(r"\\.\{}", p.display()));
        assert!(public_from_file(&device, true).is_ok(), "allowed");
        let refused = |p: &Path| public_from_file(p, false).unwrap_err().to_string();
        assert_eq!(refused(&device), NETWORK_PATH);
        assert_eq!(refused(Path::new(r"\\localhost\rift\id")), NETWORK_PATH);
        // Looks like a path on drive C, but Windows resolves it to a share.
        let hidden = Path::new("//?/C:/../UNC/localhost/rift/id");
        assert_eq!(refused(hidden), NETWORK_PATH);
    }

    /// The `.pub` file is a link without a drive letter. That counts as a
    /// network path too, and Windows finds the target on the local drive.
    #[cfg(windows)]
    #[test]
    fn public_from_file_skips_a_blocked_pub_link() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("id");
        std::fs::write(&p, PLAIN).unwrap();
        let derived = public_from_file(&p, false).unwrap();
        let (_, other_pub) = generate_ed25519("x");
        let other = dir.path().join("other");
        std::fs::write(&other, &other_pub).unwrap();
        let target = other.display().to_string()[2..].to_string();
        // Creating symlinks needs developer mode or admin on Windows.
        if std::os::windows::fs::symlink_file(target, dir.path().join("id.pub")).is_err() {
            eprintln!("skipped: no right to create symlinks");
            return;
        }
        assert_eq!(public_from_file(&p, true).unwrap(), other_pub);
        assert_eq!(public_from_file(&p, false).unwrap(), derived);
    }
}
