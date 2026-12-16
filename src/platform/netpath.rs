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

/// The drive letter if `s` is an absolute path on a drive (`C:\...`, `C:/...`
/// or `\\?\C:\...`), `None` for anything else.
///
/// The `\\?\` prefix is only accepted in exactly this spelling. Windows takes
/// such a path literally, but it normalizes every other spelling first. In
/// `//?/C:/../UNC/server/share/id` the `..` then removes `C:`, and what is left
/// is the share `\\server\share`, although the path seems to start on a local
/// drive. A `..` or `/` behind the real prefix has no meaning in a literal
/// path, so no honest path contains one, and it is refused as well.
fn drive_absolute(s: &str) -> Option<u8> {
    let s = match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.contains('/') || rest.split('\\').any(|c| c == "..") => return None,
        Some(rest) => rest.to_string(),
        // `/` becomes `\` only here, after the prefix was looked for: a
        // prefix written with slashes must not turn into the real one.
        None => s.replace('/', "\\"),
    };
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\').then(|| b[0])
}

/// `path` needs the network, given `remote(letter)` for drive letters.
/// Relative paths must be resolved by the caller first.
fn classify(path: &Path, remote: impl Fn(u8) -> bool) -> bool {
    match drive_absolute(&path.to_string_lossy()) {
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
            // Only `\\?\` in exactly this spelling is taken literally by
            // Windows. The others are normalized, and `..` removes the drive.
            "//?/C:/../UNC/server/share/id",
            "//?/C:/id",
            r"\\?/C:/id",
            r"\\?/C:\id",
            r"//?\C:\id",
            r"/\?\C:\id",
            r"\/?\C:\id",
            r"\\?\C:\..\UNC\server\share\id",
            r"\\?\C:\a\..\id",
            r"\\?\C:\a/../../UNC/server/share/id",
            r"\\?\C:/id",
        ] {
            assert!(classify(Path::new(p), local), "{p}");
        }
        for p in [
            r"C:\Users\a\.ssh\id",
            r"\\?\C:\long\id",
            r"z:\keys\id",
            "C:/Users/a/id",
            r"C:\a\..\b",
            "C:/a/../b",
            r"\\?\C:\a..b\id..",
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

    /// Windows hands out the `\\?\` form itself, for example from
    /// `canonicalize`. Such a path must not count as network.
    #[cfg(windows)]
    #[test]
    fn verbatim_paths_from_windows_pass() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("id");
        std::fs::write(&file, "x").unwrap();
        let verbatim = std::fs::canonicalize(&file).unwrap();
        assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
        assert!(!reaches_network(&verbatim));
        // As the target of a link. Needs developer mode or admin.
        let link = dir.path().join("link");
        if std::os::windows::fs::symlink_file(&verbatim, &link).is_ok() {
            assert!(!reaches_network(&link));
        }
        // A target with `..` behind the prefix goes through the same rule.
        let odd = dir.path().join("odd");
        let target = r"\\?\C:\..\UNC\server\share\id";
        if std::os::windows::fs::symlink_file(target, &odd).is_ok() {
            assert!(reaches_network(&odd));
        }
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
