//! Secrets (private keys, passphrases, passwords) in Windows Credential Manager.
//!
//! Credential target name: `Rift/<kind>/<uuid>`. Values that exceed the
//! Credential Manager blob limit (2560 bytes, e.g. a 4096-bit RSA PEM) are
//! stored DPAPI-encrypted in `<config_dir>/keys/<kind>-<uuid>.bin` instead.
//! `put`, `get` and `delete` handle both places transparently.
//! Secret values are never logged.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Max blob size of one Credential Manager entry (`CRED_MAX_CREDENTIAL_BLOB_SIZE`).
const BLOB_LIMIT: usize = 2560;

#[allow(
    dead_code,
    reason = "consumed by the SSH and editor layers in later tasks"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretKind {
    PrivateKey,
    Passphrase,
    Password,
}

impl SecretKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::PrivateKey => "PrivateKey",
            Self::Passphrase => "Passphrase",
            Self::Password => "Password",
        }
    }
}

fn target(owner: Uuid, kind: SecretKind) -> String {
    format!("Rift/{}/{owner}", kind.as_str())
}

fn entry(owner: Uuid, kind: SecretKind) -> Result<keyring_core::Entry> {
    // Initializes the default Windows credential store once.
    if let Err(e) = keyring::Entry::store_status() {
        anyhow::bail!("credential store unavailable: {e}");
    }
    let target = target(owner, kind);
    // Local persistence: never roam with a domain profile.
    let mods = HashMap::from([("target", target.as_str()), ("persistence", "Local")]);
    keyring_core::Entry::new_with_modifiers("Rift", &target, &mods)
        .context("creating credential entry")
}

fn file_path(dir: &Path, owner: Uuid, kind: SecretKind) -> PathBuf {
    dir.join(format!("{}-{owner}.bin", kind.as_str()))
}

/// Serializes Credential Manager access across threads and processes.
/// While another thread or process writes or deletes credentials, `CredReadW`
/// sometimes reports `ERROR_NOT_FOUND` for an entry that exists (measured:
/// with 8 threads, a read right after a successful write failed about 1 in
/// 400 times and the same read 200 ms later succeeded; parallel test
/// processes hit it too). The windows-native-keyring-store docs note the same.
fn cred_lock() -> Option<cred_mutex::Guard> {
    cred_mutex::lock()
}

fn put_in(dir: &Path, owner: Uuid, kind: SecretKind, value: &Zeroizing<String>) -> Result<()> {
    let _lock = cred_lock();
    let entry = entry(owner, kind)?;
    let path = file_path(dir, owner, kind);
    if value.len() <= BLOB_LIMIT {
        entry
            .set_secret(value.as_bytes())
            .context("writing credential")?;
        remove_file(&path)?;
    } else {
        let blob = dpapi::protect(value.as_bytes()).context("DPAPI encrypt")?;
        fs::create_dir_all(dir).context("creating keys folder")?;
        fs::write(&path, blob).context("writing key file")?;
        delete_credential(&entry)?;
    }
    Ok(())
}

fn get_in(dir: &Path, owner: Uuid, kind: SecretKind) -> Result<Option<Zeroizing<String>>> {
    let _lock = cred_lock();
    let bytes = match entry(owner, kind)?.get_secret() {
        Ok(b) => Some(Zeroizing::new(b)),
        Err(keyring_core::Error::NoEntry) => match fs::read(file_path(dir, owner, kind)) {
            Ok(blob) => Some(dpapi::unprotect(&blob).context("DPAPI decrypt")?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).context("reading key file"),
        },
        Err(e) => return Err(e).context("reading credential"),
    };
    bytes
        .map(|b| {
            String::from_utf8(b.to_vec())
                .map(Zeroizing::new)
                .context("secret is not valid UTF-8")
        })
        .transpose()
}

fn delete_in(dir: &Path, owner: Uuid, kind: SecretKind) -> Result<()> {
    let _lock = cred_lock();
    delete_credential(&entry(owner, kind)?)?;
    remove_file(&file_path(dir, owner, kind))
}

fn delete_credential(entry: &keyring_core::Entry) -> Result<()> {
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(e) => Err(e).context("deleting credential"),
    }
}

fn remove_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("deleting key file"),
    }
}

fn keys_dir() -> PathBuf {
    crate::platform::config_dir().join("keys")
}

/// Stores `value`, replacing any earlier one.
#[allow(
    dead_code,
    reason = "consumed by the SSH and editor layers in later tasks"
)]
pub fn put(owner: Uuid, kind: SecretKind, value: &Zeroizing<String>) -> Result<()> {
    put_in(&keys_dir(), owner, kind, value)
}

/// Returns the secret, or `None` if there is none.
#[allow(
    dead_code,
    reason = "consumed by the SSH and editor layers in later tasks"
)]
pub fn get(owner: Uuid, kind: SecretKind) -> Result<Option<Zeroizing<String>>> {
    get_in(&keys_dir(), owner, kind)
}

/// Removes the secret. Succeeds if there was none.
#[allow(
    dead_code,
    reason = "consumed by the SSH and editor layers in later tasks"
)]
pub fn delete(owner: Uuid, kind: SecretKind) -> Result<()> {
    delete_in(&keys_dir(), owner, kind)
}

/// Named mutex (per Windows session) around Credential Manager calls.
mod cred_mutex {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
    use windows::core::w;

    /// Longest wait for the lock. A stuck holder must not hang the UI or a
    /// connect, so after this the call goes ahead unlocked.
    const TIMEOUT_MS: u32 = 5_000;

