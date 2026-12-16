//! Secrets (private keys, passphrases, passwords) in Windows Credential Manager.
//!
//! Credential target name: `Rift/<kind>/<uuid>`. Values that exceed the
//! Credential Manager blob limit (2560 bytes, e.g. a 4096-bit RSA PEM) are
//! stored DPAPI-encrypted in `<config_dir>/keys/<kind>-<uuid>.bin` instead.
//! `put`, `get` and `delete` handle both places transparently.
//! Secret values are never logged.
//!
//! The `uuid` is the owner of the secret: an identity, or a connection with
//! its own login (`credentials::resolve`). The public functions work on
//! Rift's config folder; the `*_in` functions behind them take the folder
//! for the key files, so that tests can use their own.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Max blob size of one Credential Manager entry (`CRED_MAX_CREDENTIAL_BLOB_SIZE`).
const BLOB_LIMIT: usize = 2560;

/// What a stored secret is. An owner has at most one of each kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretKind {
    PrivateKey,
    Passphrase,
    Password,
}

impl SecretKind {
    /// Name in credential targets and file names. Changing one would orphan
    /// the secrets that users have saved.
    fn as_str(self) -> &'static str {
        match self {
            Self::PrivateKey => "PrivateKey",
            Self::Passphrase => "Passphrase",
            Self::Password => "Password",
        }
    }
}

/// Credential target prefix. Tests use their own namespace so they can never
/// read, overwrite or purge real `Rift/` entries.
#[cfg(not(test))]
const PREFIX: &str = "Rift";
#[cfg(test)]
const PREFIX: &str = "RiftTest";

/// Credential target name, also how the entry appears in Windows'
/// Credential Manager.
fn target(owner: Uuid, kind: SecretKind) -> String {
    format!("{PREFIX}/{}/{owner}", kind.as_str())
}

/// Handle for one Credential Manager entry, whether it exists or not.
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

/// Where a secret goes that is too big for Credential Manager.
fn file_path(dir: &Path, owner: Uuid, kind: SecretKind) -> PathBuf {
    dir.join(format!("{}-{owner}.bin", kind.as_str()))
}

/// Serializes Credential Manager access across threads and processes.
/// While another thread or process writes or deletes credentials, `CredReadW`
/// sometimes reports `ERROR_NOT_FOUND` for an entry that exists (measured:
/// with 8 threads, a read right after a successful write failed about 1 in
/// 400 times and the same read 200 ms later succeeded; parallel test
/// processes hit it too). The windows-native-keyring-store docs note the same.
///
/// The lock is held until the guard is dropped. `None` means the call goes
/// ahead without it, see [`cred_mutex::lock`].
fn cred_lock() -> Option<cred_mutex::Guard> {
    cred_mutex::lock()
}

/// Stores `value` where its size belongs, then removes an older value from
/// the other place. In this order a failed write loses nothing; a key file is
/// replaced atomically, so an older key in it survives as well. The removal
/// matters: [`get_in`] looks into Credential Manager first, so an old entry
/// there would hide a new file.
fn put_in(dir: &Path, owner: Uuid, kind: SecretKind, value: &Zeroizing<String>) -> Result<()> {
    let _lock = cred_lock();
    let entry = entry(owner, kind)?;
    let path = file_path(dir, owner, kind);
    if value.len() <= BLOB_LIMIT {
        entry
            .set_secret(value.as_bytes())
            .context("writing credential")?;
        remove_key_file(&path)?;
    } else {
        let blob = dpapi::protect(value.as_bytes()).context("DPAPI encrypt")?;
        // The temp file of the save only ever holds the encrypted blob.
        crate::store::save_bytes(&path, &blob).context("writing key file")?;
        delete_credential(&entry)?;
    }
    Ok(())
}

/// Reads a secret from Credential Manager, else from its key file. `None` if
/// it is in neither place. Does not ask for Windows Hello, see [`get`].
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
    // Validate in place: `String::from_utf8(b.to_vec())` would hand an
    // unwiped copy of the secret to the error on invalid UTF-8.
    bytes
        .map(|b| {
            std::str::from_utf8(&b)
                .map(|s| Zeroizing::new(s.to_owned()))
                .context("secret is not valid UTF-8")
        })
        .transpose()
}

