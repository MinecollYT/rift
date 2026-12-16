//! OSC 133 (FinalTerm semantic prompt) and its VS Code variant OSC 633: the
//! shell marks where a prompt starts (`A`), where the typed command starts
//! (`B`), where its output starts (`C`) and where it ended with which exit
//! code (`D;<code>`). OSC 633 adds the command line itself (`E;<text>`) and
//! properties (`P;<key>=<value>`).
//!
//! Like `osc7`, this scanner watches the raw output next to the VT parser
//! (which ignores these sequences) and keeps its state across chunks. Every
//! mark comes with the offset right after its terminator, so the caller can
//! feed the parser up to there and read the cursor at that very point.
//!
//! Everything here is untrusted server output: the payload is capped and the
//! command text loses its control characters.

use super::{BEL, CAN, ESC, SUB};

/// Longest OSC payload looked at; longer ones are dropped. Room for a long
/// command line in `633;E`.
const MAX_PAYLOAD: usize = 8192;
/// What the payload of a mark begins with: FinalTerm's number and VS Code's.
const FINALTERM: &[u8] = b"133;";
const VSCODE: &[u8] = b"633;";

/// One semantic mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// `A`: a prompt starts here.
    PromptStart,
    /// `B`: the prompt ends, the user types the command from here.
    CommandStart,
    /// `C`: the command was entered, its output starts here.
    OutputStart,
    /// `D[;code]`: the command finished (code missing: unknown).
    CommandEnd(Option<i32>),
    /// `633;E;<text>[;<nonce>]`: the command line, decoded, and the nonce
    /// it came with (only trusted when it matches the session's).
    CommandLine(String, Option<String>),
    /// `633;P;<key>=<value>`.
    Property(String, String),
}

/// A mark and the offset in the chunk right after its terminator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub end: usize,
    pub mark: Mark,
}

/// Where the scanner is in the byte stream. The same steps as in `osc7`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Esc,
    Osc,
    OscEsc,
}

/// Finds OSC 133 / 633 sequences in a stream of output chunks.
#[derive(Debug, Default)]
pub struct Scanner {
    state: State,
    /// Payload so far.
    buf: Vec<u8>,
    /// The payload is too long or no mark, and is dropped at its end.
    overflow: bool,
}

impl Scanner {
    /// Feeds one chunk; returns its marks in order.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Found> {
        let mut found = Vec::new();
        for (i, &b) in bytes.iter().enumerate() {
            self.state = match (self.state, b) {
                (State::Ground, ESC) => State::Esc,
                (State::Ground, _) => State::Ground,
                (State::Esc, b']') => self.start(),
                (State::Esc, ESC) => State::Esc,
                (State::Esc, _) => State::Ground,
                (State::Osc, BEL) => {
                    self.finish(i + 1, &mut found);
                    State::Ground
                }
                (State::Osc, ESC) => State::OscEsc,
                (State::Osc, CAN | SUB) => State::Ground,
                (State::Osc, _) => {
                    self.push(b);
                    State::Osc
                }
                (State::OscEsc, b'\\') => {
                    self.finish(i + 1, &mut found);
                    State::Ground
                }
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
        if self.overflow {
            return;
        }
        // Only 133/633 payloads are kept; others are skipped cheaply.
        if self.buf.len() < FINALTERM.len() {
            self.buf.push(b);
            if !(FINALTERM.starts_with(&self.buf) || VSCODE.starts_with(&self.buf)) {
                self.overflow = true;
            }
        } else if self.buf.len() < MAX_PAYLOAD {
            self.buf.push(b);
        } else {
            self.overflow = true;
        }
    }

    /// The OSC ended properly right before offset `end`.
    fn finish(&mut self, end: usize, found: &mut Vec<Found>) {
        let payload = std::mem::take(&mut self.buf);
        if std::mem::take(&mut self.overflow) {
            return;
        }
        if let Some(mark) = parse(&payload) {
            found.push(Found { end, mark });
        }
    }
}

/// Parses an OSC payload (`133;A`, `633;D;1`, ...).
pub fn parse(payload: &[u8]) -> Option<Mark> {
    let vscode = payload.starts_with(VSCODE);
    let rest = payload
        .strip_prefix(FINALTERM)
        .or_else(|| payload.strip_prefix(VSCODE))?;
    let text = String::from_utf8_lossy(rest);
    let mut parts = text.splitn(2, ';');
    let kind = parts.next()?;
    let args = parts.next().unwrap_or("");
    Some(match kind {
        "A" => Mark::PromptStart,
        "B" => Mark::CommandStart,
        "C" => Mark::OutputStart,
        // Options such as `aid=` follow the code; a missing or odd code is
        // unknown, not an error.
        "D" => Mark::CommandEnd(
            args.split(';')
                .next()
                .and_then(|c| c.trim().parse::<i32>().ok()),
        ),
        "E" if vscode => {
            // A nonce may follow the text after another `;` (escaped
            // semicolons in the text are `\x3b`).
            let mut it = args.split(';');
            let cmd = it.next().unwrap_or("");
            let nonce = it.next().map(clean).filter(|n| !n.is_empty());
            Mark::CommandLine(decode_command(cmd), nonce)
        }
        "P" if vscode => {
            let (k, v) = args.split_once('=')?;
            Mark::Property(clean(k), clean(v))
        }
        _ => return None,
    })
}

/// VS Code's escaping of the command line: `\\` is a backslash, `\xNN` a
/// byte. Control characters other than line breaks and tabs are dropped.
pub fn decode_command(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            match b.get(i + 1) {
                Some(b'\\') => {
                    out.push(b'\\');
                    i += 2;
                    continue;
                }
                Some(b'x') => {
                    if let Some(v) = b
                        .get(i + 2..i + 4)
                        .and_then(|h| std::str::from_utf8(h).ok())
                        .and_then(|h| u8::from_str_radix(h, 16).ok())
                    {
                        out.push(v);
                        i += 4;
                        continue;
                    }
                }
                _ => {}
            }
        }
        out.push(b[i]);
        i += 1;
    }
    clean_keep_lines(&String::from_utf8_lossy(&out))
}

