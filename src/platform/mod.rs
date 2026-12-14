//! Platform layer. Everything OS-specific goes through here so a Linux port
//! only has to add a sibling of `windows.rs`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub mod instance;
pub mod netpath;
#[cfg(windows)]
pub mod ssh_handler;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;
#[cfg(windows)]
pub use windows::animations_enabled;
#[cfg(windows)]
pub use windows::apply_backdrop;
#[cfg(windows)]
pub use windows::beep;
#[cfg(windows)]
pub use windows::font_family_installed;
#[cfg(windows)]
pub use windows::local_time;
#[cfg(windows)]
pub use windows::process_age;
#[cfg(windows)]
pub use windows::set_dark_backdrop;
#[cfg(windows)]
pub use windows::{
    hello_available, hello_verify, hide_cursor, input_idle_time, session_locked, window_handle,
};

/// A file with this name next to `rift.exe` switches on portable mode.
pub const PORTABLE_MARKER: &str = "rift.portable";

/// Folder that holds `config.toml` and `profiles\`.
///
/// Order: `rift.portable` next to the exe -> exe folder; else the
/// `HKCU\Software\Rift\ConfigDir` registry value; else `%APPDATA%\Rift`.
pub fn config_dir() -> PathBuf {
    resolve_config_dir(
        exe_dir().as_deref(),
        || sys::read_registry_path(sys::REGISTRY_KEY, sys::CONFIG_DIR_VALUE),
        sys::default_config_dir,
    )
}

/// Rift runs in portable mode (`rift.portable` next to the exe). Checked
/// once; the marker does not come and go while Rift runs.
pub fn portable_mode() -> bool {
    static PORTABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PORTABLE.get_or_init(|| exe_dir().is_some_and(|d| is_portable(&d)))
}

/// Moves the config folder to `new` and remembers it in the registry.
///
/// Copies every file, verifies the copies byte for byte, writes the registry
/// value and only then deletes the old files. On any failure before the
/// registry write the new copies are removed again and the old folder stays
/// as it was. Refused in portable mode, where the exe folder always wins.
pub fn set_config_dir(new: &Path) -> io::Result<()> {
    if exe_dir().is_some_and(|d| is_portable(&d)) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "portable mode: the config folder is fixed next to rift.exe",
        ));
    }
    if !new.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "config folder must be an absolute path",
        ));
    }
    move_config_dir(&config_dir(), new, |dir| {
        sys::write_registry_path(sys::REGISTRY_KEY, sys::CONFIG_DIR_VALUE, dir)
    })
}

/// The user's home folder (`~` in OpenSSH paths).
pub fn home_dir() -> PathBuf {
    sys::home_dir()
}

/// `%USERPROFILE%\.ssh\config`, OpenSSH's client config.
pub fn ssh_config_path() -> PathBuf {
    sys::home_dir().join(".ssh").join("config")
}

/// PuTTY saved sessions (import-relevant values only).
pub fn putty_sessions() -> io::Result<Vec<crate::import::PuttySession>> {
    sys::read_putty_sessions(sys::PUTTY_SESSIONS_KEY)
}

/// The user's `MobaXterm.ini`: the one MobaXterm last used (registry
/// `LastIniPath`, also portable installs), else `%APPDATA%\MobaXterm` or
/// `Documents\MobaXterm`. Only local paths are looked at.
pub fn mobaxterm_ini() -> Option<PathBuf> {
    let home = sys::home_dir();
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    sys::read_registry_path(sys::MOBAXTERM_KEY, "LastIniPath")
        .into_iter()
        .chain(appdata.map(|a| a.join("MobaXterm").join("MobaXterm.ini")))
        .chain([home
            .join("Documents")
            .join("MobaXterm")
            .join("MobaXterm.ini")])
        .find(|p| p.is_absolute() && !netpath::is_network_path(p) && p.is_file())
}

