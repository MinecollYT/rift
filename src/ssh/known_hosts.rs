//! Host key checking against an OpenSSH-format `known_hosts` file.
//!
//! Own parser following sshd(8) "SSH_KNOWN_HOSTS FILE FORMAT": whitespace
//! separated fields, comma lists, `*`/`?` wildcards, `!negation`,
//! `[host]:port`, hashed `|1|` entries, `@revoked` and `@cert-authority`.
//! Fails closed: only a missing file means "unknown"; revoked keys and hosts
//! covered by a CA line never come back as `Unknown`/`Known` by accident.
//!
//! The file is the user's `~/.ssh/known_hosts`, so a host trusted in `ssh` is
//! trusted here and the other way round. It is read again for every connect.
//! The session asks [`check`] in the handshake and calls [`add`] when the user
//! trusts a new host; [`stored_algorithms`] and [`host_key_order`] prepare the
//! negotiation before that.

use std::io;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use russh::keys::ssh_key::{Algorithm, HashAlg, PublicKey};
use russh::keys::{Error, known_hosts};
use sha1::Sha1;

/// Result of comparing a presented host key with the known_hosts file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyStatus {
    /// The host is listed with exactly this key.
    Known,
    /// The host is not listed (or the file does not exist).
    Unknown,
    /// The host is listed with other key(s), or covered by a `@cert-authority`
    /// line (CA validation is not supported). Must always block the connection.
    Mismatch { stored: StoredKey },
    /// The presented key is marked `@revoked`. Must always block the connection.
    Revoked { fingerprint: String },
}

/// What the known_hosts file holds for a host on mismatch. Kept as data so
/// the UI can translate the wording via `t!()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredKey {
    /// A plain host key line; SHA256 fingerprint.
    Plain(String),
    /// A `@cert-authority` line; SHA256 fingerprint of the CA key.
    CertAuthority(String),
    /// A line whose key could not be parsed; the key type field as written.
    Unparseable(String),
}

/// OpenSSH-style SHA256 fingerprint, e.g. `SHA256:abc...`.
pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// russh's error as a plain I/O error, the only kind this module returns.
fn to_io(e: Error) -> io::Error {
    match e {
        Error::IO(e) => e,
        other => io::Error::new(io::ErrorKind::InvalidData, other.to_string()),
    }
}

