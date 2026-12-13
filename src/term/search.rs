//! Search in the terminal output: the pattern of a query, a chunked scan of
//! scrollback and screen that holds the terminal lock only briefly per
//! chunk, the matches on screen for highlighting, and moving between matches.
//!
//! Written for Rift on top of alacritty_terminal's `RegexSearch`. Matches
//! are grid points; output that arrives while a search is open shifts them,
//! so the view scans again after output (see `TermCore::generation`).

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::{BuildError, RegexIter};
pub use alacritty_terminal::term::search::{Match, RegexSearch};

use super::core::TermCore;
use crate::model::SearchDirection;

/// Most matches one search collects; the count then shows "n+".
pub const MAX_MATCHES: usize = 10_000;
/// Lines scanned per hold of the terminal lock.
pub const CHUNK_LINES: usize = 500;
/// How far a chunk or the visible range grows to take in a line that wraps
/// across its edge. Bounded so one huge wrapped line (minified JSON) cannot
/// make a single lock hold scan the whole scrollback.
const MAX_WRAP_EXTEND: usize = 4 * CHUNK_LINES;
/// Most matches highlighted on screen (a pattern like `.` matches every cell).
const MAX_VISIBLE: usize = 4096;

/// What the user searches for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    /// `text` is a regular expression; otherwise it is matched literally.
    pub regex: bool,
}

impl Query {
    /// The regex for alacritty's search, `None` for an empty query.
    pub fn pattern(&self) -> Option<String> {
        if self.text.is_empty() {
            return None;
        }
        // An explicit flag, alacritty's default is smart case.
        let flags = if self.case_sensitive { "(?-i)" } else { "(?i)" };
        Some(if self.regex {
            format!("{flags}{}", self.text)
        } else {
            format!("{flags}{}", escape(&self.text))
        })
    }

    /// The compiled search, `Ok(None)` for an empty query.
    pub fn compile(&self) -> Result<Option<RegexSearch>, Box<BuildError>> {
        self.pattern().map(|p| RegexSearch::new(&p)).transpose()
    }
}

/// `text` with every regex meta character escaped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Where a scan continues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pos {
    /// Not started: at the bottom of the screen.
    Bottom,
    /// The next chunk ends with this line.
    Above(Line),
    Done,
}

/// A search through screen and scrollback, newest lines first, one chunk at
/// a time so the caller can release the terminal lock in between.
pub struct Scan {
    regex: RegexSearch,
    pos: Pos,
    /// `TermCore::generation` when the scan started.
    generation: Option<u64>,
    /// The terminal changed between chunks: matches may be off or missing.
    stale: bool,
}

impl Scan {
    pub fn new(regex: RegexSearch) -> Self {
        Self {
            regex,
            pos: Pos::Bottom,
            generation: None,
            stale: false,
        }
    }

    pub fn done(&self) -> bool {
        self.pos == Pos::Done
    }

    /// The terminal changed while the scan ran.
    pub fn stale(&self) -> bool {
        self.stale
    }

    /// `TermCore::generation` when the scan started (`None` before).
    pub fn generation(&self) -> Option<u64> {
        self.generation
    }

    /// Scans the next chunk of up to [`CHUNK_LINES`] lines and appends its
    /// matches to `out`, newest first. Returns whether the scan is done.
    pub fn step(&mut self, t: &TermCore, out: &mut Vec<Match>) -> bool {
        let generation = t.generation();
        if *self.generation.get_or_insert(generation) != generation {
            self.stale = true;
        }
        let term = &t.term;
        let top = term.topmost_line();
        let bottom = match self.pos {
            Pos::Bottom => term.bottommost_line(),
            Pos::Above(line) => line.min(term.bottommost_line()),
            Pos::Done => return true,
        };
        if bottom < top {
            self.pos = Pos::Done;
            return true;
        }
        let first = Line(bottom.0 - (CHUNK_LINES as i32 - 1)).max(top);
        let first = t.logical_start(first, MAX_WRAP_EXTEND);
        let start = Point::new(first, Column(0));
        let end = Point::new(bottom, term.last_column());
        let from = out.len();
        out.extend(RegexIter::new(
            start,
            end,
            Direction::Right,
            term,
            &mut self.regex,
        ));
        out[from..].reverse();
        self.pos = if first > top {
            Pos::Above(Line(first.0 - 1))
        } else {
            Pos::Done
        };
        self.done()
    }
}