/// WinSCP stored sessions (import-relevant values only): the registry, or
/// if that has none, a `WinSCP.ini` in `%APPDATA%` or next to an installed
/// `WinSCP.exe`.
pub fn winscp_sessions() -> io::Result<Vec<crate::import::WinscpSession>> {
    let reg = sys::read_winscp_sessions(sys::WINSCP_SESSIONS_KEY)?;
    if reg.iter().any(|s| s.key != "Default%20Settings") {
        return Ok(reg);
    }
    match winscp_ini() {
        Some(p) => Ok(crate::import::winscp_ini(&fs::read_to_string(p)?)),
        None => Ok(reg),
    }
}

fn winscp_ini() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for var in [
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
    ] {
        if let Some(v) = std::env::var_os(var) {
            let v = PathBuf::from(v);
            dirs.push(match var {
                "APPDATA" => v,
                "LOCALAPPDATA" => v.join("Programs").join("WinSCP"),
                _ => v.join("WinSCP"),
            });
        }
    }
    dirs.into_iter()
        .map(|d| d.join("WinSCP.ini"))
        .find(|p| !netpath::is_network_path(p) && p.is_file())
}

/// XPipe's storage folder: `storageDirectory` from its settings if that is
/// a local absolute path, else `%USERPROFILE%\.xpipe\storage`. `None` if
/// it has no `stores` folder.
pub fn xpipe_storage() -> Option<PathBuf> {
    let base = sys::home_dir().join(".xpipe");
    let custom = fs::read_to_string(base.join("settings").join("preferences.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["storageDirectory"].as_str().map(PathBuf::from))
        .filter(|p| p.is_absolute() && !netpath::is_network_path(p));
    custom
        .into_iter()
        .chain([base.join("storage")])
        .find(|p| p.join("stores").is_dir())
}

/// Import sources that have data on this PC: `~/.ssh/config`, PuTTY,
/// MobaXterm, WinSCP, XPipe. File and registry checks only; never call on
/// the UI thread.
pub fn import_sources_found() -> Vec<crate::import::Source> {
    use crate::import::Source;
    let mut out = Vec::new();
    if ssh_config_path().is_file() {
        out.push(Source::SshConfig);
    }
    if putty_sessions().is_ok_and(|s| s.iter().any(|s| s.key != "Default%20Settings")) {
        out.push(Source::Putty);
    }
    if mobaxterm_ini().is_some() {
        out.push(Source::MobaXterm);
    }
    if winscp_sessions().is_ok_and(|s| s.iter().any(|s| s.key != "Default%20Settings")) {
        out.push(Source::WinScp);
    }
    if xpipe_storage().is_some() {
        out.push(Source::XPipe);
    }
    out
}

/// `%USERPROFILE%\.ssh\known_hosts`, shared with OpenSSH.
pub fn known_hosts_path() -> PathBuf {
    sys::home_dir().join(".ssh").join("known_hosts")
}

/// Folder of `rift.exe` (the install folder; the installer puts the license
/// files next to it).
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

fn is_portable(exe_dir: &Path) -> bool {
    exe_dir.join(PORTABLE_MARKER).is_file()
}

/// Pure resolution order, lookups are lazy so portable mode never touches
/// the registry.
fn resolve_config_dir(
    exe_dir: Option<&Path>,
    registry: impl FnOnce() -> Option<PathBuf>,
    default: impl FnOnce() -> PathBuf,
) -> PathBuf {
    if let Some(dir) = exe_dir.filter(|d| is_portable(d)) {
        return dir.to_path_buf();
    }
    registry().unwrap_or_else(default)
}

/// Copy, verify, `commit`, then delete the old files. See [`set_config_dir`].
fn move_config_dir(
    old: &Path,
    new: &Path,
    commit: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    // Compare what the paths resolve to: on Windows the same folder can be
    // spelled with other casing, through a junction, a subst drive or an 8.3
    // name. Taking it for a different folder would delete the "old" files,
    // which are the very same files.
    let (old_real, new_real) = (resolve(old)?, resolve(new)?);
    if old_real == new_real {
        return Ok(());
    }
    if new_real.starts_with(&old_real) || old_real.starts_with(&new_real) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "new config folder must not be inside the old one or contain it",
        ));
    }

    let files = if old.is_dir() {
        list_files(old)?
    } else {
        Vec::new()
    };
    fs::create_dir_all(new)?;

    let mut created = Vec::new();
    let result = copy_and_verify(old, new, &files, &mut created).and_then(|()| commit(new));
    if let Err(e) = result {
        for path in &created {
            let _ = fs::remove_file(path);
        }
        return Err(e);
    }

    // The move is committed. Leftovers in the old folder are harmless, so
    // cleanup errors are ignored instead of reported as a failed move.
    for rel in &files {
        let _ = fs::remove_file(old.join(rel));
    }
    remove_empty_dirs(old);
    Ok(())
}

