//! OSC 7: the shell reports its current folder as
//! `ESC ] 7 ; file://host/path` ended by BEL or `ESC \`. The terminal
//! parser ignores it, so this scanner watches the raw output for it (state
//! is kept across chunks). The file panel can follow the reported folder.
//!
//! Everything here is untrusted output from the server: the payload is
//! capped, the path must be absolute and free of CR, LF and NUL.

use super::{BEL, CAN, ESC, SUB, hex_byte};

/// Longest OSC payload looked at; longer ones are dropped.
const MAX_PAYLOAD: usize = 4096;

/// Latest folder of a terminal, shared between its output pump and the UI.
pub type CwdSignal = std::sync::Arc<std::sync::Mutex<Option<Cwd>>>;

/// A folder reported by the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cwd {
    /// Host name as the shell sent it (may be empty).
    pub host: String,
    /// Absolute path, percent-decoded.
    pub path: String,
}

/// Where the scanner is in the byte stream.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Ordinary output, or a sequence of another kind.
    #[default]
    Ground,
    /// ESC seen; `]` would begin an OSC.
    Esc,
    /// Inside an OSC; collecting the payload.
    Osc,
    /// ESC seen inside an OSC (ST is `ESC \`).
    OscEsc,
}

/// Finds OSC 7 sequences in a stream of output chunks.
#[derive(Debug, Default)]
pub struct Scanner {
    state: State,
    /// Payload so far.
    buf: Vec<u8>,
    /// The payload got too long and is dropped at its end.
    overflow: bool,
}

impl Scanner {
    /// Feeds one chunk; returns the last folder reported in it, if any.
    pub fn feed(&mut self, bytes: &[u8]) -> Option<Cwd> {
        let mut found = None;
        for &b in bytes {
            self.state = match (self.state, b) {
                (State::Ground, ESC) => State::Esc,
                (State::Ground, _) => State::Ground,
                (State::Esc, b']') => self.start(),
                (State::Esc, ESC) => State::Esc,
                (State::Esc, _) => State::Ground,
                (State::Osc, BEL) => {
                    found = self.finish().or(found);
                    State::Ground
                }
                (State::Osc, ESC) => State::OscEsc,
                (State::Osc, CAN | SUB) => State::Ground,
                (State::Osc, _) => {
                    self.push(b);
                    State::Osc
                }
                (State::OscEsc, b'\\') => {
                    found = self.finish().or(found);
                    State::Ground
                }
                // ESC followed by anything else ends the OSC unterminated;
                // that ESC may start a new sequence.
                (State::OscEsc, b']') => self.start(),
                (State::OscEsc, ESC) => State::Esc,
                (State::OscEsc, _) => State::Ground,
            };
        }
        found
    }

    /// An OSC begins.
    fn start(&mut self) -> State {
        self.buf.clear();
        self.overflow = false;
        State::Osc
    }

    /// Collects one payload byte.
    fn push(&mut self, b: u8) {
        if self.buf.len() < MAX_PAYLOAD {
            self.buf.push(b);
        } else {
            self.overflow = true;
        }
    }

    /// The OSC ended properly: the folder, if it was an OSC 7 with a good one.
    fn finish(&mut self) -> Option<Cwd> {
        let payload = std::mem::take(&mut self.buf);
        if std::mem::take(&mut self.overflow) {
            return None;
        }
        let rest = payload.strip_prefix(b"7;")?;
        parse_uri(std::str::from_utf8(rest).ok()?)
    }
}

/// Parses `file://host/path` (scheme case-insensitive). The path is
/// percent-decoded and must be absolute UTF-8 without CR, LF or NUL.
pub fn parse_uri(uri: &str) -> Option<Cwd> {
    let scheme = uri.get(..7)?;
    if !scheme.eq_ignore_ascii_case("file://") {
        return None;
    }
    let rest = &uri[7..];
    let slash = rest.find('/')?;
    let host = &rest[..slash];
    if host.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let path = percent_decode(&rest[slash..])?;
    if !path.starts_with('/') || path.contains(['\r', '\n', '\0']) {
        return None;
    }
    Some(Cwd {
        host: host.to_string(),
        path,
    })
}

