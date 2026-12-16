//! Key manager tests. PPK vectors in `testdata/keys/ppk` were made with
//! PuTTYgen (see THIRD_PARTY.md); fingerprints and randomart below are
//! what Windows' `ssh-keygen -l` prints for them.

use super::copy_id::{self, Installed};
use super::inventory::{self, FileKind};
use super::*;

/// A key file from `testdata/keys/ppk` as text.
macro_rules! vector {
    ($name:literal) => {
        include_str!(concat!("../../testdata/keys/ppk/", $name))
    };
}

const ED_OPENSSH: &str = vector!("id_ed25519");
const ED_PUB: &str = vector!("id_ed25519.pub");
const ED_PPK: &str = vector!("id_ed25519.ppk");
const ED_PPK_ENC: &str = vector!("id_ed25519_enc.ppk");
const EC_OPENSSH: &str = vector!("id_ecdsa_p256");
const EC_PPK: &str = vector!("id_ecdsa_p256.ppk");
const EC_PPK_ENC: &str = vector!("id_ecdsa_p256_enc.ppk");
const RSA_OPENSSH: &str = vector!("id_rsa_3072");
const RSA_PPK: &str = vector!("id_rsa_3072.ppk");
const RSA_PPK_ENC: &str = vector!("id_rsa_3072_enc.ppk");
const RSA_PPK2: &str = vector!("id_rsa_3072.ppk2");
const RSA_PPK2_ENC: &str = vector!("id_rsa_3072_enc.ppk2");
const PEM_RSA: &str = include_str!("../../testdata/keys/rsa_pkcs1.pem");
const ED_ENC_OPENSSH: &str = include_str!("../../testdata/keys/ed25519_encrypted");

/// `s` without surrounding blanks and with LF line ends, since git may check
/// the vectors out with CRLF.
fn lf(s: &str) -> String {
    s.replace("\r\n", "\n").trim().to_string()
}

/// Asserts that both halves of two keys are equal; comments may differ.
fn same_key(a: &PrivateKey, b: &PrivateKey) {
    assert_eq!(a.key_data(), b.key_data());
    assert_eq!(a.public_key().key_data(), b.public_key().key_data());
}

#[test]
fn detects_formats_and_encryption() {
    assert_eq!(detect(ED_OPENSSH), Some(PrivateFormat::OpenSsh));
    assert_eq!(detect(ED_PPK), Some(PrivateFormat::PpkV3));
    assert_eq!(detect(RSA_PPK2), Some(PrivateFormat::PpkV2));
    assert_eq!(detect(PEM_RSA), Some(PrivateFormat::Pem));
    assert_eq!(detect(ED_PUB), None);
    assert!(!is_encrypted(ED_PPK) && is_encrypted(ED_PPK_ENC));
    assert!(is_encrypted(RSA_PPK2_ENC) && !is_encrypted(RSA_PPK2));
    assert!(is_encrypted(ED_ENC_OPENSSH) && !is_encrypted(ED_OPENSSH));
}

#[test]
fn puttygen_ppk_v2_and_v3_read_to_the_openssh_key() {
    let cases = [
        (ED_OPENSSH, ED_PPK, ED_PPK_ENC),
        (EC_OPENSSH, EC_PPK, EC_PPK_ENC),
        (RSA_OPENSSH, RSA_PPK, RSA_PPK_ENC),
        (RSA_OPENSSH, RSA_PPK2, RSA_PPK2_ENC),
    ];
    for (openssh, plain, enc) in cases {
        let want = load_private(openssh, None).unwrap();
        same_key(&load_private(plain, None).unwrap(), &want);
        same_key(&load_private(enc, Some("123")).unwrap(), &want);
        assert_eq!(
            load_private(enc, None).unwrap_err(),
            LoadError::NeedPassphrase
        );
        assert_eq!(
            load_private(enc, Some("wrong")).unwrap_err(),
            LoadError::WrongPassphrase
        );
        assert_eq!(
            load_private(plain, None).unwrap().comment().as_str_lossy(),
            "user@example.com"
        );
    }
}