/// `*` and `?` glob match (ASCII case-insensitive, like OpenSSH host matching).
///
/// Walks both strings once and only ever goes back to the latest `*`, so a
/// line with many stars cannot make it slow.
fn wildcard(pattern: &[u8], text: &[u8]) -> bool {
    // Positions in the pattern and in the text.
    let (mut p, mut t) = (0, 0);
    // The latest `*` and where in the text its match currently ends.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len()
            && (pattern[p] == b'?' || pattern[p].eq_ignore_ascii_case(&text[t]))
        {
            p += 1;
            t += 1;
        } else if let Some((sp, st)) = star {
            // Does not fit: let the `*` take one more character and retry.
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    // The text is used up; only stars may be left, they match nothing.
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

/// Whether the hashed host entry `|1|salt|hash` (`HashKnownHosts yes`) stands
/// for `name`: the hash is HMAC-SHA1 of the lower-case name with the salt as
/// the key, both in base64. A malformed entry matches nothing.
fn hashed_match(entry: &str, name: &str) -> bool {
    let Some(rest) = entry.strip_prefix("|1|") else {
        return false;
    };
    let Some((salt, hash)) = rest.split_once('|') else {
        return false;
    };
    let (Ok(salt), Ok(hash)) = (STANDARD.decode(salt), STANDARD.decode(hash)) else {
        return false;
    };
    let Ok(mut mac) = <Hmac<Sha1> as KeyInit>::new_from_slice(&salt) else {
        return false;
    };
    mac.update(name.to_ascii_lowercase().as_bytes());
    mac.verify_slice(&hash).is_ok()
}

/// Does the hosts field of a line cover `name` (`host` or `[host]:port`)?
/// A matching `!pattern` excludes the name wherever it stands in the list.
fn hosts_match(field: &str, name: &str) -> bool {
    if field.starts_with("|1|") {
        return hashed_match(field, name);
    }
    let mut positive = false;
    for pat in field.split(',') {
        if let Some(neg) = pat.strip_prefix('!') {
            if wildcard(neg.as_bytes(), name.as_bytes()) {
                return false;
            }
        } else if wildcard(pat.as_bytes(), name.as_bytes()) {
            positive = true;
        }
    }
    positive
}

/// The optional first field of a line.
#[derive(PartialEq)]
enum Marker {
    /// A normal host key line.
    None,
    /// `@revoked`: this key must never be accepted.
    Revoked,
    /// `@cert-authority`: the key signs host certificates for these hosts.
    CertAuthority,
}

/// The fields of one known_hosts line, not interpreted yet.
struct Line<'a> {
    marker: Marker,
    hosts: &'a str,
    key_type: &'a str,
    key_base64: &'a str,
}

impl<'a> Line<'a> {
    /// `None` for blank lines, comments, lines with a field missing and
    /// unknown markers (OpenSSH skips those too).
    fn parse(line: &'a str) -> Option<Self> {
        let mut fields = trim_line(line).split_whitespace();
        let first = fields.next()?;
        if first.starts_with('#') {
            return None;
        }
        let (marker, hosts) = match first {
            "@revoked" => (Marker::Revoked, fields.next()?),
            "@cert-authority" => (Marker::CertAuthority, fields.next()?),
            unknown if unknown.starts_with('@') => return None,
            hosts => (Marker::None, hosts),
        };
        Some(Self {
            marker,
            hosts,
            key_type: fields.next()?,
            key_base64: fields.next()?,
        })
    }

    /// The stored key; `None` if it is damaged or of a type that the key
    /// library does not know (`ssh-dss`).
    fn key(&self) -> Option<PublicKey> {
        PublicKey::from_openssh(&format!("{} {}", self.key_type, self.key_base64)).ok()
    }
}

/// `line` without surrounding blanks and without the byte order mark that
/// some Windows editors put at the start of a file.
fn trim_line(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
}

/// How known_hosts names a host: just `host` on the default port, else
/// `[host]:port`.
fn entry_name(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

/// Check `key` for `host:port` against the known_hosts file at `path`. An
/// error means the file exists but cannot be read; the caller must not connect
/// then.
pub fn check(path: &Path, host: &str, port: u16, key: &PublicKey) -> io::Result<HostKeyStatus> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(HostKeyStatus::Unknown),
        Err(e) => return Err(e),
    };
    let text = String::from_utf8_lossy(&bytes);
    let name = entry_name(host, port);

    let mut known = false;
    // First stored key that covers this host.
    let mut listed: Option<StoredKey> = None;
    for line in text.lines().filter_map(Line::parse) {
        let Some(stored) = line.key() else {
            // Unparseable key (e.g. ssh-dss): never trusted, but if it covers this
            // host a different presented key must block, not count as a new
            // host that the user is asked about.
            if line.marker != Marker::Revoked && hosts_match(line.hosts, &name) {
                listed.get_or_insert_with(|| StoredKey::Unparseable(line.key_type.to_string()));
            }
            continue;
        };
        // sshd(8) says a revoked key "must not ever be accepted", so the hosts
        // on its line do not matter.
        if line.marker == Marker::Revoked {
            if stored.key_data() == key.key_data() {
                return Ok(HostKeyStatus::Revoked {
                    fingerprint: fingerprint(key),
                });
            }
            continue;
        }
        if !hosts_match(line.hosts, &name) {
            continue;
        }
        if line.marker == Marker::None && stored.key_data() == key.key_data() {
            known = true;
        }
        // A CA line has no host key of its own: tag it so the dialog does not
        // present the CA fingerprint as the host's old key.
        listed.get_or_insert_with(|| match line.marker {
            Marker::CertAuthority => StoredKey::CertAuthority(fingerprint(&stored)),
            _ => StoredKey::Plain(fingerprint(&stored)),
        });
    }
    // A revoked line later in the file still wins, so Known is decided last.
    Ok(match (known, listed) {
        (true, _) => HostKeyStatus::Known,
        (false, Some(stored)) => HostKeyStatus::Mismatch { stored },
        (false, None) => HostKeyStatus::Unknown,
    })
}

