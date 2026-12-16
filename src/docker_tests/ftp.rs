//! FTP/FTPS against vsftpd: SITE CHMOD, passive data connections in every
//! mode, and a certificate that changes after it was trusted. The basic
//! round trips and pin modes are in `transfer::tests::docker` (run by the
//! same script).

use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject as _;

use crate::model::PinMode;
use crate::transfer::ftp::{self, FtpTarget, Security};
use crate::transfer::perms::PermState;
use crate::transfer::remote::{AttrChange, Remote};
use crate::transfer::{self, Cancel, FileTransfer as _, TransferError};

use super::*;

/// Plain FTP, and FTPS after `AUTH TLS`.
pub(super) const EXPLICIT: u16 = 21021;
/// FTPS from the first byte.
const IMPLICIT: u16 = 21990;
/// Explicit FTPS with a self-signed certificate outside the test CA.
const OTHER_CERT: u16 = 21022;

/// A login as `alice`, without a trusted certificate.
fn target(port: u16, security: Security, roots: Arc<rustls::RootCertStore>) -> FtpTarget {
    FtpTarget {
        host: "127.0.0.1".into(),
        port,
        security,
        username: "alice".into(),
        tls_pin: None,
        pin_mode: PinMode::Lenient,
        timeout: Duration::from_secs(10),
        roots,
    }
}

/// The password of `alice`.
fn pass() -> Zeroizing<String> {
    Zeroizing::new("s3cret".into())
}

/// Roots with an unrelated CA only (rustls refuses an empty store; the
/// app always has the Mozilla roots).
fn no_roots() -> Arc<rustls::RootCertStore> {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca = params.self_signed(&key).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.der().clone()).unwrap();
    Arc::new(roots)
}

/// Roots with the CA that signed the server's certificate.
fn ca_roots() -> Arc<rustls::RootCertStore> {
    let pem = sh("ftp", "cat /etc/vsftpd/tls/ca.pem");
    let ca = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca).unwrap();
    Arc::new(roots)
}

/// The fingerprint a first connect reports for an untrusted certificate.
async fn untrusted_fingerprint(port: u16) -> String {
    match ftp::connect(&target(port, Security::Explicit, no_roots()), &pass()).await {
        Err(TransferError::CertUntrusted { fingerprint, .. }) => fingerprint,
        r => panic!("expected CertUntrusted on {port}, got {r:?}"),
    }
}

/// SITE CHMOD in every TLS mode (passive data connections for the
/// listings), unicode names, and no owner change over FTP.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ftp_site_chmod_all_modes() {
    let ca = ca_roots();
    for (port, security) in [
        (EXPLICIT, Security::None),
        (EXPLICIT, Security::Explicit),
        (IMPLICIT, Security::Implicit),
    ] {
        let t = ftp::connect(&target(port, security, ca.clone()), &pass())
            .await
            .unwrap_or_else(|e| panic!("{security:?}: {e:?}"));
        let mut r = Remote::Ftp(t);
        let home = r.home().await.unwrap();
        let dir = format!("{}/{}", home.trim_end_matches('/'), unique("chmod"));
        r.mkdir(&dir).await.unwrap();
        let local = tempfile::tempdir().unwrap();
        let src = local.path().join("Ünïcødé ✓.txt");
        std::fs::write(&src, b"chmod me").unwrap();
        let remote = transfer::upload(&mut r, &src, &dir, &Cancel::default(), &mut |_, _| {})
            .await
            .unwrap();

        let listed = r
            .list(&dir)
            .await
            .unwrap()
            .into_iter()
            .find(|e| e.name == "Ünïcødé ✓.txt")
            .unwrap_or_else(|| panic!("{security:?}: unicode name not listed"));
        assert_eq!(listed.perms, Some(0o644), "{security:?}");
        let change = AttrChange {
            perms: Some(PermState::exact(0o600)),
            ..Default::default()
        };
        let done = r.apply_attrs(&remote, &listed, &change).await.unwrap();
        assert_eq!(done.changed, 1);
        let now = r.list(&dir).await.unwrap();
        assert_eq!(now[0].perms, Some(0o600), "{security:?}: {now:?}");
        let on_server = sh("ftp", &format!("stat -c %a '{dir}/Ünïcødé ✓.txt'"));
        assert_eq!(on_server.trim(), "600");

        // Owner changes are not FTP: refused before the server.
        let chown = AttrChange {
            uid: Some(0),
            ..Default::default()
        };
        assert!(matches!(
            r.apply_attrs(&remote, &now[0], &chown).await,
            Err(TransferError::Remote(_))
        ));
        // A mode the server refuses (not the owner): its error.
        if let Remote::Ftp(f) = &mut r {
            assert!(f.chmod("/etc/passwd", 0o666).await.is_err());
        }
        r.remove_tree(&dir).await.unwrap();
        r.close().await;
    }
}

