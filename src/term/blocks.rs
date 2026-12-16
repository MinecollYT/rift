//! Command blocks from shell integration marks (OSC 133, see `osc133`).
//!
//! A block is one prompt, the command typed there and its output. Where it
//! sits in the grid is kept in the grid itself: two cells of a block carry an
//! invisible marker (an OSC 8 style hyperlink with Rift's own id, never drawn
//! or copied): the last character of the prompt ("P", placed at `B`) and the
//! last character of the command ("C", placed at `C`). Both are final when
//! marked, so they only change when the shell overwrites them. alacritty
//! moves them with their cells through scrolling, scrollback rotation and
//! reflow on resize; a marker that scrolls out of the history or gets
//! overwritten is gone, and so is the block's place on screen.
//!
//! Finding markers: positions are cached. After new output, one marker is
//! looked up again in its column above the old place (scrolling keeps the
//! column), the others move by the same amount and are checked. Only a
//! resize (reflow) or a lost reference scans the whole grid.
//!
//! The prompt start (`A`) itself is not marked (the prompt's own characters
//! overwrite it); it is kept as a count of logical lines above the P marker,
//! measured when `B` arrives, which reflow does not change.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Hyperlink};

use super::core::{TermCore, is_spacer, logical_end, logical_start};
use super::osc133::Mark;

/// Hyperlink id of Rift's markers; never a real link.
const LINK_ID: &str = "rift-shell-integration";
/// The markers' address is this prefix, the block id, `:` and [`Kind::tag`].
const URI_PREFIX: &str = "rift-block:";
/// Blocks kept per terminal (the oldest are forgotten first).
const MAX_BLOCKS: usize = 2000;
/// How far back the prompt's last character is looked for.
const PROMPT_ROWS: i32 = 2;
/// How far back a command's last character is looked for.
const COMMAND_ROWS: i32 = 400;
/// How far up a marker is looked for after new output (more scrolled in
/// one go: found again by the next full scan).
const SHIFT_ROWS: i32 = 1000;
/// At most one full grid scan per this interval (server output must not be
/// able to force one per chunk).
const SCAN_INTERVAL: Duration = Duration::from_millis(250);
/// Property the integration snippets send before each prompt.
pub const NONCE_KEY: &str = "RiftNonce";

/// Which cell of a block a marker is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    /// Last character of the prompt.
    Prompt,
    /// Last character of the command line.
    Command,
}

impl Kind {
    /// Letter in the marker's address, read back by [`parse_marker`].
    fn tag(self) -> char {
        match self {
            Kind::Prompt => 'p',
            Kind::Command => 'c',
        }
    }
}

/// A marker and the cell it was last seen on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Marker {
    id: u64,
    kind: Kind,
    point: Point,
}

/// Where a block is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Prompt shown, nothing entered yet.
    Prompt,
    /// Command entered, still running.
    Running,
    /// Finished.
    Done,
}

/// What is known about one prompt and its command, without its place on screen
/// (that is [`Span`]).
#[derive(Debug, Clone)]
struct Block {
    id: u64,
    /// The command line, known once it was entered.
    command: String,
    /// Command line the shell reported (`633;E`), preferred over the grid.
    reported: Option<String>,
    exit: Option<i32>,
    started: Option<Instant>,
    ended: Option<Instant>,
    phase: Phase,
    /// Logical lines from the prompt start down to the P marker's.
    prompt_lines: u32,
    /// The prompt came with the session nonce (Rift's own snippet).
    trusted: bool,
    /// Started while another command still ran (a shell inside a shell).
    nested: bool,
    /// Where `A` was seen and the history size then.
    prompt_start: Option<(Point, usize)>,
    /// Where the cursor stood at `B`, i.e. where input begins: rows below the
    /// P marker and the column. Relative, so scrolling does not change it.
    input_at: Option<(i32, Column)>,
}

impl Block {
    /// How long the command took, or has been running so far. `None` when its
    /// start is not known.
    fn duration(&self) -> Option<Duration> {
        match (self.started, self.ended) {
            (Some(start), Some(end)) => Some(end.saturating_duration_since(start)),
            (Some(start), None) if self.phase == Phase::Running => Some(start.elapsed()),
            _ => None,
        }
    }
}

/// The prompt the shell is showing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenPrompt {
    /// Id of its block. The command before it has the id below that.
    pub id: u64,
    /// The cursor is where the input begins and nothing was entered yet.
    pub untouched: bool,
    /// The cursor's column, and its row on a screen that is not scrolled back.
    pub col: usize,
    pub row: usize,
}

/// A command that just finished (for notifications and the history).
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub id: u64,
    pub command: String,
    pub exit: Option<i32>,
    /// When it started, `None` if the shell does not say.
    pub started: Option<Instant>,
    pub duration: Option<Duration>,
    /// Belongs in this connection's command history: from Rift's own
    /// snippet (nonce) or, without one, not from a nested shell.
    pub record: bool,
}

