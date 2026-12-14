//! SFTP against OpenSSH's internal-sftp, on an SFTP-only connection (no
//! shell) and as a channel next to a terminal session.

use crate::model::Protocol;
use crate::transfer::perms::PermState;
use crate::transfer::remote::{AttrChange, Remote};
use crate::transfer::{self, Cancel, EntryKind, FileTransfer as _, TransferError, sftp};

use super::*;

/// An SFTP connection's session and a fresh folder in tester's home.
async fn sftp_session(env: &Env) -> (Live, Remote, String) {
    let mut c = conn(SSH_PORT);
    c.protocol = Protocol::Sftp;
    let live = login(c, pw(), env, Script::password()).await;
    let mut r = Remote::Sftp(sftp::open(&live.h).await.unwrap());
    let home = r.home().await.unwrap();
    assert_eq!(home, format!("/home/{USER}"));
    let dir = format!("{home}/{}", unique("sftp"));
    r.mkdir(&dir).await.unwrap();
    (live, r, dir)
}

fn names(list: &[transfer::Entry]) -> Vec<String> {
    let mut n: Vec<String> = list.iter().map(|e| e.name.clone()).collect();
    n.sort();
    n
}

/// Upload (also over an existing file), list, stat, download, rename,
/// delete, folders; unicode names both ways.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_sftp_file_operations() {
    let env = env();
    let (live, mut r, dir) = sftp_session(&env).await;
    let local = tempfile::tempdir().unwrap();
    let cancel = Cancel::default();
    let name = "Grüße 日本語 🦀 (1).bin";
    let src = local.path().join(name);
    let payload: Vec<u8> = (0..1_500_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &payload).unwrap();

    let remote = transfer::upload(&mut r, &src, &dir, &cancel, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(remote, format!("{dir}/{name}"));
    // The server sees the name as UTF-8, byte for byte.
    let on_server = sh("sshd", &format!("ls '{dir}' && cksum < '{dir}/{name}'"));
    assert!(on_server.contains(name), "{on_server}");
    let down = tempfile::tempdir().unwrap();
    let got = transfer::download(&mut r, &remote, down.path(), &cancel, &mut |_, _| {})
        .await
        .unwrap();
    assert!(
        std::fs::read(&got).unwrap() == payload,
        "1.5 MB came back changed"
    );
    std::fs::remove_file(&got).unwrap();
    // Again over the existing file (OpenSSH refuses a plain rename onto it).
    std::fs::write(&src, b"second version").unwrap();
    transfer::upload(&mut r, &src, &dir, &cancel, &mut |_, _| {})
        .await
        .unwrap();
    let e = r.stat(&remote).await.unwrap();
    assert_eq!((e.kind, e.size), (EntryKind::File, 14));
    assert_eq!(e.perms, Some(0o644), "umask 022 on the server");

    let list = r.list(&dir).await.unwrap();
    assert_eq!(names(&list), [name]);
    assert!(!list.iter().any(|e| e.name.ends_with(".rift-part")));

    let got = transfer::download(&mut r, &remote, down.path(), &cancel, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(got.file_name().unwrap().to_str().unwrap(), name);
    assert_eq!(std::fs::read(&got).unwrap(), b"second version");

    let renamed = format!("{dir}/renamed ✓.txt");
    r.rename(&remote, &renamed).await.unwrap();
    assert_eq!(names(&r.list(&dir).await.unwrap()), ["renamed ✓.txt"]);
    // Rename onto a missing folder: the server's error, cleaned.
    let err = r
        .rename(&renamed, &format!("{dir}/no/such"))
        .await
        .unwrap_err();
    assert!(matches!(err, TransferError::Remote(_)), "{err:?}");

    r.mkdir(&format!("{dir}/sub")).await.unwrap();
    assert!(r.mkdir(&format!("{dir}/sub")).await.is_err(), "exists");
    r.remove_file(&renamed).await.unwrap();
    r.remove_dir(&format!("{dir}/sub")).await.unwrap();
    assert!(r.list(&dir).await.unwrap().is_empty());

    // Paths with line breaks never reach the server.
    assert!(matches!(
        r.stat(&format!("{dir}/a\nb")).await,
        Err(TransferError::BadRemotePath(_))
    ));
    // Missing file: the server's error.
    assert!(matches!(
        r.stat(&format!("{dir}/missing")).await,
        Err(TransferError::Remote(_))
    ));
    r.remove_tree(&dir).await.unwrap();
    r.close().await;
    live.close().await;
}

/// chmod through the permissions dialog's path; chown to root as a normal
/// user is the server's "permission denied", nothing changes.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_sftp_chmod_and_chown() {
    let env = env();
    let (live, mut r, dir) = sftp_session(&env).await;
    let file = format!("{dir}/script.sh");
    sh_as("sshd", USER, &format!("echo hi > '{file}'"), &[]);
    let listed = r.stat(&file).await.unwrap();
    assert_eq!(listed.perms, Some(0o644));

    let change = AttrChange {
        perms: Some(PermState::exact(0o750)),
        ..Default::default()
    };
    let done = r.apply_attrs(&file, &listed, &change).await.unwrap();
    assert_eq!(done.changed, 1);
    assert_eq!(sh("sshd", &format!("stat -c %a '{file}'")).trim(), "750");

    // Folder, recursively: files and folders inside too.
    sh_as(
        "sshd",
        USER,
        &format!("mkdir -p '{dir}/t/u' && touch '{dir}/t/u/f'"),
        &[],
    );
    let t = format!("{dir}/t");
    let listed = r.stat(&t).await.unwrap();
    let change = AttrChange {
        perms: Some(PermState::exact(0o700)),
        recurse: Some(Default::default()),
        ..Default::default()
    };
    let done = r.apply_attrs(&t, &listed, &change).await.unwrap();
    assert!(done.changed >= 2, "{done:?}");
    assert_eq!(sh("sshd", &format!("stat -c %a '{t}'")).trim(), "700");

    // chown to root: refused by the server.
    let listed = r.stat(&file).await.unwrap();
    let to_root = AttrChange {
        uid: Some(0),
        gid: Some(0),
        ..Default::default()
    };
    let err = r.apply_attrs(&file, &listed, &to_root).await.unwrap_err();
    let TransferError::Remote(msg) = &err else {
        panic!("expected the server's error, got {err:?}");
    };
    assert!(msg.to_lowercase().contains("permission"), "{msg}");
    assert_eq!(
        sh("sshd", &format!("stat -c %U '{file}'")).trim(),
        USER,
        "owner unchanged"
    );
    // A root-owned file elsewhere: chmod refused too.
    let theirs = "/srv/rootonly/owned-by-root.txt";
    let listed = r.stat(theirs).await.unwrap();
    let change = AttrChange {
        perms: Some(PermState::exact(0o666)),
        ..Default::default()
    };
    assert!(matches!(
        r.apply_attrs(theirs, &listed, &change).await,
        Err(TransferError::Remote(_))
    ));

    // Names for the owner column come from /etc/passwd over SFTP.
    let acc = crate::transfer::remote::load_accounts(&mut r, Some(&live.h)).await;
    assert_eq!(acc.user_name(listed.uid.unwrap()), Some("root"));
    assert!(acc.user_name(1000).is_some());

    r.remove_tree(&dir).await.unwrap();
    r.close().await;
    live.close().await;
}