/// One highlighted stretch of a row of the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub row: usize,
    pub col: usize,
    pub cells: usize,
}

/// The parts of `m` on screen, one per row, for a view scrolled
/// `offset` lines back with `rows` rows of `cols` columns.
pub fn spans(m: &Match, offset: usize, rows: usize, cols: usize) -> Vec<Span> {
    let (start, end) = (*m.start(), *m.end());
    let mut out = Vec::new();
    if cols == 0 {
        return out;
    }
    for line in start.line.0..=end.line.0 {
        let row = line + offset as i32;
        if row < 0 || row as usize >= rows {
            continue;
        }
        let first = if line == start.line.0 {
            start.column.0
        } else {
            0
        };
        let last = if line == end.line.0 {
            end.column.0
        } else {
            cols - 1
        }
        .min(cols - 1);
        if first <= last {
            out.push(Span {
                row: row as usize,
                col: first,
                cells: last - first + 1,
            });
        }
    }
    out
}

/// Position in `matches` (newest first) to start at, for the lines
/// `view.0` (top) to `view.1` (bottom) in view. `complete` tells whether
/// `matches` holds every match; until then only a certain pick is returned.
///
/// Newest first: the newest match at or above the bottom line; without one,
/// the oldest match (nearest below the view) once complete. Oldest first:
/// the oldest match at or below the top line; without one, the oldest match
/// overall once complete.
pub fn first_index(
    matches: &[Match],
    view: (Line, Line),
    complete: bool,
    dir: SearchDirection,
) -> Option<usize> {
    match dir {
        SearchDirection::NewestFirst => {
            match matches.iter().position(|m| m.start().line <= view.1) {
                Some(i) => Some(i),
                None if complete && !matches.is_empty() => Some(matches.len() - 1),
                None => None,
            }
        }
        SearchDirection::OldestFirst => {
            // Matches at or below the top line are a prefix of the list.
            let below = matches
                .iter()
                .take_while(|m| m.start().line >= view.0)
                .count();
            // Older matches may still be missing while below == len.
            if below > 0 && (complete || below < matches.len()) {
                Some(below - 1)
            } else if below == 0 && complete && !matches.is_empty() {
                Some(matches.len() - 1)
            } else {
                None
            }
        }
    }
}

/// Whether Enter / F3 (`shift` reversed) move to an older match.
pub fn enter_older(dir: SearchDirection, shift: bool) -> bool {
    (dir == SearchDirection::NewestFirst) != shift
}

/// Position of the match nearest to `p` (by line, then column).
pub fn nearest_index(matches: &[Match], p: Point) -> Option<usize> {
    matches
        .iter()
        .enumerate()
        .min_by_key(|(_, m)| {
            let s = m.start();
            (
                (s.line.0 - p.line.0).unsigned_abs(),
                s.column.0.abs_diff(p.column.0),
            )
        })
        .map(|(i, _)| i)
}

/// The next position from `current` in a list of `len` matches, newest
/// first, wrapping around. `older` moves up into the scrollback.
pub fn step_index(current: Option<usize>, len: usize, older: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match current {
        None => 0,
        Some(i) if older => (i + 1) % len,
        Some(i) => (i + len - 1) % len,
    })
}

impl TermCore {
    /// First line of the wrapped line `line` belongs to, at most `max`
    /// lines up.
    fn logical_start(&self, mut line: Line, max: usize) -> Line {
        let term = &self.term;
        let (top, last) = (term.topmost_line(), term.last_column());
        for _ in 0..max {
            if line <= top {
                break;
            }
            let above = Line(line.0 - 1);
            if !term.grid()[Point::new(above, last)]
                .flags
                .contains(Flags::WRAPLINE)
            {
                break;
            }
            line = above;
        }
        line
    }

    /// Last line of the wrapped line `line` belongs to, at most `max` lines
    /// down.
    fn logical_end(&self, mut line: Line, max: usize) -> Line {
        let term = &self.term;
        let (bottom, last) = (term.bottommost_line(), term.last_column());
        for _ in 0..max {
            if line >= bottom
                || !term.grid()[Point::new(line, last)]
                    .flags
                    .contains(Flags::WRAPLINE)
            {
                break;
            }
            line = Line(line.0 + 1);
        }
        line
    }

