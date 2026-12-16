//! Throughput benchmark against a real server, through the app's own code
//! path (`ssh::session::connect` -> `SessionHandle::sftp` -> `sftp::open`,
//! `ftp::connect`, then `download_to` / `upload_to` / `list`).
//!
//! Ignored by default; only for measuring on a test server, e.g.
//!
//! ```text
//! $env:RIFT_BENCH_HOST="127.0.0.1"; $env:RIFT_BENCH_PORT="2222"
//! $env:RIFT_BENCH_USER="bench"; $env:RIFT_BENCH_PASS="benchpw"
//! $env:RIFT_BENCH_FILE="/home/bench/big.bin"; $env:RIFT_BENCH_DIR="/home/bench/many"
//! cargo test --release bench_sftp -- --ignored --nocapture
//! ```
//!
//! `RIFT_BENCH_FTP_PORT` adds a plain FTP run (same user and password;
//! `RIFT_BENCH_FTP_FILE` / `RIFT_BENCH_FTP_DIR` when its root differs).
//! The host key is trusted on first use into a throwaway known_hosts file.

use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use super::ftp::{self, FtpTarget, Security};
use super::remote::Remote;
use super::{Cancel, FileTransfer, download_to, upload_to};
use crate::credentials::Resolved;
use crate::model::{Connection, Login, PinMode};
use crate::ssh::session::{ConnectOptions, SessionEvent, connect};

/// An environment variable; an empty one counts as not set.
fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Throughput in MiB/s.
fn mbps(bytes: u64, took: Duration) -> f64 {
    bytes as f64 / took.as_secs_f64() / (1024.0 * 1024.0)
}

/// Download, upload and listing on `r`; prints one line each.
async fn run(label: &str, r: &mut Remote, file: &str, dir: Option<String>) {
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("big.bin");
    let cancel = Cancel::default();
    let mut nop = |_, _| {};

    let t = Instant::now();
    download_to(r, file, &local, &cancel, &mut nop)
        .await
        .unwrap();
    let took = t.elapsed();
    let size = std::fs::metadata(&local).unwrap().len();
    println!(
        "{label} download {} MiB: {:.2} s, {:.1} MiB/s",
        size >> 20,
        took.as_secs_f64(),
        mbps(size, took)
    );

    let up = format!("{file}.up");
    let t = Instant::now();
    upload_to(r, &local, &up, &cancel, &mut nop).await.unwrap();
    let took = t.elapsed();
    println!(
        "{label} upload   {} MiB: {:.2} s, {:.1} MiB/s",
        size >> 20,
        took.as_secs_f64(),
        mbps(size, took)
    );
    let back = r.stat(&up).await.unwrap();
    assert_eq!(back.size, size, "uploaded size differs");
    r.remove_file(&up).await.unwrap();

    if let Some(dir) = dir {
        let t = Instant::now();
        let n = r.list(&dir).await.unwrap().len();
        println!(
            "{label} list {n} entries: {:.0} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a test server, see the module docs"]
async fn bench_sftp() {
    let host = var("RIFT_BENCH_HOST").expect("RIFT_BENCH_HOST");
    let port: u16 = var("RIFT_BENCH_PORT").map_or(22, |p| p.parse().unwrap());
    let user = var("RIFT_BENCH_USER").expect("RIFT_BENCH_USER");
    let pass = var("RIFT_BENCH_PASS").expect("RIFT_BENCH_PASS");
    let kh = tempfile::tempdir().unwrap();
    let opts = ConnectOptions {
        connect_timeout: Duration::from_secs(10),
        known_hosts: kh.path().join("known_hosts"),
        remember_unlocked_keys: false,
        allow_network_key_paths: false,
        agent_pipe: None,
    };
    let conn = Connection {
        host: host.clone(),
        port,
        keepalive_secs: 0,
        ..Default::default()
    };
    let login = Resolved {
        owner: uuid::Uuid::new_v4(),
        login: Login {
            username: user,
            ..Login::default()
        },
    };
    let (h, mut rx) = connect(conn, login, (80, 24), opts).await;
    // Answer the prompts, then keep draining events like the UI does.
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let mut ready = Some(ready_tx);
        while let Some(ev) = rx.recv().await {
            match ev {
                SessionEvent::HostKey { reply, .. } => {
                    let _ = reply.send(true);
                }
                SessionEvent::NeedPassword { reply, .. } => {
                    let _ = reply.send(Some(Zeroizing::new(pass.clone())));
                }
                SessionEvent::Connected => {
                    if let Some(tx) = ready.take() {
                        let _ = tx.send(());
                    }
                }
                SessionEvent::Closed { reason } => panic!("closed: {}", reason.headline),
                _ => {}
            }
        }
    });
    ready_rx.await.unwrap();
    let mut r = Remote::Sftp(super::sftp::open(&h).await.unwrap());
    let file = var("RIFT_BENCH_FILE").expect("RIFT_BENCH_FILE");
    run("sftp", &mut r, &file, var("RIFT_BENCH_DIR")).await;

    if let Some(ftp_port) = var("RIFT_BENCH_FTP_PORT") {
        let target = FtpTarget {
            host,
            port: ftp_port.parse().unwrap(),
            security: Security::None,
            username: var("RIFT_BENCH_USER").unwrap(),
            tls_pin: None,
            pin_mode: PinMode::default(),
            timeout: Duration::from_secs(10),
            roots: super::tls::default_roots(),
        };
        let pass = Zeroizing::new(var("RIFT_BENCH_PASS").unwrap());
        let mut f = Remote::Ftp(ftp::connect(&target, &pass).await.unwrap());
        // FTP servers usually chroot: own paths.
        let file = var("RIFT_BENCH_FTP_FILE").unwrap_or(file);
        run("ftp ", &mut f, &file, var("RIFT_BENCH_FTP_DIR")).await;
    }
    h.close();
}