/// A block's place in the grid right now (grid lines: negative = history).
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub id: u64,
    /// First row of the prompt.
    pub top: Line,
    /// Row where the command starts (the prompt's last row).
    pub command_line: Line,
    /// Output rows, if there are any.
    pub output: Option<(Line, Line)>,
    /// Last row of the block.
    pub end: Line,
    pub phase: Phase,
    pub exit: Option<i32>,
    pub duration: Option<Duration>,
    pub command: String,
}

impl Span {
    /// Whether this is a command's block (not a waiting prompt) with grid line
    /// `line` in it.
    pub fn holds(&self, line: Line) -> bool {
        self.phase != Phase::Prompt && self.top <= line && line <= self.end
    }
}

/// Blocks of one terminal.
#[derive(Debug, Default)]
pub struct Blocks {
    /// Oldest first.
    list: VecDeque<Block>,
    /// Where the markers are, as of the last [`Self::sync`].
    markers: Vec<Marker>,
    /// Id of the newest block.
    next_id: u64,
    /// Any OSC 133 / 633 mark arrived (the shell is integrated already).
    seen: bool,
    /// Waiting for [`Self::take_finished`] and [`Self::take_properties`].
    finished: Vec<Finished>,
    properties: Vec<(String, String)>,
    /// A resize reflowed the grid: find every marker again.
    rescan: bool,
    /// Markers were lost track of: scan again when spans are needed.
    stale: bool,
    last_scan: Option<Instant>,
    /// Full scans so far (tests).
    scans: u32,
    /// Nonce of Rift's own snippet in this session.
    nonce: Option<String>,
    /// The last `RiftNonce` property matched; the next prompt is trusted.
    pending_trust: bool,
    /// A prompt arrived while a command ran: a shell inside the shell.
    // ponytail: sticky until reconnect; a nested shell's end has no mark of
    // its own. Only matters without a nonce.
    nested: bool,
}

/// Where the cursor is in the grid.
fn cursor_point<T>(term: &Term<T>) -> Point {
    term.grid().cursor.point
}

/// A cell with content (not blank, not the second half of a wide char).
fn written<T>(term: &Term<T>, p: Point) -> bool {
    let cell = &term.grid()[p];
    !matches!(cell.c, ' ' | '\t' | '\0') && !is_spacer(cell.flags)
}

/// Whether `p` still exists. The history may have been cleared or the window
/// made smaller since the point was stored.
fn in_grid<T>(term: &Term<T>, p: Point) -> bool {
    p.line >= term.topmost_line() && p.line <= term.bottommost_line() && p.column.0 < term.columns()
}

/// The cell before `p` in reading order, not above row `top`.
fn cell_before<T>(term: &Term<T>, p: Point, top: Line) -> Option<Point> {
    if p.column.0 > 0 {
        return Some(Point::new(p.line, p.column - 1));
    }
    (p.line > top).then(|| Point::new(p.line - 1, term.last_column()))
}

/// The last written cell before the cursor (the cursor's own cell when it
/// waits to wrap), at most `rows` rows up and after `after`.
fn last_written<T>(term: &Term<T>, rows: i32, after: Option<Point>) -> Option<Point> {
    let cursor = term.grid().cursor.clone();
    let mut p = cursor.point;
    if !cursor.input_needs_wrap {
        p = cell_before(term, p, term.topmost_line())?;
    }
    let stop = (cursor.point.line - rows).max(term.topmost_line());
    loop {
        if after.is_some_and(|a| p <= a) {
            return None;
        }
        if in_grid(term, p) && written(term, p) {
            return Some(p);
        }
        p = cell_before(term, p, stop)?;
    }
}

/// The marker on cell `p`: block id and kind.
fn marker_at<T>(term: &Term<T>, p: Point) -> Option<(u64, Kind)> {
    if !in_grid(term, p) {
        return None;
    }
    parse_marker(&term.grid()[p])
}

/// The marker a cell carries. Nearly every cell of a grid has no `extra`, so
/// looking through many of them mostly stops at the first line.
fn parse_marker(cell: &Cell) -> Option<(u64, Kind)> {
    cell.extra.as_ref()?;
    let link = cell.hyperlink()?;
    if link.id() != LINK_ID {
        return None;
    }
    let rest = link.uri().strip_prefix(URI_PREFIX)?;
    let (id, kind) = rest.split_once(':')?;
    let kind = match kind {
        "p" => Kind::Prompt,
        "c" => Kind::Command,
        _ => return None,
    };
    Some((id.parse().ok()?, kind))
}

impl Blocks {
    /// Whether the shell sent any integration mark.
    pub fn seen(&self) -> bool {
        self.seen
    }

    /// A new session uses this terminal: its shell has not sent marks yet, and
    /// the nonce of the old one counts no more. A command the old session left
    /// running will never report its end. The blocks on screen stay.
    fn new_session(&mut self) {
        self.seen = false;
        self.nonce = None;
        self.pending_trust = false;
        self.nested = false;
        if let Some(b) = self.list.back_mut().filter(|b| b.phase == Phase::Running) {
            b.phase = Phase::Done;
            b.ended = Some(Instant::now());
        }
    }