    /// Whether `m` still lies inside the grid (scrollback may have been
    /// cleared or the terminal resized since it was found).
    pub fn match_in_grid(&self, m: &Match) -> bool {
        let term = &self.term;
        let (s, e) = (*m.start(), *m.end());
        s <= e
            && s.line >= term.topmost_line()
            && e.line <= term.bottommost_line()
            && s.column.0 < term.columns()
            && e.column.0 < term.columns()
    }

    /// The matches of `regex` on screen, the last one of each widened over
    /// a wide character's second cell.
    pub fn visible_matches(&self, regex: &mut RegexSearch) -> Vec<Match> {
        let term = &self.term;
        let top = Line(-(self.display_offset() as i32));
        let bottom = Line(top.0 + term.screen_lines() as i32 - 1);
        let start = Point::new(self.logical_start(top, MAX_WRAP_EXTEND), Column(0));
        let end = Point::new(
            self.logical_end(bottom, MAX_WRAP_EXTEND),
            term.last_column(),
        );
        RegexIter::new(start, end, Direction::Right, term, regex)
            .filter(|m| m.end().line >= top && m.start().line <= bottom)
            .take(MAX_VISIBLE)
            .map(|m| {
                let mut e = *m.end();
                if term.grid()[e].flags.contains(Flags::WIDE_CHAR) && e.column < term.last_column()
                {
                    e.column.0 += 1;
                }
                *m.start()..=e
            })
            .collect()
    }

    /// Scrolls so `m` is in view: unchanged when it already is, otherwise
    /// with its first line a third down the screen.
    pub fn reveal(&mut self, m: &Match) {
        if !self.match_in_grid(m) {
            return;
        }
        let rows = self.term.screen_lines() as i32;
        let offset = self.display_offset() as i32;
        let (first, last) = (m.start().line.0, m.end().line.0);
        if first >= -offset && last < rows - offset {
            return;
        }
        let history = self.term.history_size() as i32;
        let want = (rows / 3 - first).clamp(0, history);
        self.term.scroll_display(Scroll::Delta(want - offset));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str, case_sensitive: bool, regex: bool) -> Query {
        Query {
            text: text.into(),
            case_sensitive,
            regex,
        }
    }

    fn regex(text: &str, case_sensitive: bool, is_regex: bool) -> RegexSearch {
        query(text, case_sensitive, is_regex)
            .compile()
            .unwrap()
            .unwrap()
    }

    /// Every match, newest first, scanned chunk by chunk.
    fn scan_all(t: &TermCore, r: RegexSearch) -> Vec<Match> {
        let mut scan = Scan::new(r);
        let mut out = Vec::new();
        while !scan.step(t, &mut out) {}
        out
    }

    fn lines(n: usize, f: impl Fn(usize) -> String) -> Vec<u8> {
        (0..n)
            .map(|i| f(i) + "\r\n")
            .collect::<String>()
            .into_bytes()
    }

    fn p(line: i32, col: usize) -> Point {
        Point::new(Line(line), Column(col))
    }

    #[test]
    fn pattern_escapes_literal_text_and_sets_case() {
        assert_eq!(query("", false, false).pattern(), None);
        assert_eq!(
            query("a.b*(c)", false, false).pattern().as_deref(),
            Some(r"(?i)a\.b\*\(c\)")
        );
        assert_eq!(
            query("a.b", true, true).pattern().as_deref(),
            Some("(?-i)a.b")
        );
        assert!(query("(unclosed", false, true).compile().is_err());
        assert!(query("(unclosed", false, false).compile().is_ok());
        assert!(query("", false, true).compile().unwrap().is_none());
    }

    #[test]
    fn case_option_overrides_smart_case() {
        let mut t = TermCore::new(40, 5, 100);
        t.feed(b"Error error ERROR");
        assert_eq!(scan_all(&t, regex("error", false, false)).len(), 3);
        assert_eq!(scan_all(&t, regex("Error", false, false)).len(), 3);
        assert_eq!(scan_all(&t, regex("error", true, false)).len(), 1);
        assert_eq!(scan_all(&t, regex("ERROR", true, false)).len(), 1);
    }

