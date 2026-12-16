//! SSH sessions against OpenSSH: logins, error classification, host keys,
//! agent forwarding, jump host and port forwards.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::ssh_key::{Algorithm, PrivateKey, PublicKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use super::*;
use crate::model::{Forward, ForwardKind};
use crate::ssh::error::ErrorKind;
use crate::ssh::known_hosts;
use crate::ssh::session::{Hop, connect_via};

// ---------------------------------------------------------------- helpers

/// The server's host key of type `kind` (`ed25519`, `ecdsa`, `rsa`).
fn host_key(service: &str, kind: &str) -> PublicKey {
    let line = sh(service, &format!("cat /etc/ssh/ssh_host_{kind}_key.pub"));
    PublicKey::from_openssh(line.trim()).unwrap()
}

/// Makes a key with the container's `ssh-keygen` (real OpenSSH output),
/// authorizes it for `tester` and returns the private key file on this PC.
/// `args`: extra `ssh-keygen` arguments (type, bits, format, passphrase).
async fn keygen(env: &Env, args: &str) -> PathBuf {
    let name = unique("/tmp/k");
    sh(
        "sshd",
        &format!("ssh-keygen -q -C rift-test {args} -f {name} </dev/null"),
    );
    let private = sh("sshd", &format!("cat {name}; rm -f {name}"));
    let public = sh("sshd", &format!("cat {name}.pub; rm -f {name}.pub"));
    authorize("sshd", &public).await;
    let path = env.dir.path().join(name.trim_start_matches("/tmp/"));
    std::fs::write(&path, private).unwrap();
    path
}

/// A fresh key no server knows.
fn ed25519() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
}

// ---------------------------------------------------------------- password

/// Unknown host key: asked once, saved, not asked again. Password login,
/// PTY shell and an exec channel next to it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_password_login_shell_and_exec() {
    let env = env();
    let mut live = login(conn(SSH_PORT), pw(), &env, Script::password()).await;
    assert_eq!(live.seen.host_key_prompts, 1);
    assert_eq!(live.seen.password_prompts, 1);
    // The key went into known_hosts in OpenSSH's format: ssh-keygen finds
    // it under the host name OpenSSH would look up.
    let saved = std::fs::read(&env.known_hosts).unwrap();
    let f = unique("/tmp/kh");
    let out = sh_as(
        "sshd",
        "root",
        &format!(
            "cat > {f} && ssh-keygen -F '[127.0.0.1]:{SSH_PORT}' -f {f}; r=$?; rm -f {f}; exit $r"
        ),
        &saved,
    );
    assert!(out.ok, "{out:?}");
    let real = host_key("sshd", "ed25519").to_openssh().unwrap();
    assert!(
        out.stdout.contains(real.split_whitespace().nth(1).unwrap()),
        "{out:?}"
    );

    live.h.write(b"echo rift-$((6*7))\n".to_vec());
    live.until(|s| s.output().contains("rift-42")).await;
    assert!(live.seen.output().contains("rift-42"), "{:?}", live.seen);
    assert_eq!(live.run("id -un").await.trim(), USER);
    let seen = live.close().await;
    assert_eq!(seen.closed.unwrap().kind, ErrorKind::ClosedByUser);

    // Known now: no prompt. OpenSSH's own client accepts the file too.
    let live = login(conn(SSH_PORT), pw(), &env, Script::password()).await;
    assert_eq!(live.seen.host_key_prompts, 0);
    live.close().await;
}

/// A shell that exits ends the session as closed by the server, with the
/// exit status in the details.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_exit_is_closed_by_server() {
    let env = env();
    let mut live = login(conn(SSH_PORT), pw(), &env, Script::password()).await;
    live.h.write(b"exit 7\n".to_vec());
    live.until(|_| false).await;
    let reason = live.seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::ClosedByServer, "{reason:?}");
    assert!(!reason.is_failure());
    assert!(reason.report().contains('7'), "{}", reason.report());
}