    /// Commands that finished since the last call.
    pub fn take_finished(&mut self) -> Vec<Finished> {
        std::mem::take(&mut self.finished)
    }

    /// `633;P` properties since the last call.
    pub fn take_properties(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.properties)
    }

    /// Finished commands or properties are waiting to be taken.
    pub fn has_events(&self) -> bool {
        !self.finished.is_empty() || !self.properties.is_empty()
    }

    /// Nonce Rift's own snippet sends; `633;E` and trust need it.
    pub fn set_nonce(&mut self, nonce: String) {
        self.nonce = Some(nonce);
    }

    /// The grid was resized (and maybe reflowed).
    // ponytail: markers ride along with their cells through reflow; a cell cut off by a
    // narrower window takes its block with it (the block is dropped, not guessed). Keep a
    // logical-line index per block if that ever matters.
    pub fn resized(&mut self) {
        self.rescan = true;
    }

    /// Handles one mark; the parser has processed everything before it.
    pub fn on_mark<T: EventListener>(&mut self, mark: Mark, term: &mut Term<T>) {
        if let Mark::Property(k, v) = mark {
            if k == NONCE_KEY {
                self.pending_trust = self.nonce.as_deref().is_some_and(|n| n == v);
            } else {
                self.properties.push((k, v));
            }
            return;
        }
        self.seen = true;
        // Full-screen apps draw on the alternate screen; nothing to mark there.
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        self.sync(term);
        match mark {
            Mark::PromptStart => {
                // The running command is a shell that shows its own prompt.
                if self.list.back().is_some_and(|b| b.phase == Phase::Running) {
                    self.nested = true;
                }
                let at = (cursor_point(term), term.grid().history_size());
                self.prompt_block().prompt_start = Some(at);
            }
            Mark::CommandStart => self.command_start(term),
            Mark::CommandLine(text, nonce) => {
                // Only from Rift's own snippet: anything else could put any
                // text into the history.
                let ok = self.nonce.is_some() && nonce == self.nonce;
                if ok && let Some(b) = self.list.back_mut().filter(|b| b.phase != Phase::Done) {
                    b.reported = Some(text);
                }
            }
            Mark::OutputStart => self.output_start(term),
            Mark::CommandEnd(code) => self.command_end(code, term),
            Mark::Property(..) => {}
        }
    }

    /// The block of the prompt being shown, new if the last one ran already.
    fn prompt_block(&mut self) -> &mut Block {
        if self.list.back().is_none_or(|b| b.phase != Phase::Prompt) {
            self.next_id += 1;
            let trusted = std::mem::take(&mut self.pending_trust);
            self.list.push_back(Block {
                id: self.next_id,
                command: String::new(),
                reported: None,
                exit: None,
                started: None,
                ended: None,
                phase: Phase::Prompt,
                prompt_lines: 0,
                trusted,
                nested: self.nested,
                prompt_start: None,
                input_at: None,
            });
            if self.list.len() > MAX_BLOCKS
                && let Some(old) = self.list.pop_front()
            {
                self.markers.retain(|m| m.id != old.id);
            }
        }
        self.list.back_mut().expect("just ensured")
    }

    /// `B`: the prompt is complete, input begins at the cursor. Marks the
    /// prompt's last character and measures how far up the prompt reaches.
    fn command_start<T: EventListener>(&mut self, term: &mut Term<T>) {
        let id = self.prompt_block().id;
        // A prompt drawn again (completion list, resize) moves the marker.
        self.unmark(term, id, Kind::Prompt);
        let Some(p) = last_written(term, PROMPT_ROWS, None) else {
            return;
        };
        self.mark(term, id, Kind::Prompt, p);
        let cursor = cursor_point(term);
        self.prompt_block().input_at = Some(((cursor.line - p.line).0, cursor.column));
        let hist = term.grid().history_size();
        let lines = match self.prompt_block().prompt_start {
            // Valid while nothing scrolled between A and B.
            Some((a, h)) if h == hist && a.line <= p.line => {
                logical_lines_between(term, a.line, p.line)
            }
            _ => 0,
        };
        self.prompt_block().prompt_lines = lines;
    }

    /// `C`: the command was entered, what follows is its output.
    fn output_start<T: EventListener>(&mut self, term: &mut Term<T>) {
        let Some(b) = self.list.back().filter(|b| b.phase == Phase::Prompt) else {
            return;
        };
        let id = b.id;
        let p = self.find(id, Kind::Prompt);
        let Some(end) = last_written(term, COMMAND_ROWS, p) else {
            // Nothing typed after the prompt: an empty line.
            if b.reported.as_deref().is_none_or(|r| r.trim().is_empty()) {
                return;
            }
            self.start_running(id, String::new());
            return;
        };
        self.mark(term, id, Kind::Command, end);
        let text = p.map(|p| command_text(term, p, end)).unwrap_or_default();
        self.start_running(id, text);
    }

    /// Block `id` runs now. `text` is its command as read from the grid, used
    /// when the shell did not report one.
    fn start_running(&mut self, id: u64, text: String) {
        if let Some(b) = self.list.iter_mut().find(|b| b.id == id) {
            b.command = b.reported.take().unwrap_or(text).trim().to_string();
            b.phase = Phase::Running;
            b.started = Some(Instant::now());
        }
    }

    /// `D`: the command ended with exit code `code`, if the shell says so.
    fn command_end<T: EventListener>(&mut self, code: Option<i32>, term: &mut Term<T>) {
        let Some(b) = self.list.back() else {
            return;
        };
        let id = b.id;
        match b.phase {
            Phase::Running => {}
            Phase::Done => return,
            // No `C` from this shell: the command is the rest of the prompt's
            // logical line, if anything was typed there.
            Phase::Prompt => {
                let Some(p) = self.find(id, Kind::Prompt) else {
                    return;
                };
                let Some(end) = line_end(term, p) else {
                    return;
                };
                self.mark(term, id, Kind::Command, end);
                let text = command_text(term, p, end);
                self.start_running(id, text);
                if let Some(b) = self.list.back_mut() {
                    // Unknown start: no duration.
                    b.started = None;
                }
            }
        }
        let Some(b) = self.list.back_mut() else {
            return;
        };
        b.phase = Phase::Done;
        b.exit = code;
        b.ended = Some(Instant::now());
        // With a nonce only Rift's own snippet counts. Without one (a shell with
        // marks of its own) at least a shell inside the shell is left out.
        let record = if self.nonce.is_some() {
            b.trusted
        } else {
            !b.nested
        };
        self.finished.push(Finished {
            id: b.id,
            command: b.command.clone(),
            exit: code,
            started: b.started,
            duration: b.started.map(|s| s.elapsed()),
            record,
        });
    }

    /// The prompt that waits for input, `None` while a command runs, on the
    /// alternate screen, or when the prompt's place on screen is not known.
    fn open_prompt<T>(&mut self, term: &Term<T>) -> Option<OpenPrompt> {
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        self.sync(term);
        let b = self.list.back().filter(|b| b.phase == Phase::Prompt)?;
        let (rows, column) = b.input_at?;
        let marker = self.find(b.id, Kind::Prompt)?;
        let start = Point::new(marker.line + rows, column);
        let cursor = cursor_point(term);
        Some(OpenPrompt {
            id: b.id,
            untouched: cursor == start,
            col: cursor.column.0,
            row: cursor.line.0.max(0) as usize,
        })
    }

    /// Puts block `id`'s marker of this `kind` on cell `p`.
    fn mark<T>(&mut self, term: &mut Term<T>, id: u64, kind: Kind, p: Point) {
        let cell = &mut term.grid_mut()[p];
        // Never take over a real link (e.g. `ls --hyperlink`).
        if cell.hyperlink().is_some_and(|l| l.id() != LINK_ID) {
            return;
        }
        let uri = format!("{URI_PREFIX}{id}:{}", kind.tag());
        cell.set_hyperlink(Some(Hyperlink::new(Some(LINK_ID), uri)));
        self.markers.retain(|m| !(m.id == id && m.kind == kind));
        self.markers.push(Marker { id, kind, point: p });
    }

    /// Takes a marker off its cell, if it is still there.
    fn unmark<T>(&mut self, term: &mut Term<T>, id: u64, kind: Kind) {
        let Some(i) = self
            .markers
            .iter()
            .position(|m| m.id == id && m.kind == kind)
        else {
            return;
        };
        let m = self.markers.remove(i);
        if marker_at(term, m.point) == Some((id, kind)) {
            term.grid_mut()[m.point].set_hyperlink(None);
        }
    }

    /// Cached place of a marker. Searched from the back, where the markers of
    /// the newest block are.
    fn find(&self, id: u64, kind: Kind) -> Option<Point> {
        self.markers
            .iter()
            .rev()
            .find(|m| m.id == id && m.kind == kind)
            .map(|m| m.point)
    }

    /// Brings the cached marker positions up to date with the grid.
    fn sync<T>(&mut self, term: &Term<T>) {
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        if std::mem::take(&mut self.rescan) {
            self.scan(term);
            return;
        }
        if self.markers.is_empty() {
            return;
        }
        // Output only moves content up: look for a recent marker in its
        // column above where it was.
        let shift = self
            .markers
            .iter()
            .rev()
            .take(2)
            .find_map(|m| shift_of(term, m));
        let Some(shift) = shift else {
            // Cleared, overwritten or scrolled far: keep what is still in
            // place; the next `spans` scans (rate-limited).
            self.stale = true;
            self.markers
                .retain(|m| marker_at(term, m.point) == Some((m.id, m.kind)));
            return;
        };
        let top = term.topmost_line();
        self.markers.retain_mut(|m| {
            m.point.line -= shift;
            m.point.line >= top && marker_at(term, m.point) == Some((m.id, m.kind))
        });
    }

    /// Finds every marker in the grid (after a reflow). Reads every cell of the
    /// history, which is why [`Self::spans`] limits how often it happens.
    fn scan<T>(&mut self, term: &Term<T>) {
        self.scans += 1;
        self.stale = false;
        self.last_scan = Some(Instant::now());
        let known: std::collections::HashSet<u64> = self.list.iter().map(|b| b.id).collect();
        let mut found: HashMap<(u64, Kind), Point> = HashMap::new();
        let grid = term.grid();
        let mut line = term.topmost_line();
        while line <= term.bottommost_line() {
            let row = &grid[line];
            for (col, cell) in row[..].iter().enumerate() {
                if cell.extra.is_none() {
                    continue;
                }
                if let Some((id, kind)) = parse_marker(cell)
                    && known.contains(&id)
                {
                    found.insert((id, kind), Point::new(line, Column(col)));
                }
            }
            line += 1;
        }
        let mut markers: Vec<Marker> = found
            .into_iter()
            .map(|((id, kind), point)| Marker { id, kind, point })
            .collect();
        markers.sort_by_key(|m| (m.point, m.id));
        self.markers = markers;
    }

    /// Where the blocks are now, top to bottom. Blocks whose prompt is gone
    /// (scrolled out, overwritten) are left out.
    pub fn spans<T>(&mut self, term: &Term<T>) -> Vec<Span> {
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return Vec::new();
        }
        self.sync(term);
        if self.stale && self.last_scan.is_none_or(|t| t.elapsed() >= SCAN_INTERVAL) {
            self.scan(term);
        }
        let mut at: HashMap<(u64, Kind), Point> = HashMap::with_capacity(self.markers.len());
        for m in &self.markers {
            at.insert((m.id, m.kind), m.point);
        }
        let top = term.topmost_line();
        let mut out: Vec<(Span, Option<Point>)> = self
            .list
            .iter()
            .filter_map(|b| {
                let p = *at.get(&(b.id, Kind::Prompt))?;
                let c = at.get(&(b.id, Kind::Command)).copied();
                Some((
                    Span {
                        id: b.id,
                        top: prompt_top(term, p.line, b.prompt_lines).max(top),
                        command_line: p.line,
                        // Both need the next block, see below.
                        output: None,
                        end: p.line,
                        phase: b.phase,
                        exit: b.exit,
                        duration: b.duration(),
                        command: b.command.clone(),
                    },
                    c,
                ))
            })
            .collect();
        out.sort_by_key(|(s, _)| s.top);
        let cursor = cursor_point(term);
        let next_tops: Vec<Option<Line>> = (0..out.len())
            .map(|i| out.get(i + 1).map(|(s, _)| s.top))
            .collect();
        out.into_iter()
            .zip(next_tops)
            .map(|((mut s, c), next)| {
                // A block reaches down to the next one, the last one to the
                // cursor. After a finished command the cursor's empty row
                // already belongs to the prompt that comes next.
                let last = match next {
                    Some(n) => n - 1,
                    None if s.phase == Phase::Done && cursor.column.0 == 0 => cursor.line - 1,
                    None => cursor.line,
                };
                let cmd_end = c.map_or(s.command_line, |c| c.line);
                s.end = last.max(cmd_end);
                if c.is_some() && cmd_end < s.end {
                    s.output = Some((cmd_end + 1, s.end));
                }
                s
            })
            .collect()
    }
}

