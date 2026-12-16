//! Profile export/import to share with colleagues. File format and rules:
//! `docs/design.md`, section "Profile export/import". No UI here (see
//! `ui::profile_share`).
//!
//! A plain export is the profile TOML itself. An encrypted export wraps it
//! in a 64-byte header (magic, version, Argon2id parameters, salt, nonce)
//! plus XChaCha20-Poly1305 ciphertext; the header is the AAD. Secrets only
//! ever travel inside the encrypted payload, as length-prefixed records
//! kept in zeroizing buffers.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read as _;
use std::ops::RangeInclusive;
use std::path::Path;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{AeadInOut as _, KeyInit as _};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rust_i18n::t;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::credentials;
use crate::model::{Auth, Credentials, KeySource, Login, Macro, PROFILE_VERSION, Profile};
use crate::secrets::SecretKind;
use crate::store;

/// Largest file an import reads.
pub const MAX_FILE: u64 = 4 * 1024 * 1024;
/// Largest single secret in an encrypted export (a 4096-bit RSA PEM is ~3.2 KB).
pub const MAX_SECRET: usize = 64 * 1024;
/// Shortest export password the UI accepts.
pub const MIN_PASSWORD: usize = 8;

const MAGIC: &[u8; 8] = b"RIFTENC\0";
const FORMAT_VERSION: u8 = 1;
const KDF_ARGON2ID: u8 = 1;
const AEAD_XCHACHA20POLY1305: u8 = 1;
/// Flag bit 0: the payload holds secret records.
const FLAG_SECRETS: u8 = 1;
const HEADER_LEN: usize = 64;
const TAG_LEN: usize = 16;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

/// Argon2id cost parameters, stored in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_kib: u32,
    /// Iterations.
    pub t: u32,
    /// Lanes.
    pub p: u32,
}

/// What an export uses: 64 MiB, 3 passes, 4 lanes (RFC 9106, second
/// recommended option).
pub const EXPORT_PARAMS: KdfParams = KdfParams {
    m_kib: 64 * 1024,
    t: 3,
    p: 4,
};

/// Accepted on import. Checked before any key derivation, so a crafted
/// header cannot make Rift allocate gigabytes or spin for minutes.
const M_RANGE: RangeInclusive<u32> = 19 * 1024..=256 * 1024;
const T_RANGE: RangeInclusive<u32> = 1..=10;
const P_RANGE: RangeInclusive<u32> = 1..=16;

/// Top-level keys of a profile file; anything else is not a profile.
const PROFILE_KEYS: [&str; 7] = [
    "version",
    "sort",
    "folders",
    "identities",
    "connections",
    "custom_widgets",
    "macros",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareError {
    /// File bigger than [`MAX_FILE`].
    TooLarge,
    /// Neither an encrypted export nor a profile TOML.
    NotAProfile,
    /// Encrypted export of an unknown format version, KDF, cipher or flags.
    Unsupported,
    /// Argon2 parameters outside the accepted range.
    BadParams,
    /// Profile written by a newer Rift.
    Newer,
    /// The file ends early.
    Truncated,
    /// Wrong password, or the file was changed after export.
    WrongPasswordOrDamaged,
    /// Parses, but the content is inconsistent (duplicate ids, stray secrets).
    Corrupt(String),
    /// Encrypted file and no (or an empty) password.
    PasswordRequired,
    /// Secrets are only ever exported encrypted.
    SecretsNeedPassword,
    Io(String),
}

impl fmt::Display for ShareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::TooLarge => t!("share.error.too_large"),
            Self::NotAProfile => t!("share.error.not_a_profile"),
            Self::Unsupported => t!("share.error.unsupported"),
            Self::BadParams => t!("share.error.bad_params"),
            Self::Newer => t!("share.error.newer"),
            Self::Truncated => t!("share.error.truncated"),
            Self::WrongPasswordOrDamaged => t!("share.error.wrong_password"),
            Self::Corrupt(detail) => t!("share.error.corrupt", detail = detail),
            Self::PasswordRequired => t!("share.error.password_required"),
            Self::SecretsNeedPassword => t!("share.error.secrets_need_password"),
            Self::Io(e) => t!("share.error.io", error = e),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for ShareError {}

/// One secret travelling with an encrypted export, keyed by its owner
/// (identity or connection with own credentials).
pub struct SharedSecret {
    pub owner: Uuid,
    pub kind: SecretKind,
    pub value: Zeroizing<String>,
}

impl fmt::Debug for SharedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never the value.
        f.debug_struct("SharedSecret")
            .field("owner", &self.owner)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// What kind of file an import got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Plain,
    /// `secrets`: the export says it holds saved secrets (authenticated
    /// only after decryption).
    Encrypted {
        secrets: bool,
    },
}

/// A parsed and validated import, before new ids are given.
#[derive(Debug)]
pub struct Bundle {
    pub profile: Profile,
    pub secrets: Vec<SharedSecret>,
}

/// What the preview shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preview {
    pub folders: usize,
    pub connections: usize,
    pub identities: usize,
    /// Global, folder and connection macros.
    pub macros: usize,
    /// "name (user@host:port)" of the first connections.
    pub first: Vec<String>,
    /// Logins with an imported key whose private key did not come along.
    pub keys_missing: usize,
    /// Key file paths that were kept (local, absolute; must exist on this PC).
    pub key_files: Vec<String>,
    /// Key file paths that were not local (UNC, device, relative) and were
    /// replaced by "key missing".
    pub key_paths_cleared: usize,
    /// What runs without a further confirm: imported disabled unless the
    /// user opts in ([`disable_auto_run`]).
    pub auto_run: Vec<AutoRun>,
    /// Macro shortcuts without Ctrl/Alt/Win that were removed (they would
    /// fire on a plain key typed into the terminal).
    pub shortcuts_dropped: usize,
    /// Saved secrets that come along.
    pub secrets: usize,
}

/// Something an imported profile runs on connect or on a keypress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoRun {
    /// Startup command of connection `connection`.
    Startup { connection: String, command: String },
    /// Enabled command widget.
    Widget { title: String, command: String },
    /// Macro bound to `keys`; `text` is what it types.
    Shortcut {
        name: String,
        keys: String,
        text: String,
    },
    /// Port forward of connection `connection`, started with the session.
    /// `spec` reads like the ssh flag, e.g. "-R 127.0.0.1:8080 -> db:5432".
    Forward { connection: String, spec: String },
    /// Connection `connection` is routed through the saved connection `via`
    /// (`None`: the jump host is not in the profile).
    Jump {
        connection: String,
        via: Option<String>,
    },
    /// Connection `connection` forwards the local SSH agent to its server.
    AgentForward { connection: String },
}

fn forward_spec(f: &crate::model::Forward) -> String {
    use crate::model::ForwardKind;
    let bind = if f.bind_address.is_empty() {
        crate::model::LOOPBACK
    } else {
        f.bind_address.as_str()
    };
    match f.kind {
        ForwardKind::Local => format!("-L {bind}:{} -> {}:{}", f.bind_port, f.host, f.port),
        ForwardKind::Remote => format!("-R {bind}:{} -> {}:{}", f.bind_port, f.host, f.port),
        ForwardKind::Dynamic => format!("-D {bind}:{}", f.bind_port),
    }
}

/// An import ready to be written: new ids, a free name, the preview.
#[derive(Debug)]
pub struct Prepared {
    pub name: String,
    pub profile: Profile,
    pub secrets: Vec<SharedSecret>,
    pub preview: Preview,
}

// ---------------------------------------------------------------- export