    #[test]
    fn literal_text_is_not_a_regex() {
        let mut t = TermCore::new(40, 5, 100);
        t.feed(b"a.c abc a.c");
        assert_eq!(scan_all(&t, regex("a.c", false, false)).len(), 2);
        assert_eq!(scan_all(&t, regex("a.c", false, true)).len(), 3);
        assert_eq!(scan_all(&t, regex(r"a\.c|abc", false, true)).len(), 3);
    }

    #[test]
    fn scan_covers_scrollback_in_chunks_newest_first() {
        let n = CHUNK_LINES * 3 + 17;
        let mut t = TermCore::new(40, 10, n + 100);
        t.feed(&lines(n, |i| format!("line {i} needle")));
        let found = scan_all(&t, regex("needle", false, false));
        assert_eq!(found.len(), n);
        // Newest first, strictly ordered, no duplicates at chunk edges.
        assert!(found.windows(2).all(|w| w[0].start() > w[1].start()));
        assert_eq!(found.last().unwrap().start().line, t.term.topmost_line());
    }

    #[test]
    fn match_wrapped_over_a_chunk_edge_is_found_once() {
        // 10 columns: the needle sits across the wrap of one long line,
        // placed so the wrap falls on the edge of the first chunk.
        let mut t = TermCore::new(10, 5, 2000);
        let mut out = String::new();
        for i in 0..CHUNK_LINES + 50 {
            out.push_str(&format!("{i}\r\n"));
        }
        out.push_str("xxxxxxxneedlexx\r\n");
        for i in 0..(CHUNK_LINES - 2) {
            out.push_str(&format!("{i}\r\n"));
        }
        t.feed(out.as_bytes());
        let found = scan_all(&t, regex("needle", false, false));
        assert_eq!(found.len(), 1);
        let m = &found[0];
        assert_eq!(m.start().line.0 + 1, m.end().line.0);
    }

    #[test]
    fn scan_marks_itself_stale_when_output_arrives() {
        let mut t = TermCore::new(40, 10, 5000);
        t.feed(&lines(CHUNK_LINES * 2, |i| format!("{i} x")));
        let mut scan = Scan::new(regex("x", false, false));
        let mut out = Vec::new();
        assert!(!scan.step(&t, &mut out));
        assert!(!scan.stale());
        t.feed(b"more x\r\n");
        while !scan.step(&t, &mut out) {}
        assert!(scan.stale());
    }

    #[test]
    fn visible_matches_and_spans_follow_the_view() {
        let mut t = TermCore::new(20, 5, 100);
        t.feed(&lines(30, |i| format!("row{i:02} hit")));
        let mut r = regex("hit", false, false);
        // Live screen: rows 26..=29 plus the empty cursor line.
        let vis = t.visible_matches(&mut r);
        assert_eq!(vis.len(), 4);
        let s = spans(&vis[0], t.display_offset(), 5, 20);
        assert_eq!(
            s,
            vec![Span {
                row: 0,
                col: 6,
                cells: 3
            }]
        );
        t.scroll(10);
        let vis = t.visible_matches(&mut r);
        assert_eq!(vis.len(), 5);
        assert_eq!(spans(&vis[0], t.display_offset(), 5, 20)[0].row, 0);
    }

    #[test]
    fn wide_char_match_covers_both_cells() {
        let mut t = TermCore::new(20, 3, 10);
        t.feed("ab漢x".as_bytes());
        let vis = t.visible_matches(&mut regex("漢", false, false));
        assert_eq!(vis.len(), 1);
        assert_eq!(
            spans(&vis[0], 0, 3, 20),
            vec![Span {
                row: 0,
                col: 2,
                cells: 2
            }]
        );
    }

    #[test]
    fn spans_split_multi_line_matches_and_clip_to_the_view() {
        let m = p(-1, 8)..=p(1, 2);
        assert_eq!(
            spans(&m, 0, 5, 10),
            vec![
                Span {
                    row: 0,
                    col: 0,
                    cells: 10
                },
                Span {
                    row: 1,
                    col: 0,
                    cells: 3
                },
            ]
        );
        assert_eq!(spans(&m, 1, 5, 10).len(), 3);
        assert!(spans(&m, 0, 5, 0).is_empty());
    }

