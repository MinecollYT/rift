//! Server widgets: the sidebar widget area and the status bar under the
//! terminal. [`WidgetHub`] follows the active tab's terminal and polls its
//! session while that session is connected and the window is visible;
//! the two [`WidgetArea`] views draw what it has.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EntityId, EventEmitter, Hsla,
    InteractiveElement as _, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _};
use rust_i18n::t;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::app::Workspace;
use super::icons::RiftIcon;
use super::menu::{ContextMenuExt as _, MenuItem};
use super::sidebar::display_name;
use crate::ssh::ExecError;
use crate::term::view::{SessionChanged, TerminalView};
use crate::widgets::config::{CustomWidget, WidgetKind, WidgetPlace};
use crate::widgets::poller::{self, CustomPoll, PollConfig, PollError, Poller, Update};
use crate::widgets::stats::Stats;

/// Asks the app to open Settings > Widgets.
pub struct CustomizeWidgets;

/// What a command widget last showed.
#[derive(Default, PartialEq)]
struct CustomState {
    text: Option<String>,
    /// The last run failed (the old text stays, greyed).
    error: Option<String>,
}

/// Values of the current session.
#[derive(Default)]
struct Data {
    stats: Option<Stats>,
    /// The last built-in poll failed (the old values stay, greyed).
    error: Option<String>,
    /// The server has no /proc.
    unsupported: bool,
    /// Built-in polls answered so far (with values or an error).
    reads: u32,
    custom: HashMap<Uuid, CustomState>,
}

struct Running {
    config: PollConfig,
    _poller: Poller,
    _task: Task<()>,
}

pub struct WidgetHub {
    workspace: Entity<Workspace>,
    terminal: Option<(EntityId, WeakEntity<TerminalView>, Subscription)>,
    /// The active terminal is connected.
    live: bool,
    /// Name of the active terminal's connection.
    host: String,
    /// The window is shown (not minimized).
    visible: bool,
    running: Option<Running>,
    data: Data,
    _subs: Vec<Subscription>,
}

impl EventEmitter<CustomizeWidgets> for WidgetHub {}

