//! When the correction of a failed command is on screen, and what Tab and Esc
//! do then, as a state machine without UI. The view (`view/correction.rs`)
//! draws it and the rules for the correction itself are in `super::fix`.
//!
//! The flow: a command fails ([`Correction::finished`]), the view looks for a
//! correction in the background and hands it over ([`Correction::found`]), and
//! it shows as soon as the shell waits at the next, still empty prompt
//! ([`Correction::visible`]). Output of the command and that prompt can arrive
//! in separate reads, so both orders work.
//!
//! The one thing that must never happen is that a key does something else than
//! the user meant. So a correction is dropped with the first input of any kind,
//! it is not offered at all when keys were typed ahead while the command ran,
//! and Tab only counts once the correction was visible for a moment.

use std::time::{Duration, Instant};

use super::blocks::{Finished, OpenPrompt};
use super::fix::{self, Fix};
use super::{history, input};

/// Tab goes to the shell until the correction was visible for this long.
/// Somebody who presses it earlier cannot have read it, and means completion.
const READ_TIME: Duration = Duration::from_millis(250);

/// With room for fewer letters than this a correction says nothing and is not
/// shown.
const MIN_TEXT: f32 = 8.;

/// How far the current correction is.
enum Stage {
    /// Nothing to offer.
    None,
    /// The block with this id failed, a correction is being looked for.
    Looking(u64),
    /// Found for the block with the id `failed`.
    Found {
        failed: u64,
        fix: Fix,
        /// When it was first visible.
        shown: Option<Instant>,
    },
}

/// The correction offered in one terminal. See the module text.
pub struct Correction {
    /// The setting "Suggest corrections for failed commands".
    pub enabled: bool,
    stage: Stage,
    /// Time of the last input, and whether it left something at the prompt,
    /// i.e. was anything but the Enter of a single command line.
    last_input: Option<Instant>,
    unsent: bool,
}

impl Correction {
    /// Nothing offered yet. `enabled` is the setting.
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            stage: Stage::None,
            last_input: None,
            unsent: false,
        }
    }

    /// User input went to the shell: keys, a paste, a macro, or input that the
    /// shell integration setup had held back.
    pub fn input(&mut self, bytes: &[u8], now: Instant) {
        self.stage = Stage::None;
        self.last_input = Some(now);
        let enter = |b: &u8| matches!(b, b'\r' | b'\n');
        // Several lines at once: the later ones are typed ahead.
        self.unsent = bytes.iter().position(enter) != bytes.len().checked_sub(1);
    }

    /// A command finished. True when a correction should be looked for, with
    /// the result going to [`Self::found`].
    pub fn finished(&mut self, f: &Finished) -> bool {
        self.stage = Stage::None;
        // Typed since the command started, so the next prompt is not empty.
        let typed_ahead =
            self.unsent || matches!((self.last_input, f.started), (Some(i), Some(s)) if i > s);
        // Not trusted: a shell inside the shell without Rift's snippet, and marks
        // that do not come from the snippet.
        if !self.enabled || !f.trusted || !fix::failed(f.exit) || typed_ahead {
            return false;
        }
        self.stage = Stage::Looking(f.id);
        true
    }

    /// The best correction for the failed block, if there is one. Ignored when
    /// the user went on in the meantime.
    pub fn found(&mut self, failed: u64, fix: Option<Fix>) {
        if matches!(self.stage, Stage::Looking(id) if id == failed) {
            self.stage = match fix.filter(|f| history::is_safe(&f.command)) {
                Some(fix) => Stage::Found {
                    failed,
                    fix,
                    shown: None,
                },
                None => Stage::None,
            };
        }
    }

    /// Whether there is anything to show at all. Saves the caller the terminal
    /// lock on every key.
    pub fn is_ready(&self) -> bool {
        matches!(self.stage, Stage::Found { .. })
    }

    /// The correction to show now. `prompt` is the shell's open prompt, `None`
    /// when there is none, or the view is scrolled away from it.
    pub fn visible(&mut self, prompt: Option<&OpenPrompt>, now: Instant) -> Option<&Fix> {
        let prompt = prompt?;
        let Stage::Found { failed, fix, shown } = &mut self.stage else {
            return None;
        };
        // Only right after the failed command, with nothing entered yet.
        if !self.enabled || prompt.id != *failed + 1 || !prompt.untouched {
            return None;
        }
        shown.get_or_insert(now);
        Some(fix)
    }

    /// Tab was pressed: the bytes that type the correction, `None` when Tab
    /// belongs to the shell.
    pub fn tab(
        &mut self,
        prompt: Option<&OpenPrompt>,
        bracketed: bool,
        now: Instant,
    ) -> Option<Vec<u8>> {
        // Not drawn yet, or just now.
        let Stage::Found { shown: Some(t), .. } = &self.stage else {
            return None;
        };
        if now.saturating_duration_since(*t) < READ_TIME {
            return None;
        }
        self.accept(prompt, bracketed, now)
    }

    /// The bytes that type the visible correction, for a click on it. It only
    /// lands at the prompt: there is no Enter in them, checked here once more
    /// because the command partly comes from the server's output.
    pub fn accept(
        &mut self,
        prompt: Option<&OpenPrompt>,
        bracketed: bool,
        now: Instant,
    ) -> Option<Vec<u8>> {
        let command = self.visible(prompt, now)?.command.clone();
        self.stage = Stage::None;
        history::is_safe(&command).then(|| input::paste_bytes(&command, bracketed))
    }

    /// Esc was pressed. True when it hid the correction and is used up.
    pub fn esc(&mut self, prompt: Option<&OpenPrompt>, now: Instant) -> bool {
        let visible = self.visible(prompt, now).is_some();
        if visible {
            self.stage = Stage::None;
        }
        visible
    }

    /// The session ended or starts over.
    pub fn clear(&mut self) {
        *self = Self::new(self.enabled);
    }
}