/// Wrong as password and as passphrase, and easy to find in a report.
const WRONG: &str = "Wr0ng-Pa55-xyzzy";
/// Nothing listens here.
const CLOSED_PORT: u16 = 22299;

/// Wrong password: asked three times, then the error panel's kind; the
/// typed password never shows up in the report.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_wrong_password() {
    let env = env();
    let script = Script {
        trust_host: true,
        password: Some(WRONG),
        ..Default::default()
    };
    let seen = closed(conn(SSH_PORT), pw(), &env, &script).await;
    assert!(!seen.connected);
    assert_eq!(seen.password_prompts, 3);
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::WrongPassword, "{reason:?}");
    assert!(reason.can_edit());
    let report = reason.report();
    assert!(!report.contains(WRONG), "{report}");
    assert!(report.contains("OpenSSH"), "server version: {report}");
}

/// An unknown user looks like a wrong password (the server does not say).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_wrong_user() {
    let env = env();
    let seen = closed(
        conn(SSH_PORT),
        pw_as("nosuchuser"),
        &env,
        &Script::password(),
    )
    .await;
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::WrongPassword, "{reason:?}");
    assert!(
        reason.report().contains("nosuchuser"),
        "{}",
        reason.report()
    );
}

/// Nothing listens: refused, fast.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_wrong_port_is_refused() {
    let env = env();
    let started = std::time::Instant::now();
    let seen = closed(conn(CLOSED_PORT), pw(), &env, &Script::password()).await;
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::Refused, "{reason:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(seen.password_prompts, 0);
}

/// A name that does not exist has an error of its own.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_unknown_host_name() {
    let env = env();
    let mut c = conn(SSH_PORT);
    c.host = "no-such-host.invalid".into();
    let seen = closed(c, pw(), &env, &Script::password()).await;
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::HostNotFound, "{reason:?}");
}

/// The FTP port answers, but not with SSH.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_to_ftp_port_is_not_ssh() {
    let env = env();
    let seen = closed(conn(super::ftp::EXPLICIT), pw(), &env, &Script::password()).await;
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::NotSsh, "{reason:?}");
    assert!(reason.report().contains("220"), "{}", reason.report());
}

// ---------------------------------------------------------------- host keys

/// Another key stored for the host: blocked before any login, nothing
/// asked, known_hosts untouched.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_host_key_mismatch_blocks() {
    let env = env();
    known_hosts::add(
        &env.known_hosts,
        "127.0.0.1",
        SSH_PORT,
        ed25519().public_key(),
    )
    .unwrap();
    let before = std::fs::read(&env.known_hosts).unwrap();
    let seen = closed(conn(SSH_PORT), pw(), &env, &Script::password()).await;
    assert_eq!(seen.blocked, 1);
    assert_eq!(seen.host_key_prompts, 0);
    assert_eq!(seen.password_prompts, 0, "must never reach auth");
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::HostKeyChanged, "{reason:?}");
    let real = known_hosts::fingerprint(&host_key("sshd", "ed25519"));
    assert!(reason.report().contains(&real), "{}", reason.report());
    assert_eq!(std::fs::read(&env.known_hosts).unwrap(), before);
}

/// Rejecting an unknown key ends the connection and saves nothing.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_host_key_rejected() {
    let env = env();
    let script = Script {
        trust_host: false,
        ..Script::password()
    };
    let seen = closed(conn(SSH_PORT), pw(), &env, &script).await;
    assert_eq!(seen.closed.unwrap().kind, ErrorKind::HostKeyRejected);
    assert_eq!(seen.password_prompts, 0);
    assert!(!env.known_hosts.exists() || std::fs::read(&env.known_hosts).unwrap().is_empty());
}