/// A trusted (pinned) self-signed certificate that changes blocks in both
/// pin modes; the new one has to be trusted on its own. Wrong password
/// over TLS is a login error.
///
/// Also: no password leaves before the certificate is trusted (vsftpd logs
/// every command of the port-2121 instance, which only this test uses),
/// and passive data connections ignore the address in the server's PASV
/// reply (that instance announces an unroutable one).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ftps_changed_certificate_blocks() {
    let logins = || {
        sh(
            "ftp",
            "grep -c 'FTP command: .*\"PASS ' /var/log/vsftpd-other.log || true",
        )
        .trim()
        .parse::<usize>()
        .unwrap_or(0)
    };
    let start = logins();
    let first = untrusted_fingerprint(EXPLICIT).await;
    let other = untrusted_fingerprint(OTHER_CERT).await;
    assert_ne!(first, other);
    assert_eq!(
        logins(),
        start,
        "password sent before the certificate was trusted"
    );

    for mode in [PinMode::Lenient, PinMode::Strict] {
        let before = logins();
        // Pinned the first certificate; the server now shows another one.
        let mut t = target(OTHER_CERT, Security::Explicit, no_roots());
        t.tls_pin = Some(first.clone());
        t.pin_mode = mode;
        match ftp::connect(&t, &pass()).await {
            Err(TransferError::CertMismatch { pinned, presented }) => {
                assert_eq!(pinned, first);
                assert_eq!(presented, other);
            }
            r => panic!("{mode:?}: expected CertMismatch, got {r:?}"),
        }
        // Not CA-trusted either, so the CA roots do not help.
        t.roots = ca_roots();
        assert!(
            matches!(
                ftp::connect(&t, &pass()).await,
                Err(TransferError::CertMismatch { .. })
            ),
            "{mode:?}"
        );
        assert_eq!(
            logins(),
            before,
            "{mode:?}: password sent to an untrusted server"
        );
        // Once the new one is trusted, it works (listing over passive
        // data connections despite the bogus PASV address).
        t.tls_pin = Some(other.clone());
        let mut f = ftp::connect(&t, &pass()).await.unwrap();
        let home = f.home().await.unwrap();
        f.list(&home).await.unwrap();
        f.quit().await;
        assert!(logins() > before, "the log shows logins");
    }

    let mut t = target(EXPLICIT, Security::Explicit, ca_roots());
    t.tls_pin = None;
    let r = ftp::connect(&t, &Zeroizing::new("wrong".into())).await;
    assert!(matches!(r, Err(TransferError::Login)), "{r:?}");
    let r = ftp::connect(
        &target(IMPLICIT, Security::Implicit, ca_roots()),
        &Zeroizing::new("wrong".into()),
    )
    .await;
    assert!(matches!(r, Err(TransferError::Login)), "{r:?}");
}

/// Explicit FTPS against the implicit port and the other way round:
/// errors, not hangs.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ftps_wrong_mode_fails_cleanly() {
    let ca = ca_roots();
    let start = std::time::Instant::now();
    let r = ftp::connect(&target(IMPLICIT, Security::Explicit, ca.clone()), &pass()).await;
    assert!(r.is_err(), "explicit on the implicit port");
    let r = ftp::connect(&target(EXPLICIT, Security::Implicit, ca), &pass()).await;
    assert!(r.is_err(), "implicit on the explicit port");
    assert!(start.elapsed() < Duration::from_secs(25));
}