/// 1-based numbers of the lines whose hosts field covers `host:port`
/// (plain, `@revoked` and `@cert-authority` lines), for error details. Empty
/// if the file cannot be read.
pub fn lines_for(path: &Path, host: &str, port: u16) -> Vec<usize> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let name = entry_name(host, port);
    String::from_utf8_lossy(&bytes)
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            // Less strict than `Line::parse`: a line without a readable key
            // is listed too, the user may have to fix exactly that one. "#"
            // stands for a missing field and is skipped like a comment.
            let mut fields = trim_line(line).split_whitespace();
            let mut hosts = fields.next().unwrap_or("#");
            if hosts.starts_with('@') {
                hosts = fields.next().unwrap_or("#");
            }
            !hosts.starts_with('#') && hosts_match(hosts, &name)
        })
        .map(|(i, _)| i + 1)
        .collect()
}

/// Key algorithms of the plain (unmarked) lines that cover `host:port`, in
/// file order without duplicates. Empty if the file is missing or unreadable
/// (`check` reports read errors).
pub fn stored_algorithms(path: &Path, host: &str, port: u16) -> Vec<Algorithm> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let name = entry_name(host, port);
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(Line::parse)
    {
        if line.marker != Marker::None || !hosts_match(line.hosts, &name) {
            continue;
        }
        if let Some(key) = line.key() {
            let alg = key.algorithm();
            if !out.contains(&alg) {
                out.push(alg);
            }
        }
    }
    out
}

/// Host key algorithms to offer, like OpenSSH's `order_hostkeyalgs`: the
/// types already stored for the host first, then the rest of `default` in
/// its order. Without this a host stored only with, say, an ECDSA key (the
/// default of OpenSSH before 8.5) would negotiate Ed25519 and be reported as
/// a changed key. A host that really changed its key type still mismatches.
pub fn host_key_order(stored: &[Algorithm], default: &[Algorithm]) -> Vec<Algorithm> {
    // A stored "ssh-rsa" key is used with rsa-sha2-512/256 signatures too.
    let same_type = |a: &Algorithm, b: &Algorithm| {
        a == b || matches!((a, b), (Algorithm::Rsa { .. }, Algorithm::Rsa { .. }))
    };
    let (mut first, rest): (Vec<_>, Vec<_>) = default
        .iter()
        .cloned()
        .partition(|d| stored.iter().any(|s| same_type(s, d)));
    first.extend(rest);
    first
}