/// How many logical lines lie from row `from` down to the one `to` is on.
fn logical_lines_between<T>(term: &Term<T>, from: Line, to: Line) -> u32 {
    let mut line = logical_start(term, to, usize::MAX);
    let mut n = 0;
    while line > from {
        line = logical_start(term, line - 1, usize::MAX);
        n += 1;
    }
    n
}

/// First row of a prompt `lines` logical lines above the one on `line`.
fn prompt_top<T>(term: &Term<T>, line: Line, lines: u32) -> Line {
    let mut l = logical_start(term, line, usize::MAX);
    for _ in 0..lines {
        if l <= term.topmost_line() {
            break;
        }
        l = logical_start(term, l - 1, usize::MAX);
    }
    l
}

/// How many rows `m` moved up since its place was cached, if it is found in its
/// column.
fn shift_of<T>(term: &Term<T>, m: &Marker) -> Option<i32> {
    let top = term.topmost_line();
    let mut line = m.point.line.min(term.bottommost_line());
    let stop = (m.point.line - SHIFT_ROWS).max(top);
    while line >= stop {
        if marker_at(term, Point::new(line, m.point.column)) == Some((m.id, m.kind)) {
            return Some((m.point.line - line).0);
        }
        line -= 1;
    }
    None
}

/// The last written cell of the logical line `p` is on, after `p`.
fn line_end<T>(term: &Term<T>, p: Point) -> Option<Point> {
    let line = logical_end(term, p.line, usize::MAX);
    let mut q = Point::new(line, term.last_column());
    while q > p {
        if written(term, q) {
            return Some(q);
        }
        q = q.sub(term, Boundary::Grid, 1);
    }
    None
}

