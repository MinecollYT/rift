//! Signed auto-update via GitHub Releases.
//!
//! Flow: `check` asks the GitHub API for the latest release, `download_and_install`
//! downloads installer and `.sig`, verifies the SSH signature (namespace
//! `rift-release`) and only then starts the installer. A failed check or
//! verification aborts without installing anything.
//!
//! The HTTP client is blocking (ureq); the async fns do not suspend and are meant
//! to run on a background executor, never on the UI thread.

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use russh::keys::ssh_key::{PublicKey, SshSig};

/// OpenSSH public key that signs releases. Placeholder until Task 13 fills in
/// the real key; while it does not parse, `check` and `download_and_install`
/// refuse to do anything.
pub const RELEASE_PUBKEY: &str = "PLACEHOLDER-FILLED-IN-TASK-13";

/// SshSig namespace used by `ssh-keygen -Y sign -n rift-release`.
const NAMESPACE: &str = "rift-release";
const LATEST_URL: &str = "https://api.github.com/repos/MinecollYT/rift/releases/latest";
const MAX_INSTALLER_BYTES: u64 = 300 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

/// A newer release with everything needed to install it.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub installer_url: String,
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

fn pubkey_configured() -> bool {
    PublicKey::from_openssh(RELEASE_PUBKEY).is_ok()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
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
    let sig_name = format!("{installer_name}.sig");
    let find = |name: &str| {
        v.assets
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.browser_download_url.clone())
    };
    let (Some(installer_url), Some(sig_url)) = (find(&installer_name), find(&sig_name)) else {
        return Ok(None);
    };
    if !installer_url.starts_with("https://") || !sig_url.starts_with("https://") {
        bail!("release asset is not served over HTTPS");
    }
    Ok(Some(Release {
        version: tag,
        installer_url,
        sig_url,
    }))
}

/// Asks GitHub for the latest release; `Some` only if it is strictly newer
/// than `current` and carries installer plus signature.
pub async fn check(current: &str) -> Result<Option<Release>> {
    if !pubkey_configured() {
        bail!("release public key not configured, updates disabled");
    }
    let body = agent()
        .get(LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", concat!("rift/", env!("CARGO_PKG_VERSION")))
        .call()
        .context("update check failed")?
        .body_mut()
        .with_config()
        .limit(MAX_JSON_BYTES)
        .read_to_string()
        .context("update check: unreadable response")?;
    parse_release(&body, current)
}

fn download(url: &str, limit: u64) -> Result<Vec<u8>> {
    let mut resp = agent()
        .get(url)
        .header("User-Agent", concat!("rift/", env!("CARGO_PKG_VERSION")))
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

/// Downloads installer and signature to a temp dir, verifies, then starts the
/// installer with `/SILENT` and exits the process. Returns only on failure.
pub async fn download_and_install(rel: Release) -> Result<()> {
    if !pubkey_configured() {
        bail!("release public key not configured, updates disabled");
    }
    let installer = download(&rel.installer_url, MAX_INSTALLER_BYTES)?;
    let sig =
        String::from_utf8(download(&rel.sig_url, 64 * 1024)?).context("signature is not text")?;
    verify(&installer, &sig, RELEASE_PUBKEY)?;
    let path = write_installer(&rel.version, &installer)?;
    std::process::Command::new(&path)
        .arg("/SILENT")
        .spawn()
        .context("could not start installer")?;
    std::process::exit(0);
}

fn write_installer(version: &str, bytes: &[u8]) -> Result<PathBuf> {
    // Fixed name built from the validated version, never from the URL.
    if semver::Version::parse(version).is_err() {
        bail!("invalid version");
    }
    let dir = std::env::temp_dir().join(format!("rift-update-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("Rift-Setup-{version}.exe"));
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// Reads `settings.check_updates` from `config.toml` without touching the file
/// (no quarantine on a broken file; that is the config loader's job). Missing
/// or unreadable means the default, which is on.
pub fn updates_enabled(config_path: &std::path::Path) -> bool {
    std::fs::read_to_string(config_path)
        .ok()
        .and_then(|t| t.trim_start_matches('\u{feff}').parse::<toml::Table>().ok())
        .and_then(|t| t.get("settings")?.get("check_updates")?.as_bool())
        .unwrap_or(true)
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
    fn placeholder_key_refuses() {
        assert!(!pubkey_configured());
        assert!(verify(b"x", "", RELEASE_PUBKEY).is_err());
    }

    #[test]
    fn updates_enabled_follows_setting() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        assert!(updates_enabled(&p), "missing file means default on");
        std::fs::write(&p, "[settings]\ncheck_updates = false\n").unwrap();
        assert!(!updates_enabled(&p));
        std::fs::write(&p, "[settings]\ncheck_updates = true\n").unwrap();
        assert!(updates_enabled(&p));
        std::fs::write(&p, "not [toml").unwrap();
        assert!(updates_enabled(&p));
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
            {{"name":"Rift-Setup-1.2.0.exe.sig","browser_download_url":"https://github.com/x/Rift-Setup-1.2.0.exe.sig"}}]}}"#
        )
    }

    #[test]
    fn parse_release_picks_assets() {
        let r = parse_release(&release_json("v1.2.0"), "1.1.0")
            .unwrap()
            .unwrap();
        assert_eq!(r.version, "1.2.0");
        assert!(r.installer_url.ends_with("Rift-Setup-1.2.0.exe"));
        assert!(r.sig_url.ends_with(".exe.sig"));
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
}
