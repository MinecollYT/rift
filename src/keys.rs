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

use crate::keymgr::files::pub_path;

/// Result of importing a private key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedKey {
    /// Public key in OpenSSH one-line format. Empty if it cannot be derived
    /// without the passphrase (encrypted PEM/PKCS#8 keys).
    pub public_key: String,
    /// The private key needs a passphrase.
    pub encrypted: bool,
}

/// Parses a private key (OpenSSH, PKCS#1 or PKCS#8 PEM) without storing it
/// anywhere. An encrypted key is no error, see [`ImportedKey`].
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

/// Generates an Ed25519 key without a passphrase. Returns (private key in
/// OpenSSH format, public key line).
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

/// Public key line for a private key file: from the `.pub` next to it if
/// there is a valid one, else derived from the key. Fails for an encrypted
/// PEM key without a `.pub`, because its public half is encrypted too. Does
/// not check whether `path` is on the network, unlike the connect and
/// `keymgr::inventory`.
pub fn public_from_file(path: &Path) -> Result<String> {
    if let Ok(text) = std::fs::read_to_string(pub_path(path))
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
        let derived = public_from_file(&p).unwrap();
        assert!(derived.starts_with("ssh-ed25519 "));
        let (_, other_pub) = generate_ed25519("x");
        std::fs::write(dir.path().join("id.pub"), &other_pub).unwrap();
        assert_eq!(public_from_file(&p).unwrap(), other_pub);
    }
}
