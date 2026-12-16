//! "Open in editor": a remote file is downloaded into a private temp
//! folder, opened in an editor, watched, and uploaded again on save.
//!
//! Layout: `%TEMP%\Rift-edit\<pid>-<random>\` per Rift process, below it
//! one folder per file panel (removed when the panel closes) and one random
//! folder per opened file, holding the file under a sanitized version of
//! its remote name (so the editor shows the real name and extension).
//! `%TEMP%` is inside the user profile and readable only by the user.
//!
//! Nothing downloaded is executed: only plain text types are handed to the
//! shell's default app, everything else opens in Notepad (see [`is_inert`]).
//!
//! The file panel (`ui::files`) drives this: it polls the local copy every
//! [`POLL`], asks its [`SaveWatch`] whether a save is complete, and compares
//! [`RemoteStamp`]s before it overwrites the file on the server.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use super::Entry;
use super::path::safe_local_name;

/// Name of the folder in `%TEMP%` holding all edit sessions.
const ROOT_NAME: &str = "Rift-edit";

/// Longest temp file name (the folder path above it is long too).
const MAX_TEMP_NAME: usize = 120;

/// Longest extension (with its dot, in bytes) that survives cutting a name.
/// Anything longer is hardly a file type.
const MAX_KEPT_EXT: usize = 16;

/// Wait after the last local change before uploading.
pub const DEBOUNCE: Duration = Duration::from_millis(1000);

/// How often the local file is checked for changes (a local stat only).
pub const POLL: Duration = Duration::from_millis(500);

/// `name` from the server turned into a file name that is always safe in
/// a local folder: forbidden characters and control characters become
/// `_`, trailing dots and spaces are dropped, device names get a `_`
/// prefix, overlong names are cut keeping the extension, an empty result
/// becomes `file`. Unlike downloads this rewrites instead of refusing,
/// since the folder is Rift's own and the upload goes back by remote path.
pub fn temp_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    while s.ends_with(['.', ' ']) {
        s.pop();
    }
    if s.chars().count() > MAX_TEMP_NAME {
        let ext: String = match s.rfind('.') {
            Some(i) if s.len() - i <= MAX_KEPT_EXT && i > 0 => s[i..].to_string(),
            _ => String::new(),
        };
        let keep = MAX_TEMP_NAME - ext.chars().count();
        let stem: String = s.chars().take(keep).collect();
        s = format!("{}{ext}", stem.trim_end_matches(['.', ' ']));
    }
    if s.is_empty() || s == "." || s == ".." {
        s = "file".into();
    }
    if safe_local_name(&s).is_none() {
        // Only device names (`CON`, `com1.txt`) are left to fail.
        s = format!("_{s}");
    }
    debug_assert!(safe_local_name(&s).is_some(), "{s:?}");
    s
}

/// Plain text types whose Windows default app only shows or edits them.
/// Only these go to the default app; everything else (programs, scripts,
/// shortcuts, installers, certificates, HTML, unknown types, no extension)
/// opens in Notepad. An allowlist, because the list of types Windows or an
/// installed tool would run is open-ended.
const INERT: &[&str] = &[
    "txt",
    "text",
    "log",
    "conf",
    "cfg",
    "cnf",
    "ini",
    "json",
    "jsonc",
    "yml",
    "yaml",
    "toml",
    "md",
    "markdown",
    "rst",
    "xml",
    "csv",
    "tsv",
    "env",
    "properties",
    "sql",
    "css",
    "scss",
    "less",
    "diff",
    "patch",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hpp",
    "hh",
    "rs",
    "go",
    "java",
    "kt",
    "kts",
    "cs",
    "swift",
    "dart",
    "ts",
    "tsx",
    "jsx",
    "vue",
    "svelte",
    "gradle",
    "proto",
    "graphql",
    "tf",
    "hcl",
    "nginx",
    "service",
    "socket",
    "timer",
    "mount",
    "conf-available",
    "rules",
    "list",
    "sources",
    "repo",
    "lock",
    "dockerignore",
    "gitignore",
    "editorconfig",
];

