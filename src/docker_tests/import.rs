//! An imported `~/.ssh/config` with `ProxyJump` and `LocalForward` works
//! end to end: the saved connections it produces log in through the jump
//! host and the forward moves bytes.

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::model::Profile;
use crate::ssh::session::{Hop, connect_via};

use super::*;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_import_ssh_config_jump_and_forward() {
    let home = tempfile::tempdir().unwrap();
    let local = free_port();
    let cfg = format!(
        "Host bastion\n  HostName 127.0.0.1\n  Port {SSH_PORT}\n  User {USER}\n\n\
         Host inner\n  HostName {TARGET_HOST}\n  User {USER}\n  ProxyJump bastion\n  \
         LocalForward {local} 127.0.0.1:{ECHO_PORT}\n"
    );
    let path = home.path().join("config");
    std::fs::write(&path, cfg).unwrap();
    let preview = crate::import::ssh_config(&path, home.path()).unwrap();
    assert!(preview.skipped.is_empty(), "{:?}", preview.skipped);
    let mut profile = Profile::default();
    assert_eq!(crate::import::apply(&mut profile, &preview, 0, true), 2);

    let inner = profile
        .connections
        .iter()
        .find(|c| c.name == "inner")
        .unwrap()
        .clone();
    assert_eq!((inner.host.as_str(), inner.port), (TARGET_HOST, 22));
    assert_eq!(inner.forwards.len(), 1);
    let hops: Vec<Hop> = crate::model::jump_chain(&inner, &profile.connections)
        .unwrap()
        .into_iter()
        .map(|c| Hop {
            conn: c.clone(),
            login: crate::credentials::resolve(c, &profile.identities),
        })
        .collect();
    assert_eq!(hops.len(), 1);
    assert_eq!(hops[0].conn.port, SSH_PORT);
    let login = crate::credentials::resolve(&inner, &profile.identities);
    assert_eq!(login.login.username, USER);

    let env = env();
    let session = connect_via(hops, inner, login, PTY, opts(&env)).await;
    let live = logged_in(session, Script::password()).await;
    assert_eq!(live.run("hostname").await.trim(), TARGET_HOST);

    let mut s = dial(local).await;
    s.write_all(b"imported forward").await.unwrap();
    let mut back = [0u8; 16];
    tokio::time::timeout(Duration::from_secs(10), s.read_exact(&mut back))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&back, b"imported forward");
    assert!(live.seen.forward_errors.is_empty(), "{:?}", live.seen);
    live.close().await;
}
