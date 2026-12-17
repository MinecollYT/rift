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
use super::switch::{self, Switch};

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
/// Shells inside shells that can have a nonce at the same time.
const MAX_SHELLS: usize = 8;
/// Prompts kept until they are taken.
const MAX_ASKED: usize = 64;
/// Property the integration snippets send before each prompt and command end.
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
    /// The shell whose nonce the prompt came with (Rift's own snippet), `None`
    /// for marks from anything else.
    shell: Option<u64>,
    /// The command opens a shell of another user.
    switch: Option<Switch>,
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

    /// Its shell is gone: a command that still ran is over, how is not known.
    fn abandon(&mut self) {
        if self.phase == Phase::Running {
            self.phase = Phase::Done;
            self.ended = Some(Instant::now());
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
    /// From a shell whose marks count: with Rift's own snippet (nonce) and one
    /// that reports the start of commands, or, without a nonce, not a nested
    /// shell.
    pub trusted: bool,
    /// Belongs in this connection's command history: trusted, and not run as
    /// another user than the one who logged in or root. Such a user could
    /// invent entries for a history that is offered to the login user.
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

/// A prompt of a shell with a nonce, also after an empty line.
#[derive(Debug, Clone, Copy)]
pub struct Asked {
    pub at: Instant,
    /// When the command before it began, `None` after an empty line.
    pub ran: Option<Instant>,
}

/// A command that began to open another user's shell.
#[derive(Debug, Clone, Copy)]
pub struct Opened {
    /// Id of its block.
    pub id: u64,
    pub at: Instant,
}

/// A shell that runs Rift's snippet.
#[derive(Debug)]
struct Shell {
    /// Never used again for another shell.
    id: u64,
    /// What its marks come with. Each shell has its own, so a user it was
    /// handed over to cannot speak for the shell outside.
    nonce: String,
    /// Its commands belong in the history, see [`Finished::record`].
    record: bool,
    /// It says when a command starts (`C`), so output cannot pass for a command
    /// (see `shell_integration::reports_start`).
    start: bool,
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
    /// The shells with Rift's snippet in this session: the login shell, then
    /// each one inside the one before.
    shells: Vec<Shell>,
    /// Id of the newest of them.
    next_shell: u64,
    /// The shell whose nonce came last: the next prompt or command end is its.
    announced: Option<u64>,
    /// The block that just began to open another user's shell, waiting for
    /// [`Self::take_switch`].
    switched: Option<Opened>,
    /// Waiting for [`TermCore::take_asked`], the oldest are dropped first.
    asked: VecDeque<Asked>,
    /// When the last command with a nonce began, until the next prompt.
    ran: Option<Instant>,
    /// How far the clock of a test is ahead.
    #[cfg(test)]
    pub(super) ahead: Duration,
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
        self.shells.clear();
        self.announced = None;
        self.switched = None;
        self.asked.clear();
        self.ran = None;
        self.nested = false;
        // More than one with a shell inside the shell.
        for b in &mut self.list {
            b.abandon();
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

    /// Finished commands, properties or a switch are waiting to be taken.
    pub fn has_events(&self) -> bool {
        !self.finished.is_empty() || !self.properties.is_empty() || self.switched.is_some()
    }

    /// Nonce Rift's own snippet sends in the login shell; `633;E` and trust
    /// need it. `start`: it reports the start of commands.
    pub fn set_nonce(&mut self, nonce: String, start: bool) {
        self.shells.clear();
        self.add_shell(nonce, start, start);
    }

    fn add_shell(&mut self, nonce: String, record: bool, start: bool) {
        self.next_shell += 1;
        self.shells.push(Shell {
            id: self.next_shell,
            nonce,
            record,
            start,
        });
    }

    /// The running command with this id, if nothing came after it.
    fn running(&self, id: u64) -> Option<&Block> {
        self.list
            .back()
            .filter(|b| b.id == id && b.phase == Phase::Running)
    }

    /// The shell that block `id` opened gets a nonce of its own. The one around
    /// it keeps its nonce for later. Without `sure` it may be the shell of
    /// somebody else than the command says. False when the command is over.
    fn enter_shell(&mut self, id: u64, nonce: String, sure: bool, start: bool) -> bool {
        let Some(switch) = self.running(id).and_then(|b| b.switch) else {
            return false;
        };
        let record = sure && start && switch.root && self.shells.last().is_some_and(|s| s.record);
        self.add_shell(nonce, record, start);
        true
    }

    /// `nonce` arrived. A shell that speaks again has the terminal back, so every
    /// shell inside it is gone: their nonces count no more, and what they
    /// left running gets no end of its own (its exit code is unknown).
    fn announce(&mut self, nonce: &str) {
        let Some(at) = self.shells.iter().position(|s| s.nonce == nonce) else {
            self.announced = None;
            return;
        };
        self.announced = Some(self.shells[at].id);
        if at + 1 < self.shells.len() {
            self.shells.truncate(at + 1);
            // The next prompt does not follow the last block, which ran in
            // another shell: no correction from there may show up here.
            self.next_id += 1;
        }
        for b in self.list.iter_mut().rev() {
            if self.shells.iter().any(|s| b.shell == Some(s.id)) {
                break;
            }
            b.abandon();
        }
    }

    /// The grid was resized (and maybe reflowed).
    // ponytail: markers ride along with their cells through reflow; a cell cut off by a
    // narrower window takes its block with it (the block is dropped, not guessed). Keep a
    // logical-line index per block if that ever matters.
    pub fn resized(&mut self) {
        self.rescan = true;
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        return Instant::now() + self.ahead;
        #[cfg(not(test))]
        Instant::now()
    }

    /// `C` was sent, so the prompt is used up. If its block did not begin to run
    /// (alternate screen, nothing to be seen of the command), what comes next is
    /// output and must not go on with the prompt in the name of the shell.
    fn use_up_prompt(&mut self) {
        if let Some(b) = self.list.back_mut().filter(|b| b.phase == Phase::Prompt) {
            b.shell = None;
        }
    }

    /// Handles one mark; the parser has processed everything before it.
    pub fn on_mark<T: EventListener>(&mut self, mark: Mark, term: &mut Term<T>) {
        if let Mark::Property(k, v) = mark {
            if k == NONCE_KEY {
                self.announce(&v);
            } else {
                self.properties.push((k, v));
            }
            return;
        }
        self.seen = true;
        // Full-screen apps draw on the alternate screen; nothing to mark there.
        if term.mode().contains(TermMode::ALT_SCREEN) {
            // A nonce still counts for one prompt only, seen or not. The end of
            // a command comes before that prompt.
            if !matches!(mark, Mark::CommandEnd(_)) {
                self.announced = None;
            }
            if mark == Mark::OutputStart {
                self.use_up_prompt();
            }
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
                let ok = nonce.is_some_and(|n| self.shells.last().is_some_and(|s| s.nonce == n));
                if ok && let Some(b) = self.list.back_mut().filter(|b| b.phase != Phase::Done) {
                    b.reported = Some(text);
                }
            }
            Mark::OutputStart => {
                // What the command prints must not pass for the shell.
                self.announced = None;
                self.output_start(term);
                self.use_up_prompt();
            }
            Mark::CommandEnd(code) => self.command_end(code, term),
            Mark::Property(..) => {}
        }
    }

    /// The block of the prompt being shown, new if the last one ran already or
    /// belongs to a shell that is gone. A prompt that is only drawn again comes
    /// without a nonce.
    fn prompt_block(&mut self) -> &mut Block {
        let shell = self.announced.take();
        if shell.is_some() {
            if self.asked.len() >= MAX_ASKED {
                self.asked.pop_front();
            }
            let ran = self.ran.take();
            self.asked.push_back(Asked {
                at: self.now(),
                ran,
            });
        }
        let same = |b: &Block| b.phase == Phase::Prompt && (shell.is_none() || b.shell == shell);
        if !self.list.back().is_some_and(same) {
            self.next_id += 1;
            self.list.push_back(Block {
                id: self.next_id,
                command: String::new(),
                reported: None,
                exit: None,
                started: None,
                ended: None,
                phase: Phase::Prompt,
                prompt_lines: 0,
                shell,
                switch: None,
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
                // Or a command that is not to be seen (echo off).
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
        let now = self.now();
        if let Some(b) = self.list.iter_mut().rev().find(|b| b.id == id) {
            b.command = b.reported.take().unwrap_or(text).trim().to_string();
            b.phase = Phase::Running;
            b.started = Some(now);
            if b.shell.is_some() {
                self.ran = Some(now);
            }
            // Only the innermost shell, and only with Rift's own marks. One that
            // does not report the start did not send this `C`.
            let inner = self
                .shells
                .last()
                .is_some_and(|s| s.start && b.shell == Some(s.id));
            if inner && self.shells.len() < MAX_SHELLS {
                b.switch = switch::parse(&b.command);
                self.switched = b.switch.map(|_| Opened { id, at: now });
            }
        }
    }

    /// `D`: the command ended with exit code `code`, if the shell says so. With a
    /// nonce it is the last command of that shell, whatever shells inside it
    /// left behind. Without one it cannot end a command of Rift's snippet.
    fn command_end<T: EventListener>(&mut self, code: Option<i32>, term: &mut Term<T>) {
        let at = match self.announced {
            Some(shell) => self.list.iter().rposition(|b| b.shell == Some(shell)),
            None => self.list.len().checked_sub(1),
        };
        let Some((at, b)) = at.and_then(|at| Some((at, self.list.get(at)?))) else {
            return;
        };
        if self.announced != b.shell {
            return;
        }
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
                if let Some(b) = self.list.get_mut(at) {
                    // Unknown start: no duration.
                    b.started = None;
                }
            }
        }
        let Some(b) = self.list.get_mut(at) else {
            return;
        };
        b.phase = Phase::Done;
        b.exit = code;
        b.ended = Some(Instant::now());
        // With a nonce only Rift's own snippet counts. Without one (a shell with
        // marks of its own) at least a shell inside the shell is left out.
        let (trusted, record) = if self.shells.is_empty() {
            (!b.nested, !b.nested)
        } else {
            let shell = self.shells.iter().find(|s| b.shell == Some(s.id));
            (
                shell.is_some_and(|s| s.start),
                shell.is_some_and(|s| s.record),
            )
        };
        self.finished.push(Finished {
            id: b.id,
            command: b.command.clone(),
            exit: code,
            started: b.started,
            duration: b.started.map(|s| s.elapsed()),
            trusted,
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

    /// State of the newest block, without its place on screen (tests).
    #[cfg(test)]
    pub fn last_phase(&self) -> Option<Phase> {
        self.blocks.list.back().map(|b| b.phase)
    }

    /// Nonce of the snippet Rift just sent into this session.
    /// `start`: the shell reports the start of commands.
    pub fn set_shell_nonce(&mut self, nonce: String, start: bool) {
        self.blocks.set_nonce(nonce, start);
    }

    /// The block that began to open another user's shell since the last call
    /// (see `super::switch`), if it still runs.
    pub fn take_switch(&mut self) -> Option<Opened> {
        let opened = self.blocks.switched.take()?;
        self.blocks.running(opened.id).map(|_| opened)
    }

    /// The prompts of shells with a nonce since the last call, in order.
    pub fn take_asked(&mut self) -> VecDeque<Asked> {
        std::mem::take(&mut self.blocks.asked)
    }

    /// What is in front of the cursor while the switch of block `id` runs: empty
    /// as long as that is still the line it was entered on. `None` once the
    /// command is over or the new shell shows marks of its own. With it, how many
    /// rows below the command that is, if its place is known.
    pub fn switch_line(&mut self, id: u64) -> Option<(String, Option<i32>)> {
        self.blocks.running(id)?;
        self.blocks.sync(&self.term);
        let entered = self.blocks.find(id, Kind::Command);
        let below = entered.map(|p| (cursor_point(&self.term).line - p.line).0);
        if below.is_some_and(|rows| rows <= 0) {
            return Some((String::new(), below));
        }
        Some((self.before_cursor(), below))
    }

    /// Nonce of the snippet Rift sends into the shell that the switch of block
    /// `id` opened. `sure`: it is that shell and not one opened in there since.
    /// False when that shell is gone.
    /// `start` as in [`Self::set_shell_nonce`].
    pub fn enter_shell(&mut self, id: u64, nonce: String, sure: bool, start: bool) -> bool {
        self.blocks.enter_shell(id, nonce, sure, start)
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
        t.blocks.set_nonce("n0nce".into(), true);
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
        t.blocks.set_nonce("abc".into(), true);
        t.feed(format!("{0}{A}$ {B}ls\r\n{C}{0}{1}", p("abc"), d(0)).as_bytes());
        t.feed(format!("{0}{A}$ {B}id\r\n{C}{0}{1}", p("xyz"), d(0)).as_bytes());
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

    fn p(nonce: &str) -> String {
        format!("\x1b]633;P;{NONCE_KEY}={nonce}\x07")
    }

    /// A login shell in which `su - bob` runs, whose shell has the snippet too.
    fn with_bob() -> TermCore {
        let mut t = TermCore::new(40, 20, 1000);
        t.set_shell_nonce("outer".into(), true);
        t.feed(format!("{}{A}$ {B}su - bob\r\n{C}", p("outer")).as_bytes());
        let id = t.take_switch().unwrap().id;
        assert!(t.enter_shell(id, "inner".into(), true, true));
        t.feed(format!("{0}{1}{A}bob$ {B}", p("inner"), d(0)).as_bytes());
        t
    }

    #[test]
    fn a_shell_inside_the_shell_keeps_the_blocks_apart() {
        for exit in [
            // `exit` is a command of the inner shell that never reports its end.
            format!("exit\r\n{C}logout\r\n"),
            // Ctrl+D: the inner prompt stays empty.
            "\r\nlogout\r\n".to_string(),
        ] {
            let mut t = with_bob();
            t.feed(format!("false\r\n{C}{}{}{A}bob$ {B}", p("inner"), d(1)).as_bytes());
            assert_eq!(t.take_finished().len(), 1);
            t.feed(format!("{exit}{}{}{A}$ {B}", p("outer"), d(3)).as_bytes());
            let done = t.take_finished();
            assert_eq!(done.len(), 1, "{done:?}");
            assert_eq!(
                (done[0].command.as_str(), done[0].exit),
                ("su - bob", Some(3))
            );
            assert!(done[0].record);
            let spans = t.spans();
            assert!(spans.iter().all(|s| s.phase != Phase::Running), "{spans:?}");
            assert_eq!(spans[0].exit, Some(3));
            assert_eq!(spans[1].exit, Some(1));
            assert!(spans.iter().all(|s| s.command != "logout"));
            // The login shell goes on as before.
            t.feed(format!("ls\r\n{C}{}{}", p("outer"), d(0)).as_bytes());
            let done = t.take_finished();
            assert_eq!(done[0].command, "ls");
            assert!(done[0].record);
        }
    }

    /// What the inner user knows is worth nothing once the shell outside is back,
    /// and cannot end its command before.
    #[test]
    fn the_inner_nonce_does_not_speak_for_the_outer_shell() {
        let mut t = with_bob();
        // No end for `su - bob` from inside, with or without the nonce.
        t.feed(format!("{}{}", d(0), p("inner")).as_bytes());
        t.feed(format!("{}{}", d(0), p("guess")).as_bytes());
        t.feed(d(0).as_bytes());
        assert!(t.take_finished().is_empty());
        t.feed(format!("exit\r\n{C}{}{}{A}$ {B}", p("outer"), d(0)).as_bytes());
        t.take_finished();
        // Something bob left running goes on with his nonce.
        t.feed(format!("make\r\n{C}").as_bytes());
        t.feed(format!("{}{}", p("inner"), d(0)).as_bytes());
        t.feed(format!("{}{A}$ {B}evil\r\n{C}{0}{1}", p("inner"), d(0)).as_bytes());
        let done = t.take_finished();
        assert!(done.iter().all(|f| !f.trusted && !f.record), "{done:?}");
        t.feed(format!("{}{}", p("outer"), d(2)).as_bytes());
        let done = t.take_finished();
        assert_eq!((done[0].command.as_str(), done[0].exit), ("make", Some(2)));
        assert!(done[0].record);
    }

    /// The shell may prompt while a program that died left the alternate screen
    /// on. Nothing is marked there, but the nonce must not vouch for what the next
    /// command prints.
    #[test]
    fn a_nonce_does_not_outlive_its_prompt() {
        let n = p("outer");
        for shell_marks in [
            format!("{n}{A}$ {B}cat evil\r\n{C}"),
            format!("{n}{}{A}$ {B}cat evil\r\n{C}", d(0)),
            // A prompt without one of its marks.
            format!("{n}{A}$ "),
            format!("{n}$ {B}"),
            format!("{n}$ {C}"),
        ] {
            let mut t = TermCore::new(40, 20, 1000);
            t.set_shell_nonce("outer".into(), true);
            t.feed(format!("\x1b[?1049h{shell_marks}\x1b[?1049l").as_bytes());
            t.feed(format!("{A}$ {B}evil\r\n{C}{n}{}", d(0)).as_bytes());
            let done = t.take_finished();
            assert!(done.iter().all(|f| !f.trusted && !f.record), "{done:?}");
        }
        // Shells inside are gone all the same.
        let mut t = with_bob();
        t.feed(format!("\x1b[?1049h{n}{A}$ {B}{C}\x1b[?1049l").as_bytes());
        t.feed(format!("{0}{A}$ {B}evil\r\n{C}{0}{1}", p("inner"), d(0)).as_bytes());
        assert!(t.take_finished().iter().all(|f| !f.trusted));
    }

    /// Entered, but not to be seen on screen (echo off): the prompt is used up.
    #[test]
    fn output_of_an_unseen_command_does_not_pass_for_one() {
        let n = p("outer");
        let mut t = TermCore::new(40, 20, 1000);
        t.set_shell_nonce("outer".into(), true);
        t.feed(format!("{n}{A}$ {B}\r\n{C}").as_bytes());
        t.feed(format!("{A}$ {B}evil\r\n{C}{n}{}", d(0)).as_bytes());
        let done = t.take_finished();
        assert!(done.iter().all(|f| !f.trusted && !f.record), "{done:?}");
        // The next command counts again.
        t.feed(format!("{n}{A}$ {B}ls\r\n{C}{n}{}", d(0)).as_bytes());
        assert!(
            t.take_finished()
                .iter()
                .any(|f| f.command == "ls" && f.record)
        );
    }

    /// The prompt was drawn before the alternate screen came on, the command
    /// starts there: the prompt is used up all the same.
    #[test]
    fn a_command_on_the_alternate_screen_uses_the_prompt_up() {
        let n = p("outer");
        for reported in ["", "\x1b]633;E;cat evil;outer\x07"] {
            for again in [format!("{A}$ {B}"), B.into(), String::new()] {
                let mut t = TermCore::new(40, 20, 1000);
                t.set_shell_nonce("outer".into(), true);
                t.feed(format!("{n}{A}$ {B}\x1b[?1049h{reported}{C}\x1b[?1049l").as_bytes());
                t.feed(format!("{again}evil\r\n{C}{n}{}", d(0)).as_bytes());
                let done = t.take_finished();
                assert!(done.iter().all(|f| !f.trusted && !f.record), "{done:?}");
                t.feed(format!("{n}{A}$ {B}ls\r\n{C}{n}{}", d(0)).as_bytes());
                let done = t.take_finished();
                assert!(done.iter().any(|f| f.command == "ls" && f.record));
            }
        }
    }

    /// A correction belongs to the prompt with the next id. After the inner shell
    /// is gone there is none, or it would offer its text to the outer one.
    #[test]
    fn the_outer_prompt_does_not_follow_an_inner_block() {
        let mut t = with_bob();
        t.feed(format!("gti\r\n{C}{}{}", p("inner"), d(127)).as_bytes());
        let failed = t.take_finished()[0].id;
        t.feed(format!("{}{}{A}$ {B}", p("outer"), d(127)).as_bytes());
        assert!(t.open_prompt().unwrap().id > failed + 1);
    }

    #[test]
    fn shells_inside_shells_have_a_limit() {
        let mut t = TermCore::new(40, 20, 1000);
        t.set_shell_nonce("n0".into(), true);
        for i in 0..20 {
            t.feed(format!("{}{A}$ {B}sudo -i\r\n{C}", p(&format!("n{i}"))).as_bytes());
            let Some(Opened { id, .. }) = t.take_switch() else {
                assert_eq!(i + 1, MAX_SHELLS);
                return;
            };
            assert!(t.enter_shell(id, format!("n{}", i + 1), true, true));
        }
        panic!("no limit");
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
