//! PuTTY private key files (`.ppk`).
//!
//! Reading (v2 and v3, plain and encrypted) is done by `ssh-key`
//! (`PrivateKey::from_ppk`). Writing v3 is implemented here from the public
//! format description in the PuTTY manual, appendix C ("PPK file format"):
//!
//! - Argon2id(passphrase, random 16-byte salt) -> 80 bytes: AES-256 key,
//!   CBC IV, HMAC-SHA-256 key. Unencrypted files skip Argon2 and use an
//!   empty MAC key.
//! - The private blob is padded with random bytes to a multiple of 16
//!   (encrypted files only) and encrypted with AES-256-CBC.
//! - MAC over string(algorithm) string(encryption) string(comment)
//!   string(public blob) string(private blob incl. padding).

use std::ops::Range;

use anyhow::{Context as _, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use hmac::{Hmac, Mac as _};
use rand::RngExt as _;
use russh::keys::ssh_key::private::KeypairData;
use russh::keys::ssh_key::{Cipher, PrivateKey, PublicKey};
use sha2::Sha256;
use zeroize::Zeroizing;

/// Argon2 parameters for new files: PuTTYgen's memory default (8 MiB,
/// one lane) with more passes than its 100 ms calibration usually picks.
const ARGON2_MEMORY_KIB: u32 = 8192;
const ARGON2_PASSES: u32 = 34;
const ARGON2_PARALLELISM: u32 = 1;
const SALT_LEN: usize = 16;
/// Base64 characters per line, as PuTTYgen writes them.
const LINE: usize = 64;
/// Most `Public-Lines` [`read_public`] accepts (3 KiB of key), so that a
/// damaged file cannot make it collect text without end. An RSA 4096 key
/// needs about 12 lines.
const MAX_PUBLIC_LINES: usize = 64;

/// AES block size; the private blob must be a multiple of it.
const AES_BLOCK: usize = 16;
/// Bytes that Argon2id derives from the passphrase. They are cut into the
/// three ranges below.
const DERIVED_LEN: usize = 80;
const AES_KEY: Range<usize> = 0..32;
const AES_IV: Range<usize> = 32..48;
const MAC_KEY: Range<usize> = 48..80;

/// SSH wire `string`: u32 big-endian length, then the bytes.
fn put_string(buf: &mut Vec<u8>, data: &[u8]) {
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(data);
}

/// SSH wire `mpint` of a non-negative big-endian number: no leading zero
/// bytes, one zero byte in front if the top bit is set, empty for zero.
fn put_mpint(buf: &mut Vec<u8>, be: &[u8]) {
    let start = be.iter().position(|b| *b != 0).unwrap_or(be.len());
    let digits = &be[start..];
    let pad = digits.first().is_some_and(|b| b & 0x80 != 0);
    buf.extend_from_slice(&((digits.len() + usize::from(pad)) as u32).to_be_bytes());
    if pad {
        buf.push(0);
    }
    buf.extend_from_slice(digits);
}

/// PuTTY's private blob for `key` (appendix C.3): only the secret numbers,
/// because the public ones are in the public blob. Fails for key types
/// PuTTY has no format for.
fn private_blob(key: &PrivateKey) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    let mut b = Zeroizing::new(Vec::new());
    match key.key_data() {
        KeypairData::Ed25519(k) => {
            let seed = Zeroizing::new(k.private.to_bytes());
            put_string(&mut b, seed.as_ref());
        }
        KeypairData::Ecdsa(k) => put_mpint(&mut b, k.private_key_bytes()),
        KeypairData::Rsa(k) => {
            let p = k.private();
            for m in [p.d(), p.p(), p.q(), p.iqmp()] {
                put_mpint(&mut b, m.as_bytes());
            }
        }
        _ => bail!("PuTTY format is not supported for {} keys", key.algorithm()),
    }
    Ok(b)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Appends `data` in Base64, below a header line `label: <number of lines>`.
fn push_lines(out: &mut String, label: &str, data: &[u8]) {
    let text = Zeroizing::new(B64.encode(data));
    let lines: Vec<&[u8]> = text.as_bytes().chunks(LINE).collect();
    out.push_str(&format!("{label}: {}\n", lines.len()));
    for l in lines {
        out.push_str(std::str::from_utf8(l).unwrap_or_default());
        out.push('\n');
    }
}

/// Derives AES key, IV and MAC key from the passphrase, see [`AES_KEY`] and
/// its neighbours. `memory` is in KiB.
fn argon2_keys(
    pass: &str,
    salt: &[u8],
    memory: u32,
    passes: u32,
    lanes: u32,
) -> anyhow::Result<Zeroizing<[u8; DERIVED_LEN]>> {
    let params = argon2::Params::new(memory, passes, lanes, Some(DERIVED_LEN))
        .map_err(|e| anyhow::anyhow!("argon2 parameters: {e}"))?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; DERIVED_LEN]);
    argon
        .hash_password_into(pass.as_bytes(), salt, out.as_mut())
        .map_err(|e| anyhow::anyhow!("argon2: {e}"))?;
    Ok(out)
}