/// Removes a secret from both places. Succeeds if there was none.
fn delete_in(dir: &Path, owner: Uuid, kind: SecretKind) -> Result<()> {
    let _lock = cred_lock();
    delete_credential(&entry(owner, kind)?)?;
    remove_key_file(&file_path(dir, owner, kind))
}

/// Deletes an entry; a missing one is fine.
fn delete_credential(entry: &keyring_core::Entry) -> Result<()> {
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(e) => Err(e).context("deleting credential"),
    }
}

/// Deletes a key file and the temp file a crash during a save may have left
/// next to it, which holds the same kind of secret. Missing ones are fine.
fn remove_key_file(path: &Path) -> Result<()> {
    for p in [path, &crate::store::tmp_path(path)] {
        match fs::remove_file(p) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("deleting key file"),
        }
    }
    Ok(())
}

/// Folder of the DPAPI-encrypted key files.
#[cfg(not(test))]
fn keys_dir() -> PathBuf {
    crate::platform::config_dir().join("keys")
}

/// Tests never touch the real config folder: DPAPI fallback files go to a
/// per-process temp folder.
#[cfg(test)]
fn keys_dir() -> PathBuf {
    std::env::temp_dir().join(format!("rift-test-keys-{}", std::process::id()))
}

/// Deletes every secret of the tracked owners on drop (also on panic), in
/// the test namespace only. Use one per test and `own` every id the test
/// creates, directly or indirectly (copies, duplicates).
#[cfg(test)]
#[derive(Default)]
pub struct TestSecrets(std::sync::Mutex<Vec<Uuid>>);

#[cfg(test)]
impl TestSecrets {
    /// Marks `id` for the cleanup and returns it.
    pub fn own(&self, id: Uuid) -> Uuid {
        self.0.lock().unwrap().push(id);
        id
    }
}

#[cfg(test)]
impl Drop for TestSecrets {
    fn drop(&mut self) {
        for id in self.0.get_mut().unwrap().drain(..) {
            let _ = delete_all(id);
        }
        let _ = fs::remove_dir(keys_dir());
    }
}

/// Stores `value`, replacing any earlier one.
pub fn put(owner: Uuid, kind: SecretKind, value: &Zeroizing<String>) -> Result<()> {
    put_in(&keys_dir(), owner, kind, value)
}

/// Returns the secret, or `None` if there is none. An existing secret is
/// only returned after the Windows Hello gate ([`crate::hello::check`]),
/// which may show a prompt and block: never call this on the UI thread.
/// A denial is a [`crate::hello::Denied`] inside the error.
pub fn get(owner: Uuid, kind: SecretKind) -> Result<Option<Zeroizing<String>>> {
    let value = get_in(&keys_dir(), owner, kind)?;
    if value.is_some() {
        crate::hello::check()?;
    }
    Ok(value)
}

/// Copies one secret of `from` to `to` if there is one. Not gated by
/// Windows Hello: the value goes from one entry to another and is not handed
/// to the caller.
pub fn copy_one(from: Uuid, to: Uuid, kind: SecretKind) -> Result<()> {
    copy_one_in(&keys_dir(), from, to, kind)
}

fn copy_one_in(dir: &Path, from: Uuid, to: Uuid, kind: SecretKind) -> Result<()> {
    match get_in(dir, from, kind)? {
        Some(value) => put_in(dir, to, kind, &value),
        None => Ok(()),
    }
}

/// Removes the secret. Succeeds if there was none.
pub fn delete(owner: Uuid, kind: SecretKind) -> Result<()> {
    delete_in(&keys_dir(), owner, kind)
}

/// For everything that concerns all secrets of an owner.
const ALL_KINDS: [SecretKind; 3] = [
    SecretKind::PrivateKey,
    SecretKind::Passphrase,
    SecretKind::Password,
];

fn copy_in(dir: &Path, from: Uuid, to: Uuid) -> Result<()> {
    ALL_KINDS
        .into_iter()
        .try_for_each(|kind| copy_one_in(dir, from, to, kind))
}

