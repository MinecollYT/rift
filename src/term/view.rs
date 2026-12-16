//! GPUI terminal view: draws one session's grid and turns keyboard, mouse
//! and clipboard gestures into input for the remote shell.
//!
//! Written for Rift (no code copied from termy, gpui-terminal or Zed). The
//! VT parser runs on the SSH runtime, off the UI thread: output is fed into
//! the shared `TermCore` there and the view only gets a coalesced redraw
//! request, so a flood of output never blocks the window.
//!
//! The way of a key press: [`TerminalView::key_down`] for keys without text,
//! the platform's input handler for typed text. Both end in
//! [`TerminalView::send`]. Each frame is drawn by [`TerminalView::grid`], with
//! prompts and notices on top ([`TerminalView::render_overlay`]).
//!
//! Parts of the view in their own files: `shell_ui` (command blocks and shell
//! integration), `correction` (corrected commands), `search_bar`.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, ClickEvent, ClipboardItem, Context,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Font, FontStyle, FontWeight,
    Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollEvent, SharedString,
    StrikethroughStyle, Styled, Subscription, Task, TextAlign, UTF16Selection, UnderlineStyle,
    Window, canvas, div, fill, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::spinner::Spinner;
use gpui_component::{ActiveTheme as _, IconName, Sizable as _, StyledExt as _};
use rust_i18n::t;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use super::core::{SelectKind, TermCore};
use super::highlight::Highlighter;
use super::input::{self as keys, ClipboardAction};
use super::log::SessionLog;
use super::search::{self, spans};
use super::snapshot::{Palette, Rgb, Snapshot};
use crate::credentials::Resolved;
use crate::keymap::cmd;
use crate::model::{
    Bell, Connection, CopyMode, CursorStyle, HighlightRule, LogFormat, SearchDirection, Settings,
};
use crate::ssh::known_hosts::HostKeyStatus;
use crate::ssh::{
    ConnectError, ConnectOptions, Hop, SessionEvent, SessionHandle, runtime, session,
};
use crate::ui::icons::RiftIcon;
use crate::ui::menu::{ContextMenuExt as _, Menu};
use crate::ui::notice::{self, Tone};

mod correction;
mod search_bar;
mod shell_ui;

/// Limits for the setting and for zooming.
const MIN_FONT_SIZE: f32 = 6.0;
const MAX_FONT_SIZE: f32 = 72.0;
/// Space between the view's edge and the grid (`px_2`, `py_1p5`). What is drawn
/// on top of the grid adds it to find a cell.
const PAD_X: f32 = 8.;
const PAD_Y: f32 = 6.;
/// Narrowest card of a secret prompt and of a failed connection. The host key
/// cards have no minimum.
const CARD_MIN_W: f32 = 320.;
/// Thickness of the bar and underline cursors.
const THIN_CURSOR: f32 = 2.;
/// How long the cursor stays on, and then off.
const BLINK_INTERVAL: Duration = Duration::from_millis(530);
/// How long the visual bell lights up the grid.
const BELL_FLASH: Duration = Duration::from_millis(150);
/// Size until the first layout measured the real one.
const INITIAL_SIZE: (u16, u16) = (80, 24);

/// Everything needed to open (and reopen) a session.
#[derive(Debug, Clone)]
pub struct Target {
    pub conn: Connection,
    /// Effective login: the identity's or the connection's own.
    pub login: Resolved,
    pub opts: ConnectOptions,
    /// Jump hosts, the one connected to directly first; the error when
    /// the chain cannot be used (cycle, deleted jump host).
    pub jumps: Result<Vec<Hop>, ConnectError>,
    /// Quick connect: `conn` is not saved in the profile (see `crate::link`).
    pub quick: bool,
}

impl Target {
    /// Starts a new session to this target on the shared SSH runtime.
    pub fn start(&self, size: (u16, u16)) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
        match &self.jumps {
            Ok(jumps) => runtime::start(
                jumps.clone(),
                self.conn.clone(),
                self.login.clone(),
                size,
                self.opts.clone(),
            ),
            Err(reason) => session::failed(reason.clone(), &self.conn.host, self.conn.port),
        }
    }
}

/// `host:port` of a connection, as prompts and notices name it.
fn target_title(conn: &Connection) -> String {
    format!("{}:{}", conn.host.trim(), conn.port)
}

/// Opens the connection editor for a connection (from a failure notice).
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = rift, no_json)]
pub struct EditConnection {
    pub id: uuid::Uuid,
}

/// Opens the connection editor on a new connection prefilled from a quick
/// connect session ("Save as connection").
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = rift, no_json)]
pub struct SaveQuickConnection {
    pub conn: Connection,
}

/// Message from the pump on the SSH runtime to the view.
enum Msg {
    /// New output was parsed; draw again.
    Redraw,
    /// Anything from the session that is not output.
    Event(SessionEvent),
}

/// Where the session is in its life.
enum Phase {
    /// Also while a prompt waits for an answer.
    Connecting,
    Connected,
    /// Ended, by the user, the server or an error.
    Closed {
        reason: ConnectError,
    },
}

impl Phase {
    /// Counts for the close confirmation: an SSH session connecting or
    /// connected, a local shell starting or running. A closed session or an
    /// exited shell does not.
    fn is_open(&self) -> bool {
        !matches!(self, Phase::Closed { .. })
    }
}

/// What a text prompt asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Password,
    Passphrase,
    Username,
}

/// A question the session waits for. Dropping it (tab closed, session
/// ended) drops the reply sender, which the session reads as "no".
enum Prompt {
    /// Unknown host key: trust it?
    HostKey {
        fingerprint: String,
        reply: oneshot::Sender<bool>,
    },
    /// A text to type. `None` as the reply means cancelled.
    Secret {
        ask: Ask,
        input: Entity<InputState>,
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
        /// Enter in `input` answers.
        _enter: Subscription,
        /// Why a key login fell back to the password.
        fallback: Option<ConnectError>,
    },
}

/// Terminal settings the view reads, copied from `Settings`.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    font_family: SharedString,
    font_size: f32,
    line_height: f32,
    cursor: CursorStyle,
    cursor_blink: bool,
    bell: Bell,
    copy_mode: CopyMode,
    search_direction: SearchDirection,
}

impl Look {
    fn from_settings(settings: &Settings) -> Self {
        Look {
            font_family: settings.font_family.clone().into(),
            font_size: settings.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE),
            line_height: settings.line_height.clamp(0.8, 3.0),
            cursor: settings.cursor,
            cursor_blink: settings.cursor_blink,
            bell: settings.bell,
            copy_mode: settings.copy_mode,
            search_direction: settings.search_direction,
        }
    }
}

/// Grid geometry of the last frame, for mouse and IME positions.
#[derive(Debug, Clone, Copy)]
struct Geometry {
    origin: Point<Pixels>,
    cell_w: Pixels,
    line_h: Pixels,
    cols: usize,
    rows: usize,
    /// Column and row of the cursor, if it is in view.
    cursor: Option<(usize, usize)>,
}

impl Geometry {
    /// Cell under `pos` (clamped to the grid) and whether it is the right half.
    fn cell_at(&self, pos: Point<Pixels>) -> (usize, usize, bool) {
        let x = ((pos.x - self.origin.x) / self.cell_w).max(0.0);
        let y = ((pos.y - self.origin.y) / self.line_h).max(0.0);
        let col = (x as usize).min(self.cols.saturating_sub(1));
        let row = (y as usize).min(self.rows.saturating_sub(1));
        (col, row, x.fract() >= 0.5)
    }

    /// Where `cells` cells from column `col` on are in `row`.
    fn rect(&self, col: usize, row: usize, cells: usize) -> Bounds<Pixels> {
        Bounds::new(
            point(
                self.origin.x + self.cell_w * col as f32,
                self.origin.y + self.line_h * row as f32,
            ),
            size(self.cell_w * cells as f32, self.line_h),
        )
    }
}

/// Upper bound for `SharedTerm::pump` yielding to the UI thread.
const PUMP_MAX_YIELDS: u32 = 1000;

/// The terminal state shared by the UI thread and the output pump. The pump
/// steps back while the UI thread waits, so a flood of output cannot starve
/// rendering or input (std mutexes are not fair).
struct SharedTerm {
    core: Mutex<TermCore>,
    /// The UI thread is waiting for `core`, see [`Self::pump`].
    ui_waiting: AtomicBool,
    /// `TermCore::app_cursor` as of the last parsed output, so a key press
    /// does not wait for the lock while output streams in.
    app_cursor: AtomicBool,
}

impl SharedTerm {
    fn new(core: TermCore) -> Arc<Self> {
        Arc::new(Self {
            core: Mutex::new(core),
            ui_waiting: AtomicBool::new(false),
            app_cursor: AtomicBool::new(false),
        })
    }

    /// Plain lock. After a panic elsewhere the screen is still worth showing, so
    /// poisoning is ignored.
    fn get(&self) -> MutexGuard<'_, TermCore> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Lock for the UI thread: announces itself so the pump yields.
    fn ui(&self) -> MutexGuard<'_, TermCore> {
        self.ui_waiting.store(true, Ordering::Release);
        let guard = self.get();
        self.ui_waiting.store(false, Ordering::Release);
        guard
    }

    /// Lock for the pump: lets a waiting UI thread go first.
    ///
    /// `ui_waiting` is only set while the UI thread blocks on the lock, which
    /// lasts at most one chunk parse, so the spin is short. It is still bounded
    /// so a runtime worker never spins indefinitely; after the bound the pump
    /// just queues on the mutex like anyone else.
    fn pump(&self) -> MutexGuard<'_, TermCore> {
        for _ in 0..PUMP_MAX_YIELDS {
            if !self.ui_waiting.load(Ordering::Acquire) {
                break;
            }
            std::thread::yield_now();
        }
        self.get()
    }
}