/// `path` with links, casing and short names resolved: the deepest existing
/// ancestor canonicalized, the not yet existing rest appended as given.
fn resolve(path: &Path) -> io::Result<PathBuf> {
    let mut rest = Vec::new();
    let mut cur = path;
    loop {
        match fs::canonicalize(cur) {
            Ok(mut real) => {
                real.extend(rest.iter().rev());
                return Ok(real);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (cur.parent(), cur.file_name()) else {
                    return Err(e);
                };
                rest.push(name.to_os_string());
                cur = parent;
            }
            Err(e) => return Err(e),
        }
    }
}

fn copy_and_verify(
    old: &Path,
    new: &Path,
    files: &[PathBuf],
    created: &mut Vec<PathBuf>,
) -> io::Result<()> {
    for rel in files {
        let (src, dst) = (old.join(rel), new.join(rel));
        if dst.exists() {
            // Identical leftovers (e.g. from an earlier, interrupted move)
            // are fine; anything else would be silently overwritten.
            if fs::read(&src)? == fs::read(&dst)? {
                continue;
            }
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists in the new folder", rel.display()),
            ));
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&src, &dst)?;
        created.push(dst);
    }
    for rel in files {
        if fs::read(old.join(rel))? != fs::read(new.join(rel))? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("copy of {} does not match the original", rel.display()),
            ));
        }
    }
    Ok(())
}

/// Regular files below `root`, as paths relative to it. Links are skipped.
fn list_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for entry in fs::read_dir(root.join(&rel))? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let child = rel.join(entry.file_name());
            if ty.is_dir() {
                stack.push(child);
            } else if ty.is_file() {
                out.push(child);
            }
        }
    }
    Ok(out)
}