#[test]
fn ppk_v3_writer_matches_puttygen_byte_for_byte() {
    // Unencrypted v3 has no random parts: same key + comment, same file.
    for (openssh, ppk) in [
        (ED_OPENSSH, ED_PPK),
        (EC_OPENSSH, EC_PPK),
        (RSA_OPENSSH, RSA_PPK),
    ] {
        let key = load_private(openssh, None).unwrap();
        let ours = encode_private(&key, OutFormat::PpkV3, None).unwrap();
        assert_eq!(lf(&ours), lf(ppk));
    }
}

#[test]
fn ppk_v3_encrypted_round_trip_and_kdf_layout() {
    let key = load_private(ED_OPENSSH, None).unwrap();
    let text = ppk::encode_v3_for_test(&key, Some("pass phrase"), [7u8; 16]).unwrap();
    assert!(text.contains("Encryption: aes256-cbc\n"));
    assert!(text.contains("Key-Derivation: Argon2id\n"));
    assert!(text.contains(&format!("Argon2-Salt: {}\n", "07".repeat(16))));
    // ssh-key's independent reader verifies the MAC and decrypts.
    same_key(&load_private(&text, Some("pass phrase")).unwrap(), &key);
    assert_eq!(
        load_private(&text, Some("pass phrasE")).unwrap_err(),
        LoadError::WrongPassphrase
    );
    // Tampering with the comment breaks the MAC.
    let bad = text.replace("Comment: user@example.com", "Comment: evil");
    assert!(load_private(&bad, Some("pass phrase")).is_err());
    // The public part is readable without the passphrase.
    let (public, encrypted) = ppk::read_public(&text).unwrap();
    assert!(encrypted);
    assert_eq!(public.key_data(), key.public_key().key_data());
    assert_eq!(public.comment().as_str_lossy(), "user@example.com");
}

#[test]
fn generate_save_load_round_trip_every_kind() {
    for kind in KeyKind::ALL {
        // RSA generation is slow even optimized; one size is enough here.
        if matches!(kind, KeyKind::Rsa3072 | KeyKind::Rsa4096) {
            continue;
        }
        let key = generate(kind, "me@rift\n").unwrap();
        assert_eq!(key.comment().as_str_lossy(), "me@rift");
        let i = info(key.public_key());
        let want_bits = match kind {
            KeyKind::Ed25519 | KeyKind::EcdsaP256 => 256,
            KeyKind::EcdsaP384 => 384,
            KeyKind::EcdsaP521 => 521,
            _ => 2048,
        };
        assert_eq!(i.bits, want_bits, "{kind:?}");
        for format in [OutFormat::OpenSsh, OutFormat::PpkV3] {
            let plain = encode_private(&key, format, None).unwrap();
            same_key(&load_private(&plain, None).unwrap(), &key);
            let enc = encode_private(&key, format, Some("secret")).unwrap();
            assert!(is_encrypted(&enc), "{kind:?} {format:?}");
            assert_eq!(
                load_private(&enc, None).unwrap_err(),
                LoadError::NeedPassphrase
            );
            let back = load_private(&enc, Some("secret")).unwrap();
            same_key(&back, &key);
            assert_eq!(back.comment().as_str_lossy(), "me@rift");
        }
    }
}

#[test]
fn rsa_sizes_are_right() {
    let key = generate(KeyKind::Rsa3072, "").unwrap();
    assert_eq!(info(key.public_key()).bits, 3072);
    assert!(KeyKind::Rsa2048.is_weak() && !KeyKind::Rsa3072.is_weak());
}

#[test]
fn pem_and_encrypted_openssh_convert_to_openssh_and_ppk() {
    let pem = load_private(PEM_RSA, None).unwrap();
    let openssh = encode_private(&pem, OutFormat::OpenSsh, None).unwrap();
    assert_eq!(detect(&openssh), Some(PrivateFormat::OpenSsh));
    same_key(&load_private(&openssh, None).unwrap(), &pem);

    assert_eq!(
        load_private(ED_ENC_OPENSSH, None).unwrap_err(),
        LoadError::NeedPassphrase
    );
    assert_eq!(
        load_private(ED_ENC_OPENSSH, Some("nope")).unwrap_err(),
        LoadError::WrongPassphrase
    );
}