/// The part of `new` that differs from `old`, in whole words, as a byte range
/// of `new`. Empty when words were only left out.
///
/// Leaves out the words both lines share at the start, then those at the end.
/// What remains of `new` in between is the change.
pub fn changed(old: &str, new: &str) -> std::ops::Range<usize> {
    // Byte range of every word.
    let words = |s: &str| -> Vec<(usize, usize)> {
        s.split_whitespace()
            .map(|w| {
                let start = w.as_ptr() as usize - s.as_ptr() as usize;
                (start, start + w.len())
            })
            .collect()
    };
    let (a, b) = (words(old), words(new));
    let same = |i: usize, j: usize| old[a[i].0..a[i].1] == new[b[j].0..b[j].1];
    // The shorter line limits both, so no word counts twice.
    let most = a.len().min(b.len());
    let head = (0..most).take_while(|&i| same(i, i)).count();
    let tail = (0..most - head)
        .take_while(|&i| same(a.len() - 1 - i, b.len() - 1 - i))
        .count();
    match b.get(head..b.len() - tail) {
        Some([first, .., last]) => first.0..last.1,
        Some([only]) => only.0..only.1,
        _ => 0..0,
    }
}

/// Where the correction goes, in cells of the grid.
#[derive(Debug, PartialEq)]
pub struct Place {
    pub row: usize,
    /// Left edge.
    pub col: f32,
    /// Cells the command may take, the rest is cut.
    pub text: usize,
}