/// Whether `path` may be opened with the Windows default app (a plain
/// text type from [`INERT`]). Everything else opens in Notepad.
pub fn is_inert(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| INERT.contains(&ext.to_ascii_lowercase().as_str()))
}

/// What the server said about a file when it was last downloaded or
/// uploaded; compared before overwriting it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteStamp {
    pub size: u64,
    pub modified: Option<SystemTime>,
}

impl RemoteStamp {
    /// The stamp of an entry from `stat` or a listing.
    pub fn of(e: &Entry) -> Self {
        Self {
            size: e.size,
            modified: e.modified,
        }
    }
}

/// Whether the remote file changed since `known` (someone else saved it):
/// a different size, or a different modification time when both are known.
pub fn remote_changed(known: &RemoteStamp, now: &RemoteStamp) -> bool {
    if known.size != now.size {
        return true;
    }
    match (known.modified, now.modified) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    }
}

/// Whether a file of `size` bytes may be opened with the limit `max_mb`
/// (0 = no limit).
pub fn within_limit(size: u64, max_mb: u32) -> bool {
    max_mb == 0 || size <= u64::from(max_mb) * 1024 * 1024
}

/// Size and modification time of the local copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalStamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl LocalStamp {
    /// Looks at the file now. Fails while an editor has it deleted or renamed.
    pub fn read(path: &Path) -> io::Result<Self> {
        let m = std::fs::metadata(path)?;
        Ok(Self {
            len: m.len(),
            modified: m.modified().ok(),
        })
    }
}

/// Decides when a saved local copy goes back up: after it changed and then
/// stayed the same for [`DEBOUNCE`] (editors often write in several steps).
#[derive(Debug, Clone)]
pub struct SaveWatch {
    /// What was last uploaded (or downloaded).
    synced: LocalStamp,
    /// Last state seen and since when it has not changed.
    seen: LocalStamp,
    since: Instant,
}

impl SaveWatch {
    /// Starts watching a copy that is equal to the file on the server.
    pub fn new(synced: LocalStamp, now: Instant) -> Self {
        Self {
            synced,
            seen: synced,
            since: now,
        }
    }

    /// Feeds one look at the file. True when it should be uploaded now; the
    /// caller then reports the upload with [`Self::uploaded`].
    pub fn poll(&mut self, stamp: LocalStamp, now: Instant) -> bool {
        if stamp != self.seen {
            self.seen = stamp;
            self.since = now;
            return false;
        }
        stamp != self.synced && now.duration_since(self.since) >= DEBOUNCE
    }

    /// The state `stamp` is on the server now (also after "skip", so the
    /// same save is not offered again).
    pub fn uploaded(&mut self, stamp: LocalStamp) {
        self.synced = stamp;
    }
}

/// `%TEMP%\Rift-edit\<pid>-<random>`, created on first use. Older folders
/// of Rift processes that are gone are removed then too.
pub fn process_root() -> io::Result<PathBuf> {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    if let Some(p) = ROOT.get() {
        return Ok(p.clone());
    }
    let base = std::env::temp_dir().join(ROOT_NAME);
    std::fs::create_dir_all(&base)?;
    sweep_stale(&base);
    let dir = base.join(format!("{}-{}", std::process::id(), random_hex()));
    std::fs::create_dir(&dir)?;
    // Two threads may get here at once. The first folder wins; the other one
    // stays empty and goes with `remove_process_root`.
    Ok(ROOT.get_or_init(|| dir).clone())
}