/// known_hosts written by OpenSSH: a hashed line for the ECDSA key counts
/// (and ECDSA is negotiated for it, not the server's ed25519 key), and a
/// `@revoked` ed25519 line blocks.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_openssh_known_hosts_file() {
    let ecdsa = bare(&sh("sshd", "cat /etc/ssh/ssh_host_ecdsa_key.pub"));
    let f = unique("/tmp/kh");
    let hashed = sh(
        "sshd",
        &format!(
            "echo '[127.0.0.1]:{SSH_PORT} {ecdsa}' > {f} && ssh-keygen -q -H -f {f} >/dev/null && cat {f}; rm -f {f} {f}.old"
        ),
    );
    assert!(hashed.starts_with("|1|"), "{hashed}");
    let env = env();
    std::fs::write(&env.known_hosts, &hashed).unwrap();
    let live = login(conn(SSH_PORT), pw(), &env, Script::password()).await;
    assert_eq!(
        live.seen.host_key_prompts, 0,
        "hashed ECDSA line must match"
    );
    live.close().await;

    let ed = bare(&sh("sshd", "cat /etc/ssh/ssh_host_ed25519_key.pub"));
    let env = super::env();
    std::fs::write(&env.known_hosts, format!("@revoked * {ed}\n")).unwrap();
    let seen = closed(conn(SSH_PORT), pw(), &env, &Script::password()).await;
    assert_eq!(seen.blocked, 1);
    assert_eq!(seen.password_prompts, 0);
    assert_eq!(seen.closed.unwrap().kind, ErrorKind::HostKeyRevoked);
}

// ---------------------------------------------------------------- keys

/// Keys made by OpenSSH's ssh-keygen: ed25519, RSA (rsa-sha2-512 on the
/// normal server, rsa-sha2-256 on the one without SHA-512), ECDSA and RSA
/// in PEM format. No password is ever asked.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_key_logins() {
    let env = env();
    let keys = [
        ("ed25519", keygen(&env, "-t ed25519 -N ''").await),
        ("rsa", keygen(&env, "-t rsa -b 3072 -N ''").await),
        ("ecdsa", keygen(&env, "-t ecdsa -b 384 -N ''").await),
        ("rsa-pem", keygen(&env, "-t rsa -b 2048 -m PEM -N ''").await),
    ];
    for (name, path) in &keys {
        let ports: &[u16] = if name.starts_with("rsa") || *name == "ed25519" {
            &[SSH_PORT, SSH_KEYONLY_PORT]
        } else {
            &[SSH_PORT]
        };
        for &port in ports {
            let live = login(conn(port), key_file(path.clone()), &env, Script::trusting()).await;
            assert_eq!(live.seen.password_prompts, 0, "{name} on {port}");
            assert_eq!(live.run("id -un").await.trim(), USER);
            live.close().await;
        }
    }
}

/// Encrypted key (ssh-keygen, passphrase): asked, wrong three times is
/// WrongPassphrase (never shown), right one logs in.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_encrypted_key() {
    let env = env();
    let path = keygen(&env, "-t ed25519 -N 'c0rrect horse'").await;
    let script = Script {
        trust_host: true,
        passphrase: Some(WRONG),
        ..Default::default()
    };
    let seen = closed(conn(SSH_PORT), key_file(path.clone()), &env, &script).await;
    assert_eq!(seen.passphrase_prompts, 3);
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::WrongPassphrase, "{reason:?}");
    assert!(!reason.report().contains(WRONG));

    let script = Script {
        trust_host: true,
        passphrase: Some("c0rrect horse"),
        ..Default::default()
    };
    let live = login(conn(SSH_PORT), key_file(path), &env, script.clone()).await;
    assert_eq!(live.seen.passphrase_prompts, 1);
    assert_eq!(live.seen.password_prompts, 0);
    live.close().await;

    // Encrypted RSA in OpenSSH's other formats: PKCS#8 and legacy PEM.
    for format in ["PKCS8", "PEM"] {
        let path = keygen(
            &env,
            &format!("-t rsa -b 2048 -m {format} -N 'c0rrect horse'"),
        )
        .await;
        let (_h, mut rx) = connect(conn(SSH_PORT), key_file(path), PTY, opts(&env)).await;
        let mut seen = Seen::default();
        pump(&mut rx, &script, &mut seen, |s| s.connected).await;
        assert!(seen.connected, "{format}: {:?}", seen.closed);
        assert_eq!(seen.passphrase_prompts, 1, "{format}");
    }
}