#[test]
fn change_passphrase_and_comment() {
    let key = load_private(ED_OPENSSH, None).unwrap();
    let enc = encode_private(&key, OutFormat::OpenSsh, Some("old")).unwrap();
    // Change: decrypt with the old one, write with the new one.
    let k = load_private(&enc, Some("old")).unwrap();
    let k = recomment(&k, "new comment");
    let re = encode_private(&k, OutFormat::OpenSsh, Some("new")).unwrap();
    assert_eq!(
        load_private(&re, Some("old")).unwrap_err(),
        LoadError::WrongPassphrase
    );
    let back = load_private(&re, Some("new")).unwrap();
    same_key(&back, &key);
    assert_eq!(back.comment().as_str_lossy(), "new comment");
    // Remove: empty passphrase writes it unencrypted.
    let open = encode_private(&back, OutFormat::OpenSsh, Some("")).unwrap();
    assert!(!is_encrypted(&open));
}

#[test]
fn fingerprints_and_randomart_match_ssh_keygen() {
    let public = PublicKey::from_openssh(ED_PUB.trim()).unwrap();
    let i = info(&public);
    assert_eq!(i.kind, "ED25519");
    assert_eq!(
        i.sha256,
        "SHA256:UCUiLr7Pjs9wFFJMDByLgc3NrtdU344OgUM45wZPcIQ"
    );
    assert_eq!(i.md5, "MD5:ae:6f:ba:1b:70:2c:ae:c7:5c:ab:6e:4d:5e:d4:c7:23");
    let art = "+--[ED25519 256]--+\n\
               |o+oO==+ o..      |\n\
               |.o++Eo+o..       |\n\
               |. +.oO.o . .     |\n\
               | . o..B.. . .    |\n\
               |  ...+ .S. o     |\n\
               |  .o. . . . .    |\n\
               |  o..    o       |\n\
               |   B      .      |\n\
               |  .o*            |\n\
               +----[SHA256]-----+";
    assert_eq!(i.randomart.trim_end(), art);
    assert_eq!(i.openssh, ED_PUB.trim());

    let rsa = load_private(RSA_OPENSSH, None).unwrap();
    let i = info(rsa.public_key());
    assert_eq!((i.kind.as_str(), i.bits), ("RSA", 3072));
    assert_eq!(
        i.sha256,
        "SHA256:Fmxts/GcV77PakFnf1Ueki5mpU4ZjUQWGRjZGAo3n/I"
    );
    let ec = load_private(EC_OPENSSH, None).unwrap();
    assert_eq!(
        info(ec.public_key()).md5,
        "MD5:02:24:b6:70:00:71:04:22:6e:84:c2:87:fa:cc:1c:ff"
    );
}

#[test]
fn rfc4716_export() {
    let public = PublicKey::from_openssh(ED_PUB.trim()).unwrap();
    let text = to_rfc4716(&public);
    assert_eq!(
        text,
        "---- BEGIN SSH2 PUBLIC KEY ----\n\
         Comment: \"user@example.com\"\n\
         AAAAC3NzaC1lZDI1NTE5AAAAILM+rvN+ot98qgEN796jTiQfZfG1KaT0PtFDJ/XFSqti\n\
         ---- END SSH2 PUBLIC KEY ----\n"
    );
    // Long comments continue with a backslash, lines stay within 72 bytes.
    let mut long = public.clone();
    long.set_comment("x".repeat(100));
    let text = to_rfc4716(&long);
    assert!(text.lines().all(|l| l.len() <= 72), "{text}");
    assert!(text.contains("\\\n"));
}

#[test]
fn passphrase_strength() {
    assert_eq!(strength(""), Strength::None);
    assert_eq!(strength("abc"), Strength::Weak);
    assert_eq!(strength("aaaaaaaaaaaaaaaaaaaa"), Strength::Weak);
    assert_eq!(strength("Summer2024"), Strength::Fair);
    assert_eq!(strength("correct horse battery staple"), Strength::Strong);
}

