//! Writing key files. Private keys get an ACL that only lets the current
//! user in (OpenSSH for Windows refuses keys others can read), set when the
//! file is created, so the key is never on disk with a wider ACL.
//!
//! Both kinds of file are written under a temporary name and then renamed,
//! so a crash never leaves half a key under the real name.

use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// `path` with `.pub` appended (`id_ed25519` -> `id_ed25519.pub`).
pub fn pub_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".pub");
    PathBuf::from(s)
}

/// Refuses an existing `path` unless `overwrite` is set (`AlreadyExists`
/// error) and creates the folder it goes into.
fn prepare(path: &Path, overwrite: bool) -> io::Result<()> {
    if !overwrite && path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists", path.display()),
        ));
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// Writes a private key file: a temp file next to it, created with the
/// owner-only ACL, then renamed over `path`. Without `overwrite` an
/// existing file is an `AlreadyExists` error.
pub fn write_private(path: &Path, contents: &[u8], overwrite: bool) -> io::Result<()> {
    prepare(path, overwrite)?;
    let tmp = temp_path(path);
    // A leftover of an earlier crash: `create_owner_only` only creates new
    // files and would fail on it.
    let _ = std::fs::remove_file(&tmp);
    let result = (|| {
        let mut f = create_owner_only(&tmp)?;
        f.write_all(contents)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Writes a public key (`.pub`, export) file with the folder's normal ACL.
/// `overwrite` as in [`write_private`].
pub fn write_public(path: &Path, contents: &str, overwrite: bool) -> io::Result<()> {
    prepare(path, overwrite)?;
    let tmp = temp_path(path);
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Hidden name next to `path`: on the same drive, so that the rename is
/// atomic. The key list skips files with this ending.
fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.rift-tmp"))
}

#[cfg(not(windows))]
fn create_owner_only(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Creates `path` (must not exist) with a protected DACL that grants only
/// the current user full control: no inherited entries, no SYSTEM or
/// Administrators entry (OpenSSH accepts those, but does not need them).
#[cfg(windows)]
fn create_owner_only(path: &Path) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::io::FromRawHandle as _;
    use windows_sys::Win32::Foundation::{
        GENERIC_READ, GENERIC_WRITE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL};

    // D:P = a DACL that inherits nothing from the folder; the one entry
    // allows (A) full access (FA) to the user.
    let sid = current_user_sid()?;
    let sddl: Vec<u16> = format!("D:P(A;;FA;;;{sid})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: sddl is NUL-terminated; sd receives a LocalAlloc'd descriptor.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: wide is NUL-terminated, attrs points to a valid descriptor.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            &attrs,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    // Read the error before LocalFree can replace it.
    let err = io::Error::last_os_error();
    // SAFETY: sd came from LocalAlloc in the conversion above.
    unsafe { LocalFree(sd as HLOCAL) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(err);
    }
    // SAFETY: a valid, owned file handle.
    Ok(unsafe { File::from_raw_handle(handle as _) })
}

/// The current user's SID as a string (`S-1-5-21-...`).
#[cfg(windows)]
fn current_user_sid() -> io::Result<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle of the own process; token receives a handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // u64 buffer keeps TOKEN_USER aligned.
    let mut buf = [0u64; 64];
    let mut len = 0u32;
    // SAFETY: buf is writable for its full size.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut len,
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: token is a handle we own.
    unsafe { CloseHandle(token) };
    if ok == 0 {
        return Err(err);
    }
    // SAFETY: GetTokenInformation filled a TOKEN_USER at the buffer start.
    let user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
    let mut s: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: the SID pointer points into buf; s receives a LocalAlloc'd string.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut s) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: s is NUL-terminated UTF-16.
    let sid = unsafe {
        let mut n = 0;
        while *s.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(s, n))
    };
    // SAFETY: s came from LocalAlloc.
    unsafe { LocalFree(s as HLOCAL) };
    Ok(sid)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn private_file_is_owner_only_and_public_is_not_touched() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub").join("id_test");
        write_private(&p, b"secret", false).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"secret");
        // No overwrite unless asked.
        let e = write_private(&p, b"other", false).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        write_private(&p, b"other", true).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"other");
        // icacls: exactly one entry, not inherited, full control.
        let out = std::process::Command::new("icacls")
            .arg(&p)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let aces: Vec<&str> = text.lines().filter(|l| l.contains(":(")).collect();
        assert_eq!(aces.len(), 1, "{text}");
        assert!(
            aces[0].contains("(F)") && !aces[0].contains("(I)"),
            "{text}"
        );
        let user = std::env::var("USERNAME").unwrap().to_lowercase();
        assert!(aces[0].to_lowercase().contains(&user), "{text}");
        // No temp file left over.
        let names: Vec<_> = std::fs::read_dir(p.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);

        write_public(&pub_path(&p), "ssh-ed25519 AAAA x\n", false).unwrap();
        assert!(pub_path(&p).ends_with("id_test.pub"));
    }
}