/// Decodes `%XX`. `None` for a broken escape or if the result is not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(hex_byte(bytes.get(i + 1..i + 3)?)?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cwd(host: &str, path: &str) -> Option<Cwd> {
        Some(Cwd {
            host: host.into(),
            path: path.into(),
        })
    }

    #[test]
    fn bel_and_st_terminated() {
        let mut s = Scanner::default();
        assert_eq!(
            s.feed(b"prompt\x1b]7;file://web1/var/www\x07$ "),
            cwd("web1", "/var/www")
        );
        assert_eq!(
            s.feed(b"\x1b]7;file://web1/home/me\x1b\\"),
            cwd("web1", "/home/me")
        );
        assert_eq!(s.feed(b"\x1b]7;file:///tmp\x07"), cwd("", "/tmp"));
    }

    #[test]
    fn split_across_chunks() {
        let mut s = Scanner::default();
        let seq = b"ls\r\n\x1b]7;file://h/srv/a%20b\x1b\\x";
        for (i, b) in seq.iter().enumerate() {
            let got = s.feed(&[*b]);
            if i == seq.len() - 2 {
                assert_eq!(got, cwd("h", "/srv/a b"));
            } else {
                assert_eq!(got, None, "byte {i}");
            }
        }
    }

    #[test]
    fn last_one_in_a_chunk_wins_and_others_are_ignored() {
        let mut s = Scanner::default();
        let out = b"\x1b]0;title\x07\x1b]7;file://h/a\x07\x1b]7;file://h/b\x07\x1b[1m";
        assert_eq!(s.feed(out), cwd("h", "/b"));
        assert_eq!(s.feed(b"\x1b]0;file://h/c\x07"), None);
        assert_eq!(s.feed(b"\x1b]8;;file://h/d\x07"), None);
    }

    #[test]
    fn hostile_payloads_are_refused() {
        let mut s = Scanner::default();
        for bad in [
            &b"\x1b]7;http://h/x\x07"[..],
            b"\x1b]7;file://h/a%0Ab\x07",
            b"\x1b]7;file://h/a%00\x07",
            b"\x1b]7;file://h/a%0d\x07",
            b"\x1b]7;file://h\x07",
            b"\x1b]7;file://h/%zz\x07",
            b"\x1b]7;file://h/%+1\x07",
            b"\x1b]7;file://h/%-0\x07",
            b"\x1b]7;file://h/100%\x07",
            b"\x1b]7;file://h/%4\x07",
            b"\x1b]7;file://h/%ff%fe\x07",
            b"\x1b]7;file://h h/x\x07",
            b"\x1b]7;file://h/x\x18\x07",
        ] {
            assert_eq!(s.feed(bad), None, "{bad:?}");
        }
        let mut long = b"\x1b]7;file://h/".to_vec();
        long.extend(std::iter::repeat_n(b'a', MAX_PAYLOAD + 10));
        long.push(0x07);
        assert_eq!(s.feed(&long), None);
        // The scanner recovers afterwards.
        assert_eq!(s.feed(b"\x1b]7;file://h/ok\x07"), cwd("h", "/ok"));
    }

    #[test]
    fn uri_parsing() {
        assert_eq!(parse_uri("FILE://x/%C3%A4"), cwd("x", "/ä"));
        assert_eq!(parse_uri("file://x/a/../b"), cwd("x", "/a/../b"));
        // Rift's bash and zsh snippets encode `%` and leave the rest, other
        // shells encode everything.
        for uri in [
            "file://x/100%25/a%2520b/ü x",
            "file://x/100%25/a%2520b/%C3%BC%20x",
        ] {
            assert_eq!(parse_uri(uri), cwd("x", "/100%/a%20b/ü x"));
        }
        assert_eq!(parse_uri("file:/x"), None);
        assert_eq!(parse_uri(""), None);
    }
}