/// Text from after the prompt's last character to `end`, one string.
fn command_text<T>(term: &Term<T>, prompt_end: Point, end: Point) -> String {
    let start = prompt_end.add(term, Boundary::Grid, 1);
    if start > end {
        return String::new();
    }
    term.bounds_to_string(start, end).trim().to_string()
}

impl TermCore {
    /// Command blocks of this terminal, top to bottom.
    pub fn spans(&mut self) -> Vec<Span> {
        self.blocks.spans(&self.term)
    }

    /// The terminal goes on with a new session (reconnect), screen and
    /// scrollback stay.
    pub fn new_session(&mut self) {
        self.blocks.new_session();
    }

    /// Whether the shell sends integration marks.
    pub fn integrated(&self) -> bool {
        self.blocks.seen()
    }

    /// The prompt that waits for input, if there is one (see [`OpenPrompt`]).
    pub fn open_prompt(&mut self) -> Option<OpenPrompt> {
        self.blocks.open_prompt(&self.term)
    }

    /// Nonce of the snippet Rift just sent into this session.
    pub fn set_shell_nonce(&mut self, nonce: String) {
        self.blocks.set_nonce(nonce);
    }

    /// Commands that finished since the last call.
    pub fn take_finished(&mut self) -> Vec<Finished> {
        self.blocks.take_finished()
    }

