//! RDP against xrdp (TLS, no NLA): certificate trust on first use, pin
//! mismatch, login with pixels on screen, wrong password.

use std::time::Duration;

use crate::rdp::{self, CertProblem, Closed, Event, Params};

use super::*;

const PORT: u16 = 33389;

/// So many pixels that are not black make a drawn desktop.
const DRAWN: usize = 5000;

/// A session as `rdpuser`, trusting only the certificate `pin`.
fn params(password: &str, pin: Option<String>) -> Params {
    Params {
        host: "127.0.0.1".into(),
        port: PORT,
        username: "rdpuser".into(),
        domain: String::new(),
        password: Zeroizing::new(password.into()),
        size: (1024, 768),
        color_depth: 32,
        pin,
        clipboard: true,
    }
}

/// How a session went, as far as the test cares.
#[derive(Debug)]
#[allow(dead_code, reason = "fields are shown through Debug")]
enum Outcome {
    Certificate(CertProblem),
    /// Connected and this many non-black pixels showed up.
    Pixels(usize),
    /// Connected, but the screen stayed black until the timeout.
    Dark,
    Closed(Closed),
    Timeout,
}

/// Runs a session until it says something the test cares about, at most 40 s.
fn run(p: Params) -> Outcome {
    let (handle, mut rx) = rdp::start(p);
    let got = crate::ssh::runtime::get().block_on(async {
        let mut connected = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
        loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(Event::Certificate(c))) => return Outcome::Certificate(c),
                Ok(Some(Event::Connected { .. })) => connected = true,
                Ok(Some(Event::Redraw)) if connected => {
                    let f = rdp::frame::lock(handle.frame());
                    let lit = f
                        .image
                        .data()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .filter(|p| p[..3] != [0, 0, 0])
                        .count();
                    drop(f);
                    if lit > DRAWN {
                        return Outcome::Pixels(lit);
                    }
                    handle.redraw_done();
                }
                Ok(Some(Event::Closed(c))) => return Outcome::Closed(c),
                Ok(Some(_)) => {}
                Ok(None) => return Outcome::Timeout,
                Err(_) if connected => return Outcome::Dark,
                Err(_) => return Outcome::Timeout,
            }
        }
    });
    handle.close();
    got
}

/// Login attempts and failures xrdp's session manager logged so far.
fn sesman_counts() -> (usize, usize) {
    let log = sh("xrdp", "cat /var/log/xrdp-sesman.log 2>/dev/null || true");
    (
        log.matches("Received system login request").count(),
        log.matches("AUTHFAIL").count(),
    )
}

/// One test, so the log counts are not disturbed by a parallel one.
///
/// Unknown self-signed certificate: asked with its fingerprint (the same
/// openssl computes) and no login reached the server; trusted, it logs in
/// and draws; another pin blocks, again before any login.
///
/// Wrong password: xrdp offers no NLA, so the TLS session comes up and
/// xrdp itself refuses the login (it shows its own login screen again).
/// Rift cannot tell that from a desktop, unlike with Windows (NLA, where
/// it is an auth error); the server's log shows the refusal.
#[test]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
fn docker_rdp_certificate_login_and_wrong_password() {
    let start = sesman_counts();
    let fingerprint = match run(params("rdp-pass", None)) {
        Outcome::Certificate(CertProblem::Unknown { fingerprint, .. }) => fingerprint,
        o => panic!("expected an unknown certificate, got {o:?}"),
    };
    let openssl = sh(
        "xrdp",
        "openssl x509 -in /etc/xrdp/cert.pem -noout -fingerprint -sha256",
    );
    let openssl = openssl.trim().rsplit('=').next().unwrap().to_string();
    assert!(
        openssl.eq_ignore_ascii_case(&fingerprint),
        "{openssl} vs {fingerprint}"
    );
    assert_eq!(sesman_counts(), start, "credentials sent before trust");

    match run(params("rdp-pass", Some(fingerprint.clone()))) {
        Outcome::Pixels(n) => eprintln!("xrdp desktop: {n} lit pixels"),
        o => panic!("expected a drawn desktop, got {o:?}"),
    }
    let logged_in = sesman_counts();
    assert_eq!(logged_in.0, start.0 + 1);
    assert_eq!(logged_in.1, start.1, "right password refused?");

    let other = "00:".repeat(31) + "00";
    match run(params("rdp-pass", Some(other.clone()))) {
        Outcome::Certificate(CertProblem::Changed { pinned, presented }) => {
            assert_eq!(pinned, other);
            assert_eq!(presented, fingerprint);
        }
        o => panic!("expected a blocked certificate, got {o:?}"),
    }
    assert_eq!(
        sesman_counts(),
        logged_in,
        "credentials sent to a changed cert"
    );

    let o = run(params("definitely-wrong", Some(fingerprint)));
    eprintln!("xrdp, wrong password: {o:?}");
    assert!(!matches!(o, Outcome::Timeout), "{o:?}");
    // Logged asynchronously by sesman.
    for _ in 0..50 {
        if sesman_counts().1 > logged_in.1 {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!(
        "xrdp did not log the refused password: {:?}",
        sesman_counts()
    );
}