#[test]
fn authorized_keys_dedupe_and_append() {
    let public = PublicKey::from_openssh(ED_PUB.trim()).unwrap();
    let blob = public.to_openssh().unwrap();
    let blob = blob.split(' ').nth(1).unwrap();
    let other = generate(KeyKind::Ed25519, "other").unwrap();
    let other_line = copy_id::authorized_line(other.public_key());

    assert!(!copy_id::contains_key("", &public));
    assert!(!copy_id::contains_key(&other_line, &public));
    // Same key with options and another comment counts.
    let with_opts = format!("{other_line}\nfrom=\"10.0.0.1\",no-pty ssh-ed25519 {blob} laptop\n");
    assert!(copy_id::contains_key(&with_opts, &public));
    // A commented-out line does not.
    assert!(!copy_id::contains_key(
        &format!("# ssh-ed25519 {blob}"),
        &public
    ));

    assert_eq!(
        copy_id::authorized_line(&public),
        format!("ssh-ed25519 {blob} user@example.com")
    );
    assert_eq!(copy_id::append_text("", "L"), "L\n");
    assert_eq!(copy_id::append_text("a\n", "L"), "L\n");
    assert_eq!(copy_id::append_text("a", "L"), "\nL\n");
}

#[tokio::test]
async fn copy_id_over_sftp_creates_and_does_not_duplicate() {
    let root = tempfile::tempdir().unwrap();
    let public = PublicKey::from_openssh(ED_PUB.trim()).unwrap();
    let run = |root: std::path::PathBuf, key: PublicKey| async move {
        let (client, server) = tokio::io::duplex(64 * 1024);
        russh_sftp::server::run(server, crate::transfer::tests::FsSftp::new(&root, false)).await;
        copy_id::install_sftp(client, &key).await
    };
    assert_eq!(
        run(root.path().into(), public.clone()).await,
        Ok(Installed::Added)
    );
    let file = root.path().join(".ssh").join("authorized_keys");
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, format!("{}\n", copy_id::authorized_line(&public)));
    assert_eq!(
        run(root.path().into(), public.clone()).await,
        Ok(Installed::AlreadyThere)
    );
    // A file without trailing newline gets one before the new key.
    let other = generate(KeyKind::Ed25519, "two").unwrap();
    std::fs::write(&file, text.trim_end()).unwrap();
    assert_eq!(
        run(root.path().into(), other.public_key().clone()).await,
        Ok(Installed::Added)
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.ends_with("two\n"));
}