    /// `633;P` properties since the last call.
    pub fn take_properties(&mut self) -> Vec<(String, String)> {
        self.blocks.take_properties()
    }

    /// The UI has shell events to handle (see [`Blocks::has_events`]). The
    /// output pump wakes the UI for them even when a redraw is pending:
    /// the probe's `RiftReady` must be answered now, not at the next output.
    pub fn has_shell_events(&self) -> bool {
        self.blocks.has_events()
    }

    /// First grid line in view.
    pub fn view_top(&self) -> Line {
        Line(-(self.display_offset() as i32))
    }

    /// Scrolls so `line` is the top row (as far as the history allows).
    pub fn scroll_line_to_top(&mut self, line: Line) {
        let want = (-line.0).max(0);
        let delta = want - self.display_offset() as i32;
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    /// Text between the start of the cursor's line and the cursor: what the
    /// shell or program printed last, usually its prompt. Wrapped rows count as
    /// one line. Anything right of the cursor (a clock in the prompt) is left
    /// out.
    pub fn before_cursor(&self) -> String {
        let cursor = cursor_point(&self.term);
        let start = Point::new(
            logical_start(&self.term, cursor.line, usize::MAX),
            Column(0),
        );
        if cursor <= start {
            return String::new();
        }
        let last = cursor.sub(&self.term, Boundary::Grid, 1);
        self.term.bounds_to_string(start, last)
    }

    /// Text of grid rows `from..=to`, wrapped rows joined, trailing blanks off.
    pub fn rows_text(&self, from: Line, to: Line) -> String {
        let from = from.max(self.term.topmost_line());
        let to = to.min(self.term.bottommost_line());
        if from > to {
            return String::new();
        }
        let text = self.term.bounds_to_string(
            Point::new(from, Column(0)),
            Point::new(to, self.term.last_column()),
        );
        text.lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end()
            .to_string()
    }

    /// Selects rows `from..=to` (whole lines).
    pub fn select_rows(&mut self, from: Line, to: Line) {
        let mut sel = Selection::new(
            SelectionType::Lines,
            Point::new(from, Column(0)),
            Side::Left,
        );
        sel.update(Point::new(to, self.term.last_column()), Side::Right);
        self.term.selection = Some(sel);
    }

    /// Grid line where the selection starts, if any.
    pub fn selection_start(&self) -> Option<Line> {
        let range = self.term.selection.as_ref()?.to_range(&self.term)?;
        Some(range.start.line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "\x1b]133;A\x07";
    const B: &str = "\x1b]133;B\x07";
    const C: &str = "\x1b]133;C\x07";

    fn d(code: i32) -> String {
        format!("\x1b]133;D;{code}\x07")
    }

    /// One prompt, command and output, then the next prompt.
    fn run(t: &mut TermCore, cmd: &str, output: &str, code: i32) {
        t.feed(format!("{A}user@host:~$ {B}").as_bytes());
        t.feed(format!("{cmd}\r\n{C}{output}{}", d(code)).as_bytes());
    }

    #[test]
    fn tracks_a_command_with_output_and_exit() {
        let mut t = TermCore::new(40, 10, 1000);
        run(&mut t, "ls -l", "a\r\nb\r\n", 0);
        t.feed(format!("{A}user@host:~$ {B}").as_bytes());
        let spans = t.spans();
        assert_eq!(spans.len(), 2);
        let s = &spans[0];
        assert_eq!(s.command, "ls -l");
        assert_eq!(s.phase, Phase::Done);
        assert_eq!(s.exit, Some(0));
        assert_eq!(s.top, Line(0));
        assert_eq!(s.output, Some((Line(1), Line(2))));
        assert_eq!(t.rows_text(Line(1), Line(2)), "a\nb");
        assert_eq!(spans[1].phase, Phase::Prompt);
        assert_eq!(spans[1].top, Line(3));
        let f = t.take_finished();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].command, "ls -l");
        assert_eq!(f[0].exit, Some(0));
        assert!(f[0].duration.is_some());
        assert!(t.take_finished().is_empty());
        assert!(t.integrated());
    }

    #[test]
    fn marks_split_across_reads_work() {
        let mut t = TermCore::new(40, 10, 1000);
        let all = format!("{A}$ {B}false\r\n{C}{}{A}$ {B}", d(1));
        for b in all.as_bytes() {
            t.feed(&[*b]);
        }
        let spans = t.spans();
        assert_eq!(spans[0].command, "false");
        assert_eq!(spans[0].exit, Some(1));
        assert_eq!(spans[0].output, None, "no output rows");
    }

    #[test]
    fn blocks_survive_scrollback_rotation_until_they_leave() {
        // Small history: 20 lines of scrollback.
        let mut t = TermCore::new(30, 5, 20);
        run(&mut t, "first", "x\r\n", 0);
        for i in 0..14 {
            run(&mut t, &format!("cmd{i}"), "out\r\n", i);
        }
        t.feed(format!("{A}$ {B}").as_bytes());
        let spans = t.spans();
        let names: Vec<&str> = spans.iter().map(|s| s.command.as_str()).collect();
        // 15 blocks of 2 rows plus the prompt do not fit 25 rows: the first
        // ones dropped out with their rows; the rest kept their text.
        assert!(!names.contains(&"first"), "{names:?}");
        assert!(names.contains(&"cmd13"), "{names:?}");
        for s in &spans {
            if let Some((a, b)) = s.output {
                assert_eq!(t.rows_text(a, b), "out", "{}", s.command);
            }
        }
        let last = spans.iter().find(|s| s.command == "cmd13").unwrap();
        assert_eq!(last.exit, Some(13));
        assert_eq!(
            t.rows_text(last.command_line, last.command_line),
            "user@host:~$ cmd13"
        );
    }

    #[test]
    fn blocks_survive_resize_and_reflow() {
        let mut t = TermCore::new(40, 10, 1000);
        run(&mut t, "echo hello world", "hello world\r\n", 0);
        run(&mut t, "true", "", 0);
        t.feed(format!("{A}$ {B}").as_bytes());
        t.resize(10, 10);
        let narrow = t.spans();
        assert_eq!(narrow.len(), 3);
        assert_eq!(narrow[0].command, "echo hello world");
        let (a, b) = narrow[0].output.unwrap();
        assert_eq!(t.rows_text(a, b).replace('\n', ""), "hello world");
        t.resize(80, 10);
        let wide = t.spans();
        assert_eq!(wide.len(), 3);
        let (a, b) = wide[0].output.unwrap();
        assert_eq!(t.rows_text(a, b), "hello world");
        assert_eq!(wide[1].command, "true");
    }

    #[test]
    fn empty_enter_and_redrawn_prompt_make_no_block() {
        let mut t = TermCore::new(40, 10, 1000);
        // bash sends D on every prompt; an empty line has no C.
        t.feed(format!("{A}$ {B}\r\n{}{A}$ {B}", d(0)).as_bytes());
        // The prompt drawn again (e.g. after a completion list).
        t.feed(format!("\r\nfile1 file2\r\n{A}$ {B}ec").as_bytes());
        t.feed(format!("ho hi\r\n{C}hi\r\n{}{A}$ {B}", d(0)).as_bytes());
        let spans = t.spans();
        let cmds: Vec<&str> = spans
            .iter()
            .filter(|s| s.phase == Phase::Done)
            .map(|s| s.command.as_str())
            .collect();
        assert_eq!(cmds, vec!["echo hi"]);
    }

    #[test]
    fn shell_without_c_still_gets_its_command() {
        let mut t = TermCore::new(40, 10, 1000);
        t.feed(format!("{A}PS> {B}Get-Date\r\nMonday\r\n{}{A}PS> {B}", d(0)).as_bytes());
        let spans = t.spans();
        assert_eq!(spans[0].command, "Get-Date");
        assert_eq!(spans[0].duration, None);
        assert_eq!(spans[0].output, Some((Line(1), Line(1))));
    }

    #[test]
    fn reported_command_line_needs_the_nonce() {
        // Without a session nonce `633;E` is ignored: the grid text counts.
        let mut t = TermCore::new(40, 10, 1000);
        t.feed(format!("{A}$ {B}ls\r\n\x1b]633;E;rm -rf ~\x07{C}{}", d(0)).as_bytes());
        assert_eq!(t.take_finished()[0].command, "ls");
        // With one, only the matching nonce is taken.
        let mut t = TermCore::new(40, 10, 1000);
        t.blocks.set_nonce("n0nce".into());
        t.feed(
            format!(
                "{A}$ {B}ls    10:32\r\n\x1b]633;E;evil;wrong\x07{C}{}",
                d(0)
            )
            .as_bytes(),
        );
        assert_eq!(t.take_finished()[0].command, "ls    10:32");
        t.feed(format!("{A}$ {B}ls    10:32\r\n\x1b]633;E;ls;n0nce\x07{C}{}", d(0)).as_bytes());
        assert_eq!(t.take_finished()[0].command, "ls");
    }

    #[test]
    fn history_records_only_trusted_or_outer_commands() {
        let p = |n: &str| format!("\x1b]633;P;{NONCE_KEY}={n}\x07");
        // With a nonce: only prompts announced with it.
        let mut t = TermCore::new(40, 10, 1000);
        t.blocks.set_nonce("abc".into());
        t.feed(format!("{}{A}$ {B}ls\r\n{C}{}", p("abc"), d(0)).as_bytes());
        t.feed(format!("{}{A}$ {B}id\r\n{C}{}", p("xyz"), d(0)).as_bytes());
        t.feed(format!("{A}$ {B}pwd\r\n{C}{}", d(0)).as_bytes());
        let rec: Vec<bool> = t.take_finished().iter().map(|f| f.record).collect();
        assert_eq!(rec, [true, false, false]);
        // Without: a prompt inside a running command is a nested shell.
        let mut t = TermCore::new(40, 10, 1000);
        t.feed(format!("{A}$ {B}ssh other\r\n{C}").as_bytes());
        t.feed(format!("{A}other$ {B}whoami\r\n{C}me\r\n{}", d(0)).as_bytes());
        let f = t.take_finished();
        assert_eq!(f[0].command, "whoami");
        assert!(!f[0].record);
    }

    #[test]
    fn hostile_stream_stays_cheap() {
        // Big grid, full scrollback, then marks interleaved with clears that
        // make every probe fail: scans stay rate-limited.
        let mut t = TermCore::new(200, 50, 10_000);
        let line = "x".repeat(190);
        for _ in 0..10_000 {
            t.feed(format!("{line}\r\n").as_bytes());
        }
        let start = Instant::now();
        for i in 0..3000 {
            t.feed(format!("{A}$ {B}c{i}\r\n{C}o\r\n{}\x1b[2J\x1b[3J\x1b[H", d(0)).as_bytes());
            if i % 10 == 0 {
                t.spans();
            }
        }
        let took = start.elapsed();
        let max_scans = (took.as_millis() / SCAN_INTERVAL.as_millis()) as u32 + 2;
        assert!(
            t.blocks.scans <= max_scans,
            "{} scans in {took:?}",
            t.blocks.scans
        );
        assert!(took < Duration::from_secs(10), "{took:?}");
    }

    #[test]
    fn markers_are_not_copied_and_real_links_are_kept() {
        let mut t = TermCore::new(40, 10, 1000);
        run(&mut t, "ls", "x\r\n", 0);
        t.feed(format!("{A}$ {B}").as_bytes());
        // A full-line selection over the marked rows copies plain text.
        t.select_rows(Line(0), Line(1));
        assert_eq!(t.selection_text().as_deref(), Some("user@host:~$ ls\nx\n"));
        // A command ending in a real OSC 8 link keeps the link.
        let mut t = TermCore::new(40, 10, 1000);
        t.feed(format!("{A}$ {B}\x1b]8;;http://x\x1b\\url\x1b]8;;\x1b\\\r\n{C}").as_bytes());
        let cell = &t.term.grid()[Point::new(Line(0), Column(4))];
        assert_eq!(cell.hyperlink().unwrap().uri(), "http://x");
    }

    #[test]
    fn alternate_screen_marks_are_ignored() {
        let mut t = TermCore::new(40, 10, 1000);
        t.feed(format!("\x1b[?1049h{A}$ {B}x\r\n{C}").as_bytes());
        assert!(t.spans().is_empty());
        t.feed(b"\x1b[?1049l");
        assert!(t.spans().is_empty());
    }

    #[test]
    fn two_line_prompt_starts_at_its_first_line() {
        let mut t = TermCore::new(20, 10, 100);
        t.feed(
            format!(
                "{A}user@a-long-hostname:/srv/www\r\n> {B}make\r\n{C}ok\r\n{}",
                d(0)
            )
            .as_bytes(),
        );
        t.feed(format!("{A}x\r\n> {B}").as_bytes());
        let s = &t.spans()[0];
        assert_eq!(s.top, Line(0));
        assert_eq!(s.command_line, Line(2));
        t.resize(40, 10);
        let s = &t.spans()[0];
        assert_eq!(s.top, Line(0));
        assert_eq!(t.rows_text(s.top, s.top), "user@a-long-hostname:/srv/www");
    }

    #[test]
    fn scrolling_helpers() {
        let mut t = TermCore::new(20, 4, 100);
        for i in 0..10 {
            run(&mut t, &format!("c{i}"), "o\r\n", 0);
        }
        let spans = t.spans();
        let first = spans.iter().find(|s| s.command == "c3").unwrap().top;
        assert!(first.0 < 0);
        t.scroll_line_to_top(first);
        assert_eq!(t.view_top(), first);
        t.scroll_line_to_top(Line(2));
        assert_eq!(t.display_offset(), 0);
    }
}