impl WidgetHub {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        let subs = vec![
            // Settings or command widgets changed.
            cx.observe(&workspace, |this, _, cx| this.sync(false, cx)),
            window.observe_window_visibility(move |vis, _, cx| {
                this.update(cx, |hub, cx| {
                    if hub.visible != vis.is_visible() {
                        hub.visible = vis.is_visible();
                        hub.sync(false, cx);
                    }
                })
                .ok();
            }),
        ];
        Self {
            workspace,
            terminal: None,
            live: false,
            host: String::new(),
            visible: window.is_visible(),
            running: None,
            data: Data::default(),
            _subs: subs,
        }
    }

    /// Follows the terminal of the active tab's focused pane (`None`: no
    /// terminal there).
    pub fn set_terminal(&mut self, term: Option<Entity<TerminalView>>, cx: &mut Context<Self>) {
        if self.terminal.as_ref().map(|(id, ..)| *id) == term.as_ref().map(Entity::entity_id) {
            return;
        }
        self.terminal = term.map(|t| {
            let sub = cx.subscribe(&t, |this, _, _: &SessionChanged, cx| {
                this.data = Data::default();
                this.sync(true, cx);
            });
            (t.entity_id(), t.downgrade(), sub)
        });
        self.data = Data::default();
        self.sync(true, cx);
        cx.notify();
    }

    /// What the settings and command widgets ask to poll.
    fn wanted(&self, cx: &App) -> PollConfig {
        let ws = self.workspace.read(cx);
        let w = &ws.config.settings.widgets;
        PollConfig {
            builtin: w.polls(),
            custom: ws
                .profile
                .custom_widgets
                .iter()
                .filter(|c| c.active())
                .map(|c| CustomPoll {
                    id: c.id,
                    command: c.command.clone(),
                    interval: c.interval(),
                    lines: c.line_limit(),
                })
                .collect(),
        }
    }

    /// Starts, restarts (`force`, or a changed config) or stops polling.
    fn sync(&mut self, force: bool, cx: &mut Context<Self>) {
        let term = self.terminal.as_ref().and_then(|(_, t, _)| t.upgrade());
        let session = term
            .as_ref()
            .and_then(|t| t.read(cx).live_session().cloned());
        let live = session.is_some();
        if live != self.live {
            self.live = live;
            if !live {
                self.data = Data::default();
            }
            cx.notify();
        }
        self.host = term
            .as_ref()
            .and_then(|t| {
                t.read(cx)
                    .target()
                    .map(|t| display_name(&t.conn).to_string())
            })
            .unwrap_or_default();
        let cfg = self.wanted(cx);
        let Some(session) = session.filter(|_| self.visible && !cfg.is_empty()) else {
            self.running = None;
            return;
        };
        if !force && self.running.as_ref().is_some_and(|r| r.config == cfg) {
            return;
        }
        self.data
            .custom
            .retain(|id, _| cfg.custom.iter().any(|c| c.id == *id));
        if cfg.builtin.is_empty() {
            self.data.stats = None;
            self.data.error = None;
            self.data.unsupported = false;
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        let poller = poller::start(&session, &cfg, tx);
        let task = cx.spawn(async move |this, cx| {
            while let Some(update) = rx.recv().await {
                if this.update(cx, |hub, cx| hub.apply(update, cx)).is_err() {
                    break;
                }
            }
        });
        self.running = Some(Running {
            config: cfg,
            _poller: poller,
            _task: task,
        });
    }

    /// Screenshot tour only: the echo server never answers the reads, so
    /// pretend two came back empty ("—" with its tooltip).
    #[cfg(feature = "audit-tour")]
    pub fn tour_no_data(&mut self, cx: &mut Context<Self>) {
        self.data.reads = 2;
        cx.notify();
    }

    /// Takes a poll result; redraws only when something changed.
    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        let d = &mut self.data;
        if matches!(update, Update::Stats(_)) {
            d.reads = d.reads.saturating_add(1);
        }
        // The first reads also turn "pending" into "no data".
        let first = d.reads <= 2;
        let changed = first
            | match update {
                Update::Stats(Ok(s)) => {
                    let changed = d.stats.as_ref() != Some(&s) || d.error.is_some();
                    d.stats = Some(s);
                    d.error = None;
                    changed
                }
                Update::Stats(Err(e)) => {
                    let text = Some(poll_error_text(&e));
                    let changed = d.error != text;
                    d.error = text;
                    changed
                }
                Update::Unsupported => !std::mem::replace(&mut d.unsupported, true),
                Update::Custom(id, r) => {
                    let state = d.custom.entry(id).or_default();
                    let new = match r {
                        Ok(text) => CustomState {
                            text: Some(text),
                            error: None,
                        },
                        Err(e) => CustomState {
                            text: state.text.clone(),
                            error: Some(exec_error_text(&e)),
                        },
                    };
                    let changed = *state != new;
                    *state = new;
                    changed
                }
            };
        if changed {
            cx.notify();
        }
    }

    /// Widgets shown in `place`: built-ins first, then command widgets.
    fn items(&self, place: WidgetPlace, cx: &App) -> Vec<Item> {
        let ws = self.workspace.read(cx);
        let mut items: Vec<Item> = ws
            .config
            .settings
            .widgets
            .shown(place)
            .map(Item::Builtin)
            .collect();
        items.extend(
            ws.profile
                .custom_widgets
                .iter()
                .filter(|w| w.active() && w.place == place)
                .cloned()
                .map(Item::Custom),
        );
        items
    }

    fn collapsed(&self, cx: &App) -> bool {
        self.workspace
            .read(cx)
            .config
            .settings
            .widgets
            .sidebar_collapsed
    }

    fn toggle_collapsed(&mut self, cx: &mut Context<Self>) {
        self.workspace.update(cx, |ws, cx| {
            let Some(result) =
                ws.edit_settings(|s| s.widgets.sidebar_collapsed = !s.widgets.sidebar_collapsed)
            else {
                return;
            };
            // Read-only config: the state only lasts for this session.
            if let Ok(write) = result {
                cx.background_executor()
                    .spawn(async move {
                        if let Err(e) = write.run() {
                            eprintln!("could not save config.toml: {e}");
                        }
                    })
                    .detach();
            }
            cx.notify();
        });
    }
}

