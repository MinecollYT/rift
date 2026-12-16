//! Key manager: generate, inspect, convert and re-encrypt SSH keys, write
//! key files, list the user's keys and install a public key on a server.
//!
//! This file holds the key operations that work on text and memory only:
//! generating, detecting the format, loading, encoding and describing a key.
//! `ppk` writes PuTTY files, `files` puts key files on disk, `inventory`
//! builds the key list of the settings page and `copy_id` installs a public
//! key on a server. The UI is in `ui::key_manager`.
//!
//! Key material stays in `ssh_key::PrivateKey` (zeroized on drop) or
//! `Zeroizing` buffers; nothing here logs or prints a secret.

pub mod copy_id;
pub mod files;
pub mod inventory;
pub mod ppk;

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use md5::{Digest as _, Md5};
use russh::keys::ssh_key::private::{EcdsaKeypair, KeypairData, RsaKeypair};
use russh::keys::ssh_key::public::KeyData;
use russh::keys::ssh_key::{Algorithm, EcdsaCurve, HashAlg, LineEnding, PrivateKey, PublicKey};
use zeroize::Zeroizing;

/// Key types the generator offers, Ed25519 first (the default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Ed25519,
    EcdsaP256,
    EcdsaP384,
    EcdsaP521,
    Rsa2048,
    Rsa3072,
    Rsa4096,
}

impl KeyKind {
    /// Every type in the order of the generator's menu. The weak RSA 2048
    /// comes last.
    pub const ALL: [KeyKind; 7] = [
        KeyKind::Ed25519,
        KeyKind::EcdsaP256,
        KeyKind::EcdsaP384,
        KeyKind::EcdsaP521,
        KeyKind::Rsa3072,
        KeyKind::Rsa4096,
        KeyKind::Rsa2048,
    ];

    /// Display name (not translated: these are technical names).
    pub fn label(self) -> &'static str {
        match self {
            KeyKind::Ed25519 => "Ed25519",
            KeyKind::EcdsaP256 => "ECDSA P-256",
            KeyKind::EcdsaP384 => "ECDSA P-384",
            KeyKind::EcdsaP521 => "ECDSA P-521",
            KeyKind::Rsa2048 => "RSA 2048",
            KeyKind::Rsa3072 => "RSA 3072",
            KeyKind::Rsa4096 => "RSA 4096",
        }
    }

    /// Below today's recommendations; the generator warns.
    pub fn is_weak(self) -> bool {
        self == KeyKind::Rsa2048
    }

    /// OpenSSH's default file name for this type in `~/.ssh`.
    pub fn default_file_name(self) -> &'static str {
        match self {
            KeyKind::Ed25519 => "id_ed25519",
            KeyKind::EcdsaP256 | KeyKind::EcdsaP384 | KeyKind::EcdsaP521 => "id_ecdsa",
            KeyKind::Rsa2048 | KeyKind::Rsa3072 | KeyKind::Rsa4096 => "id_rsa",
        }
    }
}

/// A fresh key pair. RSA 4096 takes a few seconds: call off the UI thread.
pub fn generate(kind: KeyKind, comment: &str) -> anyhow::Result<PrivateKey> {
    let mut rng = rand::rng();
    let data = match kind {
        KeyKind::Ed25519 => {
            let key = PrivateKey::random(&mut rng, Algorithm::Ed25519)?;
            return Ok(recomment(&key, comment));
        }
        // `PrivateKey::random` has no parameter for the RSA size, so the
        // other types are built from their key pair.
        KeyKind::EcdsaP256 => {
            KeypairData::Ecdsa(EcdsaKeypair::random(&mut rng, EcdsaCurve::NistP256)?)
        }
        KeyKind::EcdsaP384 => {
            KeypairData::Ecdsa(EcdsaKeypair::random(&mut rng, EcdsaCurve::NistP384)?)
        }
        KeyKind::EcdsaP521 => {
            KeypairData::Ecdsa(EcdsaKeypair::random(&mut rng, EcdsaCurve::NistP521)?)
        }
        KeyKind::Rsa2048 => KeypairData::Rsa(RsaKeypair::random(&mut rng, 2048)?),
        KeyKind::Rsa3072 => KeypairData::Rsa(RsaKeypair::random(&mut rng, 3072)?),
        KeyKind::Rsa4096 => KeypairData::Rsa(RsaKeypair::random(&mut rng, 4096)?),
    };
    Ok(PrivateKey::new(data, clean_comment(comment))?)
}