/// The export file for `profile`. Without `password` it is the plain
/// profile TOML. `secrets` (only with a password) go into the encrypted
/// payload and keep the save flags; without them every save flag is
/// cleared, so the file claims no secret it does not hold.
pub fn export(
    profile: &Profile,
    password: Option<&str>,
    secrets: Option<&[SharedSecret]>,
) -> Result<Vec<u8>, ShareError> {
    export_with(profile, password, secrets, EXPORT_PARAMS)
}

fn export_with(
    profile: &Profile,
    password: Option<&str>,
    secrets: Option<&[SharedSecret]>,
    params: KdfParams,
) -> Result<Vec<u8>, ShareError> {
    let mut p = profile.clone();
    p.version = PROFILE_VERSION;
    p.migrated_secrets.clear();
    // Whether a connection logs is the sender's local choice.
    for c in &mut p.connections {
        c.session_log = crate::model::LogMode::Default;
    }
    if secrets.is_none() {
        strip_saved(&mut p);
    }
    let toml = toml::to_string_pretty(&p).map_err(|e| ShareError::Corrupt(e.to_string()))?;
    let Some(password) = password else {
        return match secrets {
            Some(_) => Err(ShareError::SecretsNeedPassword),
            None => Ok(toml.into_bytes()),
        };
    };
    if password.is_empty() {
        return Err(ShareError::PasswordRequired);
    }
    let records = secrets.unwrap_or_default();
    check_secrets(&p, records)?;
    let payload = encode_payload(&toml, records)?;
    let flags = if secrets.is_some() { FLAG_SECRETS } else { 0 };
    seal(payload, password, flags, params)
}

/// Clears "save password" and "save passphrase" on every login.
fn strip_saved(p: &mut Profile) {
    let logins =
        p.identities
            .iter_mut()
            .map(|i| &mut i.login)
            .chain(
                p.connections
                    .iter_mut()
                    .filter_map(|c| match &mut c.credentials {
                        Credentials::Own(login) => Some(login),
                        Credentials::Identity { .. } => None,
                    }),
            );
    for login in logins {
        match &mut login.auth {
            Auth::Password { save } => *save = false,
            Auth::Key {
                save_passphrase, ..
            } => *save_passphrase = false,
            Auth::Agent => {}
        }
    }
}

/// (owner, auth) of every login that may keep secrets: identities and
/// connections with own credentials.
fn logins(p: &Profile) -> impl Iterator<Item = (Uuid, &Auth)> {
    let idents = p.identities.iter().map(|i| (i.id, &i.login.auth));
    idents.chain(p.connections.iter().filter_map(|c| match &c.credentials {
        Credentials::Own(login) => Some((c.id, &login.auth)),
        Credentials::Identity { .. } => None,
    }))
}

/// The saved secrets of `profile`'s logins, read through `get`
/// (`secrets::get` in the app). Missing ones are skipped.
pub fn secrets_to_share(
    profile: &Profile,
    mut get: impl FnMut(Uuid, SecretKind) -> anyhow::Result<Option<Zeroizing<String>>>,
) -> anyhow::Result<Vec<SharedSecret>> {
    let mut out = Vec::new();
    for (owner, auth) in logins(profile) {
        for kind in credentials::secret_kinds(auth) {
            if let Some(value) = get(owner, kind)? {
                anyhow::ensure!(value.len() <= MAX_SECRET, "a saved secret is too large");
                out.push(SharedSecret { owner, kind, value });
            }
        }
    }
    Ok(out)
}

fn kind_byte(kind: SecretKind) -> u8 {
    match kind {
        SecretKind::PrivateKey => 1,
        SecretKind::Passphrase => 2,
        SecretKind::Password => 3,
    }
}

fn kind_of(byte: u8) -> Option<SecretKind> {
    match byte {
        1 => Some(SecretKind::PrivateKey),
        2 => Some(SecretKind::Passphrase),
        3 => Some(SecretKind::Password),
        _ => None,
    }
}

fn len_u32(n: usize) -> Result<[u8; 4], ShareError> {
    u32::try_from(n)
        .map(u32::to_le_bytes)
        .map_err(|_| ShareError::TooLarge)
}

/// `u32` TOML length, TOML, then per secret: owner (16), kind (1),
/// `u32` length, UTF-8 value. Room for the tag is reserved up front, so
/// encrypting in place never reallocates and leaves no plaintext copy.
fn encode_payload(toml: &str, secrets: &[SharedSecret]) -> Result<Zeroizing<Vec<u8>>, ShareError> {
    let size = 4 + toml.len() + secrets.iter().map(|s| 21 + s.value.len()).sum::<usize>() + TAG_LEN;
    let mut out = Zeroizing::new(Vec::with_capacity(size));
    out.extend_from_slice(&len_u32(toml.len())?);
    out.extend_from_slice(toml.as_bytes());
    for s in secrets {
        if s.value.len() > MAX_SECRET {
            return Err(ShareError::TooLarge);
        }
        out.extend_from_slice(s.owner.as_bytes());
        out.push(kind_byte(s.kind));
        out.extend_from_slice(&len_u32(s.value.len())?);
        out.extend_from_slice(s.value.as_bytes());
    }
    Ok(out)
}

struct Header {
    flags: u8,
    params: KdfParams,
    salt: [u8; SALT_LEN],
    nonce: [u8; NONCE_LEN],
}

impl Header {
    fn encode(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        h[..8].copy_from_slice(MAGIC);
        h[8] = FORMAT_VERSION;
        h[9] = self.flags;
        h[10] = KDF_ARGON2ID;
        h[11] = AEAD_XCHACHA20POLY1305;
        h[12..16].copy_from_slice(&self.params.m_kib.to_le_bytes());
        h[16..20].copy_from_slice(&self.params.t.to_le_bytes());
        h[20..24].copy_from_slice(&self.params.p.to_le_bytes());
        h[24..40].copy_from_slice(&self.salt);
        h[40..64].copy_from_slice(&self.nonce);
        h
    }

    /// Checks everything that can be checked without the password.
    fn parse(file: &[u8]) -> Result<Self, ShareError> {
        if file.len() < HEADER_LEN + TAG_LEN {
            return Err(ShareError::Truncated);
        }
        let h = &file[..HEADER_LEN];
        if &h[..8] != MAGIC {
            return Err(ShareError::NotAProfile);
        }
        if h[8] != FORMAT_VERSION
            || h[9] & !FLAG_SECRETS != 0
            || h[10] != KDF_ARGON2ID
            || h[11] != AEAD_XCHACHA20POLY1305
        {
            return Err(ShareError::Unsupported);
        }
        let params = KdfParams {
            m_kib: u32_at(h, 12),
            t: u32_at(h, 16),
            p: u32_at(h, 20),
        };
        if !params_ok(params) {
            return Err(ShareError::BadParams);
        }
        let mut salt = [0u8; SALT_LEN];
        salt.copy_from_slice(&h[24..40]);
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&h[40..64]);
        Ok(Self {
            flags: h[9],
            params,
            salt,
            nonce,
        })
    }
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&b[at..at + 4]);
    u32::from_le_bytes(a)
}

fn params_ok(p: KdfParams) -> bool {
    M_RANGE.contains(&p.m_kib) && T_RANGE.contains(&p.t) && P_RANGE.contains(&p.p)
}

fn derive_key(
    password: &str,
    salt: &[u8; SALT_LEN],
    p: KdfParams,
) -> Result<Zeroizing<[u8; 32]>, ShareError> {
    let params = Params::new(p.m_kib, p.t, p.p, Some(32)).map_err(|_| ShareError::BadParams)?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|_| ShareError::BadParams)?;
    Ok(key)
}

