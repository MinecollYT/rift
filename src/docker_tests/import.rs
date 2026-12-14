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
    let local = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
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
    let (h, mut rx) = connect_via(hops, inner, login, (80, 24), opts(&env)).await;
    let script = Script::password();
    let mut seen = Seen::default();
    pump(&mut rx, &script, &mut seen, |s| s.connected).await;
    assert!(seen.connected, "{seen:?}");
    assert_eq!(
        h.exec("hostname".into()).await.unwrap().unwrap().trim(),
        TARGET_HOST
    );

    let mut s = None;
    for _ in 0..100 {
        if let Ok(c) = tokio::net::TcpStream::connect(("127.0.0.1", local)).await {
            s = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut s = s.expect("LocalForward did not listen");
    s.write_all(b"imported forward").await.unwrap();
    let mut back = [0u8; 16];
    tokio::time::timeout(Duration::from_secs(10), s.read_exact(&mut back))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&back, b"imported forward");
    assert!(seen.forward_errors.is_empty(), "{seen:?}");
    h.close();
    pump(&mut rx, &script, &mut seen, |_| false).await;
}