/// A comment as one line without control characters (it ends up in
/// `.pub` files, authorized_keys and PPK headers).
pub fn clean_comment(comment: &str) -> String {
    comment
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Private key file formats Rift can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivateFormat {
    OpenSsh,
    PpkV2,
    PpkV3,
    /// PKCS#1, SEC1 or PKCS#8 PEM.
    Pem,
}

impl PrivateFormat {
    /// Display name (not translated: these are technical names).
    pub fn label(self) -> &'static str {
        match self {
            PrivateFormat::OpenSsh => "OpenSSH",
            PrivateFormat::PpkV2 => "PuTTY PPK v2",
            PrivateFormat::PpkV3 => "PuTTY PPK v3",
            PrivateFormat::Pem => "PEM",
        }
    }

    pub fn is_ppk(self) -> bool {
        matches!(self, PrivateFormat::PpkV2 | PrivateFormat::PpkV3)
    }
}

/// Format of a private key text, from its first line. `None`: not a
/// private key Rift knows.
pub fn detect(text: &str) -> Option<PrivateFormat> {
    let t = text.trim_start();
    if let Some(rest) = t.strip_prefix("PuTTY-User-Key-File-") {
        return match rest.as_bytes().first() {
            Some(b'2') => Some(PrivateFormat::PpkV2),
            Some(b'3') => Some(PrivateFormat::PpkV3),
            _ => None,
        };
    }
    if t.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----") {
        return Some(PrivateFormat::OpenSsh);
    }
    let pem = [
        "-----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN EC PRIVATE KEY-----",
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN ENCRYPTED PRIVATE KEY-----",
    ];
    pem.iter()
        .any(|p| t.starts_with(p))
        .then_some(PrivateFormat::Pem)
}

/// Whether a passphrase protects the key text. Nothing is decrypted: all
/// formats say so in clear text. `false` for text that is not a key.
pub fn is_encrypted(text: &str) -> bool {
    match detect(text) {
        Some(PrivateFormat::OpenSsh) => PrivateKey::from_openssh(normalize(text).as_str())
            .map(|k| k.is_encrypted())
            .unwrap_or(false),
        Some(f) if f.is_ppk() => normalize(text).lines().any(|l| {
            l.strip_prefix("Encryption:")
                .is_some_and(|v| v.trim() != "none")
        }),
        // PKCS#8 has its own BEGIN line for encrypted keys, the older
        // formats say it in a header line.
        Some(PrivateFormat::Pem) => {
            text.contains("ENCRYPTED PRIVATE KEY") || text.contains("Proc-Type: 4,ENCRYPTED")
        }
        _ => false,
    }
}

