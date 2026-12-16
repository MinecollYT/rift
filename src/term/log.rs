//! Session log: a tab's output written to a file, like PuTTY's session
//! logging. Only what the server sent (`SessionEvent::Output`) is logged;
//! Rift's own login prompts never reach the channel, so passwords and
//! passphrases cannot end up here. Echoed input can, and the setting says so.
//!
//! The writer runs on its own thread behind a bounded channel: the output
//! pump only does a `try_send` and never waits for the disk. A full channel
//! drops the chunk and the file gets a note how much is missing.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use alacritty_terminal::vte::{Parser, Perform};
use tokio::sync::oneshot;

use crate::model::{LogFormat, Settings};

/// Output chunks waiting for the writer before new ones are dropped.
const QUEUE: usize = 1024;
/// Flush to disk after this long without output.
const IDLE_FLUSH: Duration = Duration::from_secs(1);
/// Longest connection name part of a file name (characters).
const MAX_NAME: usize = 64;
/// Logs of the same connection started in the same second, before giving up.
const MAX_SAME_STEM: u32 = 999;
/// Bytes collected before they go to the disk.
const WRITE_BUFFER: usize = 64 * 1024;

/// Local date and time (from `platform::local_time`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// A connection name made safe as part of a file name: letters, digits,
/// space, `.`, `-` and `_` stay, anything else (path separators, `:`,
/// control characters, ...) becomes `_`. Never empty, never a path, never a
/// reserved Windows device name.
pub fn sanitize_name(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(MAX_NAME)
        .collect();
    // Windows drops trailing dots and spaces; leading dots make hidden or
    // relative-looking names.
    let trimmed = mapped.trim_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() {
        return "session".into();
    }
    // Windows looks at the part before the first dot only: `NUL.txt` is NUL.
    let stem = trimmed.split('.').next().unwrap_or_default().trim_end();
    let reserved = matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || {
        let up = stem.to_ascii_uppercase();
        (up.starts_with("COM") || up.starts_with("LPT"))
            && up.len() == 4
            && up.as_bytes()[3].is_ascii_digit()
    };
    if reserved {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

/// `<name>_YYYY-MM-DD_HH-MM-SS` (without extension).
pub fn file_stem(name: &str, t: &LocalTime) -> String {
    format!(
        "{}_{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        sanitize_name(name),
        t.year,
        t.month,
        t.day,
        t.hour,
        t.minute,
        t.second
    )
}

/// Folder session logs go to: the setting, else `logs` in the config
/// folder. A relative setting counts from the config folder, never from
/// whatever the current directory is.
pub fn folder(settings: &Settings) -> PathBuf {
    let custom = settings.log_folder.trim();
    let base = crate::platform::config_dir();
    if custom.is_empty() {
        base.join("logs")
    } else {
        base.join(custom)
    }
}

/// Collects the printable text of terminal output.
#[derive(Default)]
struct Text {
    out: Vec<u8>,
}

impl Perform for Text {
    fn print(&mut self, c: char) {
        let mut buf = [0; 4];
        self.out
            .extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' => self.out.extend_from_slice(b"\r\n"),
            b'\t' => self.out.push(b'\t'),
            // CR, backspace, bell and the rest only move the cursor.
            _ => {}
        }
    }
}

/// Strips escape sequences and control characters from a byte stream. Keeps
/// state between chunks, so a sequence or UTF-8 character split across two
/// chunks is still handled.
#[derive(Default)]
pub struct Stripper {
    parser: Parser,
    text: Text,
}

impl Stripper {
    /// The text of `bytes`; valid until the next call.
    pub fn feed(&mut self, bytes: &[u8]) -> &[u8] {
        self.text.out.clear();
        self.parser.advance(&mut self.text, bytes);
        &self.text.out
    }
}

/// Creates `<stem>.log` in `dir`, or `<stem>_2.log`, ... if it exists.
fn create_unique(dir: &Path, stem: &str) -> io::Result<(File, PathBuf)> {
    for n in 1..=MAX_SAME_STEM {
        let name = if n == 1 {
            format!("{stem}.log")
        } else {
            format!("{stem}_{n}.log")
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((f, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many log files with the same name",
    ))
}

/// The writer's loop: writes what arrives until the log is dropped. `lost`
/// counts bytes that did not fit into the queue.
fn write_chunks(
    file: File,
    format: LogFormat,
    rx: &Receiver<Vec<u8>>,
    lost: &AtomicU64,
) -> io::Result<()> {
    let mut out = BufWriter::with_capacity(WRITE_BUFFER, file);
    let mut strip = (format == LogFormat::Plain).then(Stripper::default);
    loop {
        match rx.recv_timeout(IDLE_FLUSH) {
            Ok(chunk) => {
                let n = lost.swap(0, Ordering::Relaxed);
                if n > 0 {
                    write!(out, "\r\n[rift: {n} bytes not logged]\r\n")?;
                }
                match strip.as_mut() {
                    Some(s) => out.write_all(s.feed(&chunk))?,
                    None => out.write_all(&chunk)?,
                }
            }
            Err(RecvTimeoutError::Timeout) => out.flush()?,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    out.flush()
}

/// A running session log. Dropping it closes the file (the writer drains
/// what is queued, flushes and ends on its own; nothing waits for it).
pub struct SessionLog {
    /// Output on its way to the writer.
    tx: SyncSender<Vec<u8>>,
    /// Bytes that did not fit into the queue since the last note in the file.
    dropped: Arc<AtomicU64>,
    /// The log file, once the writer has created it.
    path: Arc<OnceLock<PathBuf>>,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only tests wait for the writer")
    )]
    writer: Option<JoinHandle<()>>,
}

impl SessionLog {
    /// Starts logging to a new file `<name>_<time>.log` in `dir`. Any error
    /// (folder, file, disk) ends the writer and is sent once to `on_error`.
    pub fn start(
        dir: PathBuf,
        name: &str,
        time: LocalTime,
        format: LogFormat,
        on_error: oneshot::Sender<String>,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(QUEUE);
        let dropped = Arc::new(AtomicU64::new(0));
        let path = Arc::new(OnceLock::new());
        let stem = file_stem(name, &time);
        let (lost, created) = (dropped.clone(), path.clone());
        let run = move || -> io::Result<()> {
            fs::create_dir_all(&dir)?;
            let (file, file_path) = create_unique(&dir, &stem)?;
            let _ = created.set(file_path);
            write_chunks(file, format, &rx, &lost)
        };
        let writer = std::thread::Builder::new()
            .name("rift-session-log".into())
            .spawn(move || {
                if let Err(e) = run() {
                    let _ = on_error.send(e.to_string());
                }
            });
        // A failed spawn drops `on_error` unsent: the channel is closed,
        // `write` does nothing and the tab just does not log. Spawning a
        // thread practically never fails.
        let writer = writer.ok();
        Self {
            tx,
            dropped,
            path,
            writer,
        }
    }

    /// The log file; `None` until the writer has created it.
    pub fn path(&self) -> Option<PathBuf> {
        self.path.get().cloned()
    }

    /// Queues output for the file; never blocks.
    pub fn write(&self, bytes: &[u8]) {
        match self.tx.try_send(bytes.to_vec()) {
            Ok(()) => {}
            Err(TrySendError::Full(chunk)) => {
                self.dropped
                    .fetch_add(chunk.len() as u64, Ordering::Relaxed);
            }
            // The writer stopped after an error it already reported.
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Closes the log and waits until the file is written (tests).
    #[cfg(test)]
    fn finish(self) {
        let Self { tx, writer, .. } = self;
        drop(tx);
        if let Some(w) = writer {
            w.join().unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: LocalTime = LocalTime {
        year: 2026,
        month: 3,
        day: 7,
        hour: 9,
        minute: 5,
        second: 1,
    };

    #[test]
    fn names_are_sanitized() {
        assert_eq!(sanitize_name("web-01.example.com"), "web-01.example.com");
        assert_eq!(sanitize_name("Prod: DB/primary"), "Prod_ DB_primary");
        assert_eq!(sanitize_name("..\\..\\Windows\\evil"), "_.._Windows_evil");
        assert_eq!(sanitize_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(sanitize_name("C:\\x"), "C__x");
        assert_eq!(sanitize_name("a\u{0}b\r\nc\t"), "a_b__c_");
        assert_eq!(sanitize_name(" ... "), "session");
        assert_eq!(sanitize_name(""), "session");
        assert_eq!(sanitize_name("Server äöü 漢"), "Server äöü 漢");
        assert_eq!(sanitize_name("con"), "_con");
        assert_eq!(sanitize_name("NUL.example"), "_NUL.example");
        assert_eq!(sanitize_name("com1"), "_com1");
        assert_eq!(sanitize_name("console"), "console");
        assert_eq!(sanitize_name(&"x".repeat(300)).len(), MAX_NAME);
        for evil in ["..", "a/b", "a\\b", "C:", "\\\\host\\share", "x|y<z>*?\""] {
            let s = sanitize_name(evil);
            assert!(
                !s.contains(['/', '\\', ':', '|', '<', '>', '*', '?', '"']),
                "{s}"
            );
            assert!(!s.starts_with('.'), "{s}");
        }
    }

    #[test]
    fn file_stem_has_name_and_time() {
        assert_eq!(file_stem("web/1", &T), "web_1_2026-03-07_09-05-01");
    }

    fn strip_all(chunks: &[&[u8]]) -> String {
        let mut s = Stripper::default();
        let mut out = Vec::new();
        for c in chunks {
            out.extend_from_slice(s.feed(c));
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn ansi_is_stripped() {
        assert_eq!(
            strip_all(&[
                b"\x1b[1;31mred\x1b[0m plain\r\n\x1b]0;title\x07next\tcol\x1b[2J\x1b[H\x08\x07"
            ]),
            "red plain\r\nnext\tcol"
        );
        // 256 colors, truecolor, private modes, charset switch, DCS.
        assert_eq!(
            strip_all(&[b"\x1b[38;5;196ma\x1b[48;2;1;2;3mb\x1b[?1049h\x1b(Bc\x1bPq#0\x1b\\d"]),
            "abcd"
        );
    }

    #[test]
    fn split_sequences_and_utf8_across_chunks() {
        let text = "x\x1b[31mä漢\x1b]2;t\x07y\r\n".as_bytes();
        for cut in 0..text.len() {
            assert_eq!(
                strip_all(&[&text[..cut], &text[cut..]]),
                "xä漢y\r\n",
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn writes_plain_and_raw_files() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        for (format, want) in [
            (LogFormat::Plain, b"hello\r\nworld".to_vec()),
            (LogFormat::Raw, b"\x1b[32mhello\x1b[0m\r\nworld".to_vec()),
        ] {
            let (tx, mut rx) = oneshot::channel();
            let log = SessionLog::start(logs.clone(), "srv:1", T, format, tx);
            log.write(b"\x1b[32mhello\x1b[0m\r\n");
            log.write(b"world");
            let path = log.path.clone();
            log.finish();
            assert!(rx.try_recv().is_err(), "no error");
            let mut files: Vec<_> = fs::read_dir(&logs)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            files.sort();
            let last = files.last().unwrap();
            assert_eq!(fs::read(last).unwrap(), want);
            assert_eq!(path.get(), Some(last), "path() names the file");
        }
        // Same name and second: the second file got a suffix.
        let mut names: Vec<String> = fs::read_dir(&logs)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "srv_1_2026-03-07_09-05-01.log",
                "srv_1_2026-03-07_09-05-01_2.log"
            ]
        );
    }

    #[test]
    fn errors_are_reported_once() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the folder should be.
        let blocked = dir.path().join("file");
        fs::write(&blocked, b"x").unwrap();
        let (tx, rx) = oneshot::channel();
        let log = SessionLog::start(blocked, "srv", T, LogFormat::Plain, tx);
        let err = rx.blocking_recv().expect("error reported");
        assert!(!err.is_empty());
        // Writing after the failure neither blocks nor panics.
        for _ in 0..(QUEUE * 2) {
            log.write(b"more");
        }
        log.finish();
    }
}