/// Places a correction of `text` cells plus `extra` for everything around it.
/// Right of the cursor if it fits there, otherwise one row below, or above when
/// the cursor is on the last row. `gap` keeps it off the cursor.
pub fn place(
    (col, row): (usize, usize),
    (cols, rows): (usize, usize),
    text: usize,
    extra: f32,
    gap: f32,
) -> Option<Place> {
    let (cols, width) = (cols as f32, text as f32 + extra);
    let right = col as f32 + gap;
    if row < rows && right + width <= cols {
        return Some(Place {
            row,
            col: right,
            text,
        });
    }
    let row = if row + 1 < rows {
        row + 1
    } else {
        row.checked_sub(1).filter(|r| *r < rows)?
    };
    // A pane too narrow for even a few letters shows nothing.
    let room = (cols - extra).floor();
    if room < MIN_TEXT {
        return None;
    }
    let text = text.min(room as usize);
    Some(Place {
        row,
        col: right.min(cols - text as f32 - extra).max(0.),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::core::TermCore;

    /// A terminal with marks, driven by a fake clock.
    struct Sim {
        c: Correction,
        term: TermCore,
        now: Instant,
    }

    const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

    fn gti() -> Option<Fix> {
        Some(Fix {
            command: "git status".into(),
            rule: "typo",
            risky: false,
        })
    }

    impl Sim {
        fn new() -> Self {
            let mut s = Self {
                c: Correction::new(true),
                term: TermCore::new(80, 24, 100),
                now: Instant::now(),
            };
            s.out(PROMPT);
            s
        }

        fn out(&mut self, text: &str) {
            self.term.feed(text.as_bytes());
            // The terminal stamps commands with the real clock.
            self.now = self.now.max(Instant::now());
        }

        fn wait(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }

        fn key(&mut self, bytes: &[u8]) {
            self.now = self.now.max(Instant::now());
            self.c.input(bytes, self.now);
        }

        /// Types and runs a command, up to its end but without a new prompt.
        fn run(&mut self, exit: i32) {
            self.key(b"gti status");
            self.key(b"\r");
            self.out("gti status\r\n\x1b]133;C\x07gti: command not found\r\n");
            self.out(&format!("\x1b]133;D;{exit}\x07"));
        }

        /// Hands over what finished, with a correction when one is wanted.
        fn look(&mut self) -> bool {
            let mut wanted = false;
            for f in self.term.take_finished() {
                wanted = self.c.finished(&f);
                if wanted {
                    self.c.found(f.id, gti());
                }
            }
            wanted
        }

        fn shows(&mut self) -> bool {
            let prompt = self.term.open_prompt();
            self.c.visible(prompt.as_ref(), self.now).is_some()
        }

        fn tab(&mut self) -> Option<String> {
            let prompt = self.term.open_prompt();
            let bytes = self.c.tab(prompt.as_ref(), true, self.now)?;
            Some(String::from_utf8(bytes).unwrap())
        }

        /// A correction that has been on screen for a while.
        fn shown() -> Self {
            let mut s = Self::new();
            s.run(127);
            s.out(PROMPT);
            assert!(s.look());
            assert!(s.shows());
            s.wait(300);
            s
        }
    }

    #[test]
    fn tab_types_the_correction_without_running_it() {
        let mut s = Sim::shown();
        assert_eq!(s.tab().as_deref(), Some("\x1b[200~git status\x1b[201~"));
        // Used up: the next Tab belongs to the shell.
        assert!(!s.shows());
        assert_eq!(s.tab(), None);
        let mut s = Sim::shown();
        let prompt = s.term.open_prompt();
        let bytes = s.c.accept(prompt.as_ref(), false, s.now).unwrap();
        assert_eq!(bytes, b"git status");
    }

    #[test]
    fn the_prompt_may_come_after_the_correction() {
        let mut s = Sim::new();
        s.run(127);
        assert!(s.look());
        assert!(!s.shows());
        assert_eq!(s.tab(), None);
        s.out("\x1b]133;A\x07");
        assert!(!s.shows());
        s.out("$ \x1b]133;B\x07");
        assert!(s.shows());
    }

    #[test]
    fn esc_hides_it_and_is_the_shells_otherwise() {
        let mut s = Sim::shown();
        let prompt = s.term.open_prompt();
        assert!(s.c.esc(prompt.as_ref(), s.now));
        assert!(!s.shows());
        assert!(!s.c.esc(prompt.as_ref(), s.now));
    }

    #[test]
    fn any_input_hides_it() {
        for key in [&b"l"[..], b"\r", b"\x1b[A", b"\x03", b"pasted text"] {
            let mut s = Sim::shown();
            s.key(key);
            assert!(!s.shows());
            assert_eq!(s.tab(), None);
        }
        // While it is still being looked for, too.
        let mut s = Sim::new();
        s.run(127);
        s.out(PROMPT);
        let f = s.term.take_finished().remove(0);
        assert!(s.c.finished(&f));
        s.key(b"l");
        s.c.found(f.id, gti());
        assert!(!s.shows());
    }

    #[test]
    fn typing_ahead_prevents_it() {
        // While the command ran: some letters, or a whole further line.
        for ahead in [&b"ls"[..], b"ls\r", b"\t", b"\r"] {
            let mut s = Sim::new();
            s.key(b"gti status");
            s.key(b"\r");
            s.out("gti status\r\n\x1b]133;C\x07");
            std::thread::sleep(Duration::from_millis(2));
            s.key(ahead);
            s.out("gti: command not found\r\n\x1b]133;D;127\x07");
            s.out(PROMPT);
            assert!(!s.look(), "{ahead:?}");
            assert!(!s.shows());
        }
        // Before the shell even started it, or flushed in one go after the
        // shell integration setup.
        for input in [&b"gti status\rls"[..], b"gti status\rls\r"] {
            let mut s = Sim::new();
            s.key(input);
            s.out("gti status\r\n\x1b]133;C\x07x\r\n\x1b]133;D;127\x07");
            s.out(PROMPT);
            assert!(!s.look(), "{input:?}");
        }
        // One held line is an ordinary command.
        let mut s = Sim::new();
        s.key(b"gti status\r");
        s.out("gti status\r\n\x1b]133;C\x07x\r\n\x1b]133;D;127\x07");
        s.out(PROMPT);
        assert!(s.look() && s.shows());
    }

    #[test]
    fn an_early_tab_is_completion() {
        let mut s = Sim::new();
        s.run(127);
        s.out(PROMPT);
        s.look();
        assert_eq!(s.tab(), None, "never drawn");
        assert!(s.shows());
        s.wait(100);
        assert_eq!(s.tab(), None, "just popped up");
    }

    #[test]
    fn it_needs_the_empty_prompt_after_the_command() {
        // Text at the prompt that is no known input (completion, another
        // client of the same session).
        let mut s = Sim::shown();
        s.out("x");
        assert!(!s.shows());
        assert_eq!(s.tab(), None);
        // The alternate screen.
        let mut s = Sim::shown();
        s.out("\x1b[?1049h");
        assert!(!s.shows());
        // Another command ran, the prompt is a later one.
        let mut s = Sim::shown();
        s.out("ls\r\n\x1b]133;C\x07");
        assert!(!s.shows());
        s.out("\x1b]133;D;0\x07");
        s.out(PROMPT);
        assert!(!s.shows());
        // The view is scrolled away.
        let mut s = Sim::shown();
        assert!(s.c.visible(None, s.now).is_none());
    }

    #[test]
    fn only_failed_commands_of_the_own_shell_count() {
        for exit in [0, 130] {
            let mut s = Sim::new();
            s.run(exit);
            s.out(PROMPT);
            assert!(!s.look(), "{exit}");
        }
        // The setting is off.
        let mut s = Sim::new();
        s.c.enabled = false;
        s.run(127);
        s.out(PROMPT);
        assert!(!s.look());
        // Switched off while it shows.
        let mut s = Sim::shown();
        s.c.enabled = false;
        assert!(!s.shows());
        // A shell inside the shell.
        let mut s = Sim::new();
        s.key(b"bash\r");
        s.out("bash\r\n\x1b]133;C\x07");
        s.out(PROMPT);
        s.run(127);
        s.out(PROMPT);
        assert!(!s.look());
        // Marks without the nonce of Rift's snippet.
        let mut s = Sim::new();
        s.term.set_shell_nonce("n".into(), true);
        s.run(127);
        s.out(PROMPT);
        assert!(!s.look());
    }

    #[test]
    fn an_unsafe_command_is_never_offered() {
        for command in ["ls\r", "ls\nreboot", "ls \u{202e}x", "ls \x1b[201~"] {
            let mut s = Sim::new();
            s.run(127);
            s.out(PROMPT);
            let f = s.term.take_finished().remove(0);
            assert!(s.c.finished(&f));
            s.c.found(
                f.id,
                Some(Fix {
                    command: command.into(),
                    rule: "typo",
                    risky: false,
                }),
            );
            assert!(!s.shows(), "{command:?}");
        }
    }

    #[test]
    fn a_new_session_starts_clean() {
        let mut s = Sim::shown();
        s.c.clear();
        assert!(!s.shows() && s.c.enabled);
    }

    #[test]
    fn changed_words() {
        let diff = |a: &str, b: &'static str| &b[changed(a, b)];
        assert_eq!(diff("gti status", "git status"), "git");
        assert_eq!(diff("git push", "git push -u origin x"), "-u origin x");
        assert_eq!(diff("cat  /etc/shadow", "sudo cat /etc/shadow"), "sudo");
        assert_eq!(diff("a b c", "a x c"), "x");
        assert_eq!(diff("a a", "a"), "");
        assert_eq!(diff("ls", "ls"), "");
        assert_eq!(diff("", "ä ö"), "ä ö");
    }

    #[test]
    fn it_stays_inside_the_pane() {
        let size = (80, 24);
        // Right of the cursor, then below, on the last row above.
        let p = place((20, 3), size, 10, 8., 1.).unwrap();
        assert_eq!((p.row, p.col, p.text), (3, 21., 10));
        let p = place((70, 3), size, 10, 8., 1.).unwrap();
        assert_eq!((p.row, p.col, p.text), (4, 62., 10));
        let p = place((70, 23), size, 10, 8., 1.).unwrap();
        assert_eq!(p.row, 22);
        // Cut when even a whole row is too short.
        let p = place((20, 3), size, 200, 8., 1.).unwrap();
        assert_eq!((p.row, p.col, p.text), (4, 0., 72));
        // Nowhere to go.
        assert_eq!(place((2, 0), (10, 5), 10, 8., 1.), None);
        assert_eq!(place((70, 0), (80, 1), 40, 8., 1.), None);
    }
}