/// Whether a key press is typed text, which `key_down` leaves alone.
///
/// Typed text (also dead keys, AltGr and IME) arrives through the input
/// handler; handling it in `key_down` as well would send it twice.
/// `prefer_character_input` alone is not enough: GPUI replays a pending
/// multi-stroke prefix (e.g. the tmux preset's Ctrl+B) as a key-down with
/// that flag set but without `key_char`, and such a key never reaches the
/// input handler, so it must be sent from `key_down`.
fn is_text_input(ev: &KeyDownEvent) -> bool {
    let key = &ev.keystroke;
    let m = &key.modifiers;
    key.key_char.is_some() && (ev.prefer_character_input || (!m.control && !m.alt && !m.platform))
}

/// A terminal color as GPUI wants it.
fn hsla(c: Rgb) -> Hsla {
    gpui::rgb((u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)).into()
}

/// Width and height of one cell. `m` is as wide as any other character, since
/// terminal fonts are monospaced.
fn cell_size(
    ts: &gpui::WindowTextSystem,
    font: &Font,
    font_size: Pixels,
    line_height: f32,
) -> (Pixels, Pixels) {
    let width = ts
        .advance(ts.resolve_font(font), font_size, 'm')
        .map(|s| s.width)
        .unwrap_or(font_size * 0.6);
    // Whole pixels, so that no gap shows between the backgrounds of two rows.
    (width, (font_size * line_height).round())
}

/// Search matches on screen, `true` for the current one. `size` is the grid's.
fn search_marks(
    term: &TermCore,
    highlight: &mut search_bar::Highlight,
    size: (u16, u16),
) -> Vec<(search::Span, bool)> {
    let (offset, rows, cols) = (
        term.display_offset(),
        usize::from(size.1),
        usize::from(size.0),
    );
    let current = highlight.current.as_ref().map(|c| *c.start());
    term.visible_matches(&mut highlight.regex)
        .iter()
        .flat_map(|m| {
            let is_current = current == Some(*m.start());
            spans(m, offset, rows, cols)
                .into_iter()
                .map(move |s| (s, is_current))
        })
        .collect()
}

/// How GPUI has to draw the text of `run`, in a variant of the font `base`.
fn text_run(run: &super::snapshot::TextRun, base: &Font) -> gpui::TextRun {
    let color = hsla(run.fg);
    gpui::TextRun {
        len: run.text.len(),
        font: Font {
            weight: if run.bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            style: if run.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            ..base.clone()
        },
        color,
        background_color: None,
        underline: run.underline.then_some(UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: false,
        }),
        strikethrough: run.strike.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: Some(color),
        }),
    }
}

/// The text of a frame, ready to paint, with the place of each piece. Takes the
/// text out of `snapshot`, which does not need it after.
fn shape_text(
    snapshot: &mut Snapshot,
    ts: &gpui::WindowTextSystem,
    base: &Font,
    font_size: Pixels,
    g: &Geometry,
) -> Vec<(Point<Pixels>, gpui::ShapedLine)> {
    let mut lines = Vec::new();
    for (r, row) in snapshot.rows.iter_mut().enumerate() {
        for run in &mut row.runs {
            let style = text_run(run, base);
            // The cell width as force_width keeps every glyph on the cell grid.
            // Each run is shaped on its own (not merged per row): equal pieces
            // of different rows then share one cached shape.
            let shaped = ts.shape_line(
                SharedString::from(std::mem::take(&mut run.text)),
                font_size,
                &[style],
                Some(g.cell_w),
            );
            lines.push((g.rect(run.col, r, run.cells).origin, shaped));
        }
    }
    lines
}

/// Follows a selection drag and its end in the whole window, since both may
/// leave the terminal's bounds. Lasts for one frame, like all listeners set
/// while painting.
fn watch_selection(view: &gpui::WeakEntity<TerminalView>, window: &mut Window) {
    let drag = view.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
        if phase == gpui::DispatchPhase::Bubble {
            let _ = drag.update(cx, |v, cx| v.mouse_drag(ev, cx));
        }
    });
    let up = view.clone();
    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
        if phase == gpui::DispatchPhase::Bubble && ev.button == MouseButton::Left {
            let _ = up.update(cx, |v, cx| v.mouse_up(cx));
        }
    });
}

/// Paints the cursor over the cells `full`. Without the focus it is an outline,
/// whatever its style.
fn paint_cursor(
    full: Bounds<Pixels>,
    style: CursorStyle,
    focused: bool,
    color: Hsla,
    window: &mut Window,
) {
    if !focused {
        window.paint_quad(gpui::outline(full, color, gpui::BorderStyle::Solid));
        return;
    }
    let thin = px(THIN_CURSOR);
    let part = match style {
        CursorStyle::Block => return, // drawn inverted by the snapshot
        CursorStyle::Bar => Bounds::new(full.origin, size(thin, full.size.height)),
        CursorStyle::Underline => Bounds::new(
            point(full.origin.x, full.origin.y + full.size.height - thin),
            size(full.size.width, thin),
        ),
    };
    window.paint_quad(fill(part, color));
}

/// Feeds session output into the terminal on the SSH runtime and forwards
/// everything else to the view. Ends when the view is gone or `stop` is set
/// (checked under the terminal lock, so no output is fed after the view set it
/// while holding that lock, e.g. on reconnect).
fn spawn_pump(
    mut events: mpsc::Receiver<SessionEvent>,
    term: Arc<SharedTerm>,
    session: SessionHandle,
    dirty: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    log: LogSlot,
    ui: mpsc::UnboundedSender<Msg>,
) {
    let bell = term.get().bell_signal();
    runtime::get().spawn(async move {
        // Deadline of a synchronized update whose end has not arrived yet.
        let mut sync_deadline = None;
        loop {
            let output = tokio::select! {
                ev = events.recv() => match ev {
                    _ if stop.load(Ordering::Acquire) => break,
                    Some(SessionEvent::Output(bytes)) => Some(bytes),
                    Some(other) => {
                        if ui.send(Msg::Event(other)).is_err() {
                            break;
                        }
                        continue;
                    }
                    None => break,
                },
                // Its end is overdue: draw what arrived (`None` = flush).
                () = tokio::time::sleep_until(sync_deadline.unwrap_or_else(tokio::time::Instant::now)),
                    if sync_deadline.is_some() => None,
            };
            let (replies, events) = {
                let mut t = term.pump();
                if stop.load(Ordering::Acquire) {
                    break;
                }
                match &output {
                    Some(bytes) => {
                        t.feed(bytes);
                        // Server output only: what Rift sends (keys, login
                        // answers) never passes here.
                        if let Some(log) = lock_log(&log).as_ref() {
                            log.write(bytes);
                        }
                    }
                    None => t.end_sync(),
                }
                sync_deadline = t.sync_deadline().map(tokio::time::Instant::from_std);
                term.app_cursor.store(t.app_cursor(), Ordering::Relaxed);
                (t.take_replies(), t.has_shell_events())
            };
            if !replies.is_empty() {
                session.write(replies);
            }
            let was_dirty = dirty.swap(true, Ordering::AcqRel);
            if wake_ui(was_dirty, bell.load(Ordering::Acquire), events)
                && ui.send(Msg::Redraw).is_err()
            {
                break;
            }
        }
    });
}

/// Whether new output must send the UI a `Msg::Redraw`. One pending redraw
/// is enough for drawing, however much output arrives (`was_dirty`): the
/// frame takes it. A bell and shell events (finished commands, the
/// integration probe's `RiftReady`) always get through, as they are only
/// handled in `on_msg`, never by the frame. Without that the probe's answer
/// waited for the next output, i.e. until the user pressed Enter.
fn wake_ui(was_dirty: bool, bell: bool, shell_events: bool) -> bool {
    !was_dirty || bell || shell_events
}

/// The tab's running session log, shared with the output pump.
type LogSlot = Arc<Mutex<Option<SessionLog>>>;

/// The log in `slot`. Poisoning is ignored as in `SharedTerm::get`.
fn lock_log(slot: &LogSlot) -> MutexGuard<'_, Option<SessionLog>> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

/// Session log settings, copied from `Settings` (used when a log starts).
#[derive(Debug, Clone, PartialEq)]
struct LogConfig {
    folder: std::path::PathBuf,
    format: LogFormat,
}

impl LogConfig {
    fn from_settings(settings: &Settings) -> Self {
        Self {
            folder: super::log::folder(settings),
            format: settings.log_format,
        }
    }
}

/// Compiled highlighting rules, `None` when off or without usable rules.
fn highlighter(settings: &Settings) -> Option<Rc<Highlighter>> {
    settings
        .highlight_enabled
        .then(|| Highlighter::new(&settings.highlight_rules))
        .filter(|h| !h.is_empty())
        .map(Rc::new)
}

/// Emitted when the session connects, closes or reconnects (server widgets
/// follow the active terminal's session).
pub struct SessionChanged;