#[derive(Clone)]
enum Item {
    Builtin(WidgetKind),
    Custom(CustomWidget),
}

fn exec_error_text(e: &ExecError) -> String {
    match e {
        ExecError::NotConnected => t!("widgets.err.not_connected").to_string(),
        ExecError::Refused => t!("widgets.err.refused").to_string(),
        ExecError::Timeout => t!("widgets.err.timeout").to_string(),
        ExecError::Exit(code, line) if line.is_empty() => {
            t!("widgets.err.exit", code = code).to_string()
        }
        ExecError::Exit(code, line) => {
            format!("{}: {line}", t!("widgets.err.exit", code = code))
        }
    }
}

fn poll_error_text(e: &PollError) -> String {
    match e {
        PollError::Exec(e) => exec_error_text(e),
        PollError::Garbled => t!("widgets.err.garbled").to_string(),
    }
}

// ---- number formatting ----

/// `v` with one decimal below 10, none above, in the UI language.
fn decimal(v: f64, sep: &str) -> String {
    let s = if v < 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    };
    s.replace('.', sep)
}

const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];

/// Unit index and divisor that fit `bytes`.
fn unit_for(bytes: f64) -> (usize, f64) {
    let mut ix = 0;
    let mut div = 1.0;
    // From 1000 on the next unit ("1.0 GiB", not "1023 MiB").
    while bytes / div >= 1000.0 && ix < UNITS.len() - 1 {
        div *= 1024.0;
        ix += 1;
    }
    (ix, div)
}

fn fmt_bytes(bytes: f64, sep: &str) -> String {
    let (ix, div) = unit_for(bytes);
    if ix == 0 {
        format!("{bytes:.0} B")
    } else {
        format!("{} {}", decimal(bytes / div, sep), UNITS[ix])
    }
}

/// "1.2 / 3.8 GiB", both in the unit of `total` (KiB values).
fn fmt_pair(used_kib: u64, total_kib: u64, sep: &str) -> String {
    let (used, total) = (used_kib as f64 * 1024.0, total_kib as f64 * 1024.0);
    let (ix, div) = unit_for(total);
    format!(
        "{} / {} {}",
        decimal(used / div, sep),
        decimal(total / div, sep),
        UNITS[ix]
    )
}

fn fmt_uptime(secs: u64) -> String {
    let (days, hours, minutes) = (secs / 86_400, secs % 86_400 / 3_600, secs % 3_600 / 60);
    if days > 0 {
        t!("widgets.uptime_days", days = days, hours = hours).to_string()
    } else {
        t!("widgets.uptime_hours", hours = hours, minutes = minutes).to_string()
    }
}

fn sep() -> String {
    crate::i18n::decimal_sep().to_string()
}

fn percent(v: f32) -> String {
    format!("{v:.0} %")
}

fn share(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64) as f32
    }
}

/// Name of a built-in widget.
pub fn kind_label(kind: WidgetKind) -> String {
    t!(match kind {
        WidgetKind::Cpu => "widgets.kind.cpu",
        WidgetKind::Memory => "widgets.kind.memory",
        WidgetKind::Disks => "widgets.kind.disks",
        WidgetKind::Load => "widgets.kind.load",
        WidgetKind::Network => "widgets.kind.network",
        WidgetKind::Uptime => "widgets.kind.uptime",
        WidgetKind::Os => "widgets.kind.os",
    })
    .to_string()
}