/// The shell fallback, run by a local `sh` (Git for Windows) with a hostile
/// comment: the key lands as data, nothing in it is executed.
#[test]
fn copy_id_shell_fallback_treats_the_key_as_data() {
    let Some(sh) = ["sh", r"C:\Program Files\Git\bin\sh.exe"]
        .into_iter()
        .find(|s| {
            std::process::Command::new(s)
                .arg("-c")
                .arg("true")
                .output()
                .is_ok()
        })
    else {
        eprintln!("no sh, skipped");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let mut key = generate(KeyKind::Ed25519, "").unwrap().public_key().clone();
    key.set_comment("x'; touch pwned; echo '$(touch pwned2) `touch pwned3`");
    let run = |key: &PublicKey| {
        use std::io::Write as _;
        let mut child = std::process::Command::new(sh)
            .arg("-c")
            .arg(copy_id::FALLBACK_COMMAND)
            .env("HOME", home.path())
            .current_dir(home.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&copy_id::fallback_input(key))
            .unwrap();
        let out = child.wait_with_output().unwrap();
        copy_id::fallback_result(&String::from_utf8_lossy(&out.stdout))
    };
    assert_eq!(run(&key), Ok(Installed::Added));
    assert_eq!(run(&key), Ok(Installed::AlreadyThere));
    let text = std::fs::read_to_string(home.path().join(".ssh/authorized_keys")).unwrap();
    assert_eq!(text, format!("{}\n", copy_id::authorized_line(&key)));
    for f in ["pwned", "pwned2", "pwned3"] {
        assert!(!home.path().join(f).exists(), "{f} was created");
    }
}

#[test]
fn inventory_merges_files_identities_and_agent() {
    use crate::model::{Auth, Identity, KeySource, Login};
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::write(d.join("id_ed25519"), ED_OPENSSH).unwrap();
    std::fs::write(d.join("id_ed25519.pub"), ED_PUB).unwrap();
    std::fs::write(d.join("work.ppk"), RSA_PPK_ENC).unwrap();
    std::fs::write(d.join("known_hosts"), "github.com ssh-ed25519 AAAA\n").unwrap();
    std::fs::write(d.join("config"), "Host x\n").unwrap();
    std::fs::write(d.join("notes.txt"), "hello").unwrap();
    let agent_only = generate(KeyKind::Ed25519, "agent").unwrap();
    let ec = load_private(EC_OPENSSH, None).unwrap();
    let ec_path = d.join("elsewhere").join("ec");
    std::fs::create_dir_all(ec_path.parent().unwrap()).unwrap();
    std::fs::write(&ec_path, EC_OPENSSH).unwrap();

    let files = inventory::scan_dir(d, false);
    assert_eq!(files.len(), 3, "{files:?}");
    let ident = |name: &str, auth: Auth, public: Option<String>| Identity {
        name: name.into(),
        login: Login {
            username: "u".into(),
            auth,
            public_key: public,
        },
        ..Default::default()
    };
    let identities = vec![
        ident(
            "file",
            Auth::Key {
                source: KeySource::File {
                    path: d.join("ID_ED25519"),
                },
                save_passphrase: false,
            },
            None,
        ),
        ident(
            "ec",
            Auth::Key {
                source: KeySource::File {
                    path: ec_path.clone(),
                },
                save_passphrase: false,
            },
            None,
        ),
        ident(
            "agent",
            Auth::Agent,
            Some(agent_only.public_key().to_openssh().unwrap()),
        ),
        ident("pw", Auth::Password { save: false }, None),
    ];
    let list = inventory::build(
        files,
        &identities,
        &[agent_only.public_key().clone()],
        false,
    );
    assert_eq!(list.len(), 4);
    let ed = list
        .iter()
        .find(|e| {
            e.public.algorithm() == Algorithm::Ed25519
                && e.public.comment().as_str_lossy() == "user@example.com"
        })
        .unwrap();
    // The .pub is folded into its private key.
    assert_eq!(ed.files.len(), 1);
    assert!(matches!(
        ed.files[0].kind,
        FileKind::Private {
            format: PrivateFormat::OpenSsh,
            encrypted: false
        }
    ));
    assert_eq!(ed.used_by.len(), 1);
    let rsa = list.iter().find(|e| e.public.algorithm().is_rsa()).unwrap();
    assert!(matches!(
        rsa.private_file().unwrap().kind,
        FileKind::Private {
            format: PrivateFormat::PpkV3,
            encrypted: true
        }
    ));
    let a = list
        .iter()
        .find(|e| e.public.key_data() == agent_only.public_key().key_data())
        .unwrap();
    assert!(a.in_agent && a.files.is_empty());
    assert_eq!(a.used_by[0].1, "agent");
    let e = list
        .iter()
        .find(|e| e.public.key_data() == ec.public_key().key_data())
        .unwrap();
    assert_eq!(e.files[0].path, ec_path);
    assert_eq!(e.used_by[0].1, "ec");
}

#[test]
fn network_paths_are_not_read_unless_allowed() {
    use std::path::Path;
    for p in [
        r"\\server\share\id",
        r"\\?\UNC\server\share\id",
        r"\??\C:\id",
        "//server/share/id",
    ] {
        assert!(!inventory::path_ok(Path::new(p), false), "{p}");
        assert!(inventory::read_file(Path::new(p), false).is_none());
        assert!(inventory::path_ok(Path::new(p), true), "{p}");
    }
    assert!(inventory::path_ok(Path::new(r"C:\Users\me\.ssh\id"), false));
}

/// SFTP server that claims every file is empty (`size = 0`).
struct LyingSftp(crate::transfer::tests::FsSftp);

impl russh_sftp::server::Handler for LyingSftp {
    type Error = russh_sftp::protocol::StatusCode;

    fn unimplemented(&self) -> Self::Error {
        russh_sftp::protocol::StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        v: u32,
        ext: std::collections::HashMap<String, String>,
    ) -> Result<russh_sftp::protocol::Version, Self::Error> {
        self.0.init(v, ext).await
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: russh_sftp::protocol::OpenFlags,
        attrs: russh_sftp::protocol::FileAttributes,
    ) -> Result<russh_sftp::protocol::Handle, Self::Error> {
        self.0.open(id, filename, pflags, attrs).await
    }

    async fn close(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
    ) -> Result<russh_sftp::protocol::Status, Self::Error> {
        self.0.close(id, handle).await
    }

    async fn read(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<russh_sftp::protocol::Data, Self::Error> {
        self.0.read(id, handle, offset, len).await
    }

    async fn write(
        &mut self,
        id: u32,
        handle: russh_sftp::protocol::SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<russh_sftp::protocol::Status, Self::Error> {
        self.0.write(id, handle, offset, data).await
    }

    async fn stat(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
        let mut a = self.0.stat(id, path).await?;
        a.attrs.size = Some(0);
        Ok(a)
    }

    async fn lstat(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
        self.stat(id, path).await
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        attrs: russh_sftp::protocol::FileAttributes,
    ) -> Result<russh_sftp::protocol::Status, Self::Error> {
        self.0.mkdir(id, path, attrs).await
    }

    async fn realpath(
        &mut self,
        id: u32,
        path: String,
    ) -> Result<russh_sftp::protocol::Name, Self::Error> {
        self.0.realpath(id, path).await
    }
}

#[tokio::test]
async fn copy_id_size_cap_counts_real_bytes_not_reported_size() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(".ssh");
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("authorized_keys");
    // One byte over the cap; the server says the file is empty.
    let big = vec![b'#'; copy_id::MAX_AUTHORIZED_KEYS + 1];
    std::fs::write(&file, &big).unwrap();
    let key = PublicKey::from_openssh(ED_PUB.trim()).unwrap();
    let run = |root: std::path::PathBuf, key: PublicKey| async move {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let h = LyingSftp(crate::transfer::tests::FsSftp::new(&root, false));
        russh_sftp::server::run(server, h).await;
        copy_id::install_sftp(client, &key).await
    };
    let err = run(root.path().into(), key.clone()).await.unwrap_err();
    assert!(err.to_string().contains("too large"), "{err}");
    // Untouched.
    assert_eq!(std::fs::read(&file).unwrap().len(), big.len());
    // At the cap it is still read and the key added.
    std::fs::write(&file, &big[..copy_id::MAX_AUTHORIZED_KEYS]).unwrap();
    assert_eq!(run(root.path().into(), key).await, Ok(Installed::Added));
}

/// Encrypted RSA keys as `ssh-keygen -m PKCS8` / `-m PEM` write them
/// (passphrase `rift-test`): detected as encrypted, a wrong passphrase is
/// told apart, the right one gives the key of the `.pub` next to it.
#[test]
fn encrypted_pkcs8_and_legacy_pem_from_ssh_keygen() {
    for name in ["rsa_pkcs8_encrypted", "rsa_pem_encrypted"] {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/keys");
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        let public = std::fs::read_to_string(dir.join(format!("{name}.pub"))).unwrap();
        assert_eq!(detect(&text), Some(PrivateFormat::Pem), "{name}");
        assert!(is_encrypted(&text), "{name}");
        assert_eq!(
            load_private(&text, None).unwrap_err(),
            LoadError::NeedPassphrase
        );
        assert_eq!(
            load_private(&text, Some("wrong")).unwrap_err(),
            LoadError::WrongPassphrase,
            "{name}"
        );
        let key = load_private(&text, Some("rift-test")).unwrap();
        assert_eq!(
            key.public_key().key_data(),
            PublicKey::from_openssh(public.trim()).unwrap().key_data(),
            "{name}"
        );
    }
}