/// The terminal of one tab: a session, its screen and everything drawn on it.
pub struct TerminalView {
    term: Arc<SharedTerm>,
    session: SessionHandle,
    /// Redraw requested by the pump and not yet drawn.
    dirty: Arc<AtomicBool>,
    /// Bell rung by the remote side (see `TermCore::bell_signal`).
    bell: Arc<AtomicBool>,
    phase: Phase,
    prompt: Option<Prompt>,
    /// Host key refused (changed or revoked): status and presented fingerprint.
    blocked: Option<(HostKeyStatus, String)>,
    /// The technical details of the visible notice are expanded.
    details_open: bool,
    /// Known when opened through `connect`; enables Reconnect.
    target: Option<Target>,
    /// Set for a local shell tab (`TerminalView::local`); enables Restart.
    local: Option<crate::local::Launch>,
    /// User name typed into the prompt of a login without one.
    asked_user: Option<String>,
    /// `host:port` the prompts name: the target, or the jump host the
    /// session is logging in to.
    title: String,
    /// Configured user of the jump host being logged in to (`None`: the
    /// target's, see `title`).
    hop_user: Option<String>,
    /// Port forwards that could not start, shown above the terminal.
    forward_errors: Vec<ConnectError>,
    /// The "not saved" bar of a quick connect session was closed.
    save_offer_closed: bool,
    focus: FocusHandle,
    look: Look,
    /// The setting's size, or another one while zoomed.
    font_size: f32,
    /// Set by every frame, `None` before the first one.
    geometry: Rc<Cell<Option<Geometry>>>,
    /// Size last sent to the session.
    sent_size: Rc<Cell<(u16, u16)>>,
    /// The left button is down after a click into the grid.
    selecting: bool,
    /// Wheel movement not yet worth a whole line.
    scroll_rest: Pixels,
    /// The cursor is in the visible half of its blinking.
    blink_on: bool,
    /// The visual bell lights up the grid right now.
    bell_flash: bool,
    /// Runs only while the cursor blinks (see `sync_blink`), so an idle,
    /// unfocused or minimized window has no timer waking it.
    blink: Option<Task<()>>,
    /// Focus and window activation observers that start and stop `blink`.
    _blink_watch: [Subscription; 3],
    /// Window the view is shown in; session events are handled there. A
    /// tab moved to another window changes it (see `move_to_window`).
    host: Rc<Cell<AnyWindowHandle>>,
    /// Hands the pump's messages to the view (see `attach`).
    _pump: Task<()>,
    /// Stops the current pump (set on reconnect, under the terminal lock).
    pump_stop: Arc<AtomicBool>,
    /// The search bar, created when first opened.
    search: Option<search_bar::SearchBar>,
    /// Search matches the grid highlights (while the bar is open).
    highlight: search_bar::SharedHighlight,
    /// Session log of this tab (`None`: not logging).
    log: LogSlot,
    /// Settings for the next log.
    log_config: LogConfig,
    /// Waits for the writer's error report of the current log.
    log_watch: Option<Task<()>>,
    /// Why the log stopped, shown until dismissed.
    log_error: Option<String>,
    /// Highlighting rules and the settings they were built from.
    highlighter: Option<Rc<Highlighter>>,
    highlight_rules: (bool, Vec<HighlightRule>),
    /// Session of an SFTP connection: no shell, only the login prompts,
    /// notices and Reconnect are drawn (inside its file panel).
    files_only: bool,
    /// Command blocks, shell integration setup (see `shell_ui`).
    shell: shell_ui::ShellUi,
    #[cfg(debug_assertions)]
    frames: Rc<Cell<FrameStats>>,
}

impl gpui::EventEmitter<SessionChanged> for TerminalView {}

impl TerminalView {
    /// View for a running session. `title` names the host in the
    /// "connecting" state. Such a view has no `Target`, so its Closed banner
    /// shows no Reconnect button; use `connect` for that.
    pub fn new(
        session: SessionHandle,
        events: mpsc::Receiver<SessionEvent>,
        title: impl Into<String>,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let term = SharedTerm::new(TermCore::new(
            INITIAL_SIZE.0,
            INITIAL_SIZE.1,
            settings.scrollback,
        ));
        let dirty = Arc::new(AtomicBool::new(false));
        let bell = term.get().bell_signal();
        let host = Rc::new(Cell::new(window.window_handle()));
        let log: LogSlot = Arc::new(Mutex::new(None));
        let (pump, pump_stop) = Self::attach(&term, &session, &dirty, &log, events, &host, cx);
        let look = Look::from_settings(settings);
        let focus = cx.focus_handle();
        let blink_watch = Self::blink_watch(&focus, window, cx);
        Self {
            term,
            session,
            dirty,
            bell,
            phase: Phase::Connecting,
            prompt: None,
            blocked: None,
            details_open: false,
            target: None,
            local: None,
            asked_user: None,
            title: title.into(),
            hop_user: None,
            forward_errors: Vec::new(),
            save_offer_closed: false,
            focus,
            font_size: look.font_size,
            look,
            geometry: Rc::new(Cell::new(None)),
            sent_size: Rc::new(Cell::new(INITIAL_SIZE)),
            selecting: false,
            scroll_rest: px(0.),
            blink_on: true,
            bell_flash: false,
            blink: None,
            _blink_watch: blink_watch,
            host,
            _pump: pump,
            pump_stop,
            search: None,
            highlight: Rc::new(RefCell::new(None)),
            log,
            log_config: LogConfig::from_settings(settings),
            log_watch: None,
            log_error: None,
            highlighter: highlighter(settings),
            highlight_rules: (settings.highlight_enabled, settings.highlight_rules.clone()),
            files_only: false,
            shell: shell_ui::ShellUi::new(settings),
            #[cfg(debug_assertions)]
            frames: Rc::new(Cell::new(FrameStats::default())),
        }
    }

    /// Opens a session to `target` and a view for it (with Reconnect).
    pub fn connect(
        target: Target,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (session, events) = target.start(INITIAL_SIZE);
        let title = target_title(&target.conn);
        let log = target.conn.session_log.enabled(settings);
        let mut view = Self::new(session, events, title, settings, window, cx);
        view.target = Some(target);
        view.resolve_shell_mode(settings);
        if log {
            view.start_log(cx);
        }
        view
    }

    /// The session of an SFTP connection, owned by its file panel: logs in
    /// without a shell and draws only prompts and notices. `focus` is the
    /// panel's, so prompts take the keys while the panel has them.
    pub fn files_only(
        target: Target,
        focus: FocusHandle,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (session, events) = target.start(INITIAL_SIZE);
        let title = target_title(&target.conn);
        let mut view = Self::new(session, events, title, settings, window, cx);
        view.target = Some(target);
        view.focus = focus;
        view.files_only = true;
        view
    }

    /// Starts a local shell and a view for it (with Restart).
    pub fn local(
        launch: crate::local::Launch,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (session, events) = crate::local::pty::start(&launch, INITIAL_SIZE);
        let mut view = Self::new(session, events, launch.title.clone(), settings, window, cx);
        view.local = Some(launch);
        view
    }

    /// The local shell this view runs (set when opened through `local`).
    pub fn local_launch(&self) -> Option<&crate::local::Launch> {
        self.local.as_ref()
    }

    /// Focus of the terminal itself; its prompts and search bar have their own.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// What this view connects to (set when opened through `connect`).
    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    /// The session while it is connected (for extra exec channels; a
    /// local shell has none).
    pub fn live_session(&self) -> Option<&SessionHandle> {
        (self.connected() && self.local.is_none()).then_some(&self.session)
    }

    /// Folder the shell last reported through OSC 7 (file panel follow).
    pub fn cwd_signal(&self) -> crate::term::osc7::CwdSignal {
        self.term.ui().cwd_signal()
    }

    /// Whether the session is still connecting or connected (a local shell:
    /// starting or running). Close confirmations count these.
    pub fn is_open(&self) -> bool {
        self.phase.is_open()
    }

    /// Whether input reaches the shell (macros are sent only then).
    pub fn is_connected(&self) -> bool {
        self.connected()
    }

    /// Placeholder values of this session for macros: the target's host,
    /// port and name, and the user name (also one typed at the prompt).
    pub fn macro_vars(&self) -> crate::macros::Vars {
        let Some(t) = &self.target else {
            return crate::macros::Vars::default();
        };
        let user = Some(t.login.login.username.as_str())
            .filter(|u| !u.is_empty())
            .or(self.asked_user.as_deref())
            .unwrap_or_default();
        crate::macros::Vars {
            host: t.conn.host.clone(),
            port: t.conn.port,
            user: user.to_string(),
            name: crate::ui::sidebar::display_name(&t.conn).to_string(),
        }
    }

    /// Types a macro's bytes into the shell (see `macros::to_bytes`).
    pub fn send_macro(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.send(bytes, cx);
    }

    /// Takes over changed look settings (font, cursor, bell, copy mode).
    /// A look change resets a zoom; the scrollback size applies to new
    /// sessions only.
    pub fn apply_settings(
        &mut self,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Applies to the next log started; a running one keeps its file.
        self.log_config = LogConfig::from_settings(settings);
        // The mode applies from the next (re)connect.
        self.resolve_shell_mode(settings);
        if self.highlight_rules.0 != settings.highlight_enabled
            || self.highlight_rules.1 != settings.highlight_rules
        {
            self.highlight_rules = (settings.highlight_enabled, settings.highlight_rules.clone());
            self.highlighter = highlighter(settings);
            cx.notify();
        }
        let look = Look::from_settings(settings);
        // Another setting changed: keep the zoom.
        if look == self.look {
            return;
        }
        self.font_size = look.font_size;
        self.look = look;
        self.sync_blink(window, cx);
        cx.notify();
    }

    /// Calls `sync_blink` whenever the focus or the active window changes.
    fn blink_watch(
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 3] {
        [
            cx.on_focus(focus, window, Self::sync_blink),
            cx.on_blur(focus, window, Self::sync_blink),
            cx.observe_window_activation(window, Self::sync_blink),
        ]
    }