/// A key the server does not know: the password is asked with the reason
/// (KeyRefused, key fingerprint); on the key-only server it ends there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_key_refused() {
    let env = env();
    let key = ed25519();
    let path = env.dir.path().join("stranger");
    std::fs::write(
        &path,
        key.to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    let fp = key.public_key().fingerprint(Default::default()).to_string();

    let live = login(
        conn(SSH_PORT),
        key_file(path.clone()),
        &env,
        Script::password(),
    )
    .await;
    assert_eq!(live.seen.password_prompts, 1);
    let why = &live.seen.fallbacks[0];
    assert_eq!(why.kind, ErrorKind::KeyRefused, "{why:?}");
    assert!(why.report().contains(&fp), "{}", why.report());
    live.close().await;

    let seen = closed(
        conn(SSH_KEYONLY_PORT),
        key_file(path),
        &env,
        &Script::password(),
    )
    .await;
    assert_eq!(
        seen.password_prompts, 0,
        "key-only server: no password prompt"
    );
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::KeyRefused, "{reason:?}");
    assert!(reason.report().contains("publickey"), "{}", reason.report());
}

// ---------------------------------------------------------------- agent forwarding

/// Message types of the SSH agent protocol (draft-miller-ssh-agent).
mod agent_msg {
    pub const FAILURE: u8 = 5;
    pub const SUCCESS: u8 = 6;
    pub const REQUEST_IDENTITIES: u8 = 11;
    pub const IDENTITIES_ANSWER: u8 = 12;
    pub const REMOVE_ALL_IDENTITIES: u8 = 19;
    pub const EXTENSION: u8 = 27;
}