/// Removes this process's edit folder (app quit). Best effort.
pub fn remove_process_root() {
    let base = std::env::temp_dir().join(ROOT_NAME);
    let prefix = format!("{}-", std::process::id());
    if let Ok(dir) = std::fs::read_dir(&base) {
        for e in dir.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

/// A new, empty folder for one file panel below the process root.
pub fn new_session_dir() -> io::Result<PathBuf> {
    let dir = process_root()?.join(random_hex());
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

/// Path for the local copy of the remote file `name`: a new random folder
/// in `session` with the sanitized name inside. The folder is created.
pub fn local_copy_path(session: &Path, name: &str) -> io::Result<PathBuf> {
    let dir = session.join(random_hex());
    std::fs::create_dir(&dir)?;
    Ok(dir.join(temp_name(name)))
}

/// Marks a downloaded file as coming from the internet (Mark of the Web),
/// so Windows warns before anything runs it. Best effort: the mark is an NTFS
/// stream next to the content, which other file systems do not have. Zone 3 is
/// "Internet".
pub fn mark_of_the_web(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(PathBuf::from(stream), "[ZoneTransfer]\r\nZoneId=3\r\n");
}

/// How the local copy is opened.
#[derive(Debug, PartialEq, Eq)]
pub enum Launch {
    /// The caller asks the shell for the default app.
    DefaultApp,
    /// Started directly (custom editor, or Notepad for risky types).
    Started,
}

/// Opens `path` in `editor` (a program path), always when one is set.
/// Without one, plain text types ([`is_inert`]) go to the Windows default
/// app and everything else opens in Notepad. A program is started directly
/// with the path as its only argument, never through a shell.
pub fn launch(path: &Path, editor: &str) -> io::Result<Launch> {
    let editor = editor.trim().trim_matches('"');
    if !editor.is_empty() {
        std::process::Command::new(editor).arg(path).spawn()?;
        return Ok(Launch::Started);
    }
    if !is_inert(path) {
        let windir = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let notepad = PathBuf::from(windir).join("System32").join("notepad.exe");
        std::process::Command::new(notepad).arg(path).spawn()?;
        return Ok(Launch::Started);
    }
    Ok(Launch::DefaultApp)
}

/// 16 random hex digits for a folder name nobody can guess beforehand.
fn random_hex() -> String {
    let mut b = [0u8; 8];
    rand::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Removes `<pid>-*` folders in `base` whose process is not running: left
/// over when Rift crashed or the PC was switched off. Windows reuses process
/// ids, so a folder may survive until a later start.
fn sweep_stale(base: &Path) {
    let Ok(dir) = std::fs::read_dir(base) else {
        return;
    };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.split('-').next().and_then(|p| p.parse::<u32>().ok()) else {
            continue;
        };
        if pid != std::process::id() && !process_alive(pid) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Whether a process with this id runs. One that cannot be opened counts as
/// gone.
#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: plain Win32 calls; the handle is closed before returning.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// Elsewhere nothing is swept.
#[cfg(not(windows))]
fn process_alive(_pid: u32) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_names_are_always_safe() {
        for (input, want) in [
            ("notes.txt", "notes.txt"),
            ("../../etc/passwd", ".._.._etc_passwd"),
            ("..", "file"),
            (".", "file"),
            ("", "file"),
            ("a:b*c?.log", "a_b_c_.log"),
            ("CON", "_CON"),
            ("com1.txt", "_com1.txt"),
            ("trail. . ", "trail"),
            ("x\r\ny\0", "x__y_"),
            ("C:\\Windows\\x.ini", "C__Windows_x.ini"),
            ("\\\\server\\share", "__server_share"),
            ("file.txt:Zone.Identifier", "file.txt_Zone.Identifier"),
        ] {
            let got = temp_name(input);
            assert_eq!(got, want, "{input:?}");
            assert!(safe_local_name(&got).is_some(), "{input:?} -> {got:?}");
        }
        let long = format!("{}.conf", "a".repeat(400));
        let got = temp_name(&long);
        assert!(got.ends_with(".conf") && got.chars().count() <= MAX_TEMP_NAME);
        assert!(safe_local_name(&temp_name(&"ü".repeat(300))).is_some());
    }

    #[test]
    fn local_copy_stays_inside_the_session() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["../escape.txt", "..", "a/b", "C:\\x", "CON"] {
            let p = local_copy_path(tmp.path(), name).unwrap();
            let parent = p.parent().unwrap();
            assert_eq!(parent.parent().unwrap(), tmp.path(), "{name:?}");
            assert!(parent.is_dir());
            assert_eq!(p.components().count(), tmp.path().components().count() + 2);
        }
        let a = local_copy_path(tmp.path(), "same.txt").unwrap();
        let b = local_copy_path(tmp.path(), "same.txt").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn only_plain_text_goes_to_the_default_app() {
        for p in [
            "a.exe",
            "A.BAT",
            "x.ps1",
            "y.lnk",
            "z.js",
            "s.hta",
            "m.msi",
            "q.Url",
            "r.sh",
            "c.pyc",
            "w.pyw",
            "z.pyzw",
            "j.jnlp",
            "t.tcl",
            "d.ade",
            "e.adp",
            "f.mde",
            "g.shb",
            "h.shs",
            "i.sct",
            "k.cer",
            "l.crt",
            "n.der",
            "o.html",
            "p.htm",
            "q.svg",
            "r.py",
            "s.php",
            "t.vbs",
            "u.scr",
            "v.cmd",
            "w.reg",
            "x.chm",
            "y.iso",
            "Makefile",
            ".bashrc",
            "noext",
            "a.txt.exe",
            "a.txt.",
        ] {
            assert!(!is_inert(Path::new(p)), "{p}");
        }
        for p in [
            "a.txt", "b.conf", "c.JSON", "d.yml", "e.log", "f.ini", "g.toml", "h.md",
        ] {
            assert!(is_inert(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn conflict_detection() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let t1 = t0 + Duration::from_secs(1);
        let known = RemoteStamp {
            size: 10,
            modified: Some(t0),
        };
        assert!(!remote_changed(&known, &known));
        assert!(remote_changed(
            &known,
            &RemoteStamp {
                size: 11,
                modified: Some(t0)
            }
        ));
        assert!(remote_changed(
            &known,
            &RemoteStamp {
                size: 10,
                modified: Some(t1)
            }
        ));
        // FTP without MLST: no time, size decides.
        assert!(!remote_changed(
            &known,
            &RemoteStamp {
                size: 10,
                modified: None
            }
        ));
        assert!(within_limit(20 * 1024 * 1024, 20));
        assert!(!within_limit(20 * 1024 * 1024 + 1, 20));
        assert!(within_limit(u64::MAX, 0));
    }

    #[test]
    fn save_is_uploaded_once_after_it_settles() {
        let start = Instant::now();
        let s0 = LocalStamp {
            len: 1,
            modified: None,
        };
        let s1 = LocalStamp {
            len: 2,
            modified: None,
        };
        let s2 = LocalStamp {
            len: 3,
            modified: None,
        };
        let at = |ms| start + Duration::from_millis(ms);
        let mut w = SaveWatch::new(s0, start);
        assert!(!w.poll(s0, at(5000)), "unchanged file is not uploaded");
        assert!(!w.poll(s1, at(5500)), "change seen, not settled");
        assert!(!w.poll(s2, at(6000)), "still being written");
        assert!(!w.poll(s2, at(6500)));
        assert!(w.poll(s2, at(7000)), "settled for the debounce time");
        w.uploaded(s2);
        assert!(!w.poll(s2, at(9000)), "no second upload of the same save");
    }

    #[test]
    fn session_dirs_are_separate_and_removable() {
        let a = new_session_dir().unwrap();
        let b = new_session_dir().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.parent(), b.parent());
        assert!(
            a.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&format!("{}-", std::process::id()))
        );
        std::fs::remove_dir_all(&a).unwrap();
        std::fs::remove_dir_all(&b).unwrap();
    }
}