    pub struct Guard(HANDLE);

    impl Drop for Guard {
        fn drop(&mut self) {
            // SAFETY: the handle is an owned mutex acquired on this thread.
            unsafe {
                let _ = ReleaseMutex(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// `None` if the mutex could not be created or the wait timed out.
    pub fn lock() -> Option<Guard> {
        // SAFETY: plain Win32 calls with a static name; the handle is closed
        // on every path.
        unsafe {
            let h = CreateMutexW(None, false, w!("Local\\Rift.CredentialManager")).ok()?;
            let r = WaitForSingleObject(h, TIMEOUT_MS);
            // An abandoned mutex (holder crashed) is ours now.
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                Some(Guard(h))
            } else {
                let _ = CloseHandle(h);
                None
            }
        }
    }
}

/// Windows DPAPI (current user scope) for values too big for Credential Manager.
mod dpapi {
    use std::io;
    use std::ptr;

    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use zeroize::Zeroizing;

    fn run(
        input: &[u8],
        op: impl FnOnce(&CRYPT_INTEGER_BLOB, &mut CRYPT_INTEGER_BLOB) -> windows::core::Result<()>,
    ) -> io::Result<Zeroizing<Vec<u8>>> {
        let inb = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(input.len())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "value too large"))?,
            pbData: input.as_ptr().cast_mut(),
        };
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        op(&inb, &mut out).map_err(io::Error::other)?;
        // SAFETY: on success the API returns a LocalAlloc'd buffer of cbData bytes.
        let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) };
        let result = Zeroizing::new(bytes.to_vec());
        // SAFETY: wipe, then free the buffer allocated by the API.
        unsafe {
            ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        }
        Ok(result)
    }

    pub fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
        // SAFETY: pointers are valid for the duration of the call.
        run(data, |i, o| unsafe {
            CryptProtectData(i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, o)
        })
        .map(|z| z.to_vec())
    }

    pub fn unprotect(blob: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
        // SAFETY: pointers are valid for the duration of the call.
        run(blob, |i, o| unsafe {
            CryptUnprotectData(i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, o)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(s: &str) -> Zeroizing<String> {
        Zeroizing::new(s.to_owned())
    }

    /// Deletes the test secrets even if an assertion fails.
    struct Cleanup(Uuid, tempfile::TempDir);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            for k in [
                SecretKind::PrivateKey,
                SecretKind::Passphrase,
                SecretKind::Password,
            ] {
                let _ = delete_in(self.1.path(), self.0, k);
            }
        }
    }

    fn setup() -> (Uuid, Cleanup) {
        let id = Uuid::new_v4();
        (id, Cleanup(id, tempfile::tempdir().unwrap()))
    }

    #[test]
    fn put_get_delete() {
        let (id, c) = setup();
        let d = c.1.path();
        put_in(d, id, SecretKind::Password, &z("hunter2 äö")).unwrap();
        let got = get_in(d, id, SecretKind::Password).unwrap().unwrap();
        assert_eq!(got.as_str(), "hunter2 äö");
        // kinds are separate entries
        assert!(get_in(d, id, SecretKind::Passphrase).unwrap().is_none());
        put_in(d, id, SecretKind::Password, &z("second")).unwrap();
        assert_eq!(
            get_in(d, id, SecretKind::Password)
                .unwrap()
                .unwrap()
                .as_str(),
            "second"
        );
        delete_in(d, id, SecretKind::Password).unwrap();
        assert!(get_in(d, id, SecretKind::Password).unwrap().is_none());
    }

    #[test]
    fn get_missing_is_none() {
        let (id, c) = setup();
        assert!(
            get_in(c.1.path(), id, SecretKind::PrivateKey)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn delete_missing_is_ok() {
        let (id, c) = setup();
        delete_in(c.1.path(), id, SecretKind::Passphrase).unwrap();
    }

    /// 4096-bit RSA PEM is about 3.2 KB, above the 2560-byte blob limit.
    #[test]
    fn large_private_key_fits() {
        let (id, c) = setup();
        let d = c.1.path();
        let body = "A1b2C3d4".repeat(8);
        let mut pem = String::from("-----BEGIN RSA PRIVATE KEY-----\n");
        for _ in 0..50 {
            pem.push_str(&body);
            pem.push('\n');
        }
        pem.push_str("-----END RSA PRIVATE KEY-----\n");
        assert!(pem.len() > BLOB_LIMIT);
        put_in(d, id, SecretKind::PrivateKey, &z(&pem)).unwrap();
        // stored encrypted on disk, not as plain text
        let file = fs::read(file_path(d, id, SecretKind::PrivateKey)).unwrap();
        assert!(!String::from_utf8_lossy(&file).contains("BEGIN RSA"));
        let got = get_in(d, id, SecretKind::PrivateKey).unwrap().unwrap();
        assert_eq!(got.as_str(), pem);
        // shrinking it moves it back into Credential Manager and drops the file
        put_in(d, id, SecretKind::PrivateKey, &z("small")).unwrap();
        assert!(!file_path(d, id, SecretKind::PrivateKey).exists());
        assert_eq!(
            get_in(d, id, SecretKind::PrivateKey)
                .unwrap()
                .unwrap()
                .as_str(),
            "small"
        );
        put_in(d, id, SecretKind::PrivateKey, &z(&pem)).unwrap();
        delete_in(d, id, SecretKind::PrivateKey).unwrap();
        assert!(get_in(d, id, SecretKind::PrivateKey).unwrap().is_none());
        assert!(!file_path(d, id, SecretKind::PrivateKey).exists());
    }
}
