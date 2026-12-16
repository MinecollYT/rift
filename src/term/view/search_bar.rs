//! The search bar of a terminal pane (Find, Ctrl+Shift+F in most presets):
//! a Windows 11 flyout in the pane's top right corner.
//!
//! Typing is debounced, then the scrollback is scanned off the UI thread in
//! short steps (see `search::Scan`), newest lines first, so the first hits
//! show while older output is still being searched and the pump is never
//! held up for long. Output that arrives while the bar is open moves the
//! matches, so they are scanned again a little later, spaced out by how long
//! a scan takes.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use alacritty_terminal::index::Line;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _,
    IntoElement as _, KeyDownEvent, MouseButton, ParentElement as _, Styled as _, Subscription,
    Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _,
};
use rust_i18n::t;

use super::{SharedTerm, TerminalView};
use crate::term::search::{
    MAX_MATCHES, Match, Query, RegexSearch, Scan, enter_older, first_index, nearest_index,
    step_index,
};

/// Wait after the last keystroke before searching.
const DEBOUNCE: Duration = Duration::from_millis(150);
/// Background work per step before the results so far are shown.
const STEP_TIME: Duration = Duration::from_millis(30);
/// Shortest wait before matches are scanned again after output.
const RESCAN_MIN: Duration = Duration::from_millis(500);
/// The wait is also this many times as long as the last scan took.
const RESCAN_REST: u32 = 4;
/// Longest selection taken over as the query when the bar opens.
const MAX_PREFILL: usize = 200;

/// What the grid paints: matches of `regex` on screen, `current` stronger.
pub(super) struct Highlight {
    pub regex: RegexSearch,
    pub current: Option<Match>,
}

/// Shared with the grid's paint closures; `None` while nothing is searched.
pub(super) type SharedHighlight = Rc<RefCell<Option<Highlight>>>;

/// What the bar says about the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// No query.
    Empty,
    /// The query is no valid regular expression.
    Invalid,
    Scanning,
    /// `capped`: stopped at [`MAX_MATCHES`], there may be more.
    Done {
        capped: bool,
    },
}

/// State of the search bar. It stays when the bar closes, so the query and the
/// options are there the next time.
pub(super) struct SearchBar {
    open: bool,
    input: Entity<InputState>,
    case_sensitive: bool,
    regex: bool,
    /// Matches, newest first.
    matches: Vec<Match>,
    /// Index in `matches` of the one the arrows step from.
    current: Option<usize>,
    status: Status,
    /// `TermCore::generation` the matches were found at.
    generation: Option<u64>,
    /// The running scan or the wait before it; dropping it cancels.
    task: Option<Task<()>>,
    /// How long the last full scan took.
    took: Duration,
    _subs: Vec<Subscription>,
}

impl SearchBar {
    fn new(window: &mut Window, cx: &mut Context<TerminalView>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("terminal.search.placeholder").to_string())
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => this.run_search(false, DEBOUNCE, cx),
            InputEvent::PressEnter { shift, .. } => this.search_key(*shift, cx),
            _ => {}
        });
        Self {
            open: false,
            input,
            case_sensitive: false,
            regex: false,
            matches: Vec::new(),
            current: None,
            status: Status::Empty,
            generation: None,
            task: None,
            took: Duration::ZERO,
            _subs: vec![sub],
        }
    }

    /// What is in the bar now.
    fn query(&self, cx: &gpui::App) -> Query {
        Query {
            text: self.input.read(cx).value().to_string(),
            case_sensitive: self.case_sensitive,
            regex: self.regex,
        }
    }

    /// "3 of 12", "No results" and the like; `None` without a query.
    fn status_text(&self) -> Option<String> {
        let (n, m) = (self.current.map_or(0, |i| i + 1), self.matches.len());
        Some(match self.status {
            Status::Empty => return None,
            Status::Invalid => t!("terminal.search.invalid").to_string(),
            Status::Scanning if m == 0 => t!("terminal.search.searching").to_string(),
            Status::Done { .. } if m == 0 => t!("terminal.search.no_results").to_string(),
            Status::Scanning | Status::Done { capped: true } => {
                t!("terminal.search.count_more", n = n, m = m).to_string()
            }
            Status::Done { capped: false } => t!("terminal.search.count", n = n, m = m).to_string(),
        })
    }
}