/// Links are shown as links; deleting one never deletes what it points
/// to (file or folder); permissions are never changed through a link.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_sftp_symlinks() {
    let env = env();
    let (live, mut r, dir) = sftp_session(&env).await;
    sh_as(
        "sshd",
        USER,
        &format!(
            "cd '{dir}' && mkdir real && echo keep > real/f && echo keep > file \
             && ln -s real link-dir && ln -s file link-file && ln -s /nowhere dangling \
             && chmod 600 file"
        ),
        &[],
    );
    let list = r.list(&dir).await.unwrap();
    let kind = |n: &str| list.iter().find(|e| e.name == n).unwrap().kind;
    assert_eq!(kind("link-dir"), EntryKind::Symlink);
    assert_eq!(kind("link-file"), EntryKind::Symlink);
    assert_eq!(kind("dangling"), EntryKind::Symlink);
    assert_eq!(kind("real"), EntryKind::Dir);

    // chmod on a link: left alone, the target keeps its mode.
    let link = list.iter().find(|e| e.name == "link-file").unwrap().clone();
    let change = AttrChange {
        perms: Some(PermState::exact(0o777)),
        ..Default::default()
    };
    let done = r
        .apply_attrs(&format!("{dir}/link-file"), &link, &change)
        .await
        .unwrap();
    assert_eq!(done.changed, 0);
    assert_eq!(
        sh("sshd", &format!("stat -c %a '{dir}/file'")).trim(),
        "600"
    );

    // Downloading through a link gives the target's content.
    let down = tempfile::tempdir().unwrap();
    let got = transfer::download(
        &mut r,
        &format!("{dir}/link-file"),
        down.path(),
        &Cancel::default(),
        &mut |_, _| {},
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(got).unwrap(), b"keep\n");

    for l in ["link-dir", "link-file", "dangling"] {
        r.remove_tree(&format!("{dir}/{l}")).await.unwrap();
    }
    assert_eq!(names(&r.list(&dir).await.unwrap()), ["file", "real"]);
    assert_eq!(
        sh("sshd", &format!("cat '{dir}/real/f' '{dir}/file'")),
        "keep\nkeep\n"
    );
    // A folder holding a link to outside: the link goes, the outside stays.
    sh_as(
        "sshd",
        USER,
        &format!("mkdir '{dir}/box' && ln -s '{dir}/real' '{dir}/box/out'"),
        &[],
    );
    r.remove_tree(&format!("{dir}/box")).await.unwrap();
    assert_eq!(sh("sshd", &format!("cat '{dir}/real/f'")), "keep\n");

    r.remove_tree(&dir).await.unwrap();
    r.close().await;
    live.close().await;
}

/// SFTP as a channel of a terminal session: both work side by side.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_sftp_next_to_the_shell() {
    let env = env();
    let mut live = login(conn(SSH_PORT), pw(), &env, Script::password()).await;
    let mut s = sftp::open(&live.h).await.unwrap();
    let home = s.home().await.unwrap();
    assert!(s.list(&home).await.is_ok());
    live.h.write(b"echo side-by-side\n".to_vec());
    let script = live.script.clone();
    pump(&mut live.rx, &script, &mut live.seen, |s| {
        s.output().contains("side-by-side\r\n")
    })
    .await;
    s.close().await;
    live.close().await;
}
