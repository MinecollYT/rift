//! Key manager against real tools: keys Rift generates are checked with
//! OpenSSH's `ssh-keygen -y` and PuTTY's `puttygen`, installed with the
//! "copy to server" code and then used to log in; PPK files made by
//! puttygen are read and used the same way.

use russh::keys::ssh_key::PublicKey;

use crate::keymgr::copy_id::{self, Installed};
use crate::keymgr::{self, KeyKind, OutFormat};

use super::*;

const PASSPHRASE: &str = "pass phrase ✓";

/// Writes `bytes` to a fresh file in the `sshd` container; returns its path.
fn put(bytes: &[u8]) -> String {
    let path = unique("/tmp/key");
    let out = sh_as("sshd", "root", &format!("umask 077; cat > {path}"), bytes);
    assert!(out.ok, "{out:?}");
    path
}

/// `type base64` of an OpenSSH public key line (no comment).
fn bare(line: &str) -> String {
    line.split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

fn bare_key(key: &PublicKey) -> String {
    bare(&key.to_openssh().unwrap())
}

/// Key file login as `user`.
fn key_login(user: &str, path: std::path::PathBuf) -> Resolved {
    let mut r = key_file(path);
    r.login.username = user.into();
    r
}

/// Generated Ed25519 and RSA 4096: ssh-keygen reads both files (plain and
/// with passphrase) to the same public key; "copy to server" installs them
/// for a user without `.ssh` (SFTP) and once more (already there), the
/// shell fallback too; then the key logs in, the encrypted file with its
/// passphrase.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_keymgr_generated_keys_log_in() {
    let env = env();
    for kind in [KeyKind::Ed25519, KeyKind::Rsa4096] {
        let key = tokio::task::spawn_blocking(move || keymgr::generate(kind, "rift test key"))
            .await
            .unwrap()
            .unwrap();
        let want = bare_key(key.public_key());

        for pass in [None, Some(PASSPHRASE)] {
            let text = keymgr::encode_private(&key, OutFormat::OpenSsh, pass).unwrap();
            let f = put(text.as_bytes());
            let p = pass.unwrap_or("");
            let got = sh("sshd", &format!("ssh-keygen -y -P '{p}' -f {f}; rm -f {f}"));
            assert_eq!(bare(&got), want, "{kind:?} pass={pass:?}");
            if pass.is_some() {
                let f = put(text.as_bytes());
                let wrong = sh_as(
                    "sshd",
                    "root",
                    &format!("ssh-keygen -y -P nope -f {f}; r=$?; rm -f {f}; exit $r"),
                    &[],
                );
                assert!(!wrong.ok, "ssh-keygen must refuse the wrong passphrase");
            }
        }

        // Install for `other` (no ~/.ssh yet on a fresh container).
        {
            let _g = AUTHORIZED_KEYS.lock().await;
            let live = login(
                conn(SSH_PORT),
                pw_as("other"),
                &env,
                Script {
                    password: Some("other-pass"),
                    ..Script::trusting()
                },
            )
            .await;
            assert_eq!(
                copy_id::install(&live.h, key.public_key()).await,
                Ok(Installed::Added),
                "{kind:?}"
            );
            assert_eq!(
                copy_id::install(&live.h, key.public_key()).await,
                Ok(Installed::AlreadyThere)
            );
            live.close().await;
        }
        let modes = sh(
            "sshd",
            "stat -c '%a %U' /home/other/.ssh /home/other/.ssh/authorized_keys",
        );
        assert_eq!(modes, "700 other\n600 other\n");

        let plain = env.dir.path().join(format!("{kind:?}"));
        std::fs::write(
            &plain,
            keymgr::encode_private(&key, OutFormat::OpenSsh, None)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        let live = login(
            conn(SSH_PORT),
            key_login("other", plain),
            &env,
            Script::trusting(),
        )
        .await;
        assert_eq!(live.seen.password_prompts, 0, "{kind:?}");
        assert_eq!(live.run("id -un").await.trim(), "other");
        // Shell fallback (no SFTP) on the real shell: finds the key too.
        let out = live
            .h
            .exec_input(
                copy_id::FALLBACK_COMMAND.into(),
                copy_id::fallback_input(key.public_key()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            copy_id::fallback_result(&out),
            Ok(Installed::AlreadyThere),
            "{out}"
        );
        live.close().await;

        let locked = env.dir.path().join(format!("{kind:?}-locked"));
        std::fs::write(
            &locked,
            keymgr::encode_private(&key, OutFormat::OpenSsh, Some(PASSPHRASE))
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        let script = Script {
            passphrase: Some(PASSPHRASE),
            ..Script::trusting()
        };
        let live = login(conn(SSH_PORT), key_login("other", locked), &env, script).await;
        assert_eq!(live.seen.passphrase_prompts, 1);
        live.close().await;
    }
}

/// The shell fallback adds a key on the real shell (busybox sh) and keeps
/// the file's other lines.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_keymgr_shell_fallback_adds() {
    let env = env();
    let key = keymgr::generate(KeyKind::Ed25519, "fallback").unwrap();
    let _g = AUTHORIZED_KEYS.lock().await;
    let before = sh("sshd", &format!("cat /home/{USER}/.ssh/authorized_keys"));
    let live = login(conn(SSH_PORT), pw(), &env, Script::password()).await;
    let out = live
        .h
        .exec_input(
            copy_id::FALLBACK_COMMAND.into(),
            copy_id::fallback_input(key.public_key()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        copy_id::fallback_result(&out),
        Ok(Installed::Added),
        "{out}"
    );
    live.close().await;
    let after = sh("sshd", &format!("cat /home/{USER}/.ssh/authorized_keys"));
    assert!(after.starts_with(&before), "existing lines kept");
    assert!(after.contains(&bare_key(key.public_key())));
}

/// PPK both ways. Rift's PPK v3 (plain and Argon2id-encrypted): puttygen
/// reads it to the same key and converts it to an OpenSSH file that
/// ssh-keygen accepts. puttygen's own PPK v2 and v3 (Ed25519, RSA, with
/// and without passphrase): Rift reads them to puttygen's public key, and
/// the key logs in.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_keymgr_ppk_both_ways() {
    // Rift -> PuTTY.
    for kind in [KeyKind::Ed25519, KeyKind::Rsa3072] {
        let key = keymgr::generate(kind, "to putty").unwrap();
        let want = bare_key(key.public_key());
        for pass in [None, Some(PASSPHRASE)] {
            let ppk = keymgr::encode_private(&key, OutFormat::PpkV3, pass).unwrap();
            let f = put(ppk.as_bytes());
            let pf = put(pass.unwrap_or("").as_bytes());
            // puttygen keeps the passphrase on the exported OpenSSH file.
            let p = pass.unwrap_or("");
            let script = format!(
                "puttygen {f} --old-passphrase {pf} -O public-openssh -o {f}.pub \
                 && puttygen {f} --old-passphrase {pf} -O private-openssh -o {f}.ossh \
                 && cat {f}.pub && ssh-keygen -y -P '{p}' -f {f}.ossh; r=$?; rm -f {f} {f}.pub {f}.ossh {pf}; exit $r"
            );
            let out = sh_as("sshd", "root", &script, &[]);
            assert!(out.ok, "{kind:?} pass={pass:?}: {out:?}");
            let lines: Vec<&str> = out.stdout.lines().collect();
            assert_eq!(bare(lines[0]), want, "puttygen public, {kind:?}");
            assert_eq!(
                bare(lines[1]),
                want,
                "ssh-keygen of puttygen's export, {kind:?}"
            );
        }
    }

    // PuTTY -> Rift, then log in with it.
    let env = env();
    for (kind, version, pass) in [
        ("ed25519", 3, None),
        ("ed25519", 2, Some(PASSPHRASE)),
        ("rsa", 3, Some(PASSPHRASE)),
        ("rsa", 2, None),
    ] {
        let name = unique("/tmp/pg");
        let pf = put(pass.unwrap_or("").as_bytes());
        let bits = if kind == "rsa" { "-b 2048" } else { "" };
        let script = format!(
            "puttygen -q -t {kind} {bits} -C putty-made --new-passphrase {pf} \
             --ppk-param version={version} -o {name}.ppk \
             && puttygen {name}.ppk --old-passphrase {pf} -O public-openssh -o {name}.pub \
             && cat {name}.pub && echo ---- && cat {name}.ppk; r=$?; rm -f {name}.ppk {name}.pub {pf}; exit $r"
        );
        let out = sh_as("sshd", "root", &script, &[]);
        assert!(out.ok, "{kind} v{version}: {out:?}");
        let (public, ppk) = out.stdout.split_once("----\n").unwrap();
        assert_eq!(
            keymgr::detect(ppk).map(|f| f.label()),
            Some(if version == 3 {
                "PuTTY PPK v3"
            } else {
                "PuTTY PPK v2"
            })
        );
        assert_eq!(keymgr::is_encrypted(ppk), pass.is_some());
        if pass.is_some() {
            assert_eq!(
                keymgr::load_private(ppk, Some("wrong")).unwrap_err(),
                keymgr::LoadError::WrongPassphrase
            );
        }
        let key =
            keymgr::load_private(ppk, pass).unwrap_or_else(|e| panic!("{kind} v{version}: {e}"));
        assert_eq!(
            bare_key(key.public_key()),
            bare(public),
            "{kind} v{version}"
        );
        authorize("sshd", public).await;
        let path = env.dir.path().join(format!("{kind}-v{version}"));
        std::fs::write(
            &path,
            keymgr::encode_private(&key, OutFormat::OpenSsh, None)
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        let live = login(conn(SSH_PORT), key_file(path), &env, Script::trusting()).await;
        assert_eq!(live.seen.password_prompts, 0, "{kind} v{version}");
        live.close().await;
    }
}
