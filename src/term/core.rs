//! One session's terminal: `alacritty_terminal`'s screen and scrollback plus its
//! VT parser. This is the only place where output goes in ([`TermCore::feed`]).
//! What the parser does not handle itself, i.e. OSC 7 and the shell integration
//! marks, is picked out of the same bytes on the way.
//!
//! Other modules of `term` add their part of `TermCore` next to their own code:
//! `blocks`, `search` and `snapshot` each have an `impl TermCore`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{
    Config, MIN_COLUMNS, MIN_SCREEN_LINES, TermMode, viewport_to_point,
};
use alacritty_terminal::vte::ansi::Processor;

use super::blocks::Blocks;
use super::osc7::{self, CwdSignal};
use super::osc133::{self, Mark};
use crate::shell_integration::{READY, ready_token};

/// Collects replies the terminal wants to send back to the remote side
/// (device attribute and cursor position queries, ...) and rings of the bell.
#[derive(Clone, Default)]
pub(super) struct Replies {
    out: Arc<Mutex<Vec<u8>>>,
    bell: Arc<AtomicBool>,
}

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(s) => {
                if let Ok(mut buf) = self.out.lock() {
                    buf.extend_from_slice(s.as_bytes());
                }
            }
            Event::Bell => self.bell.store(true, Ordering::Relaxed),
            _ => {}
        }
    }
}

/// How a mouse selection grows: by cell, by word (double click) or by line
/// (triple click).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectKind {
    Cell,
    Word,
    Line,
}

/// Terminal state for one session: grid, scrollback, modes and parser.
pub struct TermCore {
    pub(super) term: Term<Replies>,
    parser: Processor,
    replies: Replies,
    /// Bumped whenever the grid content may have moved (output, resize).
    generation: u64,
    /// Watches the output for OSC 7 (current folder, see `osc7`).
    osc7: osc7::Scanner,
    /// The folder it reported last.
    cwd: CwdSignal,
    /// Watches the output for shell integration marks (OSC 133 / 633).
    osc133: osc133::Scanner,
    /// The command blocks made from those marks.
    pub(super) blocks: Blocks,
    /// Rows of an injected integration line to wipe when the shell reports
    /// it is ready (see `shell_integration`), and the probe token that
    /// report must carry. Never logged.
    erase_on_ready: Option<(u16, String)>,
}

/// alacritty asserts on degenerate sizes, so clamp to its minimum.
fn size(cols: u16, rows: u16) -> TermSize {
    TermSize::new(
        usize::from(cols).max(MIN_COLUMNS),
        usize::from(rows).max(MIN_SCREEN_LINES),
    )
}

/// Second cell of a wide character, or the filler at the end of a row that was
/// too short for one. Neither holds a character of its own.
#[inline]
pub(super) fn is_spacer(flags: Flags) -> bool {
    flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
}

/// Whether row `line` goes on in the next row. alacritty flags the last cell of
/// a row that was wrapped.
fn wraps<T>(term: &Term<T>, line: Line) -> bool {
    term.grid()[line][term.last_column()]
        .flags
        .contains(Flags::WRAPLINE)
}

/// First row of the logical (unwrapped) line that row `line` belongs to, at most
/// `max` rows up.
pub(super) fn logical_start<T>(term: &Term<T>, mut line: Line, max: usize) -> Line {
    let top = term.topmost_line();
    for _ in 0..max {
        if line <= top || !wraps(term, line - 1) {
            break;
        }
        line -= 1;
    }
    line
}

/// Last row of the logical line that row `line` belongs to, at most `max` rows
/// down.
pub(super) fn logical_end<T>(term: &Term<T>, mut line: Line, max: usize) -> Line {
    let bottom = term.bottommost_line();
    for _ in 0..max {
        if line >= bottom || !wraps(term, line) {
            break;
        }
        line += 1;
    }
    line
}