/// Removes `dir` and its subfolders bottom-up, but only those that are empty.
fn remove_empty_dirs(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty_dirs(&entry.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write(path: &Path, data: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn font_family_check() {
        // Ships with every Windows; family names match case-insensitively.
        assert!(font_family_installed("Courier New"));
        assert!(font_family_installed("courier new"));
        // A partial name, as while typing one.
        assert!(!font_family_installed("Courier Ne"));
        assert!(!font_family_installed(""));
    }

    #[test]
    fn portable_marker_wins_over_registry() {
        let exe = TempDir::new().unwrap();
        write(&exe.path().join(PORTABLE_MARKER), "");
        let dir = resolve_config_dir(
            Some(exe.path()),
            || panic!("registry must not be read in portable mode"),
            || PathBuf::from(r"C:\appdata\Rift"),
        );
        assert_eq!(dir, exe.path());
    }

    #[test]
    fn registry_wins_over_appdata() {
        let exe = TempDir::new().unwrap();
        let dir = resolve_config_dir(
            Some(exe.path()),
            || Some(PathBuf::from(r"D:\cfg")),
            || PathBuf::from(r"C:\appdata\Rift"),
        );
        assert_eq!(dir, PathBuf::from(r"D:\cfg"));
    }

    #[test]
    fn appdata_is_the_default() {
        let dir = resolve_config_dir(None, || None, || PathBuf::from(r"C:\appdata\Rift"));
        assert_eq!(dir, PathBuf::from(r"C:\appdata\Rift"));
    }

    #[test]
    fn known_hosts_is_shared_with_openssh() {
        assert!(known_hosts_path().ends_with(r".ssh\known_hosts"));
    }

    #[test]
    fn move_copies_commits_then_removes_old() {
        let tmp = TempDir::new().unwrap();
        let (old, new) = (tmp.path().join("old"), tmp.path().join("new"));
        write(&old.join("config.toml"), "theme = 'dark'");
        write(&old.join("profiles").join("default.toml"), "[[connection]]");

        let mut committed = None;
        move_config_dir(&old, &new, |d| {
            // Copies must be complete before the pointer moves.
            assert!(d.join("profiles").join("default.toml").is_file());
            committed = Some(d.to_path_buf());
            Ok(())
        })
        .unwrap();

        assert_eq!(committed.as_deref(), Some(new.as_path()));
        assert_eq!(
            fs::read_to_string(new.join("config.toml")).unwrap(),
            "theme = 'dark'"
        );
        assert_eq!(
            fs::read_to_string(new.join("profiles").join("default.toml")).unwrap(),
            "[[connection]]"
        );
        assert!(!old.exists());
    }

    #[test]
    fn failed_commit_keeps_old_and_removes_copies() {
        let tmp = TempDir::new().unwrap();
        let (old, new) = (tmp.path().join("old"), tmp.path().join("new"));
        write(&old.join("config.toml"), "a");

        let err = move_config_dir(&old, &new, |_| Err(io::Error::other("registry"))).unwrap_err();

        assert_eq!(err.to_string(), "registry");
        assert_eq!(fs::read_to_string(old.join("config.toml")).unwrap(), "a");
        assert!(!new.join("config.toml").exists());
    }

    #[test]
    fn differing_file_in_target_is_never_overwritten() {
        let tmp = TempDir::new().unwrap();
        let (old, new) = (tmp.path().join("old"), tmp.path().join("new"));
        write(&old.join("config.toml"), "old");
        write(&old.join("profiles").join("a.toml"), "a");
        write(&new.join("profiles").join("a.toml"), "someone else's");

        let err = move_config_dir(&old, &new, |_| panic!("must not commit")).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(new.join("profiles").join("a.toml")).unwrap(),
            "someone else's"
        );
        assert!(old.join("config.toml").is_file());
    }

    #[test]
    fn identical_file_in_target_is_accepted() {
        let tmp = TempDir::new().unwrap();
        let (old, new) = (tmp.path().join("old"), tmp.path().join("new"));
        write(&old.join("config.toml"), "same");
        write(&new.join("config.toml"), "same");

        move_config_dir(&old, &new, |_| Ok(())).unwrap();

        assert_eq!(fs::read_to_string(new.join("config.toml")).unwrap(), "same");
        assert!(!old.exists());
    }

    #[test]
    fn nested_target_is_rejected() {
        let tmp = TempDir::new().unwrap();
        let old = tmp.path().join("old");
        write(&old.join("config.toml"), "x");

        let err =
            move_config_dir(&old, &old.join("sub"), |_| panic!("must not commit")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        let err = move_config_dir(&old, tmp.path(), |_| panic!("must not commit")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    /// The same folder spelled differently must not count as a move: the
    /// cleanup would delete the only copy of every file.
    #[test]
    fn same_folder_other_spelling_keeps_files() {
        let tmp = TempDir::new().unwrap();
        let old = tmp.path().join("cfg");
        write(&old.join("config.toml"), "keep");
        write(&old.join("keys").join("PrivateKey-x.bin"), "blob");
        let other = tmp.path().join("CFG").join(".").join("profiles").join("..");
        assert_ne!(old, other);

        move_config_dir(&old, &other, |_| panic!("must not commit")).unwrap();

        assert_eq!(fs::read_to_string(old.join("config.toml")).unwrap(), "keep");
        assert!(old.join("keys").join("PrivateKey-x.bin").is_file());
    }

    #[test]
    fn nested_target_other_spelling_is_rejected() {
        let tmp = TempDir::new().unwrap();
        let old = tmp.path().join("cfg");
        write(&old.join("config.toml"), "x");
        let err = move_config_dir(&old, &tmp.path().join("CFG").join("sub"), |_| {
            panic!("must not commit")
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(old.join("config.toml").is_file());
    }

    #[test]
    fn missing_old_folder_just_commits() {
        let tmp = TempDir::new().unwrap();
        let new = tmp.path().join("new");
        let mut committed = false;
        move_config_dir(&tmp.path().join("never-created"), &new, |_| {
            committed = true;
            Ok(())
        })
        .unwrap();
        assert!(committed);
        assert!(new.is_dir());
    }
}