/// Why a private key could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// Encrypted and no passphrase given.
    NeedPassphrase,
    /// Passphrase wrong (or the file was changed: the MAC does not match).
    WrongPassphrase,
    /// Not a key Rift can read; the parser's message (never key material).
    Invalid(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::NeedPassphrase => f.write_str("the key needs a passphrase"),
            LoadError::WrongPassphrase => f.write_str("wrong passphrase"),
            LoadError::Invalid(e) => write!(f, "not a valid private key: {e}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// `text` without surrounding blanks, with LF line endings and one line
/// break at the end. Pasted keys and files from Windows often differ there,
/// and the parsers expect this form.
fn normalize(text: &str) -> Zeroizing<String> {
    Zeroizing::new(text.trim().replace("\r\n", "\n").replace('\r', "\n") + "\n")
}

/// Reads a private key in any supported format (OpenSSH, PPK v2/v3, PEM
/// PKCS#1/SEC1/PKCS#8, each plain or encrypted). An empty passphrase counts
/// as none. The result is decrypted.
pub fn load_private(text: &str, passphrase: Option<&str>) -> Result<PrivateKey, LoadError> {
    let text = normalize(text);
    let pass = passphrase.filter(|p| !p.is_empty());
    let format = detect(&text).ok_or_else(|| LoadError::Invalid("unknown format".into()))?;
    match format {
        PrivateFormat::OpenSsh => {
            let key = PrivateKey::from_openssh(text.as_str())
                .map_err(|e| LoadError::Invalid(e.to_string()))?;
            if !key.is_encrypted() {
                return Ok(key);
            }
            let pass = pass.ok_or(LoadError::NeedPassphrase)?;
            key.decrypt(pass).map_err(|_| LoadError::WrongPassphrase)
        }
        PrivateFormat::PpkV2 | PrivateFormat::PpkV3 => {
            let encrypted = is_encrypted(&text);
            if encrypted && pass.is_none() {
                return Err(LoadError::NeedPassphrase);
            }
            PrivateKey::from_ppk(text.as_str(), pass.map(str::to_string)).map_err(|e| {
                // A wrong passphrase gives a wrong MAC key, and ssh-key then
                // reports "incorrect MAC".
                let msg = e.to_string();
                if encrypted && msg.to_ascii_lowercase().contains("mac") {
                    LoadError::WrongPassphrase
                } else {
                    LoadError::Invalid(msg)
                }
            })
        }
        PrivateFormat::Pem => {
            let encrypted = is_encrypted(&text);
            if encrypted && pass.is_none() {
                return Err(LoadError::NeedPassphrase);
            }
            russh::keys::decode_secret_key(text.as_str(), pass).map_err(|e| match e {
                russh::keys::Error::KeyIsEncrypted => LoadError::NeedPassphrase,
                // PEM has no checksum: a wrong passphrase decrypts to garbage,
                // and the error is whatever the parser trips over.
                _ if encrypted => LoadError::WrongPassphrase,
                e => LoadError::Invalid(e.to_string()),
            })
        }
    }
}

/// Output format of [`encode_private`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutFormat {
    OpenSsh,
    PpkV3,
}

/// Text of a private key file. With a non-empty passphrase the key is
/// encrypted (OpenSSH: aes256-ctr + bcrypt-pbkdf; PPK: Argon2id +
/// aes256-cbc), without one it is stored in clear. `key` itself must be
/// decrypted.
pub fn encode_private(
    key: &PrivateKey,
    format: OutFormat,
    passphrase: Option<&str>,
) -> anyhow::Result<Zeroizing<String>> {
    let pass = passphrase.filter(|p| !p.is_empty());
    anyhow::ensure!(!key.is_encrypted(), "key must be decrypted first");
    match format {
        OutFormat::OpenSsh => match pass {
            None => Ok(key.to_openssh(LineEnding::LF)?),
            Some(p) => Ok(key
                .encrypt(&mut rand::rng(), p)?
                .to_openssh(LineEnding::LF)?),
        },
        OutFormat::PpkV3 => ppk::encode_v3(key, pass),
    }
}

/// Copy of `key` with another comment.
pub fn recomment(key: &PrivateKey, comment: &str) -> PrivateKey {
    let mut k = key.clone();
    k.set_comment(clean_comment(comment));
    k
}

/// Everything the key list shows about a public key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    /// "ED25519", "ECDSA", "RSA", ...
    pub kind: String,
    /// Key size in bits (0 if unknown).
    pub bits: u32,
    pub comment: String,
    /// `SHA256:...` as `ssh-keygen -l` prints it.
    pub sha256: String,
    /// `MD5:aa:bb:...` as `ssh-keygen -l -E md5` prints it.
    pub md5: String,
    /// OpenSSH randomart (`ssh-keygen -lv`).
    pub randomart: String,
    /// One-line OpenSSH public key with comment.
    pub openssh: String,
}

/// OpenSSH's short type name and size of a key.
pub fn kind_and_bits(key: &KeyData) -> (String, u32) {
    match key {
        KeyData::Ed25519(_) => ("ED25519".into(), 256),
        KeyData::Ecdsa(k) => {
            let bits = match k.curve() {
                EcdsaCurve::NistP256 => 256,
                EcdsaCurve::NistP384 => 384,
                EcdsaCurve::NistP521 => 521,
            };
            ("ECDSA".into(), bits)
        }
        KeyData::Rsa(k) => ("RSA".into(), k.key_size()),
        // OpenSSH only ever made 1024-bit DSA keys.
        KeyData::Dsa(_) => ("DSA".into(), 1024),
        KeyData::SkEd25519(_) => ("ED25519-SK".into(), 256),
        KeyData::SkEcdsaSha2NistP256(_) => ("ECDSA-SK".into(), 256),
        other => (other.algorithm().as_str().to_ascii_uppercase(), 0),
    }
}