pub fn kind_icon(kind: WidgetKind) -> Icon {
    match kind {
        WidgetKind::Cpu => Icon::new(RiftIcon::Cpu),
        WidgetKind::Memory => Icon::new(RiftIcon::MemoryStick),
        WidgetKind::Disks => Icon::new(IconName::HardDrive),
        WidgetKind::Load => Icon::new(RiftIcon::Gauge),
        WidgetKind::Network => Icon::new(IconName::Network),
        WidgetKind::Uptime => Icon::new(RiftIcon::Clock),
        WidgetKind::Os => Icon::new(RiftIcon::Monitor),
    }
}

// ---- views ----

/// One place widgets are drawn in.
pub struct WidgetArea {
    hub: Entity<WidgetHub>,
    place: WidgetPlace,
    _sub: Subscription,
}

impl WidgetArea {
    pub fn new(hub: Entity<WidgetHub>, place: WidgetPlace, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&hub, |_, _, cx| cx.notify());
        Self {
            hub,
            place,
            _sub: sub,
        }
    }
}

/// Colors for the widget content.
#[derive(Clone, Copy)]
struct Ink {
    fg: Hsla,
    muted: Hsla,
    accent: Hsla,
    track: Hsla,
    warn: Hsla,
}

impl Ink {
    fn of(cx: &App, stale: bool) -> Self {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        Self {
            // Stale values (last poll failed) are drawn grey.
            fg: if stale { muted } else { theme.foreground },
            muted,
            accent: if stale { muted } else { theme.primary },
            track: muted.opacity(0.2),
            warn: if stale { muted } else { theme.danger },
        }
    }
}

impl Render for WidgetArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = self.hub.read(cx);
        if !hub.live {
            return div().into_any_element();
        }
        let items = hub.items(self.place, cx);
        if items.is_empty() {
            return div().into_any_element();
        }
        let menu_hub = self.hub.downgrade();
        let menu = move |menu: super::menu::Menu, _: &mut Window, _: &mut App| {
            let hub = menu_hub.clone();
            menu.item(
                MenuItem::new(t!("widgets.customize").to_string())
                    .icon(IconName::Settings)
                    .on_click(move |_, cx| {
                        hub.update(cx, |_, cx| cx.emit(CustomizeWidgets)).ok();
                    }),
            )
        };
        match self.place {
            WidgetPlace::Sidebar => self.render_sidebar(items, cx).context_menu(menu),
            WidgetPlace::StatusBar => self.render_bar(items, cx).context_menu(menu),
        }
        .into_any_element()
    }
}