    /// The tab holding this view moved to `window` (tear-off): the session,
    /// screen and scrollback stay; what is tied to a window (event handling,
    /// blink timer and observers, the prompt's input, the search bar) is set
    /// up again there.
    pub fn move_to_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.set(window.window_handle());
        self._blink_watch = Self::blink_watch(&self.focus, window, cx);
        self.blink = None;
        self.sync_blink(window, cx);
        // Its input belongs to the old window; the query is lost.
        self.search = None;
        *self.highlight.borrow_mut() = None;
        self.move_prompt(window, cx);
    }

    /// Gives an open text prompt a new input in `window`, with what was typed so
    /// far. An input cannot change its window.
    fn move_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Prompt::Secret {
            ask, input, _enter, ..
        }) = &mut self.prompt
        else {
            return;
        };
        let typed = input.read(cx).value().to_string();
        let masked = *ask != Ask::Username;
        let new = cx.new(|cx| {
            let mut state = InputState::new(window, cx).masked(masked);
            state.set_value(typed, window, cx);
            state
        });
        // Do not keep the typed secret in the old input's buffer.
        input.update(cx, |state, cx| state.set_value("", window, cx));
        *_enter = Self::on_prompt_enter(&new, window, cx);
        *input = new;
    }

    /// Whether this tab writes a session log.
    pub fn is_logging(&self) -> bool {
        lock_log(&self.log).is_some()
    }

    /// Where the session log goes while logging: the file, or its folder
    /// until the writer has created the file. `None`: not logging.
    pub fn log_file(&self) -> Option<std::path::PathBuf> {
        let log = lock_log(&self.log);
        let log = log.as_ref()?;
        Some(log.path().unwrap_or_else(|| self.log_config.folder.clone()))
    }

    /// Starts or stops the session log (tab context menu).
    pub fn toggle_log(&mut self, cx: &mut Context<Self>) {
        if self.is_logging() {
            self.stop_log();
        } else {
            self.start_log(cx);
        }
        cx.notify();
    }

    /// Enter in a text prompt answers it.
    fn on_prompt_enter(
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.answer_secret(true, window, cx);
            }
        })
    }

    /// Stops the session log; the writer flushes and closes the file.
    fn stop_log(&mut self) {
        lock_log(&self.log).take();
        self.log_watch = None;
    }

    /// Starts a new log file named after the connection.
    fn start_log(&mut self, cx: &mut Context<Self>) {
        let name = match &self.target {
            Some(t) => crate::ui::sidebar::display_name(&t.conn).to_string(),
            None => self.title.clone(),
        };
        let (tx, rx) = oneshot::channel();
        let log = SessionLog::start(
            self.log_config.folder.clone(),
            &name,
            crate::platform::local_time(),
            self.log_config.format,
            tx,
        );
        *lock_log(&self.log) = Some(log);
        self.log_error = None;
        // An error stops logging for this tab and shows once.
        self.log_watch = Some(cx.spawn(async move |this, cx| {
            if let Ok(reason) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    lock_log(&view.log).take();
                    view.log_error = Some(reason);
                    cx.notify();
                });
            }
        }));
    }

    /// Wires a session's events to this view; returns the UI side task and
    /// the pump's stop flag. Events are handled in the window `host` names
    /// at the time they arrive.
    fn attach(
        term: &Arc<SharedTerm>,
        session: &SessionHandle,
        dirty: &Arc<AtomicBool>,
        log: &LogSlot,
        events: mpsc::Receiver<SessionEvent>,
        host: &Rc<Cell<AnyWindowHandle>>,
        cx: &mut Context<Self>,
    ) -> (Task<()>, Arc<AtomicBool>) {
        let (ui_tx, mut ui_rx) = mpsc::unbounded_channel();
        let stop = Arc::new(AtomicBool::new(false));
        spawn_pump(
            events,
            term.clone(),
            session.clone(),
            dirty.clone(),
            stop.clone(),
            log.clone(),
            ui_tx,
        );
        let host = host.clone();
        let task = cx.spawn(async move |this, cx| {
            while let Some(msg) = ui_rx.recv().await {
                let Some(view) = this.upgrade() else {
                    break;
                };
                let handled = cx.update_window(host.get(), |_, window, cx| {
                    view.update(cx, |view, cx| view.on_msg(msg, window, cx))
                });
                if handled.is_err() {
                    break;
                }
            }
        });
        (task, stop)
    }

    /// Starts the blink timer when the cursor should blink (blinking on, a
    /// connected session, this view focused in the active window) and stops
    /// it otherwise, leaving the cursor shown.
    fn sync_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = self.look.cursor_blink
            && matches!(self.phase, Phase::Connected)
            && window.is_window_active()
            && self.focus.is_focused(window);
        if want == self.blink.is_some() {
            return;
        }
        self.blink = want.then(|| Self::blink_task(window, cx));
        if !self.blink_on {
            self.blink_on = true;
            cx.notify();
        }
    }

    /// Toggles the cursor forever. `sync_blink` drops it when blinking ends.
    fn blink_task(window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let alive = this.update_in(cx, |view, window, cx| {
                    // Only a focused, connected terminal blinks.
                    if view.focus.is_focused(window) && matches!(view.phase, Phase::Connected) {
                        view.blink_on = !view.blink_on;
                        cx.notify();
                    } else if !view.blink_on {
                        view.blink_on = true;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    /// A message of the pump, in the window the view is in.
    fn on_msg(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            // `dirty` is cleared when the next frame takes its snapshot, so
            // at most one redraw is pending per frame however fast output comes.
            Msg::Redraw => {
                if self.bell.swap(false, Ordering::AcqRel) {
                    self.ring(cx);
                }
                self.search_output(cx);
                self.shell_output(window, cx);
            }
            Msg::Event(ev) => {
                self.on_event(ev, window, cx);
                self.sync_blink(window, cx);
            }
        }
        cx.notify();
    }

    /// Moves the view along with its session: prompts, state changes, errors.
    fn on_event(&mut self, ev: SessionEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            SessionEvent::HostKey {
                fingerprint, reply, ..
            } => {
                self.prompt = Some(Prompt::HostKey { fingerprint, reply });
            }
            SessionEvent::HostKeyBlocked {
                status,
                fingerprint,
            } => {
                self.prompt = None;
                self.blocked = Some((status, fingerprint));
            }
            SessionEvent::NeedPassword { reply, reason } => {
                self.ask_secret(Ask::Password, reply, window, cx);
                if let Some(Prompt::Secret { fallback, .. }) = &mut self.prompt {
                    *fallback = reason.map(|r| r.to_error());
                }
            }
            SessionEvent::NeedPassphrase { reply } => {
                self.ask_secret(Ask::Passphrase, reply, window, cx)
            }
            SessionEvent::NeedUsername { reply } => {
                self.ask_secret(Ask::Username, reply, window, cx)
            }
            SessionEvent::HopStarted { host, user } => {
                let target = self.target.as_ref().map(|t| target_title(&t.conn));
                self.hop_user = (Some(&host) != target.as_ref()).then_some(user);
                self.title = host;
            }
            SessionEvent::ForwardFailed { reason } => self.forward_errors.push(reason),
            SessionEvent::Connected => {
                self.hop_user = None;
                self.phase = Phase::Connected;
                self.prompt = None;
                cx.emit(SessionChanged);
                self.start_shell_setup(cx);
                // Take the keys back from the prompt, but never from another tab.
                if self.focus.contains_focused(window, cx) {
                    window.focus(&self.focus, cx);
                }
            }
            SessionEvent::Closed { reason } => {
                self.prompt = None;
                self.selecting = false;
                self.details_open = false;
                self.stop_shell_setup();
                self.phase = Phase::Closed { reason };
                cx.emit(SessionChanged);
            }
            // Output is fed into the terminal by the pump.
            SessionEvent::Output(_) => {}
        }
    }

    /// Shows a text prompt. It takes the keys only if this terminal had them, so
    /// a login in the background never steals them from another tab.
    fn ask_secret(
        &mut self,
        ask: Ask,
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).masked(ask != Ask::Username));
        let enter = Self::on_prompt_enter(&input, window, cx);
        if self.focus.contains_focused(window, cx) {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.prompt = Some(Prompt::Secret {
            ask,
            input,
            reply,
            _enter: enter,
            fallback: None,
        });
        self.details_open = false;
    }

    /// Answers the text prompt: with the typed text, or (`ok` false) cancels.
    fn answer_secret(&mut self, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Prompt::Secret {
            ask, input, reply, ..
        }) = self.prompt.take()
        {
            let value = ok.then(|| Zeroizing::new(input.read(cx).value().to_string()));
            if ask == Ask::Username {
                let typed = value.as_ref().map(|v| v.trim().to_string());
                match &mut self.hop_user {
                    // A jump host's login: not the target's user.
                    Some(u) => *u = typed.unwrap_or_default(),
                    None => self.asked_user = typed,
                }
            }
            // Do not keep the typed secret in the input's buffer.
            input.update(cx, |state, cx| state.set_value("", window, cx));
            let _ = reply.send(value);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Flips the visible notice's technical details.
    fn toggle_details(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn(&mut Window, &mut gpui::App) + 'static {
        let this = cx.entity().downgrade();
        move |_, cx| {
            let _ = this.update(cx, |view, cx| {
                view.details_open = !view.details_open;
                cx.notify();
            });
        }
    }

    /// Screenshot tour only: answers the open prompt (host key: trust when
    /// `text` is set; secret: types `text`, cancels on `None`).
    #[cfg(feature = "audit-tour")]
    pub fn tour_answer(&mut self, text: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        match &self.prompt {
            Some(Prompt::HostKey { .. }) => self.answer_host_key(text.is_some(), cx),
            Some(Prompt::Secret { input, .. }) => {
                if let Some(t) = text {
                    let t = t.to_string();
                    input.update(cx, |s, cx| s.set_value(t, window, cx));
                }
                self.answer_secret(text.is_some(), window, cx);
            }
            None => {}
        }
    }

    /// Screenshot tour only: handles `bytes` as output of the server.
    #[cfg(feature = "audit-tour")]
    pub fn tour_output(&mut self, bytes: &[u8], window: &mut Window, cx: &mut Context<Self>) {
        self.term.ui().feed(bytes);
        self.shell_output(window, cx);
        cx.notify();
    }

    /// Screenshot tour only: shows the hint that typed input was dropped.
    #[cfg(feature = "audit-tour")]
    pub fn tour_lose_input(&mut self, cx: &mut Context<Self>) {
        self.shell.setup.tour_lose_input();
        cx.notify();
    }

    /// Screenshot tour only: the point `cells` right of and `rows` below the
    /// cursor, in window coordinates.
    #[cfg(feature = "audit-tour")]
    pub fn tour_beside_cursor(&self, cells: f32, rows: f32) -> Option<Point<Pixels>> {
        let g = self.geometry.get()?;
        let (col, row) = g.cursor?;
        Some(point(
            g.origin.x + g.cell_w * (col as f32 + cells),
            g.origin.y + g.line_h * (row as f32 + rows + 0.5),
        ))
    }

    /// Screenshot tour only: whether a prompt is open.
    #[cfg(feature = "audit-tour")]
    pub fn tour_has_prompt(&self) -> bool {
        self.prompt.is_some()
    }

    /// Answers the question about an unknown host key.
    fn answer_host_key(&mut self, trust: bool, cx: &mut Context<Self>) {
        if let Some(Prompt::HostKey { reply, .. }) = self.prompt.take() {
            let _ = reply.send(trust);
        }
        cx.notify();
    }

    /// Starts a new session in place of the old one (local shell: Restart). The
    /// screen and scrollback stay.
    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.target.is_none() && self.local.is_none() {
            return;
        }
        self.session.close();
        self.stop_shell_setup();
        // Stop the old pump under the lock: late output of the closed session
        // must not reach the reused screen, nor its replies the old session.
        let size = {
            let mut t = self.term.ui();
            self.pump_stop.store(true, Ordering::Release);
            // Marks of the old shell say nothing about the new one.
            t.new_session();
            self.shell.generation = t.generation();
            t.size()
        };
        let (session, events) = match (&self.target, &self.local) {
            (Some(target), _) => target.start(size),
            (None, Some(launch)) => crate::local::pty::start(launch, size),
            (None, None) => return,
        };
        self.sent_size.set(size);
        let (pump, stop) = Self::attach(
            &self.term,
            &session,
            &self.dirty,
            &self.log,
            events,
            &self.host,
            cx,
        );
        self._pump = pump;
        self.pump_stop = stop;
        self.session = session;
        self.phase = Phase::Connecting;
        self.prompt = None;
        self.blocked = None;
        self.details_open = false;
        self.title = match (&self.target, &self.local) {
            (Some(target), _) => target_title(&target.conn),
            (None, Some(launch)) => launch.title.clone(),
            (None, None) => String::new(),
        };
        self.hop_user = None;
        self.forward_errors.clear();
        cx.emit(SessionChanged);
        self.sync_blink(window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The bell rang.
    fn ring(&mut self, cx: &mut Context<Self>) {
        match self.look.bell {
            Bell::None => {}
            Bell::Sound => crate::platform::beep(),
            Bell::Visual => {
                self.bell_flash = true;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(BELL_FLASH).await;
                    let _ = this.update(cx, |view, cx| {
                        view.bell_flash = false;
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    /// Whether the session runs, so input has somewhere to go.
    fn connected(&self) -> bool {
        matches!(self.phase, Phase::Connected)
    }

    /// Writes user input to the session. All of it has to come through here:
    /// while shell integration is being set up the input is held, and what is
    /// written past the hold could end up in the setup line. Replies of the
    /// terminal itself are no user input and go out directly.
    ///
    /// It also hides the correction of the last command, which is only meant
    /// for an untouched prompt.
    fn write_input(&mut self, bytes: Vec<u8>) {
        self.shell.correction.input(&bytes, Instant::now());
        let mut now = self.shell.setup.input(bytes, Instant::now());
        if !now.is_empty() {
            self.session.write(std::mem::take(&mut *now));
        }
    }

    /// Sends input to the shell and jumps back to the live screen.
    fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if !self.connected() || bytes.is_empty() {
            return;
        }
        // Send before taking the terminal lock, which can wait for the pump.
        self.write_input(bytes);
        {
            let mut t = self.term.ui();
            t.scroll_to_bottom();
            t.clear_selection();
        }
        self.blink_on = true;
        cx.notify();
    }

    /// The selected text.
    fn selection(&self) -> Option<String> {
        self.term.ui().selection_text()
    }

    fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Copies the selection and drops it.
    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selection() {
            self.copy_text(text, cx);
            self.term.ui().clear_selection();
            cx.notify();
        }
    }

    /// Sends the clipboard's text, see `input::paste_bytes`.
    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let bracketed = self.term.ui().bracketed_paste();
        self.send(keys::paste_bytes(&text, bracketed), cx);
    }

    /// Font size of this tab only; `None` goes back to the setting.
    fn zoom(&mut self, size: Option<f32>, cx: &mut Context<Self>) {
        self.font_size = size
            .unwrap_or(self.look.font_size)
            .clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        cx.notify();
    }

    fn scroll_page(&mut self, up: bool, cx: &mut Context<Self>) {
        self.term.ui().scroll_page(up);
        cx.notify();
    }

    /// Keys that are no typed text (see `is_text_input`): Ctrl combinations,
    /// arrows, Enter and so on. Rift's own shortcuts were handled before, as
    /// actions.
    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed into the search bar or a prompt bubble up to here.
        if !self.connected() || !self.focus.is_focused(window) {
            return;
        }
        let key = &ev.keystroke;
        let m = &key.modifiers;
        if is_text_input(ev) {
            return;
        }
        if m.control && !m.alt && !m.shift && !m.platform {
            match key.key.as_str() {
                // Ctrl+C copies if the copy mode says so and something is
                // selected, otherwise it goes to the shell below.
                "c" => {
                    if let ClipboardAction::Copy(text) =
                        keys::ctrl_c(self.look.copy_mode, self.selection())
                    {
                        self.copy_text(text, cx);
                        self.term.ui().clear_selection();
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                }
                // Windows Terminal style: plain Ctrl+V pastes too.
                "v" if self.look.copy_mode == CopyMode::WindowsTerminal => {
                    self.paste(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        // Esc without modifiers hides a visible correction and ends there.
        if key.key == "escape" && !m.modified() && self.correction_esc(cx) {
            cx.stop_propagation();
            return;
        }
        let app_cursor = self.term.app_cursor.load(Ordering::Relaxed);
        if let Some(bytes) = keys::key_to_bytes(key, app_cursor) {
            self.send(bytes, cx);
            cx.stop_propagation();
        }
    }

    /// Tab / Shift+Tab bound in the `Terminal` context (see
    /// `keymap::terminal_bindings`): sent to the shell when the terminal
    /// itself has the focus, else left to focus traversal (search bar,
    /// prompts, a disconnected pane's buttons).
    fn tab_key(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.connected() || !self.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        // Tab takes a visible correction, otherwise it is the shell's.
        if !back && self.correction_tab(cx) {
            return;
        }
        let bytes: &[u8] = if back { keys::BACK_TAB } else { b"\t" };
        self.send(bytes.to_vec(), cx);
    }

    /// Starts a selection: by cells, words (double click) or lines (triple).
    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.gutter_click(ev, cx) {
            return;
        }
        let Some(g) = self.geometry.get() else {
            return;
        };
        let (col, row, right) = g.cell_at(ev.position);
        let kind = match ev.click_count {
            0 | 1 => SelectKind::Cell,
            2 => SelectKind::Word,
            _ => SelectKind::Line,
        };
        self.term.ui().start_selection(col, row, right, kind);
        self.selecting = true;
        cx.notify();
    }

    /// Extends the selection. Called for every mouse move in the window.
    fn mouse_drag(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.selecting || ev.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(g) = self.geometry.get() {
            let (col, row, right) = g.cell_at(ev.position);
            self.term.ui().update_selection(col, row, right);
            cx.notify();
        }
    }

    /// Ends the selection and copies it where the copy mode wants that.
    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.selecting) {
            return;
        }
        let selection = self.selection();
        if selection.is_none() {
            // A plain click: nothing selected.
            self.term.ui().clear_selection();
        }
        if let ClipboardAction::Copy(text) = keys::on_select_end(self.look.copy_mode, selection) {
            self.copy_text(text, cx);
        }
        cx.notify();
    }

    /// Pastes in the copy modes without a context menu.
    fn right_click(&mut self, cx: &mut Context<Self>) {
        if keys::right_click(self.look.copy_mode, self.selection()) == ClipboardAction::Paste {
            self.paste(cx);
        }
    }

    /// Scrolls by whole lines and keeps the rest (touchpads send small steps).
    fn scroll_wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(g) = self.geometry.get() else {
            return;
        };
        self.scroll_rest += ev.delta.pixel_delta(g.line_h).y;
        let lines = (self.scroll_rest / g.line_h) as i32;
        if lines == 0 {
            return;
        }
        self.scroll_rest -= g.line_h * lines as f32;
        let mut t = self.term.ui();
        if t.alt_screen() {
            // Full-screen apps have no scrollback: send arrow keys instead,
            // like Windows Terminal does.
            let seq: &[u8] = match (lines > 0, t.app_cursor()) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            drop(t);
            if self.connected() {
                self.write_input(seq.repeat(lines.unsigned_abs() as usize));
            }
        } else {
            t.scroll(lines);
            drop(t);
            cx.notify();
        }
    }

    /// The grid itself: measures cells, resizes the terminal and session,
    /// takes a snapshot, then paints backgrounds, text and cursor.
    ///
    /// Both closures run for every frame. The terminal lock is only held for the
    /// snapshot, so shaping and painting never hold up the pump.
    fn grid(
        &self,
        focused: bool,
        bars: Vec<shell_ui::Bar>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let pal = Palette::campbell(theme.is_dark());
        let cursor_color = theme.caret;
        let flash_color = theme.foreground.opacity(0.08);
        let (hit_color, current_color, current_edge) = (
            theme.primary.opacity(0.28),
            theme.primary.opacity(0.55),
            theme.primary,
        );
        let highlight = self.search_open().then(|| self.highlight.clone());
        let rules = self.highlighter.clone();
        let term = self.term.clone();
        let dirty = self.dirty.clone();
        let session = self.session.clone();
        let geometry = self.geometry.clone();
        let sent = self.sent_size.clone();
        let family = self.look.font_family.clone();
        let font_size = px(self.font_size);
        let line_height = self.look.line_height;
        let style = self.look.cursor;
        // Only a cursor with the focus blinks.
        let cursor_on = !focused || !self.look.cursor_blink || self.blink_on;
        let show_cursor = cursor_on && self.connected();
        let block = show_cursor && focused && style == CursorStyle::Block;
        let flash = self.bell_flash;
        let view = cx.entity();
        let weak = view.downgrade();
        let focus = self.focus.clone();
        #[cfg(debug_assertions)]
        let frames = self.frames.clone();

        canvas(
            move |bounds, window, _| {
                let started = Instant::now();
                let ts = window.text_system().clone();
                let base = gpui::font(family);
                let (cell_w, line_h) = cell_size(&ts, &base, font_size, line_height);
                let fit = |n: f32, min: u16| (n.floor().max(0.) as u16).max(min);
                let size = (
                    fit(bounds.size.width / cell_w, 2),
                    fit(bounds.size.height / line_h, 1),
                );
                let (mut snapshot, marks) = {
                    let mut t = term.ui();
                    // From here on new output asks for another frame.
                    dirty.store(false, Ordering::Release);
                    if t.size() != size {
                        t.resize(size.0, size.1);
                        // The gutter bars of this frame are from before the
                        // resize.
                        window.request_animation_frame();
                    }
                    let marks = highlight
                        .as_ref()
                        .and_then(|h| Some(search_marks(&t, h.borrow_mut().as_mut()?, size)))
                        .unwrap_or_default();
                    (t.snapshot_with(&pal, block, rules.as_deref()), marks)
                };
                if sent.get() != size {
                    sent.set(size);
                    session.resize(size.0, size.1);
                }
                let g = Geometry {
                    origin: bounds.origin,
                    cell_w,
                    line_h,
                    cols: usize::from(size.0),
                    rows: usize::from(size.1),
                    cursor: snapshot.cursor.map(|c| (c.col, c.row)),
                };
                geometry.set(Some(g));
                let lines = shape_text(&mut snapshot, &ts, &base, font_size, &g);
                (snapshot, marks, lines, g, started)
            },
            move |bounds, (snapshot, marks, lines, g, started), window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
                watch_selection(&weak, window);

                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    for (r, row) in snapshot.rows.iter().enumerate() {
                        for bg in &row.bgs {
                            window.paint_quad(fill(g.rect(bg.col, r, bg.cells), hsla(bg.color)));
                        }
                    }
                    for (s, current) in &marks {
                        let b = g.rect(s.col, s.row, s.cells);
                        if *current {
                            window.paint_quad(fill(b, current_color));
                            window.paint_quad(gpui::outline(
                                b,
                                current_edge,
                                gpui::BorderStyle::Solid,
                            ));
                        } else {
                            window.paint_quad(fill(b, hit_color));
                        }
                    }
                    for (origin, line) in &lines {
                        let _ = line.paint(*origin, g.line_h, TextAlign::Left, None, window, cx);
                    }
                    if show_cursor && let Some(c) = snapshot.cursor {
                        let full = g.rect(c.col, c.row, if c.wide { 2 } else { 1 });
                        paint_cursor(full, style, focused, cursor_color, window);
                    }
                    if flash {
                        window.paint_quad(fill(bounds, flash_color));
                    }
                });
                // Command block marks in the left padding, visible rows only.
                for (from, to, color) in &bars {
                    let y = bounds.origin.y + g.line_h * *from as f32;
                    let h = g.line_h * (to + 1 - from) as f32;
                    window.paint_quad(fill(
                        Bounds::new(point(bounds.origin.x - px(6.), y), size(px(3.), h)),
                        *color,
                    ));
                }
                #[cfg(debug_assertions)]
                frames.set(frames.get().record(started.elapsed()));
                #[cfg(not(debug_assertions))]
                let _ = started;
            },
        )
        .size_full()
    }

    /// Bar at the bottom when the session log stopped on an error.
    fn render_log_error(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let reason = self.log_error.clone()?;
        let theme = cx.theme();
        Some(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h_flex()
                .items_start()
                .gap_3()
                .px_3()
                .py_2()
                .bg(theme.popover)
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .v_flex()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(theme.warning)
                                .child(t!("log.failed").to_string()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(reason),
                        ),
                )
                .child(Self::dismiss_button(
                    "log-error-dismiss",
                    t!("log.dismiss").to_string(),
                    |this| this.log_error = None,
                    cx,
                ))
                .into_any_element(),
        )
    }

    /// What lies over the grid: a refused host key, a prompt, or a notice about
    /// the state of the session. One at a time, the most important first.
    fn render_overlay(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if let Some((status, presented)) = &self.blocked {
            return Some(self.render_host_key_blocked(status, presented, cx));
        }
        match (&self.prompt, &self.phase) {
            (Some(Prompt::HostKey { fingerprint, .. }), _) => {
                Some(self.render_host_key_prompt(fingerprint, cx))
            }
            (
                Some(Prompt::Secret {
                    ask,
                    input,
                    fallback,
                    ..
                }),
                _,
            ) => Some(self.render_secret_prompt(*ask, input, fallback.as_ref(), cx)),
            (None, Phase::Connecting) => Some(self.render_connecting(cx)),
            (None, Phase::Closed { reason }) => Some(self.render_closed(reason, cx)),
            (None, Phase::Connected) if !self.forward_errors.is_empty() => {
                Some(self.render_forward_errors(cx))
            }
            (None, Phase::Connected) => self.render_save_offer(cx),
        }
    }

    /// `child` in the middle of the terminal.
    fn centered(child: impl IntoElement) -> gpui::AnyElement {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(child)
            .into_any_element()
    }

    /// A bar over the first rows of the terminal, which keeps the output below
    /// readable.
    fn top_bar(cx: &Context<Self>) -> gpui::Div {
        let theme = cx.theme();
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h_flex()
            .gap_3()
            .px_3()
            .bg(theme.popover)
            .border_b_1()
            .border_color(theme.border)
    }

    /// The x at the end of a bar: runs `f` and gives the keys back to the
    /// terminal. `label` is its tooltip and its name for screen readers.
    fn dismiss_button(
        id: &'static str,
        label: String,
        f: impl Fn(&mut Self) + 'static,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .small()
            .ghost()
            .icon(IconName::Close)
            .tooltip(label.clone())
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                f(this);
                window.focus(&this.focus, cx);
                cx.notify();
            }))
    }

    /// A key or fingerprint, in the terminal's font so it can be compared
    /// character by character.
    fn mono(&self, text: String) -> gpui::Div {
        div()
            .font_family(self.look.font_family.clone())
            .text_sm()
            .child(text)
    }

    /// `err` with its expandable details.
    fn error_notice(
        &self,
        id: &str,
        err: &ConnectError,
        tone: Tone,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        notice::notice(
            id,
            err,
            tone,
            self.details_open,
            self.look.font_family.clone(),
            self.toggle_details(cx),
            cx,
        )
    }

    /// The host key is revoked or not the stored one. There is no button to go
    /// on anyway: the connection stays blocked.
    fn render_host_key_blocked(
        &self,
        status: &HostKeyStatus,
        presented: &str,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let (title, body) = if matches!(status, HostKeyStatus::Revoked { .. }) {
            (
                t!("terminal.host_key.revoked_title"),
                t!("terminal.host_key.revoked_body", host = self.title),
            )
        } else {
            (
                t!("terminal.host_key.changed_title"),
                t!("terminal.host_key.changed_body", host = self.title),
            )
        };
        let stored = match status {
            HostKeyStatus::Mismatch { stored } => Some(crate::ui::dialogs::stored_key_text(stored)),
            _ => None,
        };
        let reason = match &self.phase {
            Phase::Closed { reason } if !reason.details.is_empty() => Some(reason),
            _ => None,
        };
        Self::centered(
            notice::card(None, cx)
                .border_color(danger)
                .child(
                    div()
                        .text_color(danger)
                        .font_semibold()
                        .child(title.to_string()),
                )
                .child(div().text_sm().child(body.to_string()))
                .when_some(stored, |d, (label, value)| {
                    d.child(div().text_xs().text_color(muted).child(label))
                        .child(self.mono(value))
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(t!("terminal.host_key.presented").to_string()),
                )
                .child(self.mono(presented.to_string()))
                .when_some(reason, |d, reason| {
                    d.child(notice::details(
                        "host-key",
                        reason.details_text(),
                        reason.report(),
                        self.details_open,
                        self.look.font_family.clone(),
                        self.toggle_details(cx),
                        cx,
                    ))
                })
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .child(notice::close_button("host-key-close")),
                ),
        )
    }

    /// Asks whether to trust a host that has no stored key yet.
    fn render_host_key_prompt(
        &self,
        fingerprint: &str,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let muted = cx.theme().muted_foreground;
        Self::centered(
            notice::card(None, cx)
                .child(
                    div()
                        .font_semibold()
                        .child(t!("terminal.host_key.unknown_title").to_string()),
                )
                .child(
                    div()
                        .text_sm()
                        .child(t!("terminal.host_key.unknown_body", host = self.title).to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(t!("terminal.host_key.fingerprint").to_string()),
                )
                .child(self.mono(fingerprint.to_string()))
                .child(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("host-key-cancel")
                                .label(t!("terminal.cancel").to_string())
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.answer_host_key(false, cx)
                                })),
                        )
                        .child(
                            Button::new("host-key-trust")
                                .primary()
                                .label(t!("terminal.host_key.trust").to_string())
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.answer_host_key(true, cx)
                                })),
                        ),
                ),
        )
    }

    /// `user@host:port` the password is asked for, or without the user if it is
    /// not known. During a jump host's login that host and its user.
    fn login_name(&self) -> String {
        let user = match &self.hop_user {
            Some(u) => Some(u.as_str()).filter(|u| !u.is_empty()),
            None => self
                .target
                .as_ref()
                .map(|t| t.login.login.username.trim())
                .filter(|u| !u.is_empty())
                .or(self.asked_user.as_deref()),
        };
        match user {
            Some(u) => format!("{u}@{}", self.title),
            None => self.title.clone(),
        }
    }

    /// Asks for a password, passphrase or user name. `fallback` is why a key
    /// login did not work.
    fn render_secret_prompt(
        &self,
        ask: Ask,
        input: &Entity<InputState>,
        fallback: Option<&ConnectError>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let label = match ask {
            Ask::Passphrase => t!("terminal.passphrase_prompt").to_string(),
            Ask::Username => t!("terminal.username_prompt", host = self.title).to_string(),
            Ask::Password => t!("terminal.password_prompt", target = self.login_name()).to_string(),
        };
        Self::centered(
            notice::card(None, cx)
                .min_w(px(CARD_MIN_W))
                .when_some(fallback, |d, why| {
                    d.child(self.error_notice("fallback", why, Tone::Warning, cx))
                })
                .child(notice::prompt_label(label))
                .child(Input::new(input))
                .child(
                    notice::actions()
                        .child(
                            Button::new("secret-cancel")
                                .label(t!("terminal.cancel").to_string())
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.answer_secret(false, window, cx)
                                })),
                        )
                        .child(
                            Button::new("secret-ok")
                                .primary()
                                .label(t!("terminal.continue").to_string())
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.answer_secret(true, window, cx)
                                })),
                        ),
                ),
        )
    }

    /// "Connecting to ..." with a spinner.
    fn render_connecting(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let text = if self.local.is_some() {
            t!("local.starting", shell = self.title).to_string()
        } else {
            t!("terminal.connecting", host = self.title).to_string()
        };
        Self::centered(
            div()
                .h_flex()
                .gap_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Spinner::new())
                .child(text),
        )
    }

    /// The session ended. A failure (login cancelled or refused, connect error,
    /// lost connection) is a centered dialog like the prompts; a normal end stays
    /// a bar so the output below remains readable.
    fn render_closed(&self, reason: &ConnectError, cx: &mut Context<Self>) -> gpui::AnyElement {
        let failure = reason.is_failure();
        let tone = if failure { Tone::Danger } else { Tone::Info };
        let notice = self.error_notice("closed", reason, tone, cx);
        let buttons = self.closed_buttons(reason, cx);
        if failure {
            Self::centered(
                notice::card(Some(Tone::Danger), cx)
                    .min_w(px(CARD_MIN_W))
                    .child(notice.w_full())
                    .child(buttons),
            )
        } else {
            Self::top_bar(cx)
                .items_start()
                .py_2()
                .child(notice.flex_1())
                .child(buttons)
                .into_any_element()
        }
    }

    /// Close, Edit and Reconnect (local shell: Restart), as far as they apply.
    fn closed_buttons(&self, reason: &ConnectError, cx: &mut Context<Self>) -> gpui::Div {
        let failure = reason.is_failure();
        // Buttons in a dialog card have the dialogs' size; a bar keeps them small.
        let size = if failure {
            gpui_component::Size::Medium
        } else {
            gpui_component::Size::Small
        };
        // A quick connect target is not saved, so there is nothing to edit.
        let edit = self
            .target
            .as_ref()
            .filter(|t| reason.can_edit() && !t.quick)
            .map(|t| t.conn.id);
        div()
            .h_flex()
            .gap_2()
            .flex_none()
            .when(failure, |d| {
                d.justify_end()
                    .child(notice::close_button("closed-close").with_size(size))
            })
            .when_some(edit, |d, id| {
                d.child(notice::edit_button("edit-connection", id).with_size(size))
            })
            .when(self.target.is_some() || self.local.is_some(), |d| {
                let label = if self.local.is_some() {
                    t!("local.restart")
                } else {
                    t!("terminal.reconnect")
                };
                d.child(
                    Button::new("reconnect")
                        .primary()
                        .with_size(size)
                        .label(label.to_string())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.reconnect(window, cx)
                        })),
                )
            })
    }

    /// Port forwards that could not start. The session itself works.
    fn render_forward_errors(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let errors: Vec<_> = self
            .forward_errors
            .iter()
            .enumerate()
            .map(|(i, e)| self.error_notice(&format!("forward-{i}"), e, Tone::Warning, cx))
            .collect();
        Self::top_bar(cx)
            .items_start()
            .py_2()
            .child(div().v_flex().gap_2().flex_1().min_w_0().children(errors))
            .child(Self::dismiss_button(
                "forward-dismiss",
                t!("forward.dismiss").to_string(),
                |this| {
                    this.forward_errors.clear();
                    this.details_open = false;
                },
                cx,
            ))
            .into_any_element()
    }

    /// The connection a quick connect session would be saved as: its
    /// target with a name, and the user typed at the prompt if it had none.
    fn quick_conn(&self) -> Option<Connection> {
        let t = self.target.as_ref().filter(|t| t.quick)?;
        let mut conn = t.conn.clone();
        conn.name = conn.host.clone();
        if let crate::model::Credentials::Own(login) = &mut conn.credentials
            && login.username.trim().is_empty()
            && let Some(u) = &self.asked_user
        {
            login.username = u.clone();
        }
        Some(conn)
    }

    /// "Not saved" bar of a connected quick connect session.
    fn render_save_offer(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.save_offer_closed {
            return None;
        }
        let conn = self.quick_conn()?;
        Some(
            Self::top_bar(cx)
                .items_center()
                .py_1p5()
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(t!("quick.not_saved").to_string()),
                )
                .child(
                    Button::new("quick-save")
                        .small()
                        .primary()
                        .label(t!("quick.save").to_string())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.save_offer_closed = true;
                            cx.notify();
                            window.dispatch_action(
                                Box::new(SaveQuickConnection { conn: conn.clone() }),
                                cx,
                            )
                        })),
                )
                .child(Self::dismiss_button(
                    "quick-save-dismiss",
                    t!("quick.dismiss").to_string(),
                    |this| this.save_offer_closed = true,
                    cx,
                ))
                .into_any_element(),
        )
    }

    /// Adds the commands a terminal understands (their keys are in `keymap`).
    fn with_actions(
        el: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        el.on_action(
            cx.listener(|this, _: &cmd::TerminalTab, window, cx| this.tab_key(false, window, cx)),
        )
        .on_action(
            cx.listener(|this, _: &cmd::TerminalBackTab, window, cx| {
                this.tab_key(true, window, cx)
            }),
        )
        // In the search bar or a prompt, Copy and Paste go to its field.
        .on_action(cx.listener(|this, _: &cmd::Copy, window, cx| {
            if this.focus.is_focused(window) {
                this.copy(cx)
            } else {
                window.dispatch_action(Box::new(gpui_component::input::Copy), cx)
            }
        }))
        .on_action(cx.listener(|this, _: &cmd::Paste, window, cx| {
            if this.focus.is_focused(window) {
                this.paste(cx)
            } else {
                window.dispatch_action(Box::new(gpui_component::input::Paste), cx)
            }
        }))
        .on_action(
            cx.listener(|this, _: &cmd::ZoomIn, _, cx| this.zoom(Some(this.font_size + 1.0), cx)),
        )
        .on_action(
            cx.listener(|this, _: &cmd::ZoomOut, _, cx| this.zoom(Some(this.font_size - 1.0), cx)),
        )
        .on_action(cx.listener(|this, _: &cmd::ZoomReset, _, cx| this.zoom(None, cx)))
        .on_action(cx.listener(|this, _: &cmd::ScrollUpPage, _, cx| this.scroll_page(true, cx)))
        .on_action(cx.listener(|this, _: &cmd::ScrollDownPage, _, cx| this.scroll_page(false, cx)))
        .on_action(cx.listener(|this, _: &cmd::Find, window, cx| this.open_search(window, cx)))
        .on_action(cx.listener(|this, _: &cmd::PrevCommand, _, cx| this.jump_command(true, cx)))
        .on_action(cx.listener(|this, _: &cmd::NextCommand, _, cx| this.jump_command(false, cx)))
        .on_action(cx.listener(|this, _: &cmd::CopyCommandOutput, _, cx| this.copy_block(true, cx)))
        .on_action(cx.listener(|this, _: &cmd::CopyCommand, _, cx| this.copy_block(false, cx)))
        .on_action(
            cx.listener(|this, _: &cmd::CommandHistory, window, cx| this.open_history(window, cx)),
        )
    }
}