/// Copies every secret of `from` to `to` (duplicated profiles and
/// identities). Not gated by Windows Hello, like [`copy_one`].
pub fn copy(from: Uuid, to: Uuid) -> Result<()> {
    copy_in(&keys_dir(), from, to)
}

/// Removes every secret of `owner` (deleted profiles). Succeeds if there are none.
pub fn delete_all(owner: Uuid) -> Result<()> {
    let dir = keys_dir();
    ALL_KINDS
        .into_iter()
        .try_for_each(|kind| delete_in(&dir, owner, kind))
}

/// Whether `name` is `<PREFIX>/<kind>/<uuid>`, exactly as [`target`] writes
/// it. The purge deletes nothing else, whatever other programs store.
fn is_rift_target(name: &str) -> bool {
    let Some((kind, id)) = name
        .strip_prefix(PREFIX)
        .and_then(|r| r.strip_prefix('/'))
        .and_then(|r| r.split_once('/'))
    else {
        return false;
    };
    ALL_KINDS.iter().any(|k| k.as_str() == kind) && Uuid::try_parse(id).is_ok()
}

/// Deletes every Rift entry of the current user from Credential Manager
/// (`rift.exe --purge-secrets`, run by the uninstaller when the user asks
/// to remove Rift's data). Returns how many were deleted. The key files are
/// not touched; they lie in the config folder.
pub fn purge_credentials() -> Result<usize> {
    let _lock = cred_lock();
    let targets = cred_enum::targets(&format!("{PREFIX}/*")).context("listing credentials")?;
    let mut deleted = 0;
    for name in targets.iter().filter(|n| is_rift_target(n)) {
        cred_enum::delete(name).context("deleting credential")?;
        deleted += 1;
    }
    Ok(deleted)
}

/// Listing and deleting credentials by target name, directly through the
/// Windows API (keyring has no search).
mod cred_enum {
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredEnumerateW, CredFree,
    };
    use windows::core::{HSTRING, PCWSTR};

    /// Target names of the generic credentials matching `filter`.
    pub fn targets(filter: &str) -> windows::core::Result<Vec<String>> {
        let filter = HSTRING::from(filter);
        let mut count = 0u32;
        let mut list: *mut *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: out pointers are valid; the list is freed with CredFree below.
        let r = unsafe { CredEnumerateW(PCWSTR(filter.as_ptr()), None, &mut count, &mut list) };
        if let Err(e) = r {
            return if e.code() == ERROR_NOT_FOUND.to_hresult() {
                Ok(Vec::new())
            } else {
                Err(e)
            };
        }
        let mut out = Vec::new();
        // SAFETY: on success `list` holds `count` valid credential pointers.
        unsafe {
            for cred in std::slice::from_raw_parts(list, count as usize) {
                let cred = &**cred;
                if cred.Type == CRED_TYPE_GENERIC
                    && let Ok(name) = cred.TargetName.to_string()
                {
                    out.push(name);
                }
            }
            CredFree(list.cast());
        }
        Ok(out)
    }

    /// Deletes one generic credential; a missing one is fine.
    pub fn delete(target: &str) -> windows::core::Result<()> {
        let target = HSTRING::from(target);
        // SAFETY: plain Win32 call with a valid string.
        match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) } {
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            r => r,
        }
    }
}

/// Named mutex (per Windows session) around Credential Manager calls.
mod cred_mutex {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
    use windows::core::w;

    /// Longest wait for the lock. A stuck holder must not hang the UI or a
    /// connect, so after this the call goes ahead unlocked.
    const TIMEOUT_MS: u32 = 5_000;

    /// The held mutex; dropping it releases the lock. It must be dropped on
    /// the thread that took it: a Windows mutex belongs to a thread.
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

    /// Waits for the mutex, at most [`TIMEOUT_MS`]. `None` if it could not
    /// be created or the wait timed out.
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

    /// Calls one of the two DPAPI functions and takes over its output. The
    /// buffer that Windows allocated is wiped before it is freed, since it
    /// holds the plain secret after decryption.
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