impl WidgetArea {
    fn render_sidebar(
        &self,
        items: Vec<Item>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let hub = self.hub.read(cx);
        let surf = super::style::surfaces(cx);
        let muted = cx.theme().muted_foreground;
        let collapsed = hub.collapsed(cx);
        let toggle_label = if collapsed {
            t!("widgets.expand")
        } else {
            t!("widgets.collapse")
        }
        .to_string();
        let header = div()
            .h_flex()
            .h(px(28.))
            .pl_1()
            .pr_2()
            .gap_1()
            .child(
                Button::new("widgets-collapse")
                    .ghost()
                    .xsmall()
                    .icon(if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .tooltip(toggle_label.clone())
                    .accessibility_label(toggle_label)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.hub.update(cx, |hub, cx| hub.toggle_collapsed(cx))
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .font_semibold()
                    .child(t!("widgets.title").to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(hub.host.clone()),
            );
        let body = (!collapsed).then(|| {
            div()
                .id("widgets-sidebar-body")
                .v_flex()
                .max_h(px(360.))
                .overflow_y_scroll()
                .px_2()
                .pb_2()
                .gap_2()
                .children(
                    items
                        .iter()
                        .enumerate()
                        .map(|(ix, item)| sidebar_item(hub, item, ix, cx)),
                )
        });
        div()
            .id("widgets-sidebar")
            .flex_none()
            .mx_2()
            .mb_1()
            .v_flex()
            .rounded_lg()
            .border_1()
            .border_color(surf.card_border)
            .bg(surf.card)
            .child(header)
            .children(body)
    }

    fn render_bar(&self, items: Vec<Item>, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let hub = self.hub.read(cx);
        div()
            .id("widgets-status-bar")
            .flex_none()
            .h(px(24.))
            .mr_2()
            .mb_2()
            .mt(px(-4.))
            .px_3()
            .h_flex()
            .gap_4()
            .overflow_hidden()
            .text_xs()
            .children(
                items
                    .iter()
                    .enumerate()
                    .map(|(ix, item)| bar_item(hub, item, ix, cx)),
            )
    }
}

/// Wraps a widget with the error tooltip when its last poll failed.
fn with_error(el: gpui::Stateful<gpui::Div>, error: Option<&String>) -> gpui::Stateful<gpui::Div> {
    match error {
        Some(e) => {
            let text = SharedString::from(e.clone());
            el.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        }
        None => el,
    }
}

/// Label left, value right, on one line.
fn line(label: impl Into<SharedString>, value: impl Into<SharedString>, ink: Ink) -> gpui::Div {
    div()
        .h_flex()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(ink.muted)
                .child(label.into()),
        )
        .child(div().flex_none().text_color(ink.fg).child(value.into()))
}

/// Thin usage bar, red from 90 %.
fn meter(frac: f32, ink: Ink) -> gpui::Div {
    let frac = frac.clamp(0.0, 1.0);
    div().h(px(4.)).w_full().rounded_full().bg(ink.track).child(
        div()
            .h_full()
            .w(relative(frac))
            .rounded_full()
            .bg(if frac >= 0.9 { ink.warn } else { ink.accent }),
    )
}

/// Bars of the recent CPU values, newest right.
fn sparkline(history: &[f32], ink: Ink) -> gpui::Div {
    const H: f32 = 18.;
    div()
        .h(px(H))
        .w_full()
        .h_flex()
        .items_end()
        .justify_end()
        .gap(px(1.))
        .children(history.iter().map(|v| {
            div()
                .w(px(3.))
                .h(px((v.clamp(0.0, 100.0) / 100.0 * H).max(1.)))
                .bg(ink.accent.opacity(0.7))
        }))
}

const PENDING: &str = "\u{2026}";
/// Shown once the server answered (or failed) without this value.
const NO_DATA: &str = "\u{2014}";

impl WidgetHub {
    /// Placeholder for a missing value: "…" while the first reads are on
    /// their way (CPU and network need two), "—" after that or an error.
    fn gap(&self) -> &'static str {
        if self.data.reads >= 2 || self.data.error.is_some() {
            NO_DATA
        } else {
            PENDING
        }
    }

    /// `kind` shows "—" without an error to explain it: gets a tooltip.
    fn no_data(&self, kind: WidgetKind) -> bool {
        if self.data.unsupported || self.data.error.is_some() || self.gap() != NO_DATA {
            return false;
        }
        let Some(s) = self.data.stats.as_ref() else {
            return true;
        };
        match kind {
            WidgetKind::Cpu => s.cpu.is_none(),
            WidgetKind::Memory => s.mem.is_none(),
            WidgetKind::Disks => s.disks.is_empty(),
            WidgetKind::Load => s.load.is_none(),
            WidgetKind::Network => s.net.is_empty(),
            WidgetKind::Uptime => s.uptime_secs.is_none(),
            WidgetKind::Os => s.os.is_none(),
        }
    }
}

/// Tooltip for a widget that got nothing from the server.
fn with_no_data(el: gpui::Stateful<gpui::Div>, on: bool) -> gpui::Stateful<gpui::Div> {
    if !on {
        return el;
    }
    el.tooltip(|window, cx| Tooltip::new(t!("widgets.no_data").to_string()).build(window, cx))
}

