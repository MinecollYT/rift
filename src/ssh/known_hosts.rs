//! Host key checking against an OpenSSH-format `known_hosts` file.
//!
//! Thin layer over russh's helpers (plain, `[host]:port` and hashed `|1|`
//! entries). Unlike russh's `check_known_hosts_path`, a stored key of a
//! different type for the same host counts as a mismatch, never as unknown.

use std::io;
use std::path::Path;

use russh::keys::ssh_key::{HashAlg, PublicKey};
use russh::keys::{Error, known_hosts};

/// Result of comparing a presented host key with the known_hosts file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyStatus {
    /// The host is listed with exactly this key.
    Known,
    /// The host is not listed (or the file does not exist).
    Unknown,
    /// The host is listed with other key(s). Must always block the connection.
    Mismatch { stored_fingerprint: String },
}

/// OpenSSH-style SHA256 fingerprint, e.g. `SHA256:abc...`.
pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

fn to_io(e: Error) -> io::Error {
    match e {
        Error::IO(e) => e,
        other => io::Error::new(io::ErrorKind::InvalidData, other.to_string()),
    }
}

/// Check `key` for `host:port` against the known_hosts file at `path`.
pub fn check(path: &Path, host: &str, port: u16, key: &PublicKey) -> io::Result<HostKeyStatus> {
    let stored = match known_hosts::known_host_keys_path(host, port, path) {
        Ok(keys) => keys,
        Err(Error::IO(e)) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(HostKeyStatus::Unknown);
        }
        Err(e) => return Err(to_io(e)),
    };
    if stored.iter().any(|(_, k)| k.key_data() == key.key_data()) {
        return Ok(HostKeyStatus::Known);
    }
    Ok(match stored.first() {
        Some((_, k)) => HostKeyStatus::Mismatch {
            stored_fingerprint: fingerprint(k),
        },
        None => HostKeyStatus::Unknown,
    })
}

/// Append `key` for `host:port` (plain entry; creates the file and parents).
/// Existing lines stay untouched.
pub fn add(path: &Path, host: &str, port: u16, key: &PublicKey) -> io::Result<()> {
    known_hosts::learn_known_hosts_path(host, port, key, path).map_err(to_io)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const ED_A: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJB1Y4dwpyiH72tWKx10CTFSM8JCnqAxGe0wFjuR9XSS";
    const ED_B: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIO7/T5vaLBjguiJ6UHyQkAp4NPrEEHsvYpvOTUo1hH7r";
    const ECDSA_C: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBK4Vj9P1W6gQvhglfpxoFm5N92r5KKGmyoUsobbc5LciQsVqHZIxnkE78PnyIIU/Un68rvPQ/jAyVTZ7o5yfs8M=";
    /// Generated with `ssh-keygen -H` for `example.org` + ED_A.
    const HASHED_A: &str = "|1|MSvzDCLbNQwjom7Lxzknawq31hI=|2Im7kxNDLxO4K31domuJUMU9NJw=";

    fn key(s: &str) -> PublicKey {
        PublicKey::from_openssh(s).unwrap()
    }

    fn file(content: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("known_hosts");
        fs::write(&p, content).unwrap();
        (dir, p)
    }

    #[test]
    fn plain_host_known() {
        let (_d, p) = file(&format!("example.org {ED_A}\n"));
        assert_eq!(
            check(&p, "example.org", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(
            check(&p, "other.org", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn port_entry_uses_brackets() {
        let (_d, p) = file(&format!("[example.org]:2222 {ED_A}\n"));
        assert_eq!(
            check(&p, "example.org", 2222, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(
            check(&p, "example.org", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn hashed_entry_matches() {
        let (_d, p) = file(&format!("{HASHED_A} {ED_A}\n"));
        assert_eq!(
            check(&p, "example.org", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
        assert!(matches!(
            check(&p, "example.org", 22, &key(ED_B)).unwrap(),
            HostKeyStatus::Mismatch { .. }
        ));
        assert_eq!(
            check(&p, "other.org", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn changed_key_is_mismatch() {
        let (_d, p) = file(&format!("example.org {ED_A}\n"));
        assert_eq!(
            check(&p, "example.org", 22, &key(ED_B)).unwrap(),
            HostKeyStatus::Mismatch {
                stored_fingerprint: fingerprint(&key(ED_A))
            }
        );
    }

    #[test]
    fn different_key_type_for_same_host_is_mismatch() {
        let (_d, p) = file(&format!("example.org {ED_A}\n"));
        assert!(matches!(
            check(&p, "example.org", 22, &key(ECDSA_C)).unwrap(),
            HostKeyStatus::Mismatch { .. }
        ));
    }

    #[test]
    fn missing_file_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("nope").join("known_hosts");
        assert_eq!(
            check(&p, "example.org", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn add_appends_and_keeps_existing_lines() {
        let existing = format!("# mine\nold.org {ED_B}\n");
        let (_d, p) = file(&existing);
        add(&p, "example.org", 2222, &key(ED_A)).unwrap();
        let text = fs::read_to_string(&p).unwrap();
        assert!(text.starts_with(&existing));
        assert!(text.contains("[example.org]:2222"));
        assert_eq!(
            check(&p, "example.org", 2222, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(
            check(&p, "old.org", 22, &key(ED_B)).unwrap(),
            HostKeyStatus::Known
        );
    }

    #[test]
    fn comments_and_markers_ignored() {
        let (_d, p) = file(&format!(
            "# example.org {ED_B}\n\n@cert-authority *.example.org {ED_B}\n@revoked example.org {ED_B}\nexample.org {ED_A}\n"
        ));
        assert_eq!(
            check(&p, "example.org", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
    }

    #[test]
    fn fingerprint_is_openssh_sha256() {
        assert_eq!(
            fingerprint(&key(ED_A)),
            "SHA256:F3FkfNLuzph4wnms88a5o+WnmHHwCl4D21eDYOi+iSM"
        );
    }
}
