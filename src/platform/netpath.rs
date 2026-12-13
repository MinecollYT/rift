//! Is a local file path safe to open without talking to another computer?
//!
//! Opening a UNC or device path (`\\server\share`, `\\?\UNC\...`,
//! `\\.\...`, `\??\...`) or a file on a mapped network drive makes Windows
//! log in to that server with the user's NTLM credentials. Key files are
//! only opened from paths that pass [`reaches_network`] (unless the user
//! allows network key files in the settings).
//!
//! Allowlist: drive-absolute `X:\...` and `\\?\X:\...` on a drive that is
//! not a network drive. Everything else that starts with `\` or `/`, and
//! drive-relative `X:foo`, counts as network. Relative paths are resolved
//! against the current folder, which must pass the same check.

use std::path::{Path, PathBuf};

/// Drive letter of an allowed drive-absolute form, `None` for anything else.
fn drive_absolute(s: &str) -> Option<u8> {
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\').then(|| b[0])
}

/// `path` needs the network, given `remote(letter)` for drive letters.
/// Relative paths must be resolved by the caller first.
fn classify(path: &Path, remote: impl Fn(u8) -> bool) -> bool {
    let s = path.to_string_lossy().replace('/', "\\");
    match drive_absolute(&s) {
        Some(letter) => remote(letter),
        None => true,
    }
}

/// The drive is a network drive (mapped share).
#[cfg(windows)]
fn drive_is_remote(letter: u8) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_REMOTE: u32 = 4;
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: root is a NUL-terminated wide string.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

#[cfg(not(windows))]
fn drive_is_remote(_: u8) -> bool {
    false
}

/// `path` as an absolute path: relative ones joined to the current folder.
fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() || path.to_string_lossy().starts_with(['\\', '/']) {
        return path.to_path_buf();
    }
    match std::env::current_dir() {
        Ok(base) => base.join(path),
        // No base to resolve against: let the check refuse it.
        Err(_) => PathBuf::from(r"\unresolved").join(path),
    }
}

/// `path` is a UNC, device or network-drive path (or drive-relative).
pub fn is_network_path(path: &Path) -> bool {
    classify(&absolute(path), drive_is_remote)
}

/// `path` or a symlink chain starting at it needs the network.
/// `read_link` does not open the target, so the check itself sends nothing.
// ponytail: follows links of the file itself only, a junction on a parent
// folder to a share is not seen; walk the ancestors if that ever matters.
pub fn reaches_network(path: &Path) -> bool {
    let mut p = absolute(path);
    for _ in 0..8 {
        if is_network_path(&p) {
            return true;
        }
        match std::fs::read_link(&p) {
            Ok(target)
                if target.is_absolute() || target.to_string_lossy().starts_with(['\\', '/']) =>
            {
                p = target
            }
            Ok(target) => p = p.parent().map_or(target.clone(), |d| d.join(&target)),
            Err(_) => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_drive_absolute_local_paths_pass() {
        let local = |_| false;
        for p in [
            r"\\server\share\id",
            r"\\?\UNC\server\share\id",
            r"\\.\pipe\x",
            r"\\.\C:\id",
            r"\??\C:\id",
            r"\??\UNC\server\share\id",
            r"\\?\GLOBALROOT\Device\Mup\server\id",
            "//server/share/id",
            r"\Users\a\id",
            "/etc/id",
            "C:id",
            "C:",
        ] {
            assert!(classify(Path::new(p), local), "{p}");
        }
        for p in [
            r"C:\Users\a\.ssh\id",
            r"\\?\C:\long\id",
            r"z:\keys\id",
            "C:/Users/a/id",
        ] {
            assert!(!classify(Path::new(p), local), "{p}");
        }
    }

    #[test]
    fn network_drives_count_as_network() {
        let z_remote = |l: u8| l.eq_ignore_ascii_case(&b'z');
        assert!(classify(Path::new(r"Z:\keys\id"), z_remote));
        assert!(classify(Path::new(r"\\?\Z:\keys\id"), z_remote));
        assert!(!classify(Path::new(r"C:\keys\id"), z_remote));
    }

    #[test]
    fn relative_paths_use_the_current_folder() {
        // The test runs in a local folder.
        assert!(!is_network_path(Path::new("id")));
        assert!(!is_network_path(Path::new(r"keys\id")));
    }

    #[cfg(windows)]
    #[test]
    fn system_drive_is_local() {
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        assert!(!is_network_path(&PathBuf::from(format!(r"{sys}\Windows"))));
    }

    #[test]
    fn symlink_to_a_share_counts() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("id");
        // Creating symlinks needs developer mode or admin on Windows.
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(r"\\server\share\id", &link);
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink("//server/share/id", &link);
        let plain = dir.path().join("plain");
        std::fs::write(&plain, "x").unwrap();
        assert!(!reaches_network(&plain));
        if made.is_ok() {
            assert!(reaches_network(&link));
        }
    }
}
