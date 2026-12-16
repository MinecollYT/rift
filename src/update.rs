//! Signed auto-update via GitHub Releases.
//!
//! Flow: `check` asks the GitHub API for the latest release, `download_and_install`
//! downloads installer, manifest and `.sig`, verifies the SSH signature over the
//! manifest (namespace `rift-release`), checks that the manifest names the
//! release version and the installer's SHA-256, and only then starts the installer.
//! The manifest (`rift-release <version> <sha256hex>\n`) binds the version to the
//! signature, so an old genuine installer can not be passed off as a new release. A failed check or
//! verification aborts without installing anything.
//!
//! The HTTP client is blocking (ureq); the async fns do not suspend and are meant
//! to run on a background executor, never on the UI thread.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use russh::keys::ssh_key::{PublicKey, SshSig};
use sha2::{Digest, Sha256};

/// OpenSSH public key that signs releases (private half: `~/.ssh/rift-sign`,
/// never leaves the release machine). If it ever fails to parse, `check` and
/// `download_and_install` refuse to do anything.
pub const RELEASE_PUBKEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGyVDFlLKj21dau2pbulisKJ++8bA2u7zmHySNioaZWA rift-release";

/// SshSig namespace used by `ssh-keygen -Y sign -n rift-release`.
const NAMESPACE: &str = "rift-release";
const LATEST_URL: &str = "https://api.github.com/repos/MinecollYT/rift/releases/latest";
const MAX_INSTALLER_BYTES: u64 = 300 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
/// Size limit for the manifest and for the signature (both are a few hundred
/// bytes).
const MAX_TEXT_BYTES: u64 = 64 * 1024;
const USER_AGENT: &str = concat!("rift/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(30);
/// Body read budget for the installer download (the 30 s phase timeouts do not cover it).
const INSTALLER_BODY_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// A newer release with everything needed to install it.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub installer_url: String,
    pub manifest_url: String,
    pub sig_url: String,
}

/// Verifies `sig` (armored `SSH SIGNATURE` block) over `file` against the
/// OpenSSH public key `pubkey`, in namespace `rift-release`.
pub fn verify(file: &[u8], sig: &str, pubkey: &str) -> Result<()> {
    let key = PublicKey::from_openssh(pubkey.trim()).context("invalid release public key")?;
    let sig = SshSig::from_pem(sig.trim()).context("invalid signature")?;
    key.verify(NAMESPACE, file, &sig)
        .context("signature verification failed")?;
    Ok(())
}

