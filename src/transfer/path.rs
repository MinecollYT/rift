//! Path rules for file transfer. Every name a server sends is untrusted: it
//! must not climb out of the local folder it is downloaded into, alias a
//! Windows device, or smuggle a second FTP command into the control channel.
//!
//! Local paths are Windows paths (`Path`), remote ones plain strings with `/`.
//! [`safe_local_name`] guards the way from the server to the disk,
//! [`remote_path_ok`] and [`remote_join`] the way back.

use std::path::{Path, PathBuf};

/// Longest local file name accepted, in characters. NTFS allows 255 UTF-16
/// units; a name with emojis can have more units than characters and is then
/// refused by Windows itself when the file is created.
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

/// Whether `name` names one entry directly inside a remote folder: not
/// empty, not `.` or `..`, and without a `/`. Listings drop every other
/// name, so a server cannot make the panel act outside the listed folder.
pub fn is_segment(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

/// `dir` + `/` + `name` for the server, or `None` if `name` is not a single
/// segment (see [`is_segment`]) or the result has CR, LF or NUL.
pub fn remote_join(dir: &str, name: &str) -> Option<String> {
    if !is_segment(name) {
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

/// Parent folder of a remote path (`/a/b` -> `/a`, `/a` -> `/`), `None`
/// for `/` itself or a path without folders.
pub fn remote_parent(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.rfind('/') {
        Some(0) => Some("/".into()),
        Some(i) => Some(trimmed[..i].to_string()),
        None => None,
    }
}

/// What the user typed into the path bar, resolved against `cwd`: absolute
/// stays, relative is appended, `.` and `..` are folded (never above `/`),
/// repeated slashes collapse. `~` alone or `~/x` start at `home`.
/// `None` if the result has CR, LF or NUL.
pub fn resolve_remote(cwd: &str, home: &str, input: &str) -> Option<String> {
    let input = input.trim_matches(|c: char| c == ' ' || c == '\t');
    let base = if input == "~" || input.starts_with("~/") {
        format!("{home}/{}", input.trim_start_matches('~'))
    } else if input.starts_with('/') {
        input.to_string()
    } else {
        format!("{cwd}/{input}")
    };
    // Fold the path segment by segment; `..` at the top has nothing to remove.
    let mut parts: Vec<&str> = Vec::new();
    for seg in base.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let out = format!("/{}", parts.join("/"));
    (!out.contains(['\r', '\n', '\0'])).then_some(out)
}

/// Breadcrumbs of an absolute remote path: `(label, path)` from `/` down.
pub fn crumbs(path: &str) -> Vec<(String, String)> {
    let mut out = vec![("/".to_string(), "/".to_string())];
    let mut acc = String::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        acc.push('/');
        acc.push_str(seg);
        out.push((seg.to_string(), acc.clone()));
    }
    out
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

    #[test]
    fn parents_resolution_and_crumbs() {
        assert_eq!(remote_parent("/a/b"), Some("/a".into()));
        assert_eq!(remote_parent("/a/b/"), Some("/a".into()));
        assert_eq!(remote_parent("/a"), Some("/".into()));
        assert_eq!(remote_parent("/"), None);
        assert_eq!(remote_parent("rel"), None);
        let r = |input| resolve_remote("/srv/www", "/home/me", input);
        assert_eq!(r("logs"), Some("/srv/www/logs".into()));
        assert_eq!(r("../etc//x/./"), Some("/srv/etc/x".into()));
        assert_eq!(r("/../../.."), Some("/".into()));
        assert_eq!(r("~"), Some("/home/me".into()));
        assert_eq!(r("~/a"), Some("/home/me/a".into()));
        assert_eq!(r("~x"), Some("/srv/www/~x".into()));
        assert_eq!(r("a\nb"), None);
        assert_eq!(
            crumbs("/var/log"),
            vec![
                ("/".to_string(), "/".to_string()),
                ("var".to_string(), "/var".to_string()),
                ("log".to_string(), "/var/log".to_string()),
            ]
        );
        assert_eq!(crumbs("/").len(), 1);
    }
}