fn seal(
    mut payload: Zeroizing<Vec<u8>>,
    password: &str,
    flags: u8,
    params: KdfParams,
) -> Result<Vec<u8>, ShareError> {
    let mut header = Header {
        flags,
        params,
        salt: [0; SALT_LEN],
        nonce: [0; NONCE_LEN],
    };
    rand::fill(&mut header.salt);
    rand::fill(&mut header.nonce);
    let head = header.encode();
    let key = derive_key(password, &header.salt, params)?;
    let cipher = XChaCha20Poly1305::new((&*key).into());
    cipher
        .encrypt_in_place(&XNonce::from(header.nonce), &head, &mut *payload)
        .map_err(|_| ShareError::Corrupt("encryption failed".into()))?;
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&head);
    out.extend_from_slice(&payload);
    Ok(out)
}

// ---------------------------------------------------------------- import

/// Reads `path`, refusing files over [`MAX_FILE`].
pub fn read_file(path: &Path) -> Result<Vec<u8>, ShareError> {
    let f = std::fs::File::open(path).map_err(|e| ShareError::Io(e.to_string()))?;
    let mut buf = Vec::new();
    f.take(MAX_FILE + 1)
        .read_to_end(&mut buf)
        .map_err(|e| ShareError::Io(e.to_string()))?;
    if buf.len() as u64 > MAX_FILE {
        return Err(ShareError::TooLarge);
    }
    Ok(buf)
}

/// Plain or encrypted (by content, not extension). An encrypted file's
/// header is fully checked here, before a password is asked.
pub fn kind(bytes: &[u8]) -> Result<FileKind, ShareError> {
    if bytes.len() as u64 > MAX_FILE {
        return Err(ShareError::TooLarge);
    }
    if !bytes.starts_with(MAGIC) {
        return Ok(FileKind::Plain);
    }
    let h = Header::parse(bytes)?;
    Ok(FileKind::Encrypted {
        secrets: h.flags & FLAG_SECRETS != 0,
    })
}

/// Parses and validates an export. `password` is needed for encrypted
/// files only.
pub fn read(bytes: &[u8], password: Option<&str>) -> Result<Bundle, ShareError> {
    match kind(bytes)? {
        FileKind::Plain => {
            let text = std::str::from_utf8(bytes).map_err(|_| ShareError::NotAProfile)?;
            Ok(Bundle {
                profile: parse_profile(text)?,
                secrets: Vec::new(),
            })
        }
        FileKind::Encrypted { secrets: flagged } => {
            let password = password
                .filter(|p| !p.is_empty())
                .ok_or(ShareError::PasswordRequired)?;
            let header = Header::parse(bytes)?;
            let key = derive_key(password, &header.salt, header.params)?;
            let cipher = XChaCha20Poly1305::new((&*key).into());
            let mut plain = Zeroizing::new(bytes[HEADER_LEN..].to_vec());
            cipher
                .decrypt_in_place(
                    &XNonce::from(header.nonce),
                    &bytes[..HEADER_LEN],
                    &mut *plain,
                )
                .map_err(|_| ShareError::WrongPasswordOrDamaged)?;
            let (toml, secrets) = decode_payload(&plain, flagged)?;
            let profile = parse_profile(toml)?;
            check_secrets(&profile, &secrets)?;
            Ok(Bundle { profile, secrets })
        }
    }
}

/// Splits a decrypted payload into the profile TOML and the secret records.
fn decode_payload(p: &[u8], flagged: bool) -> Result<(&str, Vec<SharedSecret>), ShareError> {
    let take = |at: usize, n: usize| -> Result<&[u8], ShareError> {
        at.checked_add(n)
            .and_then(|end| p.get(at..end))
            .ok_or_else(|| ShareError::Corrupt("payload ends early".into()))
    };
    let toml_len = u32_at(take(0, 4)?, 0) as usize;
    let toml = std::str::from_utf8(take(4, toml_len)?).map_err(|_| ShareError::NotAProfile)?;
    let mut at = 4 + toml_len;
    let mut secrets = Vec::new();
    while at < p.len() {
        if !flagged {
            return Err(ShareError::Corrupt(
                "unexpected data after the profile".into(),
            ));
        }
        let owner = Uuid::from_slice(take(at, 16)?)
            .map_err(|_| ShareError::Corrupt("bad secret owner".into()))?;
        let kind = kind_of(take(at + 16, 1)?[0])
            .ok_or_else(|| ShareError::Corrupt("unknown secret kind".into()))?;
        let len = u32_at(take(at + 17, 4)?, 0) as usize;
        if len > MAX_SECRET {
            return Err(ShareError::Corrupt("secret too large".into()));
        }
        let value = std::str::from_utf8(take(at + 21, len)?)
            .map_err(|_| ShareError::Corrupt("secret is not UTF-8".into()))?;
        secrets.push(SharedSecret {
            owner,
            kind,
            value: Zeroizing::new(value.to_owned()),
        });
        at += 21 + len;
    }
    Ok((toml, secrets))
}

/// A profile TOML: only profile keys, a known version, unique ids. Version
/// 1 files are converted like local ones. Dangling references are repaired.
fn parse_profile(text: &str) -> Result<Profile, ShareError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let table: toml::Table = toml::from_str(text).map_err(|_| ShareError::NotAProfile)?;
    if table.is_empty() || table.keys().any(|k| !PROFILE_KEYS.contains(&k.as_str())) {
        return Err(ShareError::NotAProfile);
    }
    match table.get("version") {
        None => {}
        Some(toml::Value::Integer(v)) if (1..=i64::from(PROFILE_VERSION)).contains(v) => {}
        Some(toml::Value::Integer(v)) if *v > i64::from(PROFILE_VERSION) => {
            return Err(ShareError::Newer);
        }
        Some(_) => return Err(ShareError::NotAProfile),
    }
    let mut profile: Profile = toml::Value::Table(table)
        .try_into()
        .map_err(|e: toml::de::Error| ShareError::Corrupt(e.message().to_string()))?;
    // Secrets of split identities exist only on the exporting PC.
    profile.migrated_secrets.clear();
    let mut seen = HashSet::new();
    let ids = profile
        .folders
        .iter()
        .map(|f| f.id)
        .chain(profile.identities.iter().map(|i| i.id))
        .chain(profile.connections.iter().map(|c| c.id));
    for id in ids {
        if !seen.insert(id) {
            return Err(ShareError::Corrupt(format!("duplicate id {id}")));
        }
    }
    repair(&mut profile);
    Ok(profile)
}

/// Folder parents and connection folders that point nowhere become top
/// level, folder cycles are cut, connections with a missing identity get
/// own credentials (asked on connect).
fn repair(p: &mut Profile) {
    let folder_ids: HashSet<Uuid> = p.folders.iter().map(|f| f.id).collect();
    for f in &mut p.folders {
        if f.parent
            .is_some_and(|x| x == f.id || !folder_ids.contains(&x))
        {
            f.parent = None;
        }
    }
    let mut parent: HashMap<Uuid, Option<Uuid>> =
        p.folders.iter().map(|f| (f.id, f.parent)).collect();
    for f in &mut p.folders {
        let mut at = f.parent;
        let mut steps = 0;
        while let Some(id) = at {
            if id == f.id {
                f.parent = None;
                parent.insert(f.id, None);
                break;
            }
            steps += 1;
            if steps > folder_ids.len() {
                break;
            }
            at = parent.get(&id).copied().flatten();
        }
    }
    let ident_ids: HashSet<Uuid> = p.identities.iter().map(|i| i.id).collect();
    for c in &mut p.connections {
        if c.folder.is_some_and(|x| !folder_ids.contains(&x)) {
            c.folder = None;
        }
        if let Credentials::Identity { id } = c.credentials
            && !ident_ids.contains(&id)
        {
            c.credentials = Credentials::Own(Login::default());
        }
    }
}