/// Context menu of the terminal. `integrated`: the shell marks its commands, so
/// there are commands to copy and a history.
fn terminal_menu(menu: Menu, integrated: bool) -> Menu {
    let menu = if integrated {
        menu.action(
            t!("action.copy_command_output").to_string(),
            IconName::Copy,
            Box::new(cmd::CopyCommandOutput),
        )
        .action(
            t!("action.copy_command").to_string(),
            IconName::Copy,
            Box::new(cmd::CopyCommand),
        )
        .action(
            t!("action.command_history").to_string(),
            RiftIcon::ScrollText,
            Box::new(cmd::CommandHistory),
        )
        .separator()
    } else {
        menu
    };
    menu.action(
        t!("terminal.copy").to_string(),
        IconName::Copy,
        Box::new(cmd::Copy),
    )
    .action(
        t!("terminal.paste").to_string(),
        RiftIcon::ClipboardPaste,
        Box::new(cmd::Paste),
    )
    .action(
        t!("terminal.find").to_string(),
        IconName::Search,
        Box::new(cmd::Find),
    )
    .separator()
    .action(
        t!("macros.run").to_string(),
        RiftIcon::Zap,
        Box::new(cmd::RunMacro),
    )
}

impl Drop for TerminalView {
    fn drop(&mut self) {
        // Pending prompts drop with the view; the session must not outlive it.
        self.pump_stop.store(true, Ordering::Release);
        self.session.close();
        // Closes the log file now, not when the pump notices.
        lock_log(&self.log).take();
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.files_only {
            // No screen: the panel shows this only while not connected.
            return div()
                .id("sftp-session")
                .relative()
                .size_full()
                .children(self.render_overlay(cx))
                .into_any_element();
        }
        let focused = self.focus.is_focused(window);
        let bars = self.shell_frame(cx);
        let integrated = !bars.is_empty() || self.term.ui().integrated();
        let grid = self.grid(focused, bars, cx);
        let sticky = self.render_sticky(cx);
        let badge = self.render_hover_badge(cx);
        let setup_hint = self.render_setup_hint(cx);
        let correction = self.render_correction(cx);
        let search = self.render_search_bar(cx);
        let overlay = self.render_overlay(cx);
        let log_error = self.render_log_error(cx);
        let base = Self::with_actions(div().id("terminal"), cx)
            .key_context("Terminal")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .px_2()
            .py_1p5()
            .cursor_text()
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.shell_menu_target(ev);
                    this.right_click(cx)
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.shell_hover(ev, cx)))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.scroll_wheel(ev, cx)))
            .child(grid)
            .children(sticky)
            .children(badge)
            .children(correction)
            .children(setup_hint)
            .children(search)
            .children(overlay)
            .children(log_error);
        if self.look.copy_mode == CopyMode::WindowsTerminal {
            let focus = self.focus.clone();
            base.context_menu(move |menu, _, _| {
                terminal_menu(menu.action_context(focus.clone()), integrated)
            })
            .into_any_element()
        } else {
            base.into_any_element()
        }
    }
}