/// `s` without control characters.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// `s` without control characters other than line breaks and tabs.
fn clean_keep_lines(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(found: Vec<Found>) -> Vec<Mark> {
        found.into_iter().map(|f| f.mark).collect()
    }

    #[test]
    fn all_four_marks_with_offsets() {
        let mut s = Scanner::default();
        let out = b"\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07a b\r\n\x1b]133;D;0\x1b\\";
        let f = s.feed(out);
        assert_eq!(
            marks(f.clone()),
            vec![
                Mark::PromptStart,
                Mark::CommandStart,
                Mark::OutputStart,
                Mark::CommandEnd(Some(0))
            ]
        );
        assert_eq!(f[0].end, 8);
        assert_eq!(&out[..f[1].end], b"\x1b]133;A\x07$ \x1b]133;B\x07");
        assert_eq!(f[3].end, out.len());
    }

    #[test]
    fn exit_codes_and_extras() {
        assert_eq!(parse(b"133;D;127"), Some(Mark::CommandEnd(Some(127))));
        assert_eq!(parse(b"133;D"), Some(Mark::CommandEnd(None)));
        assert_eq!(parse(b"133;D;2;aid=12"), Some(Mark::CommandEnd(Some(2))));
        assert_eq!(parse(b"133;D;x"), Some(Mark::CommandEnd(None)));
        assert_eq!(parse(b"133;A;cl=m;aid=3"), Some(Mark::PromptStart));
        assert_eq!(parse(b"633;D;-1"), Some(Mark::CommandEnd(Some(-1))));
        assert_eq!(parse(b"133;Z"), None);
        assert_eq!(parse(b"7;file:///x"), None);
        // E and P only in the VS Code variant.
        assert_eq!(parse(b"133;E;ls"), None);
    }

    #[test]
    fn split_across_reads() {
        let mut s = Scanner::default();
        let seq = b"x\x1b]133;D;1\x1b\\\x1b]633;E;git commit -m a\\x3bb\x07";
        let mut got = Vec::new();
        for b in seq {
            got.extend(marks(s.feed(&[*b])));
        }
        assert_eq!(
            got,
            vec![
                Mark::CommandEnd(Some(1)),
                Mark::CommandLine("git commit -m a;b".into(), None)
            ]
        );
        assert_eq!(
            parse(b"633;E;ls\\x3b id;abc123"),
            Some(Mark::CommandLine("ls; id".into(), Some("abc123".into())))
        );
        // Offsets are relative to the chunk that ends the sequence.
        let mut s = Scanner::default();
        assert!(s.feed(b"\x1b]13").is_empty());
        let f = s.feed(b"3;C\x07rest");
        assert_eq!(
            f,
            vec![Found {
                end: 4,
                mark: Mark::OutputStart
            }]
        );
    }

    #[test]
    fn command_line_decoding_drops_controls() {
        assert_eq!(decode_command(r"a\\b"), r"a\b");
        assert_eq!(decode_command(r"echo\x0ahi"), "echo\nhi");
        assert_eq!(decode_command(r"x\x1b[2Jy\x07"), "x[2Jy");
        assert_eq!(decode_command(r"bad\xZZ"), r"bad\xZZ");
        assert_eq!(
            parse(b"633;P;RiftReady=5.2.15,,"),
            Some(Mark::Property("RiftReady".into(), "5.2.15,,".into()))
        );
    }

    #[test]
    fn other_and_oversized_sequences_are_ignored() {
        let mut s = Scanner::default();
        assert!(s.feed(b"\x1b]0;133;A\x07\x1b]7;file://h/x\x07").is_empty());
        let mut long = b"\x1b]633;E;".to_vec();
        long.extend(std::iter::repeat_n(b'a', MAX_PAYLOAD + 5));
        long.push(0x07);
        assert!(s.feed(&long).is_empty());
        assert_eq!(marks(s.feed(b"\x1b]133;B\x07")), vec![Mark::CommandStart]);
    }
}