    /// Encrypts `data` so that only the current Windows user can read it.
    pub fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
        // SAFETY: pointers are valid for the duration of the call.
        run(data, |i, o| unsafe {
            CryptProtectData(i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, o)
        })
        .map(|z| z.to_vec())
    }

    /// Decrypts what [`protect`] returned. Fails for another user's data.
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
            for k in ALL_KINDS {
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
    fn copy_duplicates_every_kind() {
        let (from, c) = setup();
        let to = Uuid::new_v4();
        // Credential entries of `to` (key files live in `d`, removed below).
        let _cleanup_to = Cleanup(to, tempfile::tempdir().unwrap());
        let d = c.1.path();
        put_in(d, from, SecretKind::Password, &z("pw")).unwrap();
        put_in(
            d,
            from,
            SecretKind::PrivateKey,
            &z(&"k".repeat(BLOB_LIMIT + 1)),
        )
        .unwrap();
        copy_in(d, from, to).unwrap();
        // Deleting the original leaves the copy intact.
        delete_in(d, from, SecretKind::Password).unwrap();
        delete_in(d, from, SecretKind::PrivateKey).unwrap();
        let got = |k| get_in(d, to, k).unwrap().map(|v| v.to_string());
        assert_eq!(got(SecretKind::Password).as_deref(), Some("pw"));
        assert_eq!(
            got(SecretKind::PrivateKey).map(|v| v.len()),
            Some(BLOB_LIMIT + 1)
        );
        assert_eq!(got(SecretKind::Passphrase), None);
        for k in ALL_KINDS {
            delete_in(d, to, k).unwrap();
        }
    }

    #[test]
    fn only_rift_targets_are_purged() {
        let id = Uuid::new_v4();
        assert!(is_rift_target(&target(id, SecretKind::Password)));
        assert!(is_rift_target(&target(id, SecretKind::PrivateKey)));
        for other in [
            "RiftTest",
            "RiftTest/Password",
            "RiftTest/Password/not-a-uuid",
            "RiftTest/Token/6d1f2b7e-5c0a-4e57-9b6b-7a1e2c3d4f10",
            // The production namespace is never ours in tests.
            "Rift/Password/6d1f2b7e-5c0a-4e57-9b6b-7a1e2c3d4f10",
            "git:https://github.com",
            "RiftTestX/Password/6d1f2b7e-5c0a-4e57-9b6b-7a1e2c3d4f10",
        ] {
            assert!(!is_rift_target(other), "{other}");
        }
    }

    /// Enumeration works and finds an entry written through keyring.
    #[test]
    fn enumeration_sees_rift_entries() {
        let (id, c) = setup();
        put_in(c.1.path(), id, SecretKind::Passphrase, &z("x")).unwrap();
        let name = target(id, SecretKind::Passphrase);
        {
            let _lock = cred_lock();
            let found = cred_enum::targets(&name).unwrap();
            assert_eq!(found, vec![name.clone()]);
            cred_enum::delete(&name).unwrap();
            assert!(cred_enum::targets(&name).unwrap().is_empty());
        }
        assert!(
            get_in(c.1.path(), id, SecretKind::Passphrase)
                .unwrap()
                .is_none()
        );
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

    /// Replacing a large key keeps the old one if the write fails, and leaves
    /// no temp file either way.
    #[test]
    fn failed_write_keeps_the_old_key_file() {
        let (id, c) = setup();
        let d = c.1.path();
        let kind = SecretKind::PrivateKey;
        let large = |s: &str| z(&s.repeat(BLOB_LIMIT + 1));
        let stored = || get_in(d, id, kind).unwrap().unwrap();
        let tmp = crate::store::tmp_path(&file_path(d, id, kind));
        put_in(d, id, kind, &large("a")).unwrap();
        assert!(!tmp.exists());

        // A folder in the place of the temp file makes the write fail.
        fs::create_dir(&tmp).unwrap();
        assert!(put_in(d, id, kind, &large("b")).is_err());
        assert_eq!(stored(), large("a"));
        fs::remove_dir(&tmp).unwrap();

        put_in(d, id, kind, &large("b")).unwrap();
        assert_eq!(stored(), large("b"));
        assert!(!tmp.exists());

        // Deleting also takes a temp file that a crash left behind.
        fs::write(&tmp, "leftover").unwrap();
        delete_in(d, id, kind).unwrap();
        assert_eq!(fs::read_dir(d).unwrap().count(), 0);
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