/// Every secret belongs to a login of `p` that stores that kind, once.
fn check_secrets(p: &Profile, secrets: &[SharedSecret]) -> Result<(), ShareError> {
    let owners: HashMap<Uuid, &Auth> = logins(p).collect();
    let mut seen = HashSet::new();
    for s in secrets {
        let fits = owners
            .get(&s.owner)
            .is_some_and(|auth| credentials::secret_kinds(auth).contains(&s.kind));
        if !fits || !seen.insert((s.owner, kind_byte(s.kind))) {
            return Err(ShareError::Corrupt(
                "secret does not match the profile".into(),
            ));
        }
    }
    Ok(())
}

/// New ids for everything (a colleague's ids never clash with local ones
/// or reach local secrets), secrets moved to the new ids, a profile name
/// from `file_stem` not in `existing`, and the preview.
pub fn prepare(bundle: Bundle, file_stem: &str, existing: &[String]) -> Prepared {
    let Bundle {
        mut profile,
        mut secrets,
    } = bundle;
    let renewed: HashMap<Uuid, Uuid> = profile.renew_ids().into_iter().collect();
    // Forwards start with the session: an imported one must not open a port
    // to the network. The bind address stays, so it fails visibly until the
    // user ticks "allow other computers" again.
    for f in profile
        .connections
        .iter_mut()
        .flat_map(|c| c.forwards.iter_mut())
    {
        f.allow_public = false;
    }
    // A pinned FTPS certificate is trust the sender decided on; an imported
    // pin would let their certificate pass here. The first connect asks again.
    // The same goes for a plain FTP warning they turned off.
    for c in &mut profile.connections {
        c.tls_pin = None;
        c.skip_plain_warning = false;
        // Imported connections never start writing files on their own.
        c.session_log = crate::model::LogMode::Off;
    }
    secrets.retain_mut(|s| match renewed.get(&s.owner) {
        Some(new) => {
            s.owner = *new;
            true
        }
        None => false,
    });
    let key_paths_cleared = clear_remote_key_paths(&mut profile);
    let shortcuts_dropped = drop_bare_shortcuts(&mut profile);
    let mut preview = preview(&profile, &secrets);
    preview.key_paths_cleared = key_paths_cleared;
    preview.shortcuts_dropped = shortcuts_dropped;
    Prepared {
        name: unique_name(file_stem, existing),
        profile,
        secrets,
        preview,
    }
}

/// How many connections the preview lists by name.
const PREVIEW_FIRST: usize = 8;

fn preview(p: &Profile, secrets: &[SharedSecret]) -> Preview {
    let has_key = |owner: Uuid| {
        secrets
            .iter()
            .any(|s| s.owner == owner && s.kind == SecretKind::PrivateKey)
    };
    let mut v = Preview {
        folders: p.folders.len(),
        connections: p.connections.len(),
        identities: p.identities.len(),
        macros: p.macros.len()
            + p.folders.iter().map(|f| f.macros.len()).sum::<usize>()
            + p.connections.iter().map(|c| c.macros.len()).sum::<usize>(),
        secrets: secrets.len(),
        ..Preview::default()
    };
    for (owner, auth) in logins(p) {
        match auth {
            Auth::Key {
                source: KeySource::Imported,
                ..
            } if !has_key(owner) => v.keys_missing += 1,
            Auth::Key {
                source: KeySource::File { path },
                ..
            } => v.key_files.push(path.display().to_string()),
            _ => {}
        }
    }
    v.auto_run = auto_run(p);
    v.first = p
        .connections
        .iter()
        .take(PREVIEW_FIRST)
        .map(|c| {
            let user = credentials::username(c, &p.identities);
            let at = if user.is_empty() {
                format!("{}:{}", c.host, c.port)
            } else {
                format!("{user}@{}:{}", c.host, c.port)
            };
            if c.name.is_empty() {
                at
            } else {
                format!("{} ({at})", c.name)
            }
        })
        .collect();
    v
}

/// Every macro of `p` (global, folder, connection).
fn macros_mut(p: &mut Profile) -> impl Iterator<Item = &mut Macro> {
    p.macros
        .iter_mut()
        .chain(p.folders.iter_mut().flat_map(|f| f.macros.iter_mut()))
        .chain(p.connections.iter_mut().flat_map(|c| c.macros.iter_mut()))
}

fn all_macros(p: &Profile) -> impl Iterator<Item = &Macro> {
    p.macros
        .iter()
        .chain(p.folders.iter().flat_map(|f| f.macros.iter()))
        .chain(p.connections.iter().flat_map(|c| c.macros.iter()))
}

/// What `p` runs on connect or on a keypress, with the text it runs.
fn auto_run(p: &Profile) -> Vec<AutoRun> {
    let label = |c: &crate::model::Connection| {
        if c.name.is_empty() {
            c.host.clone()
        } else {
            c.name.clone()
        }
    };
    let startup = p
        .connections
        .iter()
        .filter(|c| !c.startup_command.trim().is_empty())
        .map(|c| AutoRun::Startup {
            connection: label(c),
            command: c.startup_command.clone(),
        });
    let forwards = p.connections.iter().flat_map(|c| {
        c.forwards.iter().map(move |f| AutoRun::Forward {
            connection: label(c),
            spec: forward_spec(f),
        })
    });
    let jumps = p.connections.iter().filter_map(|c| {
        let id = c.jump_host?;
        let via = p
            .connections
            .iter()
            .find(|j| j.id == id)
            .map(|j| format!("{} ({}:{})", label(j), j.host, j.port));
        Some(AutoRun::Jump {
            connection: label(c),
            via,
        })
    });
    let agents = p
        .connections
        .iter()
        .filter(|c| c.forward_agent)
        .map(|c| AutoRun::AgentForward {
            connection: label(c),
        });
    let widgets = p
        .custom_widgets
        .iter()
        .filter(|w| w.enabled)
        .map(|w| AutoRun::Widget {
            title: w.title.clone(),
            command: w.command.clone(),
        });
    let shortcuts = all_macros(p).filter_map(|m| {
        m.shortcut.as_ref().map(|keys| AutoRun::Shortcut {
            name: m.name.clone(),
            keys: keys.clone(),
            text: m.text.clone(),
        })
    });
    startup
        .chain(forwards)
        .chain(jumps)
        .chain(agents)
        .chain(widgets)
        .chain(shortcuts)
        .collect()
}

/// Imports without the user's opt-in: startup commands, port forwards,
/// jump hosts and agent forwarding are left out (a remote forward reaches
/// into this PC's network, a jump host sees the first connect to a new
/// target, a forwarded agent signs for the server), command widgets
/// switched off, macro shortcuts removed (the macros stay and can be run
/// from the macro list).
pub fn disable_auto_run(p: &mut Profile) {
    for c in &mut p.connections {
        c.startup_command.clear();
        c.forwards.clear();
        c.jump_host = None;
        c.forward_agent = false;
    }
    for w in &mut p.custom_widgets {
        w.enabled = false;
    }
    for m in macros_mut(p) {
        m.shortcut = None;
    }
}

/// The first stroke of a shortcut holds Ctrl, Alt or Win. Anything else
/// (a plain letter, Shift only) would fire while typing in the terminal.
fn has_modifier(shortcut: &str) -> bool {
    let Some(first) = shortcut.split_whitespace().next() else {
        return false;
    };
    let mut parts: Vec<&str> = first.split('-').collect();
    parts.pop();
    parts.iter().any(|m| {
        matches!(
            m.to_ascii_lowercase().as_str(),
            "ctrl" | "alt" | "super" | "win" | "cmd" | "platform" | "secondary"
        )
    })
}

/// Removes macro shortcuts without a modifier. Returns how many.
fn drop_bare_shortcuts(p: &mut Profile) -> usize {
    let mut n = 0;
    for m in macros_mut(p) {
        if m.shortcut.as_deref().is_some_and(|k| !has_modifier(k)) {
            m.shortcut = None;
            n += 1;
        }
    }
    n
}

