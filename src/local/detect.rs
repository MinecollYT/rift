//! Finds the local shells on this PC: PowerShell 7, Windows PowerShell, the
//! Command Prompt and the WSL distributions. [`detect`] looks at files and
//! starts `wsl.exe`, so it runs on a background thread (see
//! [`super::detect_in_background`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

/// Shells found on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detected {
    /// PowerShell 7 (`pwsh.exe`).
    pub pwsh: Option<PathBuf>,
    /// Windows PowerShell 5.1.
    pub powershell: Option<PathBuf>,
    /// The Command Prompt.
    pub cmd: Option<PathBuf>,
    /// Names of the WSL distributions, in the order `wsl.exe -l -q` lists them.
    pub wsl: Vec<String>,
}

/// Longest WSL distribution name accepted.
const MAX_DISTRO: usize = 64;
/// How long `wsl.exe -l -q` may take. It is killed after that.
const WSL_TIMEOUT: Duration = Duration::from_secs(10);

/// Whether `name` can be the name of a WSL distribution. WSL itself only allows
/// letters, digits, `.`, `_` and `-`. Everything else is rejected here, so a
/// name can never bring quotes, spaces or an option into a command line.
pub fn valid_distro(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_DISTRO
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Whether this is a distribution that Docker Desktop or Rancher Desktop uses
/// internally. They have no usable shell, and Windows Terminal hides them too.
fn helper_distro(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("docker-desktop") || n.starts_with("rancher-desktop")
}

/// The text that `wsl.exe` printed. It writes UTF-16 with or without a byte
/// order mark, or UTF-8 if the user has set `WSL_UTF8=1`.
pub fn decode_output(bytes: &[u8]) -> String {
    // Without a mark, a zero as second byte gives UTF-16 away: distribution
    // names are ASCII, so every second byte is zero.
    let utf16 = bytes.starts_with(&[0xFF, 0xFE])
        || (bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes[1] == 0);
    if utf16 {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// The distribution names in the output of `wsl.exe -l -q`, in its order.
/// Leaves out duplicates, the helpers of Docker and Rancher, and lines that
/// cannot be a name, such as the message that nothing is installed.
pub fn parse_wsl_list(bytes: &[u8]) -> Vec<String> {
    let text = decode_output(bytes);
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let name = line
            .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0')
            .to_string();
        if valid_distro(&name) && !helper_distro(&name) && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The first file called `name` in the folders of `path`, a PATH value.
pub fn find_on_path(name: &str, path: &str) -> Option<PathBuf> {
    path.split(';')
        .map(|dir| dir.trim().trim_matches('"'))
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|p| p.is_file())
}

/// The folder `%SystemRoot%\System32`.
pub fn system32_dir() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
}

/// Looks for every shell. Blocks for as long as `wsl.exe` takes, so never call
/// it on the UI thread.
pub fn detect() -> Detected {
    let system32 = system32_dir();
    let path = std::env::var("PATH").unwrap_or_default();
    // The normal install folder first, then PATH for copies installed
    // elsewhere.
    let pwsh = std::env::var_os("ProgramFiles")
        .map(|p| PathBuf::from(p).join(r"PowerShell\7\pwsh.exe"))
        .filter(|p| p.is_file())
        .or_else(|| find_on_path("pwsh.exe", &path));
    let powershell =
        Some(system32.join(r"WindowsPowerShell\v1.0\powershell.exe")).filter(|p| p.is_file());
    let cmd = std::env::var_os("ComSpec")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| Some(system32.join("cmd.exe")).filter(|p| p.is_file()));
    let wsl_exe = system32.join("wsl.exe");
    let wsl = if wsl_exe.is_file() {
        list_distros(&wsl_exe)
    } else {
        Vec::new()
    };
    Detected {
        pwsh,
        powershell,
        cmd,
        wsl,
    }
}

/// Asks `wsl.exe` for the installed distributions, without showing a console
/// window. Any failure (WSL is not set up, nothing is installed, no answer in
/// time) gives an empty list.
#[cfg(windows)]
fn list_distros(wsl_exe: &Path) -> Vec<String> {
    use std::io::Read as _;
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Ok(mut child) = Command::new(wsl_exe)
        .args(["-l", "-q"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    else {
        return Vec::new();
    };
    let Some(mut stdout) = child.stdout.take() else {
        return Vec::new();
    };
    // Read on a thread of its own, so that a `wsl.exe` that hangs does not hold
    // up the timeout below.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.by_ref().take(64 * 1024).read_to_end(&mut buf);
        buf
    });
    let status = wait_or_kill(&mut child, WSL_TIMEOUT);
    let out = reader.join().unwrap_or_default();
    match status {
        Some(s) if s.success() => parse_wsl_list(&out),
        _ => Vec::new(),
    }
}

/// Waits for `child` to end, at most `timeout`; a child still running then is
/// killed. `None` if it did not end by itself.
#[cfg(windows)]
fn wait_or_kill(
    child: &mut std::process::Child,
    timeout: Duration,
) -> Option<std::process::ExitStatus> {
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(not(windows))]
fn list_distros(_: &Path) -> Vec<String> {
    let _ = WSL_TIMEOUT;
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str, bom: bool) -> Vec<u8> {
        let mut out = if bom { vec![0xFF, 0xFE] } else { Vec::new() };
        out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        out
    }

    #[test]
    fn wsl_list_is_utf16_with_crlf() {
        let out = utf16("Ubuntu-24.04\r\nDebian\r\ndocker-desktop\r\n\r\n", false);
        assert_eq!(parse_wsl_list(&out), ["Ubuntu-24.04", "Debian"]);
    }

    #[test]
    fn wsl_list_with_bom_and_nul_padding() {
        let mut out = utf16("\u{feff}kali-linux\r\nopenSUSE-Tumbleweed\r\n", true);
        out.extend([0, 0]);
        assert_eq!(parse_wsl_list(&out), ["kali-linux", "openSUSE-Tumbleweed"]);
    }

    #[test]
    fn wsl_list_in_utf8_mode() {
        assert_eq!(
            parse_wsl_list(b"Ubuntu\nUbuntu\nAlpine\n"),
            ["Ubuntu", "Alpine"]
        );
    }

    #[test]
    fn invalid_names_are_dropped() {
        let out = utf16(
            "Ubuntu (Default)\r\nfoo&calc\r\n\"x\"\r\n-d\r\nArch\r\n",
            false,
        );
        assert_eq!(parse_wsl_list(&out), ["Arch"]);
        assert!(!valid_distro(&"a".repeat(65)));
        assert!(valid_distro("Ubuntu_22.04-LTS"));
    }

    #[test]
    fn no_distributions_message_gives_nothing_usable() {
        // Without distributions wsl prints a sentence (and fails); its words
        // with spaces never pass as names.
        let out = utf16(
            "Windows Subsystem for Linux has no installed distributions.\r\n",
            false,
        );
        assert!(parse_wsl_list(&out).is_empty());
        assert!(parse_wsl_list(&[]).is_empty());
    }

    #[test]
    fn path_search_finds_the_first_folder_with_the_file() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(b.path().join("pwsh.exe"), b"").unwrap();
        let path = format!(
            "{};\"{}\";;{}",
            a.path().display(),
            b.path().display(),
            a.path().display()
        );
        assert_eq!(
            find_on_path("pwsh.exe", &path),
            Some(b.path().join("pwsh.exe"))
        );
        assert_eq!(find_on_path("nope.exe", &path), None);
    }
}