/// MD5 fingerprint in OpenSSH's legacy form (`MD5:aa:bb:...`). Only shown,
/// for comparing with old tools; Rift never decides anything by it.
pub fn md5_fingerprint(key: &PublicKey) -> String {
    let blob = key.to_bytes().unwrap_or_default();
    let digest = Md5::digest(&blob);
    let mut out = String::from("MD5:");
    for (i, b) in digest.iter().enumerate() {
        if i > 0 {
            out.push(':');
        }
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Collects everything the UI shows about `key`.
pub fn info(key: &PublicKey) -> KeyInfo {
    let (kind, bits) = kind_and_bits(key.key_data());
    let fp = key.fingerprint(HashAlg::Sha256);
    let header = if bits > 0 {
        format!("[{kind} {bits}]")
    } else {
        format!("[{kind}]")
    };
    KeyInfo {
        randomart: fp.to_randomart(&header),
        sha256: fp.to_string(),
        md5: md5_fingerprint(key),
        comment: key.comment().as_str_lossy().to_string(),
        openssh: key.to_openssh().unwrap_or_default(),
        kind,
        bits,
    }
}

/// Longest header line RFC 4716 allows, in bytes, without the line break.
const RFC4716_HEADER_LINE: usize = 72;
/// Base64 characters per line. RFC 4716 allows 72; ssh-keygen writes 70.
const RFC4716_BODY_LINE: usize = 70;

/// RFC 4716 ("SSH2") public key file, as PuTTYgen and ssh-keygen -e write it.
pub fn to_rfc4716(key: &PublicKey) -> String {
    let blob = B64.encode(key.to_bytes().unwrap_or_default());
    let mut out = String::from("---- BEGIN SSH2 PUBLIC KEY ----\n");
    let comment = clean_comment(key.comment().as_str_lossy());
    if !comment.is_empty() {
        let comment = comment.replace('\\', "\\\\").replace('"', "\\\"");
        // A longer header goes on in the next line after a `\`, which itself
        // needs one byte of the line.
        let line = format!("Comment: \"{comment}\"");
        let mut cur = String::new();
        for ch in line.chars() {
            if cur.len() + ch.len_utf8() > RFC4716_HEADER_LINE - 1 {
                out.push_str(&cur);
                out.push_str("\\\n");
                cur.clear();
            }
            cur.push(ch);
        }
        out.push_str(&cur);
        out.push('\n');
    }
    for chunk in blob.as_bytes().chunks(RFC4716_BODY_LINE) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push('\n');
    }
    out.push_str("---- END SSH2 PUBLIC KEY ----\n");
    out
}

/// Rough passphrase strength, for a hint next to the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    /// Empty: the key is stored unencrypted.
    None,
    Weak,
    Fair,
    Strong,
}

/// Below this many estimated bits a passphrase counts as weak.
const FAIR_BITS: f64 = 45.0;
/// From this many estimated bits on it counts as strong.
const STRONG_BITS: f64 = 70.0;

/// Estimates bits from length, character classes and repeats. Not a
/// cracking model, only enough to say "too short" or "fine".
pub fn strength(pass: &str) -> Strength {
    if pass.is_empty() {
        return Strength::None;
    }
    // How many different characters someone guessing would have to try per
    // position: the sizes of all character classes that occur.
    let mut pool = 0u32;
    let has = |f: fn(char) -> bool| pass.chars().any(f);
    if has(|c| c.is_ascii_lowercase()) {
        pool += 26;
    }
    if has(|c| c.is_ascii_uppercase()) {
        pool += 26;
    }
    if has(|c| c.is_ascii_digit()) {
        pool += 10;
    }
    if has(|c| c.is_ascii_punctuation() || c == ' ') {
        pool += 33;
    }
    if has(|c| !c.is_ascii()) {
        // Unicode has far more; this is a rough guess at what people use.
        pool += 100;
    }
    // "aaaaaaaaaaaa" is not worth its length: every different character
    // counts at most twice.
    let mut distinct: Vec<char> = pass.chars().collect();
    distinct.sort_unstable();
    distinct.dedup();
    let len = pass.chars().count().min(distinct.len() * 2) as f64;
    let bits = len * f64::from(pool.max(2)).log2();
    if bits < FAIR_BITS {
        Strength::Weak
    } else if bits < STRONG_BITS {
        Strength::Fair
    } else {
        Strength::Strong
    }
}

#[cfg(test)]
mod tests;