impl TermCore {
    /// An empty terminal that keeps up to `scrollback` lines of history.
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let config = Config {
            scrolling_history: scrollback,
            ..Config::default()
        };
        let replies = Replies::default();
        let term = Term::new(config, &size(cols, rows), replies.clone());
        Self {
            term,
            parser: Processor::new(),
            replies,
            generation: 0,
            osc7: osc7::Scanner::default(),
            cwd: CwdSignal::default(),
            osc133: osc133::Scanner::default(),
            blocks: Blocks::default(),
            erase_on_ready: None,
        }
    }

    /// Feeds raw bytes from the remote side through the VT parser.
    ///
    /// A shell mark says something about the cell the cursor is on at that very
    /// moment, so the chunk is parsed in pieces that end right behind a mark.
    pub fn feed(&mut self, bytes: &[u8]) {
        let marks = self.osc133.feed(bytes);
        let mut done = 0;
        for found in marks {
            self.parser.advance(&mut self.term, &bytes[done..found.end]);
            done = found.end;
            // A synchronized update would hold that output back; draw it
            // now so the mark lands on the right cell.
            if self.sync_deadline().is_some() {
                self.parser.stop_sync(&mut self.term);
            }
            self.wipe_probe_echo(&found.mark);
            self.blocks.on_mark(found.mark, &mut self.term);
        }
        self.parser.advance(&mut self.term, &bytes[done..]);
        self.generation = self.generation.wrapping_add(1);
        if let Some(cwd) = self.osc7.feed(bytes)
            && let Ok(mut slot) = self.cwd.lock()
        {
            *slot = Some(cwd);
        }
    }

    /// Removes the echo of the probe line once its report arrives (see
    /// [`Self::arm_erase`]). Only the probe's own report counts: a `RiftReady`
    /// printed by the server (or `cat` of a file) must not wipe anything.
    fn wipe_probe_echo(&mut self, mark: &Mark) {
        let Mark::Property(key, value) = mark else {
            return;
        };
        let Some((rows, token)) = &self.erase_on_ready else {
            return;
        };
        if key != READY || ready_token(value) != Some(token.as_str()) {
            return;
        }
        // Up to the first row of the echo, then clear to the end of the screen.
        // The prompt it was typed at goes too; the shell draws a new one.
        let wipe = format!("\r\x1b[{rows}A\x1b[J");
        self.erase_on_ready = None;
        self.parser.advance(&mut self.term, wipe.as_bytes());
    }

    /// Folder last reported by the shell through OSC 7. Shared so the file
    /// panel can read it without locking the terminal.
    pub fn cwd_signal(&self) -> CwdSignal {
        self.cwd.clone()
    }

    /// Changes whenever output or a resize may have moved the grid content,
    /// so search matches found before may be off.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// When an open synchronized update (DEC mode 2026) must be drawn even
    /// though its end never arrived. The parser holds such output back until
    /// the end marker; without this deadline a program that dies mid-update
    /// would freeze the screen.
    pub fn sync_deadline(&self) -> Option<std::time::Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Applies the output of an open synchronized update now, without its end.
    pub fn end_sync(&mut self) {
        self.parser.stop_sync(&mut self.term);
        self.generation = self.generation.wrapping_add(1);
    }

    /// Changes the size of the screen. Lines wrap anew, so every grid position
    /// seen before is void.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(size(cols, rows));
        self.blocks.resized();
        self.generation = self.generation.wrapping_add(1);
    }

    /// An integration probe line of `len` characters carrying `token` is
    /// about to be typed at the cursor: remembers how many rows its echo
    /// takes, to wipe them when the shell reports ready with that token.
    /// `None` cancels.
    pub fn arm_erase(&mut self, armed: Option<(usize, String)>) {
        self.erase_on_ready = armed.map(|(len, token)| {
            let cols = self.term.columns().max(1);
            let col = self.term.grid().cursor.point.column.0;
            let rows = u16::try_from((col + len).div_ceil(cols).max(1)).unwrap_or(u16::MAX);
            (rows, token)
        });
    }

    /// Takes the bytes the terminal wants to write back to the remote side.
    pub fn take_replies(&mut self) -> Vec<u8> {
        self.replies
            .out
            .lock()
            .map(|mut b| std::mem::take(&mut *b))
            .unwrap_or_default()
    }

    /// Visible screen as text, one string per row, trailing blanks trimmed
    /// (tests). Wide characters appear once (their spacer cells are skipped).
    #[cfg(test)]
    pub fn grid_text(&self) -> Vec<String> {
        let grid = self.term.grid();
        (0..grid.screen_lines())
            .map(|row| {
                let line = Line(row as i32 - grid.display_offset() as i32);
                let mut text: String = (0..grid.columns())
                    .map(|col| &grid[Point::new(line, Column(col))])
                    .filter(|c| !is_spacer(c.flags))
                    .map(|c| c.c)
                    .collect();
                text.truncate(text.trim_end().len());
                text
            })
            .collect()
    }

    /// Selected text, `None` when nothing is selected.
    pub fn selection_text(&self) -> Option<String> {
        self.term.selection_to_string().filter(|s| !s.is_empty())
    }

    /// Set when the remote side rings the bell (BEL); the reader clears it.
    /// Shared so the UI can check it without locking the terminal.
    pub fn bell_signal(&self) -> Arc<AtomicBool> {
        self.replies.bell.clone()
    }

    /// Grid size as (columns, rows).
    pub fn size(&self) -> (u16, u16) {
        let clamp = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
        (clamp(self.term.columns()), clamp(self.term.screen_lines()))
    }

    /// Scrolls the view `lines` into the history (negative: back down).
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    /// Scrolls one screen up or down.
    pub fn scroll_page(&mut self, up: bool) {
        self.term
            .scroll_display(if up { Scroll::PageUp } else { Scroll::PageDown });
    }

    /// Jumps back to the live screen (after typing).
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// Lines the view is scrolled back into the history (0 = live screen).
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Full-screen apps (vim, htop, less) run on the alternate screen, which
    /// has no scrollback.
    pub fn alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Grid point of a visible cell (`row` counted from the top of the view).
    fn view_point(&self, col: usize, row: usize) -> Point {
        let col = col.min(self.term.columns().saturating_sub(1));
        let row = row.min(self.term.screen_lines().saturating_sub(1));
        viewport_to_point(self.display_offset(), Point::new(row, Column(col)))
    }

    /// Starts a mouse selection at a visible cell. `right_half` is true when
    /// the pointer is on the right half of the cell: the selection then begins
    /// behind that cell.
    pub fn start_selection(&mut self, col: usize, row: usize, right_half: bool, kind: SelectKind) {
        let ty = match kind {
            SelectKind::Cell => SelectionType::Simple,
            SelectKind::Word => SelectionType::Semantic,
            SelectKind::Line => SelectionType::Lines,
        };
        let side = if right_half { Side::Right } else { Side::Left };
        self.term.selection = Some(Selection::new(ty, self.view_point(col, row), side));
    }

    /// Extends the current selection to a visible cell.
    pub fn update_selection(&mut self, col: usize, row: usize, right_half: bool) {
        let point = self.view_point(col, row);
        let side = if right_half { Side::Right } else { Side::Left };
        if let Some(sel) = self.term.selection.as_mut() {
            sel.update(point, side);
        }
    }

    /// Drops the selection.
    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    /// DECCKM: arrow keys send SS3 instead of CSI sequences.
    pub fn app_cursor(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }

    /// The shell wants pasted text in markers, see `input::paste_bytes`.
    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Characters of one screen row with their cell width (1 or 2).
    #[cfg(test)]
    fn line_cells(&self, line: i32) -> Vec<(char, usize)> {
        let grid = self.term.grid();
        let mut out = Vec::new();
        for col in 0..grid.columns() {
            let cell = &grid[Point::new(Line(line), Column(col))];
            if is_spacer(cell.flags) {
                continue;
            }
            let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            out.push((cell.c, width));
        }
        while out.last() == Some(&(' ', 1)) {
            out.pop();
        }
        out
    }

    #[cfg(test)]
    fn cursor_col(&self) -> usize {
        self.term.grid().cursor.point.column.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_probes_ready_mark_wipes_its_echo() {
        let mut t = TermCore::new(80, 24, 1000);
        t.feed(b"keep 1\r\nkeep 2\r\n$ ");
        t.arm_erase(Some((10, "tok1".to_string())));
        // The echo, then the Enter the probe line ends in.
        t.feed(b"probe echo\r\n");
        // A spoofed mark (server output, `cat` of a file) wipes nothing and
        // leaves the wipe armed.
        t.feed(b"\x1b]633;P;RiftReady=5.2.21(1)-release,,\x07");
        t.feed(b"\x1b]633;P;RiftReady=evil,5.2,,\x07");
        assert_eq!(t.grid_text()[..3], ["keep 1", "keep 2", "$ probe echo"]);
        // The probe's own token wipes the echo row once.
        t.feed(b"\x1b]633;P;RiftReady=tok1,5.2,,\x07");
        assert_eq!(t.grid_text()[..3], ["keep 1", "keep 2", ""]);
        t.feed(b"\r\n$ again");
        t.feed(b"\x1b]633;P;RiftReady=tok1,5.2,,\x07");
        assert_eq!(t.grid_text()[2], "");
        assert_eq!(t.grid_text()[3], "$ again");
    }

    #[test]
    fn feed_plain_text() {
        let mut t = TermCore::new(80, 24, 1000);
        t.feed(b"hello\r\nworld");
        let g = t.grid_text();
        assert_eq!(g.len(), 24);
        assert_eq!(g[0], "hello");
        assert_eq!(g[1], "world");
        assert_eq!(g[2], "");
    }

    #[test]
    fn umlaut_and_cjk_and_emoji_cells() {
        let mut t = TermCore::new(80, 24, 1000);
        t.feed("äöü 漢字 😀".as_bytes());
        assert_eq!(t.grid_text()[0], "äöü 漢字 😀");
        // Columns: ä ö ü _ 漢漢 字字 _ 😀😀 -> 11 cells wide.
        let widths: Vec<(char, usize)> = t.line_cells(0);
        assert_eq!(
            widths,
            vec![
                ('ä', 1),
                ('ö', 1),
                ('ü', 1),
                (' ', 1),
                ('漢', 2),
                ('字', 2),
                (' ', 1),
                ('😀', 2),
            ]
        );
        assert_eq!(widths.iter().map(|(_, w)| w).sum::<usize>(), 11);
        assert_eq!(t.cursor_col(), 11);
    }

    #[test]
    fn resize_during_output_no_panic() {
        // Deterministic xorshift so failures are reproducible.
        let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        let pieces: [&[u8]; 10] = [
            b"\x1b[31m",
            b"\x1b[0m",
            b"\r\n",
            b"\x1b[2J",
            b"\x1b[10;5H",
            b"\x1b[K",
            "漢".as_bytes(),
            "😀".as_bytes(),
            "ä".as_bytes(),
            b"\x1b[?1049h",
        ];
        let mut data = Vec::with_capacity(1 << 20);
        while data.len() < 1 << 20 {
            let r = next();
            if r % 8 == 0 {
                data.extend_from_slice(pieces[(r >> 8) as usize % pieces.len()]);
            } else {
                data.push(b' ' + ((r >> 16) % 95) as u8);
            }
        }
        let sizes = [(80, 24), (40, 10), (200, 60)];
        let mut t = TermCore::new(80, 24, 1000);
        for (i, chunk) in data.chunks(4096).enumerate() {
            t.feed(chunk);
            let (c, r) = sizes[i % sizes.len()];
            t.resize(c, r);
        }
        t.resize(200, 60);
        assert_eq!(t.grid_text().len(), 60);
    }

    #[test]
    fn selection_text_none_without_selection() {
        let mut t = TermCore::new(80, 24, 1000);
        t.feed(b"abc");
        assert_eq!(t.selection_text(), None);
    }

    #[test]
    fn selection_text_returns_selected_cells() {
        use alacritty_terminal::index::Side;
        use alacritty_terminal::selection::{Selection, SelectionType};
        let mut t = TermCore::new(80, 24, 1000);
        t.feed("hello 漢字 world".as_bytes());
        let mut sel = Selection::new(
            SelectionType::Simple,
            Point::new(Line(0), Column(6)),
            Side::Left,
        );
        sel.update(Point::new(Line(0), Column(9)), Side::Right);
        t.term.selection = Some(sel);
        assert_eq!(t.selection_text().as_deref(), Some("漢字"));
    }

    #[test]
    fn device_attribute_query_produces_reply() {
        let mut t = TermCore::new(80, 24, 1000);
        t.feed(b"\x1b[c");
        assert!(t.take_replies().starts_with(b"\x1b[?"));
        assert!(t.take_replies().is_empty());
    }

    #[test]
    fn synchronized_update_is_held_until_its_end_or_deadline() {
        let mut t = TermCore::new(80, 24, 1000);
        assert_eq!(t.sync_deadline(), None);
        t.feed(b"\x1b[?2026hframe");
        assert_eq!(t.grid_text()[0], "", "held back during the update");
        assert!(t.sync_deadline().is_some());
        t.end_sync();
        assert_eq!(t.grid_text()[0], "frame");
        assert_eq!(t.sync_deadline(), None);

        t.feed(b"\x1b[?2026h two\x1b[?2026l");
        assert_eq!(t.grid_text()[0], "frame two");
        assert_eq!(t.sync_deadline(), None);
    }

    #[test]
    fn modes_follow_escape_sequences() {
        let mut t = TermCore::new(80, 24, 1000);
        assert!(!t.app_cursor() && !t.bracketed_paste());
        t.feed(b"\x1b[?1h\x1b[?2004h");
        assert!(t.app_cursor() && t.bracketed_paste());
    }
}