/// Append `key` for `host:port` (plain entry; creates the file and parents).
/// Existing lines stay untouched. Called after the user trusted a host that
/// [`check`] reported as `Unknown`.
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

    /// Parses one of the public key lines above.
    fn key(s: &str) -> PublicKey {
        PublicKey::from_openssh(s).unwrap()
    }

    /// A known_hosts file with `content`. It lives as long as the `TempDir`.
    fn file(content: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("known_hosts");
        fs::write(&p, content).unwrap();
        (dir, p)
    }

    #[test]
    fn stored_types_are_offered_first() {
        let (_d, p) = file(&format!(
            "other.org {ED_A}\nexample.org {ECDSA_C}\n@revoked example.org {ED_B}\n"
        ));
        let stored = stored_algorithms(&p, "example.org", 22);
        let p256 = Algorithm::Ecdsa {
            curve: russh::keys::ssh_key::EcdsaCurve::NistP256,
        };
        assert_eq!(stored, vec![p256.clone()]);
        let default = russh::Preferred::DEFAULT.key;
        assert_eq!(default[0], Algorithm::Ed25519, "test assumes russh's order");
        let order = host_key_order(&stored, &default);
        assert_eq!(order[0], p256);
        // Nothing is dropped: a changed key type still negotiates and mismatches.
        assert_eq!(order.len(), default.len());
        assert!(order.contains(&Algorithm::Ed25519));
        // Unknown host: russh's order unchanged.
        assert_eq!(host_key_order(&[], &default), default.to_vec());
    }

    #[test]
    fn stored_rsa_puts_every_rsa_signature_first() {
        let default = russh::Preferred::DEFAULT.key;
        let order = host_key_order(&[Algorithm::Rsa { hash: None }], &default);
        let rsa = default
            .iter()
            .filter(|a| matches!(a, Algorithm::Rsa { .. }))
            .count();
        assert!(rsa >= 2);
        assert!(
            order[..rsa]
                .iter()
                .all(|a| matches!(a, Algorithm::Rsa { .. }))
        );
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
                stored: StoredKey::Plain(fingerprint(&key(ED_A)))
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
    fn comments_and_non_matching_markers_ignored() {
        let (_d, p) = file(&format!(
            "# example.org {ED_B}\n\n@cert-authority *.example.org {ED_B}\n@revoked example.org {ED_B}\nexample.org {ED_A}\n"
        ));
        assert_eq!(
            check(&p, "example.org", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
    }

    #[test]
    fn unparseable_key_type_for_host_still_mismatches() {
        let st = status(
            "example.org ssh-dss AAAAB3NzaC1kc3MAAAAA\n",
            "example.org",
            22,
            ED_A,
        );
        assert_eq!(
            st,
            HostKeyStatus::Mismatch {
                stored: StoredKey::Unparseable("ssh-dss".into())
            }
        );
    }

    #[test]
    fn unparseable_cert_authority_for_host_still_mismatches() {
        let c = "@cert-authority *.example.org ssh-dss AAAAB3NzaC1kc3MAAAAA\n";
        assert_eq!(
            status(c, "a.example.org", 22, ED_A),
            HostKeyStatus::Mismatch {
                stored: StoredKey::Unparseable("ssh-dss".into())
            }
        );
        assert_eq!(status(c, "other.org", 22, ED_A), HostKeyStatus::Unknown);
        // An unparseable revoked line still does not mark the host as listed.
        let c = "@revoked example.org ssh-dss AAAAB3NzaC1kc3MAAAAA\n";
        assert_eq!(status(c, "example.org", 22, ED_A), HostKeyStatus::Unknown);
    }

    #[test]
    fn cert_authority_mismatch_is_labelled() {
        let st = status(
            &format!("@cert-authority example.org {ED_B}\n"),
            "example.org",
            22,
            ED_A,
        );
        assert_eq!(
            st,
            HostKeyStatus::Mismatch {
                stored: StoredKey::CertAuthority(fingerprint(&key(ED_B)))
            }
        );
    }

    /// Result of [`check`] for key `k` against a file with `content`.
    fn status(content: &str, host: &str, port: u16, k: &str) -> HostKeyStatus {
        let (_d, p) = file(content);
        check(&p, host, port, &key(k)).unwrap()
    }

    #[test]
    fn revoked_key_blocks_even_if_known() {
        let st = status(
            &format!("example.org {ED_A}\n@revoked example.org {ED_A}\n"),
            "example.org",
            22,
            ED_A,
        );
        assert_eq!(
            st,
            HostKeyStatus::Revoked {
                fingerprint: fingerprint(&key(ED_A))
            }
        );
        // Revoked line before the known line too.
        let st = status(
            &format!("@revoked example.org {ED_A}\nexample.org {ED_A}\n"),
            "example.org",
            22,
            ED_A,
        );
        assert!(matches!(st, HostKeyStatus::Revoked { .. }));
    }

    #[test]
    fn revoked_matches_any_host() {
        let st = status(
            &format!("@revoked unrelated.example {ED_A}\n"),
            "example.org",
            22,
            ED_A,
        );
        assert!(matches!(st, HostKeyStatus::Revoked { .. }));
        let st = status(
            &format!("@revoked unrelated.example {ED_A}\n"),
            "example.org",
            22,
            ED_B,
        );
        assert_eq!(st, HostKeyStatus::Unknown);
    }

    #[test]
    fn cert_authority_for_host_is_mismatch_not_unknown() {
        let c = format!("@cert-authority *.example.org {ED_B}\n");
        assert!(matches!(
            status(&c, "a.example.org", 22, ED_A),
            HostKeyStatus::Mismatch { .. }
        ));
        // Even presenting the CA key itself as a plain host key is not trusted.
        assert!(matches!(
            status(&c, "a.example.org", 22, ED_B),
            HostKeyStatus::Mismatch { .. }
        ));
        assert_eq!(status(&c, "other.org", 22, ED_A), HostKeyStatus::Unknown);
    }

    #[test]
    fn wildcard_entry_mismatch() {
        let c = format!("*.example.org {ED_A}\n");
        assert_eq!(status(&c, "a.example.org", 22, ED_A), HostKeyStatus::Known);
        assert!(matches!(
            status(&c, "a.example.org", 22, ED_B),
            HostKeyStatus::Mismatch { .. }
        ));
        assert_eq!(status(&c, "example.com", 22, ED_B), HostKeyStatus::Unknown);
    }

    #[test]
    fn negated_pattern_excludes() {
        let c = format!("*.example.org,!bad.example.org {ED_A}\n");
        assert_eq!(status(&c, "ok.example.org", 22, ED_A), HostKeyStatus::Known);
        assert_eq!(
            status(&c, "bad.example.org", 22, ED_A),
            HostKeyStatus::Unknown
        );
        let c = format!("!bad.example.org,*.example.org {ED_A}\n");
        assert_eq!(
            status(&c, "bad.example.org", 22, ED_A),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn comma_list_and_tabs() {
        let c = format!("one.org,two.org\t{ED_A}\n  three.org \t {ED_B}  \n");
        assert_eq!(status(&c, "two.org", 22, ED_A), HostKeyStatus::Known);
        assert_eq!(status(&c, "three.org", 22, ED_B), HostKeyStatus::Known);
    }

    #[test]
    fn question_mark_wildcard() {
        let c = format!("host?.org {ED_A}\n");
        assert_eq!(status(&c, "host1.org", 22, ED_A), HostKeyStatus::Known);
        assert_eq!(status(&c, "host12.org", 22, ED_A), HostKeyStatus::Unknown);
        assert_eq!(status(&c, "host.org", 22, ED_A), HostKeyStatus::Unknown);
    }

    #[test]
    fn io_error_other_than_notfound_is_err() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check(dir.path(), "example.org", 22, &key(ED_A)).is_err());
    }

    #[test]
    fn garbage_lines_never_turn_mismatch_into_unknown() {
        let c =
            format!("example.org {ED_B}\nexample.org ssh-ed25519 !!!notbase64\njunk\n@revoked\n");
        assert!(matches!(
            status(&c, "example.org", 22, ED_A),
            HostKeyStatus::Mismatch { .. }
        ));
    }

    #[test]
    fn wildcard_port_entry() {
        let c = format!("[*.example.org]:2222 {ED_A}\n");
        assert_eq!(
            status(&c, "a.example.org", 2222, ED_A),
            HostKeyStatus::Known
        );
        assert_eq!(
            status(&c, "a.example.org", 22, ED_A),
            HostKeyStatus::Unknown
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