/// The two options of the bar.
#[derive(Debug, Clone, Copy)]
enum Toggle {
    Case,
    Regex,
}

/// Scans for [`STEP_TIME`] or until `limit` matches are found, which are the most
/// it returns.
fn scan_step(mut scan: Scan, term: &SharedTerm, limit: usize) -> (Scan, Vec<Match>) {
    let until = Instant::now() + STEP_TIME;
    let mut found = Vec::new();
    // One chunk per lock: the pump gets in between.
    while !scan.step(&term.pump(), &mut found) && found.len() < limit && Instant::now() < until {}
    found.truncate(limit);
    (scan, found)
}

impl TerminalView {
    /// Opens the search bar (or takes the keys back to it). A short
    /// one-line selection becomes the query.
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefill = self
            .selection()
            .filter(|s| !s.contains(['\n', '\r']) && s.chars().count() <= MAX_PREFILL);
        let s = self
            .search
            .get_or_insert_with(|| SearchBar::new(window, cx));
        let was_open = std::mem::replace(&mut s.open, true);
        let input = s.input.clone();
        if let Some(text) = &prefill {
            input.update(cx, |i, cx| i.set_value(text.clone(), window, cx));
        }
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        if !was_open || prefill.is_some() {
            self.run_search(false, Duration::ZERO, cx);
        }
        cx.notify();
    }

    /// Closes the bar, clears the highlights and gives the keys back to the
    /// terminal. The query stays for the next time.
    pub(super) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.search.as_mut() else {
            return;
        };
        s.open = false;
        s.task = None;
        s.matches.clear();
        s.current = None;
        s.status = Status::Empty;
        *self.highlight.borrow_mut() = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether the bar is shown.
    pub(super) fn search_open(&self) -> bool {
        self.search.as_ref().is_some_and(|s| s.open)
    }

    /// Searches the current query after `delay`. `keep` scans again for the
    /// same query (after output): the old matches stay until the new ones
    /// are complete and the current match stays where it was, without
    /// scrolling. Otherwise matches show as they are found and the first one
    /// is scrolled into view.
    fn run_search(&mut self, keep: bool, delay: Duration, cx: &mut Context<Self>) {
        let Some(s) = self.search.as_mut().filter(|s| s.open) else {
            return;
        };
        let query = s.query(cx);
        s.task = None;
        if !keep {
            s.matches.clear();
            s.current = None;
            s.status = if query.text.is_empty() {
                Status::Empty
            } else {
                Status::Scanning
            };
            *self.highlight.borrow_mut() = None;
            cx.notify();
        }
        if query.text.is_empty() {
            return;
        }
        let term = self.term.clone();
        // Dropping the task (`s.task`) ends it at its next await.
        let task = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let compiled = cx
                .background_executor()
                .spawn(async move { query.compile() })
                .await;
            let regex = match compiled {
                Ok(Some(regex)) => regex,
                Ok(None) => return,
                Err(_) => {
                    let _ = this.update(cx, |view, cx| view.search_invalid(cx));
                    return;
                }
            };
            if !keep {
                let regex = regex.clone();
                let alive = this.update(cx, |view, cx| {
                    *view.highlight.borrow_mut() = Some(Highlight {
                        regex,
                        current: None,
                    });
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
            let started = Instant::now();
            let mut scan = Scan::new(regex);
            let mut all = Vec::new();
            let mut count = 0;
            loop {
                let term = term.clone();
                let limit = MAX_MATCHES - count;
                let step = async move { scan_step(scan, &term, limit) };
                let (back, found) = cx.background_executor().spawn(step).await;
                scan = back;
                count += found.len();
                let capped = count >= MAX_MATCHES;
                let finished = scan.done() || capped;
                if keep {
                    all.extend(found);
                } else if this
                    .update(cx, |view, cx| {
                        view.search_found(found, finished, capped, cx)
                    })
                    .is_err()
                {
                    return;
                }
                if finished {
                    let done = Done {
                        all: keep.then_some(all),
                        capped,
                        stale: scan.stale(),
                        generation: scan.generation(),
                        took: started.elapsed(),
                    };
                    let _ = this.update(cx, |view, cx| view.search_done(done, cx));
                    return;
                }
            }
        });
        if let Some(s) = self.search.as_mut() {
            s.task = Some(task);
        }
    }

    /// The query does not compile.
    fn search_invalid(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.search.as_mut() {
            s.status = Status::Invalid;
            s.task = None;
            cx.notify();
        }
    }

    /// New matches of a fresh search (older than the ones before).
    fn search_found(
        &mut self,
        found: Vec<Match>,
        finished: bool,
        capped: bool,
        cx: &mut Context<Self>,
    ) {
        let view = self.view_lines();
        let dir = self.look.search_direction;
        let Some(s) = self.search.as_mut() else {
            return;
        };
        s.matches.extend(found);
        s.status = if finished {
            Status::Done { capped }
        } else {
            Status::Scanning
        };
        if s.current.is_none() {
            s.current = first_index(&s.matches, view, finished, dir);
            if s.current.is_some() {
                self.reveal_current();
            }
        }
        self.sync_highlight();
        cx.notify();
    }

    /// The scan is complete. After a rescan the matches are replaced here, and
    /// the current one is the nearest to where it was.
    fn search_done(&mut self, done: Done, cx: &mut Context<Self>) {
        let view = self.view_lines();
        let dir = self.look.search_direction;
        let Some(s) = self.search.as_mut() else {
            return;
        };
        s.task = None;
        s.took = done.took;
        s.generation = done.generation;
        s.status = Status::Done {
            capped: done.capped,
        };
        if let Some(all) = done.all {
            let at = s.current.and_then(|i| s.matches.get(i)).map(|m| *m.start());
            s.matches = all;
            s.current = match at {
                Some(p) => nearest_index(&s.matches, p),
                None => first_index(&s.matches, view, true, dir),
            };
        }
        self.sync_highlight();
        if done.stale {
            self.schedule_rescan(cx);
        }
        cx.notify();
    }

    /// New output arrived: scan again soon if the matches may have moved.
    pub(super) fn search_output(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.search.as_ref() else {
            return;
        };
        if !s.open || s.task.is_some() || !matches!(s.status, Status::Done { .. }) {
            return;
        }
        let generation = s.generation;
        if Some(self.term.ui().generation()) != generation {
            self.schedule_rescan(cx);
        }
    }

    /// Scans again after a wait that grows with the length of a scan, so that
    /// constant output never keeps a core busy.
    fn schedule_rescan(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.search.as_ref() else {
            return;
        };
        let delay = RESCAN_MIN.max(s.took * RESCAN_REST);
        self.run_search(true, delay, cx);
    }

    /// Enter / F3 and Shift+Enter / Shift+F3: the direction comes from the
    /// search direction setting, Shift reverses it.
    pub(super) fn search_key(&mut self, shift: bool, cx: &mut Context<Self>) {
        self.search_step(enter_older(self.look.search_direction, shift), cx);
    }

    /// One step: `older` goes up into the scrollback, otherwise down.
    pub(super) fn search_step(&mut self, older: bool, cx: &mut Context<Self>) {
        let Some(s) = self.search.as_mut() else {
            return;
        };
        s.current = step_index(s.current, s.matches.len(), older);
        if s.current.is_some() {
            self.reveal_current();
            self.sync_highlight();
            cx.notify();
        }
    }

    /// Flips an option and searches again; the keys stay in the query field.
    fn toggle_search(&mut self, which: Toggle, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.search.as_mut() else {
            return;
        };
        match which {
            Toggle::Case => s.case_sensitive = !s.case_sensitive,
            Toggle::Regex => s.regex = !s.regex,
        }
        let input = s.input.clone();
        input.update(cx, |i, cx| i.focus(window, cx));
        self.run_search(false, Duration::ZERO, cx);
    }

    /// First and last line of the grid in view.
    fn view_lines(&self) -> (Line, Line) {
        let t = self.term.ui();
        let top = -(t.display_offset() as i32);
        (Line(top), Line(top + i32::from(t.size().1) - 1))
    }

    /// Scrolls the current match into view.
    fn reveal_current(&mut self) {
        let Some(m) = self.search.as_ref().and_then(|s| s.matches.get(s.current?)) else {
            return;
        };
        self.term.ui().reveal(m);
    }

    /// Tells the grid which match is the current one.
    fn sync_highlight(&self) {
        let current = self
            .search
            .as_ref()
            .and_then(|s| s.matches.get(s.current?))
            .cloned();
        if let Some(h) = self.highlight.borrow_mut().as_mut() {
            h.current = current;
        }
    }

    /// Button of an option.
    fn toggle_button(
        id: &'static str,
        text: &'static str,
        on: bool,
        which: Toggle,
        tip: String,
        cx: &mut Context<Self>,
    ) -> Button {
        // On: filled like the selected button elsewhere (auth method tabs).
        let b = Button::new(id).xsmall().label(text).selected(on);
        let b = if on { b.primary() } else { b.ghost() };
        b.toggled(on)
            .tooltip(tip.clone())
            .accessibility_label(tip)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.toggle_search(which, window, cx)
            }))
    }

    /// Arrow button to the next older or newer match.
    fn nav_button(
        id: &'static str,
        icon: IconName,
        older: bool,
        enabled: bool,
        tip: String,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(icon)
            .disabled(!enabled)
            .tooltip(tip.clone())
            .accessibility_label(tip)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.search_step(older, cx)))
    }

    /// The bar, while it is open.
    pub(super) fn render_search_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.search.as_ref().filter(|s| s.open)?;
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let status = s.status_text();
        let has_matches = !s.matches.is_empty();
        let case = Self::toggle_button(
            "search-case",
            "Aa",
            s.case_sensitive,
            Toggle::Case,
            t!("terminal.search.case").to_string(),
            cx,
        );
        let regex = Self::toggle_button(
            "search-regex",
            ".*",
            s.regex,
            Toggle::Regex,
            t!("terminal.search.regex").to_string(),
            cx,
        );
        let up = Self::nav_button(
            "search-up",
            IconName::ChevronUp,
            true,
            has_matches,
            t!("terminal.search.up").to_string(),
            cx,
        );
        let down = Self::nav_button(
            "search-down",
            IconName::ChevronDown,
            false,
            has_matches,
            t!("terminal.search.down").to_string(),
            cx,
        );
        let close_tip = t!("terminal.search.close").to_string();
        Some(
            crate::ui::menu::flyout(cx)
                .id("terminal-search")
                .key_context("TerminalSearch")
                .occlude()
                .absolute()
                .top(px(crate::ui::menu::MARGIN))
                .right(px(crate::ui::menu::MARGIN))
                .h_flex()
                .items_center()
                .gap_1()
                .p_1()
                .cursor_default()
                // Clicks here must not start a selection in the terminal.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    let key = &ev.keystroke;
                    match key.key.as_str() {
                        "escape" => this.close_search(window, cx),
                        "f3" => this.search_key(key.modifiers.shift, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .child(
                    div().w(px(220.)).child(
                        Input::new(&s.input)
                            .small()
                            .aria_label(t!("terminal.search.placeholder").to_string())
                            .prefix(Icon::new(IconName::Search).small().text_color(muted)),
                    ),
                )
                .child(
                    div()
                        .min_w(px(72.))
                        .px_1()
                        .text_xs()
                        .text_color(if s.status == Status::Invalid {
                            danger
                        } else {
                            muted
                        })
                        .when_some(status, |d, text| d.child(text)),
                )
                .child(case)
                .child(regex)
                .child(up)
                .child(down)
                .child(
                    Button::new("search-close")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip(close_tip.clone())
                        .accessibility_label(close_tip)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.close_search(window, cx)
                        })),
                )
                .into_any_element(),
        )
    }
}

/// Result of a finished scan.
struct Done {
    /// All matches of a rescan (`keep`); a fresh search delivered them already.
    all: Option<Vec<Match>>,
    capped: bool,
    stale: bool,
    generation: Option<u64>,
    took: Duration,
}