/// An absolute path on a local drive (`C:\...`). UNC (`\\host\share`),
/// `\\?\`, `\\.\` device paths, drive-relative (`C:x`) and relative
/// paths are refused: opening a remote path makes Windows send the user's
/// NTLM credentials to that host.
pub fn is_local_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

/// Key file logins with a non-local path become imported-key logins
/// without a key ("key missing"). Returns how many.
fn clear_remote_key_paths(p: &mut Profile) -> usize {
    let logins =
        p.identities
            .iter_mut()
            .map(|i| &mut i.login)
            .chain(
                p.connections
                    .iter_mut()
                    .filter_map(|c| match &mut c.credentials {
                        Credentials::Own(login) => Some(login),
                        Credentials::Identity { .. } => None,
                    }),
            );
    let mut n = 0;
    for login in logins {
        if let Auth::Key { source, .. } = &mut login.auth
            && let KeySource::File { path } = source
            && !is_local_path(path)
        {
            *source = KeySource::Imported;
            n += 1;
        }
    }
    n
}

/// `stem` if it is a valid, free profile name, else with " (2)", " (3)",
/// ...; an invalid stem falls back to "Imported".
pub fn unique_name(stem: &str, existing: &[String]) -> String {
    let stem = stem.trim();
    let base = if store::validate_profile_name(stem) {
        stem.to_string()
    } else {
        "Imported".to_string()
    };
    let taken = |n: &str| existing.iter().any(|e| store::same_name(e, n));
    if !taken(&base) {
        return base;
    }
    // Room for the suffix within the 64-character limit.
    let short: String = base.chars().take(56).collect();
    let short = short.trim_end();
    (2..)
        .map(|n| format!("{short} ({n})"))
        .find(|n| store::validate_profile_name(n) && !taken(n))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Connection, Folder, Identity, Macro};

    /// Cheapest accepted parameters: tests stay fast, the code path is the same.
    const FAST: KdfParams = KdfParams {
        m_kib: 19 * 1024,
        t: 1,
        p: 1,
    };

    fn sample() -> Profile {
        let folder = Folder {
            name: "Prod".into(),
            ..Folder::default()
        };
        let imported = Identity {
            name: "deploy".into(),
            login: Login {
                username: "deploy".into(),
                auth: Auth::Key {
                    source: KeySource::Imported,
                    save_passphrase: true,
                },
                public_key: Some("ssh-ed25519 AAAA test".into()),
            },
            ..Identity::default()
        };
        let file_key = Identity {
            name: "ops".into(),
            login: Login {
                username: "ops".into(),
                auth: Auth::Key {
                    source: KeySource::File {
                        path: r"C:\Users\x\.ssh\id_ed25519".into(),
                    },
                    save_passphrase: false,
                },
                public_key: None,
            },
            ..Identity::default()
        };
        let web = Connection {
            name: "web".into(),
            host: "web.example".into(),
            credentials: Credentials::Identity { id: imported.id },
            folder: Some(folder.id),
            startup_command: "uptime".into(),
            ..Connection::default()
        };
        let db = Connection {
            name: "db".into(),
            host: "db.example".into(),
            port: 2222,
            credentials: Credentials::Own(Login {
                username: "root".into(),
                auth: Auth::Password { save: true },
                public_key: None,
            }),
            macros: vec![Macro {
                name: "logs".into(),
                text: "journalctl -f".into(),
                confirm: true,
                ..Macro::default()
            }],
            ..Connection::default()
        };
        Profile {
            folders: vec![folder],
            identities: vec![imported, file_key],
            connections: vec![web, db],
            ..Profile::default()
        }
    }

    fn secret(owner: Uuid, kind: SecretKind, value: &str) -> SharedSecret {
        SharedSecret {
            owner,
            kind,
            value: Zeroizing::new(value.into()),
        }
    }

    fn sample_secrets(p: &Profile) -> Vec<SharedSecret> {
        vec![
            secret(
                p.identities[0].id,
                SecretKind::PrivateKey,
                "-----BEGIN OPENSSH PRIVATE KEY-----\nx\n",
            ),
            secret(p.identities[0].id, SecretKind::Passphrase, "pass phrase"),
            secret(p.connections[1].id, SecretKind::Password, "hunter2 ä"),
        ]
    }

    fn encrypted(p: &Profile, pw: &str, secrets: Option<&[SharedSecret]>) -> Vec<u8> {
        export_with(p, Some(pw), secrets, FAST).unwrap()
    }

    fn saved_flags(p: &Profile) -> Vec<bool> {
        logins(p)
            .map(|(_, a)| match a {
                Auth::Password { save } => *save,
                Auth::Key {
                    save_passphrase, ..
                } => *save_passphrase,
                Auth::Agent => false,
            })
            .collect()
    }

    #[test]
    fn plain_round_trip_strips_saved_flags() {
        let p = sample();
        let bytes = export(&p, None, None).unwrap();
        assert_eq!(kind(&bytes).unwrap(), FileKind::Plain);
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("version = 2"));
        let b = read(&bytes, None).unwrap();
        assert!(b.secrets.is_empty());
        assert!(saved_flags(&b.profile).iter().all(|s| !s));
        assert_eq!(b.profile.connections.len(), 2);
        assert_eq!(b.profile.connections[1].port, 2222);
        assert!(b.profile.connections[1].macros[0].confirm);
        assert_eq!(
            b.profile.identities[0].login.auth,
            Auth::Key {
                source: KeySource::Imported,
                save_passphrase: false
            }
        );
    }

    #[test]
    fn rdp_options_travel_and_the_pin_stays_home() {
        let mut p = sample();
        let c = &mut p.connections[1];
        c.protocol = crate::model::Protocol::Rdp;
        c.tls_pin = Some("AA:BB".into());
        c.rdp = crate::model::RdpOptions {
            domain: "CORP".into(),
            width: 1920,
            height: 1080,
            color_depth: 16,
            clipboard: false,
        };
        let want = c.rdp.clone();
        let b = read(&export(&p, None, None).unwrap(), None).unwrap();
        let prep = prepare(b, "work", &[]);
        let c = &prep.profile.connections[1];
        assert_eq!(c.protocol, crate::model::Protocol::Rdp);
        assert_eq!(c.rdp, want);
        assert_eq!(c.tls_pin, None);
    }

    #[test]
    fn sftp_connection_round_trips() {
        let mut p = sample();
        let c = &mut p.connections[1];
        c.protocol = crate::model::Protocol::Sftp;
        c.port = 2222;
        let b = read(&export(&p, None, None).unwrap(), None).unwrap();
        let prep = prepare(b, "work", &[]);
        let c = &prep.profile.connections[1];
        assert_eq!(c.protocol, crate::model::Protocol::Sftp);
        assert_eq!(c.port, 2222);
    }

    #[test]
    fn shell_integration_choice_travels() {
        let mut p = sample();
        p.connections[0].shell_integration = crate::model::ShellIntegrationMode::Automatic;
        let b = read(&export(&p, None, None).unwrap(), None).unwrap();
        let prep = prepare(b, "work", &[]);
        assert_eq!(
            prep.profile.connections[0].shell_integration,
            crate::model::ShellIntegrationMode::Automatic
        );
        // Unset stays out of the file.
        assert_eq!(
            prep.profile.connections[1].shell_integration,
            crate::model::ShellIntegrationMode::Default
        );
    }

    #[test]
    fn export_leaves_out_session_log_choice() {
        let mut p = sample();
        p.connections[0].session_log = crate::model::LogMode::On;
        let text = String::from_utf8(export(&p, None, None).unwrap()).unwrap();
        assert!(!text.contains("session_log"), "{text}");
    }

    #[test]
    fn plain_export_refuses_secrets() {
        let p = sample();
        let s = sample_secrets(&p);
        assert_eq!(
            export(&p, None, Some(&s)).unwrap_err(),
            ShareError::SecretsNeedPassword
        );
    }

    #[test]
    fn encrypted_round_trip_without_secrets() {
        let p = sample();
        let bytes = encrypted(&p, "correct horse", None);
        assert!(bytes.starts_with(MAGIC));
        assert_eq!(
            kind(&bytes).unwrap(),
            FileKind::Encrypted { secrets: false }
        );
        // Host names are not readable in the file.
        assert!(!bytes.windows(11).any(|w| w == b"web.example"));
        let b = read(&bytes, Some("correct horse")).unwrap();
        assert!(b.secrets.is_empty());
        assert!(saved_flags(&b.profile).iter().all(|s| !s));
        assert_eq!(b.profile.connections[0].host, "web.example");
    }

    #[test]
    fn encrypted_round_trip_with_secrets() {
        let p = sample();
        let s = sample_secrets(&p);
        let bytes = encrypted(&p, "correct horse", Some(&s));
        assert_eq!(kind(&bytes).unwrap(), FileKind::Encrypted { secrets: true });
        assert!(!bytes.windows(7).any(|w| w == b"hunter2"));
        let b = read(&bytes, Some("correct horse")).unwrap();
        assert_eq!(saved_flags(&b.profile), saved_flags(&p));
        assert_eq!(b.secrets.len(), 3);
        for (a, e) in b.secrets.iter().zip(&s) {
            assert_eq!((a.owner, a.kind), (e.owner, e.kind));
            assert_eq!(*a.value, *e.value);
        }
    }

    #[test]
    fn two_exports_differ() {
        let p = sample();
        assert_ne!(
            encrypted(&p, "pw123456", None),
            encrypted(&p, "pw123456", None)
        );
    }

    #[test]
    fn default_params_are_accepted_on_import() {
        assert!(params_ok(EXPORT_PARAMS));
        assert!(params_ok(FAST));
    }

    #[test]
    fn wrong_or_missing_password() {
        let bytes = encrypted(&sample(), "correct horse", None);
        assert_eq!(
            read(&bytes, Some("wrong horse")).unwrap_err(),
            ShareError::WrongPasswordOrDamaged
        );
        assert_eq!(
            read(&bytes, None).unwrap_err(),
            ShareError::PasswordRequired
        );
        assert_eq!(
            read(&bytes, Some("")).unwrap_err(),
            ShareError::PasswordRequired
        );
        assert_eq!(
            export_with(&sample(), Some(""), None, FAST).unwrap_err(),
            ShareError::PasswordRequired
        );
    }

    #[test]
    fn tampered_ciphertext_fails() {
        let bytes = encrypted(&sample(), "pw123456", None);
        for at in [HEADER_LEN, bytes.len() / 2, bytes.len() - 1] {
            let mut t = bytes.clone();
            t[at] ^= 0x01;
            assert_eq!(
                read(&t, Some("pw123456")).unwrap_err(),
                ShareError::WrongPasswordOrDamaged,
                "byte {at}"
            );
        }
    }

    #[test]
    fn tampered_header_fails() {
        let bytes = encrypted(&sample(), "pw123456", None);
        // Salt, nonce, a parameter that stays in range: authenticated as AAD.
        for at in [24, 39, 40, 63, 12] {
            let mut t = bytes.clone();
            t[at] ^= 0x01;
            assert_eq!(
                read(&t, Some("pw123456")).unwrap_err(),
                ShareError::WrongPasswordOrDamaged,
                "byte {at}"
            );
        }
        // Setting the secrets flag is caught by the AAD as well.
        let mut t = bytes.clone();
        t[9] = FLAG_SECRETS;
        assert_eq!(
            read(&t, Some("pw123456")).unwrap_err(),
            ShareError::WrongPasswordOrDamaged
        );
    }

    #[test]
    fn unknown_header_fields_are_rejected() {
        let bytes = encrypted(&sample(), "pw123456", None);
        for (at, value) in [(8, 2), (9, 0x80), (10, 2), (11, 0)] {
            let mut t = bytes.clone();
            t[at] = value;
            assert_eq!(kind(&t).unwrap_err(), ShareError::Unsupported, "byte {at}");
        }
    }

    #[test]
    fn hostile_params_are_rejected_before_derivation() {
        let bytes = encrypted(&sample(), "pw123456", None);
        let set = |at: usize, v: u32| {
            let mut t = bytes.clone();
            t[at..at + 4].copy_from_slice(&v.to_le_bytes());
            t
        };
        for t in [
            set(12, u32::MAX),
            set(12, 1024),
            set(16, 0),
            set(16, 1_000_000),
            set(20, 0),
            set(20, 255),
        ] {
            assert_eq!(
                read(&t, Some("pw123456")).unwrap_err(),
                ShareError::BadParams
            );
        }
    }

    #[test]
    fn truncated_files_fail_cleanly() {
        let bytes = encrypted(&sample(), "pw123456", None);
        for len in [8, 30, HEADER_LEN, HEADER_LEN + TAG_LEN - 1] {
            assert_eq!(
                kind(&bytes[..len]).unwrap_err(),
                ShareError::Truncated,
                "{len}"
            );
        }
        for len in [HEADER_LEN + TAG_LEN, bytes.len() - 1] {
            assert_eq!(
                read(&bytes[..len], Some("pw123456")).unwrap_err(),
                ShareError::WrongPasswordOrDamaged
            );
        }
        let plain = export(&sample(), None, None).unwrap();
        // Cut mid-file: either an error or a valid shorter profile, never a panic.
        for len in 0..plain.len() {
            let _ = read(&plain[..len], None);
        }
    }

    #[test]
    fn bad_payloads_are_rejected() {
        let p = sample();
        let toml = toml::to_string_pretty(&p).unwrap();
        let seal_raw = |payload: Vec<u8>, flags| {
            let bytes = seal(Zeroizing::new(payload), "pw123456", flags, FAST).unwrap();
            read(&bytes, Some("pw123456"))
        };
        // Length prefix past the end.
        let mut bad = (u32::MAX).to_le_bytes().to_vec();
        bad.extend_from_slice(toml.as_bytes());
        assert!(matches!(seal_raw(bad, 0), Err(ShareError::Corrupt(_))));
        // Records without the secrets flag.
        let good = encode_payload(&toml, &sample_secrets(&p)).unwrap().to_vec();
        assert!(matches!(
            seal_raw(good.clone(), 0),
            Err(ShareError::Corrupt(_))
        ));
        assert!(seal_raw(good.clone(), FLAG_SECRETS).is_ok());
        // Record cut short.
        assert!(matches!(
            seal_raw(good[..good.len() - 3].to_vec(), FLAG_SECRETS),
            Err(ShareError::Corrupt(_))
        ));
        // Unknown owner, kind the login does not store, duplicate.
        for s in [
            vec![secret(Uuid::new_v4(), SecretKind::Password, "x")],
            vec![secret(p.identities[1].id, SecretKind::PrivateKey, "x")],
            vec![
                secret(p.connections[1].id, SecretKind::Password, "x"),
                secret(p.connections[1].id, SecretKind::Password, "y"),
            ],
        ] {
            let payload = encode_payload(&toml, &s).unwrap().to_vec();
            assert!(matches!(
                seal_raw(payload, FLAG_SECRETS),
                Err(ShareError::Corrupt(_))
            ));
            assert!(matches!(
                export_with(&p, Some("pw123456"), Some(&s), FAST),
                Err(ShareError::Corrupt(_))
            ));
        }
        // Unknown kind byte.
        let mut payload = encode_payload(&toml, &[]).unwrap().to_vec();
        payload.extend_from_slice(p.connections[1].id.as_bytes());
        payload.push(9);
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.push(b'x');
        assert!(matches!(
            seal_raw(payload, FLAG_SECRETS),
            Err(ShareError::Corrupt(_))
        ));
    }

    #[test]
    fn not_a_profile() {
        let config = store::to_text(&crate::model::Config::default()).unwrap();
        for bytes in [
            b"".as_slice(),
            b"   ".as_slice(),
            b"\x00\x01\x02garbage".as_slice(),
            b"\xff\xfe not utf8".as_slice(),
            b"name = \"x\"".as_slice(),
            b"version = \"2\"".as_slice(),
            b"[[[[[".as_slice(),
            config.as_bytes(),
        ] {
            assert_eq!(
                read(bytes, None).unwrap_err(),
                ShareError::NotAProfile,
                "{bytes:?}"
            );
        }
        // Deep nesting must not overflow the stack.
        let deep = format!(
            "connections = {}{}",
            "[".repeat(100_000),
            "]".repeat(100_000)
        );
        assert!(read(deep.as_bytes(), None).is_err());
        // Right keys, wrong shapes.
        assert!(matches!(
            read(b"version = 2\nconnections = 5", None),
            Err(ShareError::Corrupt(_))
        ));
    }

    #[test]
    fn newer_profile_version_is_refused() {
        let text = format!("version = {}\n", PROFILE_VERSION + 1);
        assert_eq!(read(text.as_bytes(), None).unwrap_err(), ShareError::Newer);
    }

    #[test]
    fn oversize_file_is_refused() {
        let big = vec![b' '; MAX_FILE as usize + 1];
        assert_eq!(kind(&big).unwrap_err(), ShareError::TooLarge);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.toml");
        std::fs::write(&path, &big).unwrap();
        assert_eq!(read_file(&path).unwrap_err(), ShareError::TooLarge);
    }

    #[test]
    fn version_1_profile_converts() {
        let ident = Uuid::new_v4();
        let text = format!(
            r#"
version = 1
[[identities]]
id = "{ident}"
name = "laptop key"
kind = {{ type = "imported" }}

[[connections]]
name = "a"
host = "a.example"
user = "alice"
identity = "{ident}"

[[connections]]
name = "b"
host = "b.example"
user = "bob"
save_password = true
"#
        );
        let b = read(text.as_bytes(), None).unwrap();
        assert_eq!(b.profile.version, PROFILE_VERSION);
        assert!(b.profile.migrated_secrets.is_empty());
        assert_eq!(b.profile.identities[0].login.username, "alice");
        assert!(matches!(
            b.profile.connections[1].credentials,
            Credentials::Own(Login {
                auth: Auth::Password { save: true },
                ..
            })
        ));
        let prep = prepare(b, "old", &[]);
        assert_eq!(prep.preview.keys_missing, 1);
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let mut p = sample();
        p.connections[1].id = p.connections[0].id;
        let bytes = export(&p, None, None).unwrap();
        assert!(matches!(read(&bytes, None), Err(ShareError::Corrupt(_))));
        let mut p = sample();
        p.folders[0].id = p.identities[0].id;
        let bytes = export(&p, None, None).unwrap();
        assert!(matches!(read(&bytes, None), Err(ShareError::Corrupt(_))));
    }

    #[test]
    fn dangling_references_and_cycles_are_repaired() {
        let mut p = sample();
        let (a, b, c) = (Folder::default(), Folder::default(), Folder::default());
        let (a_id, b_id, c_id) = (a.id, b.id, c.id);
        p.folders = vec![
            Folder {
                parent: Some(b_id),
                ..a
            },
            Folder {
                parent: Some(a_id),
                ..b
            },
            Folder {
                parent: Some(Uuid::new_v4()),
                ..c
            },
        ];
        p.connections[0].folder = Some(Uuid::new_v4());
        p.connections[1].credentials = Credentials::Identity { id: Uuid::new_v4() };
        let bytes = export(&p, None, None).unwrap();
        let r = read(&bytes, None).unwrap().profile;
        // The a <-> b cycle is cut at one place, c is top level.
        let roots = r.folders.iter().filter(|f| f.parent.is_none()).count();
        assert_eq!(roots, 2);
        assert!(
            r.folders
                .iter()
                .find(|f| f.id == c_id)
                .unwrap()
                .parent
                .is_none()
        );
        assert_eq!(r.connections[0].folder, None);
        assert_eq!(
            r.connections[1].credentials,
            Credentials::Own(Login::default())
        );
    }

    #[test]
    fn prepare_gives_new_ids_and_remaps_secrets() {
        let p = sample();
        let s = sample_secrets(&p);
        let bytes = encrypted(&p, "pw123456", Some(&s));
        let prep = prepare(read(&bytes, Some("pw123456")).unwrap(), "work", &[]);
        let old: HashSet<Uuid> = p
            .secret_owners()
            .chain(p.folders.iter().map(|f| f.id))
            .collect();
        let new = &prep.profile;
        assert!(new.secret_owners().all(|id| !old.contains(&id)));
        assert!(new.folders.iter().all(|f| !old.contains(&f.id)));
        // References follow the new ids.
        assert_eq!(new.connections[0].folder, Some(new.folders[0].id));
        assert_eq!(new.connections[0].identity(), Some(new.identities[0].id));
        let owners: HashSet<Uuid> = new.secret_owners().collect();
        assert_eq!(prep.secrets.len(), 3);
        assert!(prep.secrets.iter().all(|s| owners.contains(&s.owner)));
        assert_eq!(prep.secrets[2].owner, new.connections[1].id);
        assert_eq!(prep.preview.keys_missing, 0);
        assert_eq!(prep.preview.secrets, 3);
    }

    #[test]
    fn imported_forwards_never_stay_public() {
        let mut p = sample();
        p.connections[0].forwards.push(crate::model::Forward {
            bind_address: "0.0.0.0".into(),
            allow_public: true,
            ..Default::default()
        });
        p.connections[1].jump_host = Some(p.connections[0].id);
        p.connections[1].tls_pin = Some("AA:BB".into());
        p.connections[1].skip_plain_warning = true;
        p.connections[1].session_log = crate::model::LogMode::On;
        let mut prep = prepare(
            Bundle {
                profile: p,
                secrets: vec![],
            },
            "work",
            &[],
        );
        assert!(!prep.profile.connections[0].forwards[0].allow_public);
        assert_eq!(prep.profile.connections[1].tls_pin, None);
        assert!(!prep.profile.connections[1].skip_plain_warning);
        assert!(
            prep.profile
                .connections
                .iter()
                .all(|c| c.session_log == crate::model::LogMode::Off)
        );
        // Both show up in the preview and need the opt-in.
        let run = &prep.preview.auto_run;
        assert!(run.iter().any(
            |a| matches!(a, AutoRun::Forward { spec, .. } if spec.starts_with("-L 0.0.0.0:"))
        ));
        assert!(run.iter().any(|a| matches!(a, AutoRun::Jump { .. })));
        disable_auto_run(&mut prep.profile);
        assert!(
            prep.profile
                .connections
                .iter()
                .all(|c| c.forwards.is_empty() && c.jump_host.is_none())
        );
    }

    #[test]
    fn imported_agent_forwarding_needs_the_opt_in() {
        let mut p = sample();
        p.connections[0].forward_agent = true;
        let mut prep = prepare(
            Bundle {
                profile: p,
                secrets: vec![],
            },
            "work",
            &[],
        );
        let name = prep.profile.connections[0].name.clone();
        assert!(
            prep.preview
                .auto_run
                .contains(&AutoRun::AgentForward { connection: name })
        );
        disable_auto_run(&mut prep.profile);
        assert!(prep.profile.connections.iter().all(|c| !c.forward_agent));
    }

    #[test]
    fn importing_twice_never_collides() {
        let bytes = export(&sample(), None, None).unwrap();
        let first = prepare(read(&bytes, None).unwrap(), "work", &["work".into()]);
        let existing = vec!["work".to_string(), first.name.clone()];
        let second = prepare(read(&bytes, None).unwrap(), "work", &existing);
        assert_eq!(first.name, "work (2)");
        assert_eq!(second.name, "work (3)");
        let ids: HashSet<Uuid> = first.profile.secret_owners().collect();
        assert!(second.profile.secret_owners().all(|id| !ids.contains(&id)));
    }

    #[test]
    fn preview_counts_and_warnings() {
        let mut p = sample();
        p.custom_widgets.push(crate::widgets::config::CustomWidget {
            enabled: true,
            command: "df -h".into(),
            ..Default::default()
        });
        let bytes = export(&p, None, None).unwrap();
        let prepared = prepare(read(&bytes, None).unwrap(), "x", &[]);
        // "Ask before running" survives the import.
        assert!(prepared.profile.connections[1].macros[0].confirm);
        let v = prepared.preview;
        assert_eq!(
            (v.folders, v.connections, v.identities, v.macros),
            (1, 2, 2, 1)
        );
        assert_eq!(v.keys_missing, 1);
        assert_eq!(v.key_files, vec![r"C:\Users\x\.ssh\id_ed25519".to_string()]);
        assert_eq!(v.key_paths_cleared, 0);
        assert_eq!(
            v.auto_run,
            vec![
                AutoRun::Startup {
                    connection: "web".into(),
                    command: "uptime".into()
                },
                AutoRun::Widget {
                    title: String::new(),
                    command: "df -h".into()
                },
            ]
        );
        assert_eq!(v.secrets, 0);
        assert_eq!(
            v.first,
            vec![
                "web (deploy@web.example:22)".to_string(),
                "db (root@db.example:2222)".to_string()
            ]
        );
    }

    #[test]
    fn remote_key_paths_become_key_missing() {
        let local = [r"C:\Users\x\.ssh\id", "D:/keys/id"];
        let remote = [
            r"\\attacker\share\id",
            "//attacker/share/id",
            r"\\?\UNC\attacker\share\id",
            r"\\?\C:\keys\id",
            r"\\.\pipe\x",
            r"C:keys\id",
            r"keys\id",
            r"\keys\id",
            "",
        ];
        for path in local {
            assert!(is_local_path(Path::new(path)), "{path}");
        }
        for path in remote {
            assert!(!is_local_path(Path::new(path)), "{path}");
        }
        let mut p = sample();
        p.identities[1].login.auth = Auth::Key {
            source: KeySource::File {
                path: remote[0].into(),
            },
            save_passphrase: false,
        };
        p.connections[1].credentials = Credentials::Own(Login {
            auth: Auth::Key {
                source: KeySource::File {
                    path: local[1].into(),
                },
                save_passphrase: false,
            },
            ..Login::default()
        });
        let bytes = export(&p, None, None).unwrap();
        let prep = prepare(read(&bytes, None).unwrap(), "x", &[]);
        assert_eq!(prep.preview.key_paths_cleared, 1);
        assert_eq!(prep.preview.key_files, vec![local[1].to_string()]);
        // The cleared login asks for the key again instead of opening the share.
        assert_eq!(prep.preview.keys_missing, 2);
        assert_eq!(
            prep.profile.identities[1].login.auth,
            Auth::Key {
                source: KeySource::Imported,
                save_passphrase: false
            }
        );
    }

    #[test]
    fn shortcuts_need_a_modifier_and_auto_run_can_be_disabled() {
        for keys in ["ctrl-alt-1", "alt-x", "ctrl-b c", "super-k", "Ctrl-Shift-L"] {
            assert!(has_modifier(keys), "{keys}");
        }
        for keys in ["a", "enter", "shift-a", "f5", "", "b ctrl-c", "-"] {
            assert!(!has_modifier(keys), "{keys}");
        }
        let mut p = sample();
        let mac = |name: &str, keys: &str| Macro {
            name: name.into(),
            text: format!("echo {name}"),
            shortcut: Some(keys.into()),
            ..Macro::default()
        };
        p.macros = vec![mac("bare", "x"), mac("ok", "ctrl-alt-9")];
        p.folders[0].macros = vec![mac("enter", "enter")];
        p.custom_widgets.push(crate::widgets::config::CustomWidget {
            title: "disk".into(),
            enabled: true,
            command: "df -h".into(),
            ..Default::default()
        });
        let bytes = export(&p, None, None).unwrap();
        let mut prep = prepare(read(&bytes, None).unwrap(), "x", &[]);
        assert_eq!(prep.preview.shortcuts_dropped, 2);
        assert!(prep.preview.auto_run.contains(&AutoRun::Shortcut {
            name: "ok".into(),
            keys: "ctrl-alt-9".into(),
            text: "echo ok".into()
        }));
        // Startup command, widget, one shortcut; the connection macro has none.
        assert_eq!(prep.preview.auto_run.len(), 3);
        disable_auto_run(&mut prep.profile);
        assert!(auto_run(&prep.profile).is_empty());
        // The macros and the widget stay, only switched off.
        assert_eq!(all_macros(&prep.profile).count(), 4);
        assert_eq!(prep.profile.custom_widgets.len(), 1);
    }

    #[test]
    fn unique_names() {
        let existing = vec!["Work".to_string(), "x (2)".to_string(), "x".to_string()];
        assert_eq!(unique_name("home", &existing), "home");
        assert_eq!(unique_name("work", &existing), "work (2)");
        assert_eq!(unique_name("x", &existing), "x (3)");
        assert_eq!(unique_name("con", &existing), "Imported");
        assert_eq!(unique_name("a/b", &existing), "Imported");
        let long = "n".repeat(64);
        let named = unique_name(&long, std::slice::from_ref(&long));
        assert!(store::validate_profile_name(&named), "{named}");
    }

    #[test]
    fn secrets_to_share_reads_only_stored_kinds() {
        let p = sample();
        let mut asked = Vec::new();
        let got = secrets_to_share(&p, |owner, kind| {
            asked.push((owner, kind));
            Ok((kind != SecretKind::Passphrase).then(|| Zeroizing::new("v".to_string())))
        })
        .unwrap();
        // Identity 0: key + passphrase, identity 1 (key file, no passphrase): none,
        // connection 1: password. Connection 0 uses an identity.
        assert_eq!(asked.len(), 3);
        assert_eq!(got.len(), 2);
        assert!(
            secrets_to_share(&p, |_, _| Ok(Some(Zeroizing::new(
                "v".repeat(MAX_SECRET + 1)
            ))))
            .is_err()
        );
    }

    #[test]
    fn profile_keys_cover_every_profile_field() {
        let mut p = sample();
        p.custom_widgets.push(Default::default());
        p.macros.push(Macro::default());
        let table: toml::Table = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
        for key in table.keys() {
            assert!(
                PROFILE_KEYS.contains(&key.as_str()),
                "{key} missing in PROFILE_KEYS"
            );
        }
    }

    #[test]
    fn error_texts_exist_in_locales() {
        for e in [
            ShareError::TooLarge,
            ShareError::NotAProfile,
            ShareError::Unsupported,
            ShareError::BadParams,
            ShareError::Newer,
            ShareError::Truncated,
            ShareError::WrongPasswordOrDamaged,
            ShareError::Corrupt("x".into()),
            ShareError::PasswordRequired,
            ShareError::SecretsNeedPassword,
            ShareError::Io("x".into()),
        ] {
            let text = e.to_string();
            assert!(!text.starts_with("share."), "{text}");
        }
    }
}