    #[test]
    fn reveal_scrolls_only_when_needed() {
        let mut t = TermCore::new(20, 5, 200);
        t.feed(&lines(100, |i| format!("x{i}y")));
        let found = scan_all(&t, regex("x42y", false, false));
        assert_eq!(found.len(), 1);
        let m = found[0].clone();
        t.reveal(&m);
        let offset = t.display_offset() as i32;
        let row = m.start().line.0 + offset;
        assert!((0..5).contains(&row), "row {row}");
        // Already in view: stays.
        t.reveal(&m);
        assert_eq!(t.display_offset() as i32, offset);
        // A match on the live screen scrolls back down.
        let live = p(2, 0)..=p(2, 1);
        t.reveal(&live);
        assert_eq!(t.display_offset(), 0);
    }

    #[test]
    fn stale_match_outside_the_grid_is_ignored() {
        let mut t = TermCore::new(20, 5, 10);
        let gone = p(-500, 0)..=p(-500, 3);
        assert!(!t.match_in_grid(&gone));
        t.reveal(&gone);
        assert_eq!(t.display_offset(), 0);
        assert!(!t.match_in_grid(&(p(0, 0)..=p(0, 25))));
        assert!(t.match_in_grid(&(p(0, 0)..=p(0, 19))));
    }

    #[test]
    fn first_index_newest_first_starts_in_or_above_the_view() {
        use SearchDirection::NewestFirst as D;
        let m = |line| p(line, 0)..=p(line, 1);
        let found = vec![m(3), m(-5), m(-40)];
        let v = |top, bottom| (Line(top), Line(bottom));
        assert_eq!(first_index(&found, v(-20, 4), false, D), Some(0));
        assert_eq!(first_index(&found, v(-30, -10), false, D), Some(2));
        assert_eq!(first_index(&found, v(-80, -50), false, D), None);
        assert_eq!(first_index(&found, v(-80, -50), true, D), Some(2));
        assert_eq!(first_index(&[], v(0, 0), true, D), None);
    }

    #[test]
    fn first_index_oldest_first_starts_in_or_below_the_view() {
        use SearchDirection::OldestFirst as D;
        let m = |line| p(line, 0)..=p(line, 1);
        let found = vec![m(3), m(-5), m(-40)];
        let v = |top, bottom| (Line(top), Line(bottom));
        // Matches 3 and -5 are at or below the top line -20: the oldest is -5.
        assert_eq!(first_index(&found, v(-20, 4), false, D), Some(1));
        // Everything is in view and scanning may find older ones: unsure.
        assert_eq!(first_index(&found, v(-50, -30), false, D), None);
        assert_eq!(first_index(&found, v(-50, -30), true, D), Some(2));
        // Nothing at or below the view: wrap to the oldest once complete.
        assert_eq!(first_index(&found, v(10, 20), false, D), None);
        assert_eq!(first_index(&found, v(10, 20), true, D), Some(2));
        assert_eq!(first_index(&[], v(0, 0), true, D), None);
    }

    #[test]
    fn enter_direction_follows_the_setting_and_shift_reverses() {
        use SearchDirection::{NewestFirst, OldestFirst};
        assert!(enter_older(NewestFirst, false));
        assert!(!enter_older(NewestFirst, true));
        assert!(!enter_older(OldestFirst, false));
        assert!(enter_older(OldestFirst, true));
        // Oldest first: Enter walks 2 -> 1 -> 0 -> wraps to 2 (newer).
        let older = enter_older(OldestFirst, false);
        assert_eq!(step_index(Some(2), 3, older), Some(1));
        assert_eq!(step_index(Some(0), 3, older), Some(2));
    }

    #[test]
    fn stepping_wraps_and_nearest_finds_the_closest() {
        assert_eq!(step_index(None, 3, true), Some(0));
        assert_eq!(step_index(Some(0), 3, true), Some(1));
        assert_eq!(step_index(Some(2), 3, true), Some(0));
        assert_eq!(step_index(Some(0), 3, false), Some(2));
        assert_eq!(step_index(Some(0), 0, true), None);
        let m = |line, col| p(line, col)..=p(line, col);
        let found = vec![m(3, 0), m(-5, 4), m(-5, 9), m(-40, 0)];
        assert_eq!(nearest_index(&found, p(-6, 8)), Some(2));
        assert_eq!(nearest_index(&found, p(-30, 0)), Some(3));
        assert_eq!(nearest_index(&[], p(0, 0)), None);
    }
}
