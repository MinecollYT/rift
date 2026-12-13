//! Path rules for file transfer. Every name a server sends is untrusted: it
//! must not climb out of the local folder it is downloaded into, alias a
//! Windows device, or smuggle a second FTP command into the control channel.

use std::path::{Path, PathBuf};

/// Longest local file name accepted (NTFS limit in UTF-16 units; counted in
/// chars here, which is never more).
const MAX_NAME: usize = 255;

/// `name` (one path segment from the server) as a file name that is safe to
/// create inside a local folder, or `None`. Rejects empty names, `.` and
/// `..`, separators (`/`, `\`), drive and stream syntax (`:`), the other
/// characters Windows forbids, control characters, trailing dots or spaces
/// (Windows strips them, so `a.` would alias `a`), and device names like
/// `CON` or `com1.txt`. Nothing is rewritten: a bad name is refused, not
/// guessed into a different file.
pub fn safe_local_name(name: &str) -> Option<&str> {
    let len = name.chars().count();
    if !(1..=MAX_NAME).contains(&len) || name == "." || name == ".." {
        return None;
    }
    if name.ends_with(['.', ' ']) {
        return None;
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return None;
    }
    // Reserved device names, with any extension too ("nul.tar.gz").
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let up = stem.to_ascii_uppercase();
    let reserved = matches!(
        up.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ((up.starts_with("COM") || up.starts_with("LPT"))
        && up.chars().count() == 4
        && matches!(up.chars().nth(3), Some('0'..='9' | '¹' | '²' | '³')));
    (!reserved).then_some(name)
}

/// `dir` joined with the server-supplied `name`, or `None` if the name is
/// not a plain, safe file name (see [`safe_local_name`]). The result is
/// always a direct child of `dir`.
pub fn local_target(dir: &Path, name: &str) -> Option<PathBuf> {
    let name = safe_local_name(name)?;
    let joined = dir.join(name);
    // Belt and braces: exactly one normal component was added.
    (joined.parent() == Some(dir) && joined.file_name() == Some(name.as_ref())).then_some(joined)
}

/// Last segment of a remote path (`/a/b.txt` -> `b.txt`). Trailing slashes
/// are ignored. Empty for `/` or an empty path.
pub fn remote_file_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// Whether `path` can be sent to a server. CR, LF and NUL are refused: on
/// FTP they would end the command line and start another one.
pub fn remote_path_ok(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\r', '\n', '\0'])
}

/// `dir` + `/` + `name` for the server, or `None` if `name` is not a single
/// segment (contains `/`, is `.` or `..`, empty) or has CR/LF/NUL.
pub fn remote_join(dir: &str, name: &str) -> Option<String> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return None;
    }
    let joined = if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    };
    remote_path_ok(&joined).then_some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_and_separators_are_refused() {
        for bad in [
            "",
            ".",
            "..",
            "../x",
            "..\\x",
            "a/b",
            "a\\b",
            "/etc/passwd",
            "C:\\Windows\\x",
            "C:x",
            "file.txt:stream",
            "\\\\server\\share",
            "x\0y",
            "line\nbreak",
            "tab\there",
            "what?",
            "star*",
            "pipe|",
            "quote\"",
            "<lt",
            "gt>",
        ] {
            assert_eq!(safe_local_name(bad), None, "{bad:?}");
            assert_eq!(local_target(Path::new("C:\\dl"), bad), None, "{bad:?}");
        }
    }

    #[test]
    fn windows_aliases_are_refused() {
        for bad in [
            "CON",
            "con",
            "Con.txt",
            "nul.tar.gz",
            "AUX",
            "prn.",
            "COM1",
            "com9.log",
            "LPT1",
            "lpt3.x",
            "COM¹",
            "CONIN$",
            "a.",
            "a ",
            "a...",
        ] {
            assert_eq!(safe_local_name(bad), None, "{bad:?}");
        }
        assert_eq!(safe_local_name(&"a".repeat(256)), None);
    }

    #[test]
    fn ordinary_names_pass_unchanged() {
        for ok in [
            "a",
            "report.pdf",
            ".bashrc",
            "..hidden",
            "a..b",
            "COM10",
            "console.log",
            "Grüße 漢字 😀.txt",
            " leading space",
            "LPT",
        ] {
            assert_eq!(safe_local_name(ok), Some(ok), "{ok:?}");
        }
        let dir = Path::new("C:\\dl");
        assert_eq!(local_target(dir, "a.txt"), Some(dir.join("a.txt")));
        assert_eq!(safe_local_name(&"a".repeat(255)).map(str::len), Some(255));
    }

    #[test]
    fn remote_names_and_joins() {
        assert_eq!(remote_file_name("/a/b.txt"), "b.txt");
        assert_eq!(remote_file_name("/a/dir/"), "dir");
        assert_eq!(remote_file_name("b"), "b");
        assert_eq!(remote_file_name("/"), "");
        assert_eq!(remote_join("/srv", "x"), Some("/srv/x".into()));
        assert_eq!(remote_join("/srv/", "x"), Some("/srv/x".into()));
        assert_eq!(remote_join("", "x"), Some("x".into()));
        for bad in ["", ".", "..", "a/b", "x\r\nDELE y", "x\0"] {
            assert_eq!(remote_join("/srv", bad), None, "{bad:?}");
        }
        assert!(!remote_path_ok("a\nb"));
        assert!(!remote_path_ok(""));
        assert!(remote_path_ok("/a b/ä"));
    }
}