fn sidebar_item(hub: &WidgetHub, item: &Item, ix: usize, cx: &App) -> AnyElement {
    let sep = sep();
    let base = div().id(("widget", ix)).v_flex().gap_1().text_xs();
    match item {
        Item::Custom(w) => {
            let state = hub.data.custom.get(&w.id);
            let error = state.and_then(|s| s.error.as_ref());
            let ink = Ink::of(cx, error.is_some());
            let text = state.and_then(|s| s.text.clone());
            let mono = cx.theme().mono_font_family.clone();
            with_error(base, error)
                .child(
                    div()
                        .truncate()
                        .text_color(ink.muted)
                        .child(w.title.clone()),
                )
                .child(
                    div()
                        .v_flex()
                        .font_family(mono)
                        .text_color(ink.fg)
                        .children(
                            text.unwrap_or_else(|| {
                                if error.is_some() { NO_DATA } else { PENDING }.into()
                            })
                            .lines()
                            .map(|l| div().truncate().child(l.to_string()))
                            .collect::<Vec<_>>(),
                        ),
                )
                .into_any_element()
        }
        Item::Builtin(kind) => {
            let ink = Ink::of(cx, hub.data.error.is_some());
            let base = with_no_data(
                with_error(base, hub.data.error.as_ref()),
                hub.no_data(*kind),
            );
            let gap = hub.gap();
            if hub.data.unsupported {
                return base
                    .child(line(
                        kind_label(*kind),
                        t!("widgets.unsupported").to_string(),
                        ink,
                    ))
                    .into_any_element();
            }
            let Some(s) = hub.data.stats.as_ref() else {
                return base
                    .child(line(kind_label(*kind), gap, ink))
                    .into_any_element();
            };
            match kind {
                WidgetKind::Cpu => base
                    .child(line(
                        kind_label(*kind),
                        s.cpu.map(percent).unwrap_or(gap.into()),
                        ink,
                    ))
                    .when(!s.cpu_history.is_empty(), |d| {
                        d.child(sparkline(&s.cpu_history, ink))
                    }),
                WidgetKind::Memory => match s.mem {
                    Some(m) => base
                        .child(line(
                            kind_label(*kind),
                            fmt_pair(m.used(), m.total, &sep),
                            ink,
                        ))
                        .child(meter(share(m.used(), m.total), ink))
                        .when(m.swap_total > 0, |d| {
                            d.child(line(
                                t!("widgets.swap").to_string(),
                                fmt_pair(m.swap_used(), m.swap_total, &sep),
                                ink,
                            ))
                            .child(meter(share(m.swap_used(), m.swap_total), ink))
                        }),
                    None => base.child(line(kind_label(*kind), gap, ink)),
                },
                WidgetKind::Disks => {
                    if s.disks.is_empty() {
                        base.child(line(kind_label(*kind), gap, ink))
                    } else {
                        base.children(s.disks.iter().map(|d| {
                            div()
                                .v_flex()
                                .gap_1()
                                .child(line(d.mount.clone(), fmt_pair(d.used, d.total, &sep), ink))
                                .child(meter(share(d.used, d.total), ink))
                        }))
                    }
                }
                WidgetKind::Load => base.child(line(
                    kind_label(*kind),
                    s.load
                        .map(|l| {
                            l.iter()
                                .map(|v| format!("{v:.2}").replace('.', &sep))
                                .collect::<Vec<_>>()
                                .join("  ")
                        })
                        .unwrap_or(gap.into()),
                    ink,
                )),
                WidgetKind::Network => {
                    if s.net.is_empty() {
                        base.child(line(kind_label(*kind), gap, ink))
                    } else {
                        base.children(
                            s.net
                                .iter()
                                .map(|n| line(n.name.clone(), net_text(n.rate, &sep), ink)),
                        )
                    }
                }
                WidgetKind::Uptime => base.child(line(
                    kind_label(*kind),
                    s.uptime_secs.map(fmt_uptime).unwrap_or(gap.into()),
                    ink,
                )),
                WidgetKind::Os => base
                    .child(
                        div()
                            .truncate()
                            .text_color(ink.fg)
                            .child(s.os.clone().unwrap_or(gap.into())),
                    )
                    .when_some(s.kernel.clone(), |d, k| {
                        d.child(div().truncate().text_color(ink.muted).child(k))
                    }),
            }
            .into_any_element()
        }
    }
}