/// Strict semver comparison. Unparsable versions are never newer, so a
/// garbage tag can not trigger an update.
pub fn is_newer(current: &str, candidate: &str) -> bool {
    let parse = |v: &str| semver::Version::parse(v.trim().trim_start_matches('v')).ok();
    match (parse(current), parse(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Verifies the signed manifest `manifest` (signature `sig`) and that it
/// belongs to `version` and to exactly the bytes in `installer`.
pub fn verify_release(
    installer: &[u8],
    manifest: &str,
    sig: &str,
    pubkey: &str,
    version: &str,
) -> Result<()> {
    verify(manifest.as_bytes(), sig, pubkey)?;
    let expected = format!("rift-release {version} {}\n", sha256_hex(installer));
    if manifest != expected {
        bail!("manifest does not match version or installer");
    }
    Ok(())
}

fn pubkey_configured() -> bool {
    PublicKey::from_openssh(RELEASE_PUBKEY).is_ok()
}

/// ring provider (aws-lc-rs needs NASM). The deprecation only notes the
/// missing post-quantum key exchange, which is fine for GitHub downloads.
#[allow(deprecated)]
fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build()
}

fn agent(body_timeout: Duration) -> ureq::Agent {
    // ureq (rustls-no-provider) never installs a crypto provider itself and
    // panics without one, so pass ring explicitly.
    ureq::Agent::config_builder()
        .tls_config(tls_config())
        .timeout_connect(Some(TIMEOUT))
        .timeout_recv_response(Some(TIMEOUT))
        .timeout_recv_body(Some(body_timeout))
        .https_only(true)
        .build()
        .into()
}

/// Picks the installer and signature assets out of a `releases/latest` JSON
/// body. `None` when the release is not newer than `current` or lacks assets.
fn parse_release(json: &str, current: &str) -> Result<Option<Release>> {
    let v: wire::Value = wire::parse(json)?;
    let tag = v.tag_name.trim_start_matches('v').to_string();
    if v.draft || v.prerelease || !is_newer(current, &tag) {
        return Ok(None);
    }
    let installer_name = format!("Rift-Setup-{tag}.exe");
    let manifest_name = format!("{installer_name}.manifest");
    let sig_name = format!("{manifest_name}.sig");
    let find = |name: &str| {
        v.assets
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.browser_download_url.clone())
    };
    let (Some(installer_url), Some(manifest_url), Some(sig_url)) =
        (find(&installer_name), find(&manifest_name), find(&sig_name))
    else {
        return Ok(None);
    };
    if ![&installer_url, &manifest_url, &sig_url]
        .iter()
        .all(|u| u.starts_with("https://"))
    {
        bail!("release asset is not served over HTTPS");
    }
    Ok(Some(Release {
        version: tag,
        installer_url,
        manifest_url,
        sig_url,
    }))
}

/// Asks GitHub for the latest release; `Some` only if it is strictly newer
/// than `current` and carries installer plus signature.
pub async fn check(current: &str) -> Result<Option<Release>> {
    if !pubkey_configured() {
        bail!("release public key not configured, updates disabled");
    }
    let body = agent(TIMEOUT)
        .get(LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", USER_AGENT)
        .call()
        .context("update check failed")?
        .body_mut()
        .with_config()
        .limit(MAX_JSON_BYTES)
        .read_to_string()
        .context("update check: unreadable response")?;
    parse_release(&body, current)
}

fn download(url: &str, limit: u64, body_timeout: Duration) -> Result<Vec<u8>> {
    let mut resp = agent(body_timeout)
        .get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .with_context(|| format!("download failed: {url}"))?;
    let mut buf = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(limit + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        bail!("download exceeds size limit");
    }
    Ok(buf)
}

/// A verified installer waiting in the update folder ([`cache_dir`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub version: String,
    pub installer: PathBuf,
}

impl Ready {
    /// Paths for `version` in `dir`. File names come from the validated
    /// version only, never from a URL.
    fn at(dir: &Path, version: &str) -> Result<Self> {
        if semver::Version::parse(version).is_err() {
            bail!("invalid version");
        }
        Ok(Self {
            version: version.to_string(),
            installer: dir.join(format!("Rift-Setup-{version}.exe")),
        })
    }

    fn manifest(&self) -> PathBuf {
        self.installer.with_extension("exe.manifest")
    }

    fn sig(&self) -> PathBuf {
        self.installer.with_extension("exe.manifest.sig")
    }

    /// Deletes the installer and its manifest and signature.
    pub fn discard(&self) {
        for p in [self.installer.clone(), self.manifest(), self.sig()] {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Per-user update folder, `%LOCALAPPDATA%\Rift\updates` (only the user and
/// admins can write there, unlike a shared temp folder).
pub fn cache_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Rift")
        .join("updates")
}

/// Downloads installer, manifest and signature, verifies them, and stores
/// them in `dir` (anything else in there is deleted first). Nothing is
/// written when the verification fails.
pub fn download_to(dir: &Path, rel: &Release) -> Result<Ready> {
    if !pubkey_configured() {
        bail!("release public key not configured, updates disabled");
    }
    let ready = Ready::at(dir, &rel.version)?;
    let text = |url: &str| -> Result<String> {
        String::from_utf8(download(url, MAX_TEXT_BYTES, TIMEOUT)?).context("not text")
    };
    let manifest = text(&rel.manifest_url)?;
    let sig = text(&rel.sig_url)?;
    let installer = download(
        &rel.installer_url,
        MAX_INSTALLER_BYTES,
        INSTALLER_BODY_TIMEOUT,
    )?;
    verify_release(&installer, &manifest, &sig, RELEASE_PUBKEY, &rel.version)?;
    store(&ready, &installer, &manifest, &sig)?;
    Ok(ready)
}

fn store(ready: &Ready, installer: &[u8], manifest: &str, sig: &str) -> Result<()> {
    use std::io::Write;
    let dir = ready.installer.parent().context("no update folder")?;
    prune(dir);
    std::fs::create_dir_all(dir)?;
    let files = [
        (ready.installer.clone(), installer),
        (ready.manifest(), manifest.as_bytes()),
        (ready.sig(), sig.as_bytes()),
    ];
    for (path, bytes) in files {
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| f.write_all(bytes));
        if let Err(e) = written {
            ready.discard();
            return Err(e).context("could not store the update");
        }
    }
    Ok(())
}

/// Deletes every file in the update folder (old or installed versions).
pub fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The verified installer of `version` from an earlier download, if it is
/// still in `dir` and still passes the signature check. Files that fail it
/// are deleted.
pub fn cached(dir: &Path, version: &str) -> Option<Ready> {
    cached_with(dir, version, RELEASE_PUBKEY)
}

fn cached_with(dir: &Path, version: &str, pubkey: &str) -> Option<Ready> {
    let ready = Ready::at(dir, version).ok()?;
    if !ready.installer.is_file() {
        return None;
    }
    match open_verified(&ready, pubkey) {
        Ok(_) => Some(ready),
        Err(e) => {
            eprintln!("cached update rejected: {e:#}");
            ready.discard();
            None
        }
    }
}

/// Opens the installer so nobody else can write, rename or delete it while
/// the handle lives, then verifies the bytes read through that very handle.
/// What gets executed is what was checked.
fn open_verified(ready: &Ready, pubkey: &str) -> Result<std::fs::File> {
    let mut f = open_locked(&ready.installer).context("could not open the update")?;
    let mut bytes = Vec::new();
    (&mut f)
        .take(MAX_INSTALLER_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INSTALLER_BYTES {
        bail!("update exceeds size limit");
    }
    let manifest = std::fs::read_to_string(ready.manifest())?;
    let sig = std::fs::read_to_string(ready.sig())?;
    verify_release(&bytes, &manifest, &sig, pubkey, &ready.version)?;
    Ok(f)
}

#[cfg(windows)]
fn open_locked(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 0x1;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

#[cfg(not(windows))]
fn open_locked(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// Verifies the cached installer again and starts it silently. With
/// `relaunch`, Setup starts Rift again when it is done (`/RELAUNCH=1`,
/// non-elevated, see `installer/rift.iss`). The caller quits Rift right
/// after. A file that fails the check is deleted and never run.
pub fn launch(ready: &Ready, relaunch: bool) -> Result<()> {
    launch_with(ready, relaunch, RELEASE_PUBKEY)
}

fn launch_with(ready: &Ready, relaunch: bool, pubkey: &str) -> Result<()> {
    let lock = match open_verified(ready, pubkey) {
        Ok(f) => f,
        Err(e) => {
            ready.discard();
            return Err(e);
        }
    };
    // No /ALLUSERS or /CURRENTUSER: either flag bypasses UsePreviousPrivileges,
    // and Setup already reuses the mode of the existing install on its own.
    // /CLOSEAPPLICATIONS closes any Rift instance still holding rift.exe open.
    let mut cmd = std::process::Command::new(&ready.installer);
    cmd.args(["/SILENT", "/CLOSEAPPLICATIONS"]);
    if relaunch {
        cmd.arg("/RELAUNCH=1");
    }
    cmd.spawn().context("could not start installer")?;
    // The running image can not be changed anymore; the lock may go.
    drop(lock);
    Ok(())
}

/// Installer to run when Rift quits, and whether to start Rift again after.
static PENDING: Mutex<Option<(Ready, bool)>> = Mutex::new(None);

fn pending() -> std::sync::MutexGuard<'static, Option<(Ready, bool)>> {
    PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Remembers `ready` for [`run_pending`] at quit.
pub fn set_pending(ready: Ready, relaunch: bool) {
    *pending() = Some((ready, relaunch));
}

/// "Restart now": the pending installer starts Rift again when done.
pub fn request_relaunch() {
    if let Some((_, relaunch)) = pending().as_mut() {
        *relaunch = true;
    }
}

/// The installer waiting for quit, if any.
pub fn pending_version() -> Option<String> {
    pending().as_ref().map(|(r, _)| r.version.clone())
}

/// Called on quit: starts the pending installer. Without an explicit
/// "restart now" (`relaunch`) it only runs while `auto_install` is still on,
/// so turning the setting off before quitting keeps the old version.
pub fn run_pending(auto_install: bool) {
    let Some((ready, relaunch)) = pending().take() else {
        return;
    };
    if !relaunch && !auto_install {
        return;
    }
    if let Err(e) = launch(&ready, relaunch) {
        eprintln!("update install skipped: {e:#}");
    }
}

/// What the startup check should do with its result.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    Nothing,
    /// Tell the user; they install with one click.
    Offer(Release),
    /// Download and verify in the background, install on quit.
    Prepare(Release),
}

/// Update settings as stored in `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prefs {
    pub check: bool,
    pub auto_install: bool,
}

/// Decides what to do with the result of the startup check. Automatic
/// install only acts while checking is on.
pub fn plan(prefs: Prefs, found: Option<Release>) -> Plan {
    match found {
        Some(rel) if prefs.check && prefs.auto_install => Plan::Prepare(rel),
        Some(rel) if prefs.check => Plan::Offer(rel),
        _ => Plan::Nothing,
    }
}

/// Reads the update settings from `config.toml` without touching the file
/// (no quarantine on a broken file; that is the config loader's job).
/// Missing or unreadable values mean the defaults, which are on.
pub fn prefs(config_path: &Path) -> Prefs {
    let table = std::fs::read_to_string(config_path)
        .ok()
        .and_then(|t| t.trim_start_matches('\u{feff}').parse::<toml::Table>().ok());
    let get = |key: &str| {
        table
            .as_ref()
            .and_then(|t| t.get("settings")?.get(key)?.as_bool())
            .unwrap_or(true)
    };
    Prefs {
        check: get("check_updates"),
        auto_install: get("auto_install_updates"),
    }
}

/// Minimal typed view of the GitHub release JSON.
mod wire {
    use anyhow::Result;
    use serde::Deserialize;

    #[derive(Deserialize)]
    pub struct Value {
        pub tag_name: String,
        #[serde(default)]
        pub draft: bool,
        #[serde(default)]
        pub prerelease: bool,
        #[serde(default)]
        pub assets: Vec<Asset>,
    }

    #[derive(Deserialize)]
    pub struct Asset {
        pub name: String,
        pub browser_download_url: String,
    }

    pub fn parse(json: &str) -> Result<Value> {
        Ok(serde_json::from_str(json)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::ssh_key::{Algorithm, HashAlg, PrivateKey};

    fn keypair() -> (PrivateKey, String) {
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let pubkey = key.public_key().to_openssh().unwrap();
        (key, pubkey)
    }

    fn sign(key: &PrivateKey, ns: &str, msg: &[u8]) -> String {
        key.sign(ns, HashAlg::Sha512, msg)
            .unwrap()
            .to_pem(russh::keys::ssh_key::LineEnding::LF)
            .unwrap()
    }

    #[test]
    fn valid_signature_ok() {
        let (k, p) = keypair();
        let sig = sign(&k, NAMESPACE, b"installer");
        verify(b"installer", &sig, &p).unwrap();
    }

    #[test]
    fn tampered_file_fails() {
        let (k, p) = keypair();
        let sig = sign(&k, NAMESPACE, b"installer");
        assert!(verify(b"installer!", &sig, &p).is_err());
    }

    #[test]
    fn wrong_namespace_fails() {
        let (k, p) = keypair();
        let sig = sign(&k, "file", b"installer");
        assert!(verify(b"installer", &sig, &p).is_err());
    }

    #[test]
    fn wrong_key_fails() {
        let (k, _) = keypair();
        let (_, other) = keypair();
        let sig = sign(&k, NAMESPACE, b"installer");
        assert!(verify(b"installer", &sig, &other).is_err());
    }

    #[test]
    fn missing_sig_fails() {
        let (_, p) = keypair();
        assert!(verify(b"installer", "", &p).is_err());
    }

    #[test]
    fn release_key_parses_and_garbage_key_refuses() {
        assert!(pubkey_configured());
        assert!(verify(b"x", "", RELEASE_PUBKEY).is_err());
        assert!(verify(b"x", "", "PLACEHOLDER").is_err());
    }

    #[test]
    fn prefs_follow_settings() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        let on = Prefs {
            check: true,
            auto_install: true,
        };
        assert_eq!(prefs(&p), on, "missing file means defaults (on)");
        std::fs::write(&p, "[settings]\ncheck_updates = false\n").unwrap();
        assert_eq!(
            prefs(&p),
            Prefs {
                check: false,
                auto_install: true
            }
        );
        std::fs::write(&p, "[settings]\nauto_install_updates = false\n").unwrap();
        assert_eq!(
            prefs(&p),
            Prefs {
                check: true,
                auto_install: false
            }
        );
        std::fs::write(&p, "not [toml").unwrap();
        assert_eq!(prefs(&p), on);
    }

    fn rel(v: &str) -> Release {
        Release {
            version: v.into(),
            installer_url: String::new(),
            manifest_url: String::new(),
            sig_url: String::new(),
        }
    }

    #[test]
    fn plan_follows_settings() {
        let p = |check, auto_install| Prefs {
            check,
            auto_install,
        };
        let r = rel("1.2.0");
        assert_eq!(
            plan(p(true, true), Some(r.clone())),
            Plan::Prepare(r.clone())
        );
        assert_eq!(
            plan(p(true, false), Some(r.clone())),
            Plan::Offer(r.clone())
        );
        // Checking off: nothing happens, auto-install or not.
        assert_eq!(plan(p(false, true), Some(r.clone())), Plan::Nothing);
        assert_eq!(plan(p(false, false), Some(r)), Plan::Nothing);
        // Same version or no release: nothing.
        assert_eq!(plan(p(true, true), None), Plan::Nothing);
    }

    /// Stores a signed installer for `version` in `dir`, like `download_to`.
    fn stored(dir: &Path, k: &PrivateKey, version: &str, bytes: &[u8]) -> Ready {
        let (m, s) = signed(k, version, bytes);
        let ready = Ready::at(dir, version).unwrap();
        store(&ready, bytes, &m, &s).unwrap();
        ready
    }

    #[test]
    fn cached_installer_is_reused() {
        let dir = tempfile::tempdir().unwrap();
        let (k, p) = keypair();
        let ready = stored(dir.path(), &k, "1.2.0", b"inst");
        assert_eq!(cached_with(dir.path(), "1.2.0", &p), Some(ready));
        assert_eq!(cached_with(dir.path(), "1.3.0", &p), None, "other version");
    }

    #[test]
    fn tampered_cached_installer_is_rejected_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let (k, p) = keypair();
        let ready = stored(dir.path(), &k, "1.2.0", b"inst");
        std::fs::write(&ready.installer, b"evil").unwrap();
        assert_eq!(cached_with(dir.path(), "1.2.0", &p), None);
        assert!(!ready.installer.exists() && !ready.manifest().exists());
    }

    #[test]
    fn tampered_installer_is_never_launched() {
        let dir = tempfile::tempdir().unwrap();
        let (k, p) = keypair();
        let ready = stored(dir.path(), &k, "1.2.0", b"inst");
        std::fs::write(&ready.installer, b"evil").unwrap();
        let err = launch_with(&ready, false, &p).unwrap_err();
        assert!(format!("{err:#}").contains("manifest"), "{err:#}");
        assert!(!ready.installer.exists());
    }

    #[test]
    fn locked_installer_can_not_be_swapped() {
        let dir = tempfile::tempdir().unwrap();
        let (k, p) = keypair();
        let ready = stored(dir.path(), &k, "1.2.0", b"inst");
        let lock = open_verified(&ready, &p).unwrap();
        if cfg!(windows) {
            assert!(std::fs::write(&ready.installer, b"evil").is_err());
            assert!(std::fs::rename(&ready.installer, dir.path().join("x")).is_err());
        }
        drop(lock);
    }

    #[test]
    fn store_replaces_old_versions() {
        let dir = tempfile::tempdir().unwrap();
        let (k, p) = keypair();
        let old = stored(dir.path(), &k, "1.1.0", b"old");
        let new = stored(dir.path(), &k, "1.2.0", b"new");
        assert!(!old.installer.exists());
        assert_eq!(cached_with(dir.path(), "1.2.0", &p), Some(new));
        prune(dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn invalid_version_never_becomes_a_path() {
        assert!(Ready::at(Path::new("x"), "../../evil").is_err());
        assert!(Ready::at(Path::new("x"), "1.2.0\\..\\x").is_err());
    }

    #[test]
    fn restart_now_sets_relaunch() {
        let r = Ready::at(Path::new("x"), "1.2.0").unwrap();
        set_pending(r.clone(), false);
        assert_eq!(pending_version().as_deref(), Some("1.2.0"));
        request_relaunch();
        assert_eq!(pending().take(), Some((r, true)));
        // Nothing pending: quitting does nothing.
        run_pending(true);
    }

    #[test]
    fn same_version_not_newer() {
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "v0.1.0"));
    }

    #[test]
    fn older_not_newer() {
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("0.1.0", "v0.1.1"));
        assert!(!is_newer("0.1.0", "garbage"));
    }

    #[test]
    fn prerelease_not_newer_than_release() {
        assert!(!is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(is_newer("1.0.0-rc.1", "1.0.0"));
    }

    fn release_json(tag: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"assets":[
            {{"name":"Rift-Setup-1.2.0.exe","browser_download_url":"https://github.com/x/Rift-Setup-1.2.0.exe"}},
            {{"name":"Rift-Setup-1.2.0.exe.manifest","browser_download_url":"https://github.com/x/Rift-Setup-1.2.0.exe.manifest"}},
            {{"name":"Rift-Setup-1.2.0.exe.manifest.sig","browser_download_url":"https://github.com/x/Rift-Setup-1.2.0.exe.manifest.sig"}}]}}"#
        )
    }

    #[test]
    fn parse_release_picks_assets() {
        let r = parse_release(&release_json("v1.2.0"), "1.1.0")
            .unwrap()
            .unwrap();
        assert_eq!(r.version, "1.2.0");
        assert!(r.installer_url.ends_with("Rift-Setup-1.2.0.exe"));
        assert!(r.manifest_url.ends_with(".exe.manifest"));
        assert!(r.sig_url.ends_with(".manifest.sig"));
    }

    #[test]
    fn parse_release_not_newer_or_missing_assets() {
        assert_eq!(
            parse_release(&release_json("v1.2.0"), "1.2.0").unwrap(),
            None
        );
        let no_assets = r#"{"tag_name":"v9.0.0","assets":[]}"#;
        assert_eq!(parse_release(no_assets, "1.0.0").unwrap(), None);
    }

    fn signed(k: &PrivateKey, version: &str, installer: &[u8]) -> (String, String) {
        let m = format!("rift-release {version} {}\n", sha256_hex(installer));
        let s = sign(k, NAMESPACE, m.as_bytes());
        (m, s)
    }

    #[test]
    fn release_manifest_ok() {
        let (k, p) = keypair();
        let (m, s) = signed(&k, "1.2.0", b"inst");
        verify_release(b"inst", &m, &s, &p, "1.2.0").unwrap();
    }

    #[test]
    fn old_installer_renamed_as_new_version_fails() {
        let (k, p) = keypair();
        let (m, s) = signed(&k, "0.1.0", b"old installer");
        assert!(verify_release(b"old installer", &m, &s, &p, "9.9.9").is_err());
    }

    #[test]
    fn manifest_with_other_installer_fails() {
        let (k, p) = keypair();
        let (m, s) = signed(&k, "1.2.0", b"inst");
        assert!(verify_release(b"evil", &m, &s, &p, "1.2.0").is_err());
    }

    #[test]
    fn agent_builds_without_panic() {
        // Building the TLS config must work offline and carry the ring provider.
        let _ = agent(TIMEOUT);
        let tls = tls_config();
        assert!(tls.unversioned_rustls_crypto_provider().is_some());
    }
}
