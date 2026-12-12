//! Wraps `alacritty_terminal::Term` plus its VT parser.

use std::sync::{Arc, Mutex};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, MIN_COLUMNS, MIN_SCREEN_LINES, TermMode};
use alacritty_terminal::vte::ansi::Processor;

/// Collects replies the terminal wants to send back to the remote side
/// (device attribute and cursor position queries, ...).
#[derive(Clone, Default)]
struct Replies(Arc<Mutex<Vec<u8>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(s) = event
            && let Ok(mut buf) = self.0.lock()
        {
            buf.extend_from_slice(s.as_bytes());
        }
    }
}

/// Terminal state for one session: grid, scrollback, modes and parser.
pub struct TermCore {
    term: Term<Replies>,
    parser: Processor,
    replies: Replies,
}

/// alacritty asserts on degenerate sizes, so clamp to its minimum.
fn size(cols: u16, rows: u16) -> TermSize {
    TermSize::new(
        usize::from(cols).max(MIN_COLUMNS),
        usize::from(rows).max(MIN_SCREEN_LINES),
    )
}

impl TermCore {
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
        }
    }

    /// Feeds raw bytes from the remote side through the VT parser.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(size(cols, rows));
    }

    /// Takes the bytes the terminal wants to write back to the remote side.
    pub fn take_replies(&mut self) -> Vec<u8> {
        self.replies
            .0
            .lock()
            .map(|mut b| std::mem::take(&mut *b))
            .unwrap_or_default()
    }

    /// Visible screen as text, one string per row, trailing blanks trimmed.
    /// Wide characters appear once (their spacer cells are skipped).
    pub fn grid_text(&self) -> Vec<String> {
        let grid = self.term.grid();
        (0..grid.screen_lines())
            .map(|row| {
                let line = Line(row as i32 - grid.display_offset() as i32);
                let mut text: String = (0..grid.columns())
                    .map(|col| &grid[Point::new(line, Column(col))])
                    .filter(|c| {
                        !c.flags
                            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                    })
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

    /// DECCKM: arrow keys send SS3 instead of CSI sequences.
    pub fn app_cursor(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }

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
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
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
    fn modes_follow_escape_sequences() {
        let mut t = TermCore::new(80, 24, 1000);
        assert!(!t.app_cursor() && !t.bracketed_paste());
        t.feed(b"\x1b[?1h\x1b[?2004h");
        assert!(t.app_cursor() && t.bracketed_paste());
    }
}