fn net_text(rate: Option<(f64, f64)>, sep: &str) -> String {
    match rate {
        Some((rx, tx)) => format!(
            "\u{2193} {}/s  \u{2191} {}/s",
            fmt_bytes(rx, sep),
            fmt_bytes(tx, sep)
        ),
        None => PENDING.into(),
    }
}

fn bar_item(hub: &WidgetHub, item: &Item, ix: usize, cx: &App) -> AnyElement {
    let sep = sep();
    let base = div().id(("bar-widget", ix)).flex_none().h_flex().gap_1();
    let pair = |label: String, value: String, ink: Ink| {
        [
            div().text_color(ink.muted).child(label),
            div().text_color(ink.fg).child(value),
        ]
    };
    match item {
        Item::Custom(w) => {
            let state = hub.data.custom.get(&w.id);
            let error = state.and_then(|s| s.error.as_ref());
            let ink = Ink::of(cx, error.is_some());
            let first = state
                .and_then(|s| s.text.as_deref())
                .map(|t| t.lines().next().unwrap_or("").to_string())
                .unwrap_or(if error.is_some() { NO_DATA } else { PENDING }.into());
            with_error(base, error)
                .max_w(px(320.))
                .children(pair(w.title.clone(), first, ink))
                .into_any_element()
        }
        Item::Builtin(kind) => {
            let ink = Ink::of(cx, hub.data.error.is_some());
            let base = with_no_data(
                with_error(base, hub.data.error.as_ref()),
                hub.no_data(*kind),
            );
            let gap = hub.gap();
            let label = kind_label(*kind);
            let value = match hub.data.stats.as_ref() {
                _ if hub.data.unsupported => t!("widgets.unsupported").to_string(),
                None => gap.into(),
                Some(s) => match kind {
                    WidgetKind::Cpu => s.cpu.map(percent).unwrap_or(gap.into()),
                    WidgetKind::Memory => s
                        .mem
                        .map(|m| fmt_pair(m.used(), m.total, &sep))
                        .unwrap_or(gap.into()),
                    WidgetKind::Disks => s
                        .disks
                        .iter()
                        .map(|d| format!("{} {}", d.mount, percent(share(d.used, d.total) * 100.)))
                        .collect::<Vec<_>>()
                        .join("  "),
                    WidgetKind::Load => s
                        .load
                        .map(|l| format!("{:.2}", l[0]).replace('.', &sep))
                        .unwrap_or(gap.into()),
                    WidgetKind::Network => s
                        .net
                        .iter()
                        .take(2)
                        .map(|n| format!("{} {}", n.name, net_text(n.rate, &sep)))
                        .collect::<Vec<_>>()
                        .join("  "),
                    WidgetKind::Uptime => s.uptime_secs.map(fmt_uptime).unwrap_or(gap.into()),
                    WidgetKind::Os => s.os.clone().unwrap_or(gap.into()),
                },
            };
            base.children(pair(label, value, ink)).into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_formats() {
        assert_eq!(fmt_bytes(512.0, "."), "512 B");
        assert_eq!(fmt_pair(2_252, 1_048_572, ","), "0,0 / 1,0 GiB");
        assert_eq!(fmt_bytes(1536.0, "."), "1.5 KiB");
        assert_eq!(fmt_bytes(50.0 * 1024.0 * 1024.0, ","), "50 MiB");
        assert_eq!(fmt_pair(1_258_291, 4_026_120, "."), "1.2 / 3.8 GiB");
        assert_eq!(fmt_pair(0, 0, "."), "0.0 / 0.0 B");
        assert_eq!(decimal(2.26, ","), "2,3");
    }

    #[test]
    fn share_of_nothing_is_zero() {
        assert_eq!(share(5, 0), 0.0);
        assert_eq!(share(1, 4), 0.25);
    }
}