/// An SSH agent on a fresh named pipe holding `key` (listing only; it
/// cannot sign). Records the type byte of every request.
#[cfg(windows)]
fn fake_agent(key: PublicKey) -> (String, Arc<Mutex<Vec<u8>>>) {
    use tokio::net::windows::named_pipe::ServerOptions;
    let pipe = format!(r"\\.\pipe\rift-docker-agent-{}", uuid::Uuid::new_v4());
    let requests: Arc<Mutex<Vec<u8>>> = Arc::default();
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&pipe)
        .unwrap();
    let blob = key.to_bytes().unwrap();
    let comment = b"rift-test";
    // One key: its public blob and its comment, each with a length before it.
    let mut answer = vec![agent_msg::IDENTITIES_ANSWER, 0, 0, 0, 1];
    answer.extend_from_slice(&(blob.len() as u32).to_be_bytes());
    answer.extend_from_slice(&blob);
    answer.extend_from_slice(&(comment.len() as u32).to_be_bytes());
    answer.extend_from_slice(comment);
    let (name, seen) = (pipe.clone(), requests.clone());
    tokio::spawn(async move {
        while server.connect().await.is_ok() {
            let Ok(next) = ServerOptions::new().create(&name) else {
                return;
            };
            let mut io = std::mem::replace(&mut server, next);
            let (seen, answer) = (seen.clone(), answer.clone());
            tokio::spawn(async move {
                loop {
                    let mut len = [0u8; 4];
                    if io.read_exact(&mut len).await.is_err() {
                        return;
                    }
                    let mut body = vec![0; u32::from_be_bytes(len) as usize];
                    if body.is_empty() || io.read_exact(&mut body).await.is_err() {
                        return;
                    }
                    seen.lock().unwrap().push(body[0]);
                    let reply: &[u8] = match body[0] {
                        agent_msg::REQUEST_IDENTITIES => &answer,
                        agent_msg::EXTENSION => &[agent_msg::SUCCESS],
                        _ => &[agent_msg::FAILURE],
                    };
                    let mut out = (reply.len() as u32).to_be_bytes().to_vec();
                    out.extend_from_slice(reply);
                    if io.write_all(&out).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (pipe, requests)
}

/// On: `ssh-add -L` on the server lists the local agent's key, and only
/// listing/signing reach the agent (`ssh-add -D` is refused before it).
/// Off: the server has no agent at all.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_agent_forwarding() {
    let key = ed25519();
    let (pipe, requests) = fake_agent(key.public_key().clone());
    let env = env();
    let mut o = opts(&env);
    o.agent_pipe = Some(pipe);

    let mut c = conn(SSH_PORT);
    c.forward_agent = true;
    let session = connect(c, pw(), PTY, o.clone()).await;
    let live = logged_in(session, Script::password()).await;
    let listed = live.run("ssh-add -L").await;
    let want = key.public_key().to_openssh().unwrap();
    assert!(
        listed.contains(want.split_whitespace().nth(1).unwrap()),
        "{listed}"
    );
    let removed = live.h.exec("ssh-add -D".into()).await.unwrap();
    assert!(removed.is_err(), "ssh-add -D must fail: {removed:?}");
    assert!(
        !requests
            .lock()
            .unwrap()
            .contains(&agent_msg::REMOVE_ALL_IDENTITIES),
        "REMOVE_ALL reached the agent: {:?}",
        requests.lock().unwrap()
    );
    assert!(live.seen.forward_errors.is_empty(), "{:?}", live.seen);
    live.close().await;

    // Off (the default): no agent socket on the server.
    let session = connect(conn(SSH_PORT), pw(), PTY, o).await;
    let live = logged_in(session, Script::password()).await;
    let r = live.h.exec("ssh-add -L".into()).await.unwrap();
    assert!(
        matches!(&r, Err(crate::ssh::ExecError::Exit(2, _))),
        "agent must not be reachable: {r:?}"
    );
    let sock = live.run("echo \"[$SSH_AUTH_SOCK]\"").await;
    assert_eq!(sock.trim(), "[]");
    live.close().await;
}

// ---------------------------------------------------------------- jump host

/// Starts a session to `target` through the main server.
async fn through_jump_host(
    target: Connection,
    env: &Env,
) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
    let hop = Hop {
        conn: conn(SSH_PORT),
        login: pw(),
    };
    connect_via(vec![hop], target, pw(), PTY, opts(env)).await
}

/// The server that only the jump host reaches.
fn target() -> Connection {
    let mut c = conn(22);
    c.host = TARGET_HOST.into();
    c
}

/// Through the jump host to `target`, which only the jump host reaches.
/// Both host keys are asked (target under its own name); the session lands
/// on the target.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_jump_host() {
    let env = env();
    let session = through_jump_host(target(), &env).await;
    let live = logged_in(session, Script::password()).await;
    assert_eq!(
        live.seen.hops,
        [format!("127.0.0.1:{SSH_PORT}"), "target:22".into()]
    );
    assert_eq!(live.seen.host_key_prompts, 2);
    assert_eq!(live.seen.password_prompts, 2);
    assert_eq!(live.run("hostname").await.trim(), TARGET_HOST);
    let saved = std::fs::read_to_string(&env.known_hosts).unwrap();
    assert!(saved.lines().any(|l| l.starts_with("target ")), "{saved}");
    live.close().await;
}

/// The target's key changes (here: another key stored): blocked behind
/// the jump host, no password for the target.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_jump_host_target_key_mismatch_blocks() {
    let env = env();
    known_hosts::add(
        &env.known_hosts,
        "127.0.0.1",
        SSH_PORT,
        &host_key("sshd", "ed25519"),
    )
    .unwrap();
    known_hosts::add(&env.known_hosts, TARGET_HOST, 22, ed25519().public_key()).unwrap();
    let session = through_jump_host(target(), &env).await;
    let seen = ended(session, &Script::password()).await;
    assert_eq!(seen.blocked, 1);
    assert_eq!(seen.password_prompts, 1, "only the jump host's");
    assert_eq!(seen.closed.unwrap().kind, ErrorKind::HostKeyChanged);
}

/// A name the jump host cannot reach: a tunnel error naming both.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_jump_host_cannot_reach_the_target() {
    let env = env();
    let mut nowhere = target();
    nowhere.host = "nowhere.invalid".into();
    let session = through_jump_host(nowhere, &env).await;
    let seen = ended(session, &Script::password()).await;
    let reason = seen.closed.unwrap();
    assert_eq!(reason.kind, ErrorKind::JumpTunnel, "{reason:?}");
    assert!(reason.report().contains("nowhere.invalid"));
}