/// HMAC-SHA-256 over `fields`, each written as an SSH `string`, in hex. It
/// protects the headers too: nobody can change the comment or swap the
/// public key without the passphrase.
fn private_mac(mac_key: &[u8], fields: [&[u8]; 5]) -> anyhow::Result<String> {
    let mut input = Zeroizing::new(Vec::new());
    for field in fields {
        put_string(&mut input, field);
    }
    let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(mac_key)
        .map_err(|_| anyhow::anyhow!("HMAC key"))?;
    mac.update(&input);
    Ok(hex(&mac.finalize().into_bytes()))
}

/// PPK v3 text of a decrypted key. A non-empty `pass` encrypts it.
pub fn encode_v3(key: &PrivateKey, pass: Option<&str>) -> anyhow::Result<Zeroizing<String>> {
    encode_v3_with(key, pass, None)
}

/// [`encode_v3`] with a fixed salt (tests compare against known files).
fn encode_v3_with(
    key: &PrivateKey,
    pass: Option<&str>,
    salt: Option<[u8; SALT_LEN]>,
) -> anyhow::Result<Zeroizing<String>> {
    let algorithm = key.algorithm().as_str().to_string();
    let comment = super::clean_comment(key.comment().as_str_lossy());
    let public = key.public_key().to_bytes()?;
    let mut private = private_blob(key)?;
    let pass = pass.filter(|p| !p.is_empty());
    let encryption = if pass.is_some() { "aes256-cbc" } else { "none" };

    // With a passphrase: derive the keys, describe the derivation in the
    // header and pad the private blob. Without one the MAC key stays empty.
    let mut kdf_lines = String::new();
    let mut derived = None;
    if let Some(pass) = pass {
        let salt = salt.unwrap_or_else(|| rand::rng().random());
        let keys = argon2_keys(
            pass,
            &salt,
            ARGON2_MEMORY_KIB,
            ARGON2_PASSES,
            ARGON2_PARALLELISM,
        )?;
        derived = Some(keys);
        kdf_lines = format!(
            "Key-Derivation: Argon2id\nArgon2-Memory: {ARGON2_MEMORY_KIB}\n\
             Argon2-Passes: {ARGON2_PASSES}\nArgon2-Parallelism: {ARGON2_PARALLELISM}\n\
             Argon2-Salt: {}\n",
            hex(&salt)
        );
        let pad = (AES_BLOCK - private.len() % AES_BLOCK) % AES_BLOCK;
        let mut rng = rand::rng();
        for _ in 0..pad {
            private.push(rng.random());
        }
    }

    // The MAC covers the plain private blob with its padding, so it must be
    // computed before the blob is encrypted in place.
    let mac_key = derived.as_ref().map_or(&[][..], |keys| &keys[MAC_KEY]);
    let mac = private_mac(
        mac_key,
        [
            algorithm.as_bytes(),
            encryption.as_bytes(),
            comment.as_bytes(),
            &public,
            &private,
        ],
    )?;
    if let Some(keys) = &derived {
        Cipher::Aes256Cbc
            .encrypt(&keys[AES_KEY], &keys[AES_IV], &mut private)
            .map_err(|e| anyhow::anyhow!("aes256-cbc: {e}"))?;
    }

    let mut out = Zeroizing::new(String::new());
    out.push_str(&format!("PuTTY-User-Key-File-3: {algorithm}\n"));
    out.push_str(&format!("Encryption: {encryption}\n"));
    out.push_str(&format!("Comment: {comment}\n"));
    push_lines(&mut out, "Public-Lines", &public);
    out.push_str(&kdf_lines);
    push_lines(&mut out, "Private-Lines", &private);
    out.push_str(&format!("Private-MAC: {mac}\n"));
    Ok(out)
}

/// The public key of a `.ppk` (it is stored in clear) and whether the
/// private part is encrypted. Needs no passphrase, and therefore cannot
/// check the MAC: good enough for a list, not for trusting the file.
pub fn read_public(text: &str) -> anyhow::Result<(PublicKey, bool)> {
    let text = text.replace("\r\n", "\n");
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    if !first.starts_with("PuTTY-User-Key-File-") {
        bail!("not a PuTTY key file");
    }
    let (mut comment, mut encrypted, mut blob) = (String::new(), false, None);
    while let Some(line) = lines.next() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name {
            "Comment" => comment = value.to_string(),
            "Encryption" => encrypted = value != "none",
            "Public-Lines" => {
                let n: usize = value.parse().context("Public-Lines")?;
                if n > MAX_PUBLIC_LINES {
                    bail!("public key too long");
                }
                let mut b64 = String::new();
                for _ in 0..n {
                    b64.push_str(lines.next().context("public key cut short")?.trim());
                }
                blob = Some(B64.decode(b64).context("public key base64")?);
            }
            _ => {}
        }
    }
    let mut key = PublicKey::from_bytes(&blob.context("no public key")?)?;
    key.set_comment(comment);
    Ok((key, encrypted))
}

/// [`encode_v3_with`] for the tests of the parent module.
#[cfg(test)]
pub(super) fn encode_v3_for_test(
    key: &PrivateKey,
    pass: Option<&str>,
    salt: [u8; SALT_LEN],
) -> anyhow::Result<Zeroizing<String>> {
    encode_v3_with(key, pass, Some(salt))
}