/// Typed text from the platform (including IME commits and dead keys).
/// Rift does not show IME composition inline; the IME window shows it. So there
/// is no marked text, and the terminal has no text the platform could read or
/// edit: most of these answer "none".
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        None
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send(text.as_bytes().to_vec(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    /// Places the IME candidate window at the cursor.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let g = self.geometry.get()?;
        let (col, row) = g.cursor?;
        Some(g.rect(col, row, 1))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

/// Debug builds: paint time of the grid, logged with `RIFT_FRAME_LOG=1`.
#[cfg(debug_assertions)]
#[derive(Debug, Clone, Copy, Default)]
struct FrameStats {
    count: u64,
    max: Duration,
    last_paint: Option<Instant>,
    max_gap: Duration,
}

#[cfg(debug_assertions)]
impl FrameStats {
    fn record(mut self, took: Duration) -> Self {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| std::env::var_os("RIFT_FRAME_LOG").is_some()) {
            return self;
        }
        let now = Instant::now();
        // Gap between two paints while output streams = how long the UI
        // thread was busy elsewhere (only meaningful under constant output).
        let gap = self.last_paint.map(|t| now - t).unwrap_or_default();
        self.last_paint = Some(now);
        self.count += 1;
        self.max = self.max.max(took);
        if gap < Duration::from_secs(1) {
            self.max_gap = self.max_gap.max(gap);
        }
        if took > Duration::from_millis(16) || self.count.is_multiple_of(120) {
            eprintln!(
                "frame {}: paint {:.1} ms (max {:.1} ms), gap {:.1} ms (max {:.1} ms)",
                self.count,
                took.as_secs_f64() * 1e3,
                self.max.as_secs_f64() * 1e3,
                gap.as_secs_f64() * 1e3,
                self.max_gap.as_secs_f64() * 1e3,
            );
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_events_wake_the_ui_while_a_redraw_is_pending() {
        // Regression: the probe echo woke the UI, its `RiftReady` came in
        // the next packet before the frame, and was only answered at the
        // next output (the user's Enter).
        let mut core = crate::term::core::TermCore::new(80, 24, 100);
        core.feed(b" stty -echo; ...\r\n");
        assert!(!core.has_shell_events());
        assert!(!wake_ui(true, false, core.has_shell_events()));
        core.feed(b"\x1b]633;P;RiftReady=5.2.21(1)-release,,\x07");
        assert!(core.has_shell_events());
        assert!(wake_ui(true, false, core.has_shell_events()));
        assert_eq!(core.take_properties().len(), 1);
        assert!(!core.has_shell_events());
        assert!(wake_ui(false, false, false) && wake_ui(true, true, false));
    }

    /// Not a regression test: how long the UI thread waits for the terminal
    /// lock while output streams in (what a key press used to wait before
    /// its bytes went out).
    /// `cargo test --release -- --ignored --nocapture lock_wait_timing`
    #[test]
    #[ignore = "timing report, run by hand"]
    fn lock_wait_timing() {
        let term = SharedTerm::new(TermCore::new(200, 50, 10_000));
        let done = Arc::new(AtomicBool::new(false));
        let feeder = {
            let (term, done) = (term.clone(), done.clone());
            std::thread::spawn(move || {
                let chunk = b"\x1b[1;32mhello\x1b[0m world 0123456789\r\n".repeat(1000);
                while !done.load(Ordering::Relaxed) {
                    term.pump().feed(&chunk[..32 * 1024]);
                }
            })
        };
        let mut waits = Vec::new();
        for _ in 0..2000 {
            std::thread::sleep(Duration::from_micros(500));
            let t = Instant::now();
            drop(term.ui());
            waits.push(t.elapsed().as_secs_f64() * 1e6);
        }
        done.store(true, Ordering::Relaxed);
        feeder.join().unwrap();
        waits.sort_by(f64::total_cmp);
        println!(
            "TIMING ui lock wait under output: median {:.0} us, p95 {:.0} us, max {:.0} us",
            waits[waits.len() / 2],
            waits[waits.len() * 95 / 100],
            waits[waits.len() - 1]
        );
    }

    fn key_down(keystroke: &'static str, prefer_character_input: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: gpui::Keystroke::parse(keystroke).unwrap(),
            is_held: false,
            prefer_character_input,
        }
    }

    #[test]
    fn replayed_ctrl_b_goes_to_the_terminal() {
        // GPUI's replay of a pending prefix: flag set, no key_char.
        assert!(!is_text_input(&key_down("ctrl-b", true)));
        assert!(!is_text_input(&key_down("ctrl-b", false)));
    }

    #[test]
    fn typed_text_is_left_to_the_input_handler() {
        // AltGr text (e.g. "@" on a German layout) comes as ctrl-alt with a key_char.
        assert!(is_text_input(&key_down("ctrl-alt-q->@", true)));
        assert!(is_text_input(&key_down("a->a", false)));
        assert!(!is_text_input(&key_down("ctrl-c", false)));
    }

    #[test]
    fn close_confirmation_counts_running_sessions_and_shells_only() {
        assert!(Phase::Connecting.is_open());
        assert!(Phase::Connected.is_open());
        assert!(
            !Phase::Closed {
                reason: ConnectError::by_user()
            }
            .is_open()
        );
        // A local shell that exited (any code) no longer counts.
        let exited = ConnectError::new(
            crate::ssh::error::ErrorKind::ClosedByServer,
            "The process exited with code 0.",
        );
        assert!(!Phase::Closed { reason: exited }.is_open());
    }

    /// A real local shell: running counts, exited does not (the view's
    /// phase follows these events, see `on_event`).
    #[cfg(windows)]
    #[test]
    fn local_shell_counts_until_it_exits() {
        let found = crate::local::Detected {
            cmd: std::env::var_os("ComSpec").map(Into::into),
            ..Default::default()
        };
        let launch = crate::local::launch(&crate::local::ShellId::Cmd, &found, &Default::default())
            .expect("cmd");
        let (handle, mut rx) = crate::local::pty::start(&launch, (80, 24));
        let mut phase = Phase::Connecting;
        assert!(phase.is_open());
        let mut seen_running = false;
        handle.write(b"exit 0\r".to_vec());
        while let Some(ev) = rx.blocking_recv() {
            match ev {
                SessionEvent::Connected => {
                    phase = Phase::Connected;
                    seen_running = phase.is_open();
                }
                SessionEvent::Closed { reason } => {
                    phase = Phase::Closed { reason };
                    break;
                }
                _ => {}
            }
        }
        assert!(seen_running);
        assert!(!phase.is_open());
    }

    #[test]
    fn geometry_maps_pixels_to_cells() {
        let g = Geometry {
            origin: point(px(10.), px(20.)),
            cell_w: px(8.),
            line_h: px(16.),
            cols: 80,
            rows: 24,
            cursor: None,
        };
        assert_eq!(g.cell_at(point(px(10.), px(20.))), (0, 0, false));
        assert_eq!(
            g.cell_at(point(px(10. + 8. * 3. + 5.), px(20. + 16. * 2.))),
            (3, 2, true)
        );
        // Outside the grid clamps to the nearest cell.
        assert_eq!(g.cell_at(point(px(0.), px(0.))), (0, 0, false));
        assert_eq!(g.cell_at(point(px(5000.), px(5000.))).0, 79);
        assert_eq!(g.cell_at(point(px(5000.), px(5000.))).1, 23);
    }
}