/// The target is not reachable directly (internal network).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_target_needs_the_jump_host() {
    let env = env();
    let seen = closed(target(), pw(), &env, &Script::password()).await;
    assert!(!seen.connected);
    assert_eq!(seen.password_prompts, 0);
}

// ---------------------------------------------------------------- forwards

/// Sends `msg` to an echo service and expects it back.
async fn round_trip(s: &mut TcpStream, msg: &[u8]) {
    s.write_all(msg).await.unwrap();
    let mut back = vec![0; msg.len()];
    timeout(Duration::from_secs(10), s.read_exact(&mut back))
        .await
        .expect("echo timed out")
        .unwrap();
    assert_eq!(back, msg);
}

/// First bytes a service sends (an SSH banner).
async fn banner(s: &mut TcpStream) -> String {
    let mut buf = vec![0; 64];
    let n = timeout(Duration::from_secs(10), s.read(&mut buf))
        .await
        .expect("no banner")
        .unwrap();
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// The parts of SOCKS 5 (RFC 1928) the forward test needs.
mod socks5 {
    pub const VERSION: u8 = 5;
    pub const NO_AUTH: u8 = 0;
    pub const CONNECT: u8 = 1;
    pub const IPV4: u8 = 1;
    pub const DOMAIN: u8 = 3;
    pub const SUCCEEDED: u8 = 0;
}

/// Asks the SOCKS proxy on `port` for a connection to `addr` (written as
/// `atyp` says) and `to`. Returns the stream and the proxy's reply code.
async fn socks_connect(port: u16, atyp: u8, addr: &[u8], to: u16) -> (TcpStream, u8) {
    use socks5::{CONNECT, NO_AUTH, VERSION};
    let mut s = dial(port).await;
    // One login method on offer: none.
    s.write_all(&[VERSION, 1, NO_AUTH]).await.unwrap();
    let mut choice = [0; 2];
    s.read_exact(&mut choice).await.unwrap();
    assert_eq!(choice, [VERSION, NO_AUTH]);
    let mut req = vec![VERSION, CONNECT, 0, atyp];
    req.extend_from_slice(addr);
    req.extend_from_slice(&to.to_be_bytes());
    s.write_all(&req).await.unwrap();
    // Version, code, reserved, then an IPv4 address and port.
    let mut reply = [0; 10];
    timeout(Duration::from_secs(10), s.read_exact(&mut reply))
        .await
        .unwrap()
        .unwrap();
    (s, reply[1])
}

/// Plain TCP echo service on this PC (target of the -R test).
async fn local_echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = sock.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

/// -L, -R and -D on one session, bytes moved through each.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_port_forwards() {
    let env = env();
    let (local, to_target, socks) = (free_port(), free_port(), free_port());
    let echo_here = local_echo().await;
    // Remote port in the container: random, outside the ones in use.
    let remote = 20000 + (rand::random::<u16>() % 10000);
    let mut c = conn(SSH_PORT);
    c.forwards = vec![
        Forward {
            bind_port: local,
            host: "127.0.0.1".into(),
            port: ECHO_PORT,
            ..Forward::default()
        },
        Forward {
            bind_port: to_target,
            host: TARGET_HOST.into(),
            port: 22,
            ..Forward::default()
        },
        Forward {
            kind: ForwardKind::Dynamic,
            bind_port: socks,
            ..Forward::default()
        },
        Forward {
            kind: ForwardKind::Remote,
            bind_port: remote,
            host: "127.0.0.1".into(),
            port: echo_here,
            ..Forward::default()
        },
    ];
    let mut live = login(c, pw(), &env, Script::password()).await;

    // -L to the echo service inside the server, two connections at once.
    let mut a = dial(local).await;
    let mut b = dial(local).await;
    round_trip(&mut a, b"through -L").await;
    round_trip(&mut b, &vec![0xA5; 300_000]).await;
    round_trip(&mut a, b"still there").await;
    // -L to a name only the server resolves.
    let mut t = dial(to_target).await;
    assert!(banner(&mut t).await.starts_with("SSH-2.0-OpenSSH"));

    // -D: by address and by name; a closed port is refused.
    let (mut s, code) = socks_connect(socks, socks5::IPV4, &[127, 0, 0, 1], ECHO_PORT).await;
    assert_eq!(code, socks5::SUCCEEDED);
    round_trip(&mut s, b"through -D").await;
    let mut name = vec![TARGET_HOST.len() as u8];
    name.extend_from_slice(TARGET_HOST.as_bytes());
    let (mut s, code) = socks_connect(socks, socks5::DOMAIN, &name, 22).await;
    assert_eq!(code, socks5::SUCCEEDED);
    assert!(banner(&mut s).await.starts_with("SSH-2.0-OpenSSH"));
    let (_, code) = socks_connect(socks, socks5::IPV4, &[127, 0, 0, 1], 1).await;
    assert_ne!(code, socks5::SUCCEEDED);

    // -R: the server listens on its loopback only and sends to this PC.
    let mut listening = String::new();
    for _ in 0..50 {
        listening = live.run("netstat -ltn").await;
        if listening.contains(&format!(":{remote} ")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let ours: Vec<&str> = listening
        .lines()
        .filter(|l| l.contains(&format!(":{remote} ")))
        .collect();
    assert!(!ours.is_empty(), "{listening}");
    assert!(
        ours.iter()
            .all(|l| l.contains("127.0.0.1:") || l.contains("::1:")),
        "remote forward must stay on loopback: {ours:?}"
    );
    let back = live
        .run(&format!(
            "printf through-R | socat -t 5 - TCP:127.0.0.1:{remote}"
        ))
        .await;
    assert_eq!(back, "through-R");

    assert!(live.seen.forward_errors.is_empty(), "{:?}", live.seen);
    // The shell still works next to all of it.
    live.h.write(b"echo shell-$((1+1))\n".to_vec());
    live.until(|s| s.output().contains("shell-2")).await;
    live.close().await;

    // Everything stops with the session.
    let deadline = Instant::now() + Duration::from_secs(5);
    while TcpStream::connect(("127.0.0.1", local)).await.is_ok() {
        assert!(Instant::now() < deadline, "listener still open");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A remote port that is taken on the server: reported, the session goes on.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_ssh_remote_forward_refused() {
    let env = env();
    let mut c = conn(SSH_PORT);
    c.forwards = vec![Forward {
        kind: ForwardKind::Remote,
        // Taken by the echo service.
        bind_port: ECHO_PORT,
        host: "127.0.0.1".into(),
        port: 9,
        ..Forward::default()
    }];
    let mut live = login(c, pw(), &env, Script::password()).await;
    live.until(|s| !s.forward_errors.is_empty()).await;
    assert_eq!(live.seen.forward_errors[0].kind, ErrorKind::Forward);
    assert_eq!(live.run("echo ok").await.trim(), "ok");
    live.close().await;
}
