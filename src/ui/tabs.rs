//! The tab bar and the pane area below it.
//!
//! A tab is a layout of panes ([`PaneNode`]), and every pane hosts a view of
//! its own (SSH or local terminal, RDP desktop, file panel, tools, settings)
//! with its own title and icon. Any kind can therefore sit next to any other.
//! Panes and tabs are moved by drag and drop (docking), from menus or from the
//! palette; their views move with them and nothing reconnects.
//!
//! [`TabsView`] keeps the tabs (layout and focus, plain data) apart from the
//! panes' content (`panes`, looked up by [`PaneId`]), so that moving a pane
//! only changes ids in a tree. It does not know what the views do. Moving
//! something to another window is asked for with [`TabsEvent::TearOff`] and
//! done in `tab_window`.
//!
//! How a drag runs: the first move event is noted in `drag`, which makes every
//! pane draw its drop overlay. The pane under the cursor keeps `drop_target` up
//! to date. The release ends in a drop handler (tab, bar or pane), in
//! [`TabsView::released_outside`] if it happens outside the window, or nowhere.

use std::collections::HashMap;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Bounds, ClickEvent, Context, DragMoveEvent, Entity,
    EventEmitter, FocusHandle, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, SharedString, Size,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
    relative, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _};
use rust_i18n::t;

use super::icons::RiftIcon;
use super::menu::{ContextMenuExt as _, Menu, MenuItem};
use super::panes::{Axis, CloseResult, Direction, DropZone, PaneId, PaneNode, drop_zone};
use crate::keymap::cmd;
use crate::model::TagColor;
use crate::term::view::TerminalView;

/// How far a resize shortcut moves the divider per press, as a share of the
/// split.
const RESIZE_STEP: f32 = 0.05;
/// Width of the grab area of a split divider.
const DIVIDER_GRAB: f32 = 6.;
/// Height of the header of a pane in a tab with more than one pane.
const PANE_HEADER_H: f32 = 26.;
/// Distance from the left edge of the tab area to a point that lies on the
/// first tab. A torn-off window opens with this point under the cursor.
const FIRST_TAB_GRAB_X: f32 = 60.;

/// Payload of a divider drag: the split at `path` in tab `tab` (see
/// [`PaneNode::set_ratio`] for paths).
struct DividerDrag {
    tab: usize,
    path: Vec<bool>,
}

/// Drags need a view to draw under the cursor; a divider drag draws nothing.
struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Payload of a tab drag: tab `ix` of the tab bar it started in.
struct TabDrag {
    ix: usize,
}

/// Payload of a pane drag (started on the pane's header).
struct PaneDrag {
    pane: PaneId,
}

/// What follows the cursor while a tab or pane is dragged: its title.
struct TabGhost(SharedString);

impl Render for TabGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surf = super::style::surfaces(cx);
        div()
            .h(px(super::style::BAR_CONTROL_H))
            .max_w(px(220.))
            .px_2p5()
            .flex()
            .items_center()
            .rounded_lg()
            .border_1()
            .border_color(surf.layer_border)
            .bg(cx.theme().popover)
            // Drawn outside the window's root, which sets the font.
            .font_family(cx.theme().font_family.clone())
            .text_sm()
            .text_color(cx.theme().foreground)
            .truncate()
            .child(self.0.clone())
    }
}

/// Whether a drag released at `pos` (window coordinates) ended outside the
/// window of size `viewport`: the dragged tab or pane is torn off.
pub fn outside_window(viewport: Size<Pixels>, pos: Point<Pixels>) -> bool {
    pos.x < px(0.) || pos.y < px(0.) || pos.x > viewport.width || pos.y > viewport.height
}

/// The active index after removing tab `removed`; `len` is the number of tabs
/// left. If the active tab itself was removed, the one after it becomes active,
/// or the last one.
fn active_after_remove(active: usize, removed: usize, len: usize) -> usize {
    if active > removed || active >= len {
        active.saturating_sub(1)
    } else {
        active
    }
}

/// The index of the tab that was at `at` after moving tab `from` to `to`.
fn index_after_move(at: usize, from: usize, to: usize) -> usize {
    if at == from {
        to
    } else if from < at && at <= to {
        at - 1
    } else if to <= at && at < from {
        at + 1
    } else {
        at
    }
}

/// Where a dragged tab was released.
#[derive(Clone, Copy, Debug)]
pub struct DropAt {
    /// Screen position of the release.
    pub screen: Point<Pixels>,
    /// Where the cursor should land in a new window (window coordinates):
    /// on its first tab.
    pub grab: Point<Pixels>,
}

/// What leaves the tab bar for another window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detach {
    /// Tab `ix` with all its panes.
    Tab(usize),
    /// One pane, as a tab of its own.
    Pane(PaneId),
}

/// Asks the window to move a tab or pane elsewhere (handled by the window
/// root).
pub enum TabsEvent {
    /// Move `what` out: to the Rift window under the drop, or into a new
    /// window there. `None`: a new window next to this one (menus, palette).
    TearOff { what: Detach, at: Option<DropAt> },
}

/// What a pane shows; picks its icon and what it may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneKind {
    /// SSH or local shell terminal.
    Terminal,
    /// A remote desktop (`RdpView`).
    Rdp,
    /// SFTP or FTP/FTPS file panel.
    Files,
    Tools,
    Settings,
}

impl PaneKind {
    pub fn icon(self) -> Icon {
        match self {
            PaneKind::Terminal => Icon::new(IconName::SquareTerminal),
            PaneKind::Rdp => Icon::new(RiftIcon::Monitor),
            PaneKind::Files => Icon::new(IconName::Folder),
            PaneKind::Tools => super::conn_icons::connection_icon(Some("wrench")),
            PaneKind::Settings => Icon::new(IconName::Settings),
        }
    }

    /// Sessions, drawn on the terminal surface.
    pub fn is_session(self) -> bool {
        matches!(self, PaneKind::Terminal | PaneKind::Rdp)
    }

    /// Whether the view can move to another window: terminals and desktops
    /// re-bind there (`move_to_window`). The others hold window-bound state
    /// (inputs, running transfers) and stay in their window.
    pub fn crosses_windows(self) -> bool {
        self.is_session()
    }
}

/// Title, kind and look of one pane. A tab shows those of its focused pane (see
/// [`TabsView::tab_meta`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PaneMeta {
    pub title: String,
    pub kind: PaneKind,
    /// Color tag of the connection, drawn on the icon.
    pub color: Option<TagColor>,
    /// Connection icon id (`conn_icons`); `None` shows the kind's icon.
    pub icon: Option<String>,
}

impl PaneMeta {
    pub fn new(title: impl Into<String>, kind: PaneKind) -> Self {
        Self {
            title: title.into(),
            kind,
            color: None,
            icon: None,
        }
    }

    /// Sets color tag and connection icon.
    pub fn look(mut self, color: Option<TagColor>, icon: Option<String>) -> Self {
        self.color = color;
        self.icon = icon;
        self
    }

    /// The pane's icon in its tag color.
    fn icon_element(&self) -> Icon {
        let icon = self
            .icon
            .as_deref()
            .and_then(super::conn_icons::find)
            .map_or_else(|| self.kind.icon(), |i| i.icon());
        match self.color {
            Some(c) => icon.text_color(tag_color(c)),
            None => icon,
        }
    }
}

/// A view to put into a pane, with its meta and the focus target that takes
/// the keys when the pane is focused (`None`: the tab bar keeps them).
pub struct PaneContent {
    pub meta: PaneMeta,
    pub view: AnyView,
    pub focus: Option<FocusHandle>,
}

/// Where new content opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A new tab.
    Tab,
    /// Next to the focused pane of the active tab (a new tab if none is
    /// open). `Horizontal`: right, `Vertical`: below.
    Split(Axis),
}

/// The content of one pane. `view` is `None` for an empty placeholder, see
/// [`PaneContent`] for `focus`.
struct Slot {
    meta: PaneMeta,
    view: Option<AnyView>,
    focus: Option<FocusHandle>,
}

/// One tab: a layout of panes without their content. Plain data, so its logic
/// can be tested without a window.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub root: PaneNode,
    /// The pane that gets the keys while the tab is active. Always part of
    /// `root`.
    pub focused: PaneId,
    /// Pane shown alone (maximized) inside the tab.
    pub zoomed: Option<PaneId>,
}

impl Tab {
    fn new(root: PaneNode, focused: PaneId) -> Self {
        Self {
            root,
            focused,
            zoomed: None,
        }
    }

    /// The maximized pane, if it is still part of a split layout.
    pub fn zoomed_pane(&self) -> Option<PaneId> {
        self.zoomed
            .filter(|p| self.root.contains(*p) && self.root.pane_count() > 1)
    }

    /// Removes `pane`; if it had the focus, a neighbour gets it (like in
    /// Windows Terminal). True if the tab is empty now.
    fn remove(&mut self, pane: PaneId) -> bool {
        if !self.root.contains(pane) {
            return false;
        }
        // Found before the pane is removed, afterwards it has no neighbours.
        let next = if self.focused == pane {
            [
                Direction::Left,
                Direction::Up,
                Direction::Right,
                Direction::Down,
            ]
            .into_iter()
            .find_map(|d| self.root.neighbor(pane, d))
        } else {
            Some(self.focused)
        };
        if self.zoomed == Some(pane) {
            self.zoomed = None;
        }
        match self.root.close(pane) {
            CloseResult::Empty => true,
            CloseResult::Remaining(root) => {
                self.focused = next
                    .filter(|p| root.contains(*p))
                    .or_else(|| root.leaves().first().copied())
                    .unwrap_or(pane);
                false
            }
        }
    }

    /// Docks `node` at `zone` of pane `at` and focuses `focus`, a pane in
    /// `node`. Ends a zoom, otherwise the new pane would be hidden. False if
    /// `at` is not in this tab.
    fn dock(&mut self, node: PaneNode, at: PaneId, zone: DropZone, focus: PaneId) -> bool {
        if !self.root.dock(at, node, zone) {
            return false;
        }
        self.zoomed = None;
        self.focused = focus;
        true
    }

    /// Exchanges the focused pane with its neighbour in `dir`; the focus
    /// stays on the moved content.
    fn swap(&mut self, dir: Direction) -> bool {
        let Some(other) = self.root.neighbor(self.focused, dir) else {
            return false;
        };
        self.zoomed = None;
        self.root.swap(self.focused, other)
    }

    /// Maximizes the focused pane, or restores the layout. False with only
    /// one pane (nothing to maximize).
    fn toggle_zoom(&mut self) -> bool {
        if self.zoomed_pane().is_some() {
            self.zoomed = None;
            return true;
        }
        if self.root.pane_count() < 2 {
            return false;
        }
        self.zoomed = Some(self.focused);
        true
    }

    /// Moves the focus to the neighbouring pane; ends a zoom.
    fn focus_dir(&mut self, dir: Direction) -> bool {
        let Some(pane) = self.root.neighbor(self.focused, dir) else {
            return false;
        };
        self.zoomed = None;
        self.focused = pane;
        true
    }
}

/// A tab taken out of its tab bar with the views of its panes, ready to be
/// inserted into another one (the views and their sessions live on).
pub struct DetachedTab {
    tab: Tab,
    slots: Vec<(PaneId, Slot)>,
}

impl DetachedTab {
    /// Views of the tab's panes.
    pub fn views(&self) -> impl Iterator<Item = &AnyView> {
        self.slots.iter().filter_map(|(_, s)| s.view.as_ref())
    }
}

/// Stable element id of the split at `path`: one bit per step, with a leading 1
/// so that paths of different length never get the same id.
fn path_id(path: &[bool]) -> u64 {
    path.iter()
        .fold(1u64, |v, &b| v.wrapping_shl(1) | u64::from(b))
}

/// Builds the local shell dropdown next to the "+" button.
pub type LocalMenu =
    std::rc::Rc<dyn Fn(super::menu::Menu, &mut Window, &mut gpui::App) -> super::menu::Menu>;

/// What is being dragged inside this window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragSrc {
    Tab(usize),
    Pane(PaneId),
}

/// The tab bar and pane area of one window.
pub struct TabsView {
    /// Local shell list of the "+" dropdown (set by the window).
    local_menu: Option<LocalMenu>,
    tabs: Vec<Tab>,
    /// Index of the active tab; meaningless while `tabs` is empty.
    active: usize,
    /// Number of the next new pane. Ids are never used twice in a window.
    next_pane: u64,
    /// Content of every pane in every tab.
    panes: HashMap<PaneId, Slot>,
    /// The active pane changed: the next render moves the keyboard focus there.
    /// Most callers have no `Window` at hand, which focusing needs.
    refocus: bool,
    /// Takes the keys while no pane can (no tab open, empty pane).
    focus: FocusHandle,
    /// Tab or pane being dragged, and the bounds of this view at that time. The
    /// bounds say where the first tab is when the drag ends as a tear-off.
    drag: Option<(DragSrc, Bounds<Pixels>)>,
    /// Pane and zone under the dragged tab or pane.
    drop_target: Option<(PaneId, DropZone)>,
}

impl EventEmitter<TabsEvent> for TabsView {}

/// Context menu entry: start or stop the session log of `term`.
fn log_menu(menu: Menu, term: &Entity<TerminalView>, cx: &App) -> Menu {
    let key = if term.read(cx).is_logging() {
        "log.stop"
    } else {
        "log.start"
    };
    let term = term.clone();
    menu.item(
        MenuItem::new(t!(key).to_string())
            .icon(RiftIcon::ScrollText)
            .on_click(move |_, cx| term.update(cx, |v, cx| v.toggle_log(cx))),
    )
}

/// Color of the recording dot: theme danger (darker red in light), at
/// least 3:1 on the window.
fn log_dot_color(cx: &App) -> Hsla {
    super::style::with_contrast(
        cx.theme().danger,
        super::style::window_bg(cx.theme().is_dark()),
        3.,
    )
}

/// Red "recording" dot for a tab or pane whose terminal writes a session
/// log to `file`. `pulse`: fades in and out once a second (static with
/// reduced motion, see `App::reduce_motion`).
fn log_dot(id: gpui::ElementId, file: &std::path::Path, pulse: bool, color: Hsla) -> AnyElement {
    use gpui::{Animation, AnimationExt as _};
    let tip: SharedString = t!("log.indicator", file = file.display())
        .to_string()
        .into();
    let dot = div().size(px(7.)).rounded_full().bg(color);
    let dot = if pulse {
        dot.with_animation(
            id.clone(),
            Animation::new(std::time::Duration::from_secs(1))
                .repeat()
                // A slow pulse needs few frames; keeps the window redraws cheap.
                .with_max_fps(20.),
            // Full at t = 0 (the static frame), dimmest halfway; the dim
            // point stays opaque enough for 3:1.
            |d, t| d.opacity(0.85 + 0.15 * (t * std::f32::consts::TAU).cos()),
        )
        .into_any_element()
    } else {
        dot.into_any_element()
    };
    div()
        .id(id)
        .flex_none()
        .p_0p5()
        .role(gpui::Role::Image)
        .aria_label(tip.clone())
        .tooltip(move |window, cx| crate::ui::menu::tip(tip.clone())(window, cx))
        .child(dot)
        .into_any_element()
}

/// Swatch color of a connection color tag (tab dot, sidebar dot).
pub fn tag_color(c: TagColor) -> Hsla {
    rgb(match c {
        TagColor::Red => 0xef4444,
        TagColor::Orange => 0xf97316,
        TagColor::Yellow => 0xeab308,
        TagColor::Green => 0x22c55e,
        TagColor::Teal => 0x14b8a6,
        TagColor::Blue => 0x3b82f6,
        TagColor::Purple => 0xa855f7,
        TagColor::Pink => 0xec4899,
        TagColor::Gray => 0x6b7280,
    })
    .into()
}

/// Icon button of the tab bar. `label` is its tooltip and the name that screen
/// readers get.
fn bar_button(id: &'static str, icon: impl Into<Icon>, label: String) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .size(px(super::style::BAR_CONTROL_H))
        .icon(icon.into())
        .tooltip(label.clone())
        .accessibility_label(label)
}

impl TabsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            local_menu: None,
            tabs: Vec::new(),
            active: 0,
            next_pane: 1,
            panes: HashMap::new(),
            refocus: false,
            focus: cx.focus_handle(),
            drag: None,
            drop_target: None,
        }
    }

    /// Sets the content of the dropdown next to "+". Without it there is no
    /// dropdown.
    pub fn set_local_menu(&mut self, menu: LocalMenu) {
        self.local_menu = Some(menu);
    }

    /// A new, unused pane id.
    fn alloc_pane(&mut self) -> PaneId {
        let id = PaneId(self.next_pane);
        self.next_pane += 1;
        id
    }

    /// Opens `content` at `place` and focuses it. Returns the new pane. A split
    /// without any open tab becomes a tab.
    pub fn open(&mut self, content: PaneContent, place: Place, cx: &mut Context<Self>) -> PaneId {
        let slot = Slot {
            meta: content.meta,
            view: Some(content.view),
            focus: content.focus,
        };
        let pane = self.alloc_pane();
        self.panes.insert(pane, slot);
        let split = match place {
            Place::Split(axis) => self.tabs.get_mut(self.active).map(|tab| (tab, axis)),
            Place::Tab => None,
        };
        match split {
            Some((tab, axis)) => {
                let at = tab.focused;
                tab.dock(PaneNode::Leaf(pane), at, split_zone(axis), pane);
            }
            None => self.push_tab(Tab::new(PaneNode::Leaf(pane), pane)),
        }
        self.refocus = true;
        cx.notify();
        pane
    }

    /// Appends `tab` and makes it the active one.
    fn push_tab(&mut self, tab: Tab) {
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
    }

    /// Splits the focused pane with an empty placeholder pane, which takes over
    /// the kind of its neighbour.
    pub fn split_empty(&mut self, axis: Axis, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let kind = self
            .panes
            .get(&tab.focused)
            .map_or(PaneKind::Terminal, |s| s.meta.kind);
        let pane = self.alloc_pane();
        self.panes.insert(
            pane,
            Slot {
                meta: PaneMeta::new(t!("tabs.empty_pane").to_string(), kind),
                view: None,
                focus: None,
            },
        );
        let tab = &mut self.tabs[self.active];
        let at = tab.focused;
        tab.dock(PaneNode::Leaf(pane), at, split_zone(axis), pane);
        self.refocus = true;
        cx.notify();
    }

    /// Focus target of the active tab's focused pane (the tab bar itself if
    /// that pane has no view), so shortcuts and typing keep working.
    fn active_focus(&self) -> FocusHandle {
        self.tabs
            .get(self.active)
            .and_then(|tab| self.panes.get(&tab.focused))
            .and_then(|s| s.focus.as_ref())
            .unwrap_or(&self.focus)
            .clone()
    }

    /// Makes tab `ix` the active one and focuses its pane. Ignored if there is
    /// no such tab.
    pub fn activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.tabs.len() {
            self.active = ix;
            self.refocus = true;
            cx.notify();
        }
    }

    /// Closes a whole tab and drops the views of all its panes.
    pub fn close_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        drop(self.take_tab(ix, cx));
    }

    /// Removes tab `ix` from the list and corrects the active index. Its panes
    /// stay in `panes`; the caller takes them out or docks them somewhere.
    fn remove_tab(&mut self, ix: usize) -> Tab {
        let tab = self.tabs.remove(ix);
        self.active = active_after_remove(self.active, ix, self.tabs.len());
        self.refocus = true;
        tab
    }

    /// Removes tab `ix` and hands it out with its views (to move it to
    /// another window).
    pub fn take_tab(&mut self, ix: usize, cx: &mut Context<Self>) -> Option<DetachedTab> {
        if ix >= self.tabs.len() {
            return None;
        }
        let tab = self.remove_tab(ix);
        let slots = self.take_slots(&tab.root);
        cx.notify();
        Some(DetachedTab { tab, slots })
    }

    /// Takes `pane` out of its tab (the tab closes if it was its last pane)
    /// and hands it out as a tab of its own.
    fn take_pane(&mut self, pane: PaneId, cx: &mut Context<Self>) -> Option<DetachedTab> {
        let node = self.detach_pane(pane)?;
        let slots = self.take_slots(&node);
        cx.notify();
        Some(DetachedTab {
            tab: Tab::new(node, pane),
            slots,
        })
    }

    /// Takes the content of all panes of `layout` out of this view.
    fn take_slots(&mut self, layout: &PaneNode) -> Vec<(PaneId, Slot)> {
        layout
            .leaves()
            .into_iter()
            .filter_map(|p| Some((p, self.panes.remove(&p)?)))
            .collect()
    }

    /// Takes `what` out of this tab bar.
    pub fn take(&mut self, what: Detach, cx: &mut Context<Self>) -> Option<DetachedTab> {
        match what {
            Detach::Tab(ix) => self.take_tab(ix, cx),
            Detach::Pane(pane) => self.take_pane(pane, cx),
        }
    }

    /// Removes `pane` from the layout of its tab, which closes if this was its
    /// last pane. Returns the pane as a layout of its own. Its content stays in
    /// `panes`.
    fn detach_pane(&mut self, pane: PaneId) -> Option<PaneNode> {
        let ix = self.tab_of_pane(pane)?;
        if self.tabs[ix].remove(pane) {
            self.remove_tab(ix);
        }
        Some(PaneNode::Leaf(pane))
    }

    /// Appends and activates a tab that was taken out of another tab bar. Its
    /// panes get new ids, since the old ones may be in use here. Layout and
    /// focused pane stay the same.
    pub fn insert_tab(&mut self, detached: DetachedTab, cx: &mut Context<Self>) {
        let DetachedTab { mut tab, slots } = detached;
        let mut ids = HashMap::new();
        tab.root.remap(&mut |old| {
            let new = self.alloc_pane();
            ids.insert(old, new);
            new
        });
        tab.focused = ids.get(&tab.focused).copied().unwrap_or(tab.focused);
        tab.zoomed = tab.zoomed.and_then(|z| ids.get(&z).copied());
        for (pane, slot) in slots {
            if let Some(new) = ids.get(&pane) {
                self.panes.insert(*new, slot);
            }
        }
        self.push_tab(tab);
        self.refocus = true;
        cx.notify();
    }

    /// Whether `what` can move to another window: only if every pane in it
    /// can (see [`PaneKind::crosses_windows`]).
    pub fn can_detach(&self, what: Detach) -> bool {
        let panes = match what {
            Detach::Tab(ix) => match self.tabs.get(ix) {
                Some(t) => t.root.leaves(),
                None => return false,
            },
            Detach::Pane(p) => vec![p],
        };
        panes.iter().all(|p| {
            self.panes
                .get(p)
                .is_some_and(|s| s.view.is_none() || s.meta.kind.crosses_windows())
        })
    }

    /// Asks the window to move `what` to a new window; no-op if it cannot
    /// move.
    pub fn tear_off(&mut self, what: Detach, cx: &mut Context<Self>) {
        if self.can_detach(what) {
            cx.emit(TabsEvent::TearOff { what, at: None });
        }
    }

    /// Moves the active tab to a new window (palette entry).
    pub fn tear_off_active(&mut self, cx: &mut Context<Self>) {
        self.tear_off(Detach::Tab(self.active), cx);
    }

    /// Moves the focused pane to a new window (palette entry).
    pub fn tear_off_focused_pane(&mut self, cx: &mut Context<Self>) {
        if let Some(pane) = self.focused_pane() {
            self.tear_off(Detach::Pane(pane), cx);
        }
    }

    /// Closes the active tab.
    pub fn close_active_tab(&mut self, cx: &mut Context<Self>) {
        self.close_tab(self.active, cx);
    }

    /// Views of all panes in all tabs.
    pub fn views(&self) -> impl Iterator<Item = &AnyView> {
        self.panes.values().filter_map(|s| s.view.as_ref())
    }

    /// Activates the tab whose pane shows `view` and focuses that pane.
    /// False if none does.
    pub fn activate_view(&mut self, view: &AnyView, cx: &mut Context<Self>) -> bool {
        let Some(pane) = self.pane_of_view(view) else {
            return false;
        };
        self.focus_pane_id(pane, cx)
    }

    /// Activates the tab of `pane` and focuses it (a maximized other pane is
    /// restored).
    fn focus_pane_id(&mut self, pane: PaneId, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.tab_of_pane(pane) else {
            return false;
        };
        let tab = &mut self.tabs[ix];
        if tab.zoomed_pane().is_some_and(|z| z != pane) {
            tab.zoomed = None;
        }
        tab.focused = pane;
        self.activate(ix, cx);
        true
    }

    /// Renames the pane that shows `view` (e.g. after a language change).
    pub fn set_view_title(&mut self, view: &AnyView, title: String, cx: &mut Context<Self>) {
        if let Some(pane) = self.pane_of_view(view)
            && let Some(slot) = self.panes.get_mut(&pane)
            && slot.meta.title != title
        {
            slot.meta.title = title;
            cx.notify();
        }
    }

    /// The pane that shows `view`.
    fn pane_of_view(&self, view: &AnyView) -> Option<PaneId> {
        self.panes
            .iter()
            .find(|(_, s)| {
                s.view
                    .as_ref()
                    .is_some_and(|v| v.entity_id() == view.entity_id())
            })
            .map(|(p, _)| *p)
    }

    /// Index of the tab whose layout contains `pane`.
    fn tab_of_pane(&self, pane: PaneId) -> Option<usize> {
        self.tabs.iter().position(|t| t.root.contains(pane))
    }

    /// Meta of the active tab's focused pane (what the title bar shows).
    pub fn active_tab(&self) -> Option<&PaneMeta> {
        self.tab_meta(self.tabs.get(self.active)?)
    }

    /// Title and icon of `tab`: its focused pane's, except that a file
    /// panel next to a terminal (or another pane) does not turn the tab into
    /// a folder tab; the first other pane speaks for it then.
    fn tab_meta(&self, tab: &Tab) -> Option<&PaneMeta> {
        let focused = self.panes.get(&tab.focused).map(|s| &s.meta)?;
        if focused.kind != PaneKind::Files {
            return Some(focused);
        }
        let other = tab
            .root
            .leaves()
            .into_iter()
            .filter_map(|id| self.panes.get(&id).map(|s| &s.meta))
            .find(|m| m.kind != PaneKind::Files);
        Some(other.unwrap_or(focused))
    }

    /// Whether any tab is open.
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Focused pane of the active tab.
    pub fn focused_pane(&self) -> Option<PaneId> {
        self.tabs.get(self.active).map(|t| t.focused)
    }

    /// View in the focused pane of the active tab.
    pub fn focused_view(&self) -> Option<&AnyView> {
        let tab = self.tabs.get(self.active)?;
        self.panes.get(&tab.focused)?.view.as_ref()
    }

    /// Closes the focused pane of the active tab; the last pane closes the tab.
    pub fn close_focused_pane(&mut self, cx: &mut Context<Self>) {
        if let Some(pane) = self.focused_pane() {
            self.close_pane(pane, cx);
        }
    }

    /// Closes `pane` and drops its view; the last pane closes its tab.
    pub fn close_pane(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        if self.detach_pane(pane).is_some() {
            self.panes.remove(&pane);
            self.refocus = true;
            cx.notify();
        }
    }

    /// Activates the tab `step` places to the right (negative: to the left),
    /// starting over at the ends.
    pub fn cycle(&mut self, step: isize, cx: &mut Context<Self>) {
        let n = self.tabs.len() as isize;
        if n > 0 {
            self.activate((self.active as isize + step).rem_euclid(n) as usize, cx);
        }
    }

    /// Moves focus to the neighbouring pane. False if there is none.
    pub fn focus_dir(&mut self, dir: Direction, cx: &mut Context<Self>) -> bool {
        self.change_active_tab(cx, |tab| tab.focus_dir(dir))
    }

    /// Runs `change` on the active tab. If it returns true, the keyboard focus
    /// follows the tab's focused pane. Returns what `change` returned, false
    /// without a tab.
    fn change_active_tab(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Tab) -> bool,
    ) -> bool {
        let changed = self.tabs.get_mut(self.active).is_some_and(change);
        if changed {
            self.refocus = true;
            cx.notify();
        }
        changed
    }

    /// Moves the nearest divider around the focused pane. False if there is
    /// none on that axis or a pane is maximized.
    pub fn resize(&mut self, dir: Direction, cx: &mut Context<Self>) -> bool {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && tab.zoomed_pane().is_none()
            && tab.root.resize(tab.focused, dir, RESIZE_STEP)
        {
            cx.notify();
            return true;
        }
        false
    }

    /// Exchanges the focused pane with its neighbour in `dir`.
    pub fn swap(&mut self, dir: Direction, cx: &mut Context<Self>) -> bool {
        self.change_active_tab(cx, |tab| tab.swap(dir))
    }

    /// Maximizes the focused pane inside its tab, or restores the layout.
    pub fn toggle_zoom(&mut self, cx: &mut Context<Self>) -> bool {
        self.change_active_tab(cx, Tab::toggle_zoom)
    }

    /// Whether the active tab has more than one pane (pane commands apply).
    pub fn active_is_split(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|t| t.root.pane_count() > 1)
    }

    /// Docks pane `src` at `zone` of pane `target` (any tab of this bar).
    pub fn move_pane(
        &mut self,
        src: PaneId,
        target: PaneId,
        zone: DropZone,
        cx: &mut Context<Self>,
    ) {
        if src == target || self.tab_of_pane(target).is_none() {
            return;
        }
        let Some(node) = self.detach_pane(src) else {
            return;
        };
        self.dock_node(node, target, zone, src, cx);
    }

    /// Docks every pane of tab `ix` at `zone` of pane `target` in another tab.
    pub fn move_tab_into(
        &mut self,
        ix: usize,
        target: PaneId,
        zone: DropZone,
        cx: &mut Context<Self>,
    ) {
        if ix >= self.tabs.len() || self.tabs[ix].root.contains(target) {
            return;
        }
        if self.tab_of_pane(target).is_none() {
            return;
        }
        let tab = self.remove_tab(ix);
        self.dock_node(tab.root, target, zone, tab.focused, cx);
    }

    /// Puts `node` (detached from this bar) at `zone` of `target`, focuses
    /// `focus` and activates that tab.
    fn dock_node(
        &mut self,
        node: PaneNode,
        target: PaneId,
        zone: DropZone,
        focus: PaneId,
        cx: &mut Context<Self>,
    ) {
        match self.tab_of_pane(target) {
            Some(ix) => {
                self.tabs[ix].dock(node, target, zone, focus);
                self.active = ix;
            }
            // The callers have checked this, so it should not happen. If it
            // does, the panes live on in a tab of their own and no session is
            // lost.
            None => self.push_tab(Tab::new(node, focus)),
        }
        self.refocus = true;
        cx.notify();
    }

    /// Makes `pane` a tab of its own (appended).
    pub fn pane_to_new_tab(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let Some(ix) = self.tab_of_pane(pane) else {
            return;
        };
        if self.tabs[ix].root.pane_count() == 1 {
            // Already alone: move its tab to the end.
            self.reorder(ix, self.tabs.len() - 1, cx);
            return;
        }
        if let Some(node) = self.detach_pane(pane) {
            self.push_tab(Tab::new(node, pane));
            self.refocus = true;
            cx.notify();
        }
    }

    /// Makes the focused pane a tab of its own (palette entry).
    pub fn focused_pane_to_new_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(pane) = self.focused_pane() {
            self.pane_to_new_tab(pane, cx);
        }
    }

    /// Moves `pane` into tab `ix`, to the right of its whole layout.
    fn pane_to_tab(&mut self, pane: PaneId, ix: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else {
            return;
        };
        if tab.root.contains(pane) {
            return;
        }
        // Taking the pane out may close its old tab, which shifts the indices.
        // A pane of the target tab finds that tab again.
        let anchor = tab.focused;
        let Some(node) = self.detach_pane(pane) else {
            return;
        };
        if let Some(ix) = self.tab_of_pane(anchor) {
            let tab = &mut self.tabs[ix];
            let old = std::mem::replace(&mut tab.root, PaneNode::Leaf(pane));
            tab.root = PaneNode::Split {
                axis: Axis::Horizontal,
                ratio: 0.5,
                a: Box::new(old),
                b: Box::new(node),
            };
            tab.zoomed = None;
            tab.focused = pane;
            self.active = ix;
        }
        self.refocus = true;
        cx.notify();
    }

    /// Moves tab `from` to position `to` (tab bar order).
    pub fn reorder(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let n = self.tabs.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = index_after_move(self.active, from, to);
        cx.notify();
    }

    /// The terminal in `pane`, if it shows one.
    fn terminal_in(&self, pane: PaneId) -> Option<Entity<TerminalView>> {
        let view = self.panes.get(&pane)?.view.clone()?;
        view.downcast::<TerminalView>().ok()
    }

    /// Log file of the first of `panes` whose terminal writes a session log.
    fn log_file_of(
        &self,
        panes: impl IntoIterator<Item = PaneId>,
        cx: &App,
    ) -> Option<std::path::PathBuf> {
        panes
            .into_iter()
            .find_map(|p| self.terminal_in(p)?.read(cx).log_file())
    }

    /// A click into `pane` of the active tab: it becomes the focused one and
    /// gets the keys, right away and not on the next render, so that a control
    /// in it can take the focus during the same click.
    fn focus_pane(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && tab.focused != pane
        {
            tab.focused = pane;
            cx.notify();
        }
        // The pane's view (or the tab bar for an empty pane) takes the keys.
        window.focus(&self.active_focus(), cx);
    }

    /// A tab or pane was dragged a bit further. The first call starts the drag,
    /// which makes the panes draw their drop zones. `bounds` are those of this
    /// view.
    fn track_drag(&mut self, src: DragSrc, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        if self.drag.is_none() {
            self.drop_target = None;
            cx.notify();
        }
        self.drag = Some((src, bounds));
    }

    /// The cursor moved during a drag. Called for every pane on every move;
    /// `bounds` are those of `pane`, `pos` is the cursor.
    fn track_drop(
        &mut self,
        pane: PaneId,
        bounds: Bounds<Pixels>,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let target = if bounds.contains(&pos) {
            let x = (pos.x - bounds.left()) / bounds.size.width;
            let y = (pos.y - bounds.top()) / bounds.size.height;
            Some((pane, drop_zone(x, y)))
        } else if self.drop_target.is_some_and(|(p, _)| p == pane) {
            // The cursor left this pane.
            None
        } else {
            // Not over this pane, and another one may be the target.
            return;
        };
        if self.drop_target != target {
            self.drop_target = target;
            cx.notify();
        }
    }

    /// Something was dropped on `pane`: docks it in the zone that was
    /// highlighted last.
    fn drop_on_pane(&mut self, src: DragSrc, pane: PaneId, cx: &mut Context<Self>) {
        let zone = match self.drop_target.take() {
            Some((p, zone)) if p == pane => zone,
            _ => DropZone::Center,
        };
        self.drag = None;
        match src {
            DragSrc::Pane(src) => self.move_pane(src, pane, zone, cx),
            DragSrc::Tab(ix) => self.move_tab_into(ix, pane, zone, cx),
        }
        cx.notify();
    }

    /// The mouse button was released outside of this view. If that ends a drag
    /// outside of the window, the dragged tab or pane is torn off.
    fn released_outside(&mut self, pos: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some((src, root)) = self.drag.take() else {
            return;
        };
        if !cx.has_active_drag() || !outside_window(window.viewport_size(), pos) {
            return;
        }
        let what = match src {
            DragSrc::Tab(ix) => Detach::Tab(ix),
            DragSrc::Pane(p) => Detach::Pane(p),
        };
        let at = DropAt {
            screen: window.bounds().origin + pos,
            grab: gpui::point(
                root.left() + px(FIRST_TAB_GRAB_X),
                root.top() + px(super::style::BAR_H / 2.),
            ),
        };
        if self.can_detach(what) {
            cx.emit(TabsEvent::TearOff { what, at: Some(at) });
        }
    }

    /// Context menu of a pane header. `movable`: the pane can go to another
    /// window.
    fn pane_menu(
        menu: Menu,
        this: &WeakEntity<Self>,
        pane: PaneId,
        zoomed: bool,
        movable: bool,
    ) -> Menu {
        let on = |f: fn(&mut Self, PaneId, &mut Context<Self>)| {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |t, cx| f(t, pane, cx)).ok();
            }
        };
        let zoom_key = if zoomed {
            "tabs.pane_restore"
        } else {
            "tabs.pane_maximize"
        };
        menu.item(
            MenuItem::new(t!(zoom_key).to_string())
                .icon(if zoomed {
                    RiftIcon::Minimize2
                } else {
                    RiftIcon::Maximize2
                })
                .on_click(on(|t, pane, cx| {
                    if t.focus_pane_id(pane, cx) {
                        t.toggle_zoom(cx);
                    }
                })),
        )
        .item(
            MenuItem::new(t!("tabs.pane_to_new_tab").to_string())
                .icon(IconName::Plus)
                .on_click(on(|t, pane, cx| t.pane_to_new_tab(pane, cx))),
        )
        .item(
            MenuItem::new(t!("tabs.pane_to_new_window").to_string())
                .icon(IconName::ExternalLink)
                .disabled(!movable)
                .on_click(on(|t, pane, cx| t.tear_off(Detach::Pane(pane), cx))),
        )
        .separator()
        .item(
            MenuItem::new(t!("tabs.close_pane").to_string())
                .icon(IconName::Close)
                .on_click(on(|t, pane, cx| t.close_pane(pane, cx))),
        )
    }

    /// Context menu of tab `ix`. `log_term` is the terminal in its focused
    /// pane, it adds the entry for the session log. `movable`: the tab can go
    /// to another window.
    fn tab_menu(
        menu: Menu,
        this: &WeakEntity<Self>,
        ix: usize,
        movable: bool,
        log_term: Option<&Entity<TerminalView>>,
        cx: &App,
    ) -> Menu {
        let (move_tabs, close_tabs) = (this.clone(), this.clone());
        let menu = match log_term {
            Some(term) => log_menu(menu, term, cx).separator(),
            None => menu,
        };
        menu.item(
            MenuItem::new(t!("tabs.move_to_new_window").to_string())
                .icon(IconName::ExternalLink)
                .disabled(!movable)
                .on_click(move |_, cx| {
                    move_tabs
                        .update(cx, |t, cx| t.tear_off(Detach::Tab(ix), cx))
                        .ok();
                }),
        )
        .separator()
        .item(
            MenuItem::new(t!("tabs.close_tab").to_string())
                .icon(IconName::Close)
                .on_click(move |_, cx| {
                    close_tabs.update(cx, |t, cx| t.close_tab(ix, cx)).ok();
                }),
        )
    }

    /// One tab of the bar: icon, title, recording dot, number of panes and
    /// close button. It can be dragged, and takes drops of other tabs (reorder)
    /// and of panes (dock into this tab).
    fn render_tab(&self, ix: usize, tab: &Tab, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let (fg, muted) = (theme.foreground, theme.muted_foreground);
        let active = ix == self.active;
        let movable = self.can_detach(Detach::Tab(ix));
        let group: SharedString = format!("tab-{ix}").into();
        let meta = self
            .tab_meta(tab)
            .cloned()
            .unwrap_or_else(|| PaneMeta::new(String::new(), PaneKind::Terminal));
        let title: SharedString = meta.title.clone().into();
        let this = cx.entity().downgrade();
        let log_term = self.terminal_in(tab.focused);
        let count = tab.root.pane_count();
        let log_file = self.log_file_of(tab.root.leaves(), cx);
        let dot_color = log_dot_color(cx);
        let tip = title.clone();
        div()
            .id(("tab", ix))
            .group(group.clone())
            // The full title when the tab is too narrow for it.
            .tooltip(move |window, cx| crate::ui::menu::tip(tip.clone())(window, cx))
            .h_flex()
            .flex_shrink(1.)
            .min_w(px(96.))
            .max_w(px(220.))
            .h(px(super::style::BAR_CONTROL_H))
            .gap_2()
            .pl_2p5()
            .pr_1()
            .rounded_lg()
            .border_1()
            .cursor_pointer()
            .text_sm()
            .map(|d| {
                if active {
                    d.bg(surf.selected)
                        .border_color(surf.layer_border)
                        .text_color(fg)
                } else {
                    d.border_color(gpui::transparent_black())
                        .text_color(muted)
                        .hover(|s| s.bg(surf.hover).text_color(fg))
                }
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.activate(ix, cx)))
            .on_drag(TabDrag { ix }, move |_, _, _, cx| {
                let title = title.clone();
                cx.new(|_| TabGhost(title))
            })
            // A pane dragged over a tab shows that tab, so it can be
            // docked into its layout.
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<PaneDrag>, _, cx| {
                    if this.active != ix && ev.bounds.contains(&ev.event.position) {
                        this.activate(ix, cx);
                    }
                }),
            )
            .drag_over::<TabDrag>(move |s, _, _, _| s.border_color(surf.layer_border))
            .drag_over::<PaneDrag>(move |s, _, _, _| s.bg(surf.hover))
            .on_drop(cx.listener(move |this, d: &TabDrag, _, cx| {
                this.drag = None;
                this.reorder(d.ix, ix, cx);
            }))
            .on_drop(cx.listener(move |this, d: &PaneDrag, _, cx| {
                this.drag = None;
                this.pane_to_tab(d.pane, ix, cx);
            }))
            .context_menu(move |menu, _, cx| {
                Self::tab_menu(menu, &this, ix, movable, log_term.as_ref(), cx)
            })
            .child(meta.icon_element().small().flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(meta.title.clone()),
            )
            // Any pane of the tab writes a session log.
            .when_some(log_file, |d, file| {
                d.child(log_dot(("tab-log", ix).into(), &file, true, dot_color))
            })
            // A split tab says how many panes it holds.
            .when(count > 1, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(muted)
                        .child(count.to_string()),
                )
            })
            // Like Windows 11 tabs: the close button shows on the
            // active tab and on hover; it stays keyboard reachable.
            .child(
                div()
                    .flex_none()
                    .when(!active, |d| {
                        d.invisible().group_hover(group, |s| s.visible())
                    })
                    .child(
                        Button::new(("close-tab", ix))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip(t!("tabs.close_tab").to_string())
                            .accessibility_label(t!("tabs.close_tab").to_string())
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(ix, cx);
                            })),
                    ),
            )
    }

    /// The tabs, followed by the buttons for a new tab, local shells and tools;
    /// file panel and macros sit at the right end.
    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(ix, tab)| self.render_tab(ix, tab, cx))
            .collect();
        div()
            .id("tab-bar")
            .h_flex()
            .flex_none()
            .min_w_0()
            .h(px(super::style::BAR_H))
            .gap_1()
            // The first tab starts flush with the content layer below.
            .pr_1p5()
            // Dropped on the free part of the bar: a pane becomes its own
            // tab, a tab goes to the end.
            .on_drop(cx.listener(|this, d: &PaneDrag, _, cx| {
                this.drag = None;
                this.pane_to_new_tab(d.pane, cx);
            }))
            .on_drop(cx.listener(|this, d: &TabDrag, _, cx| {
                this.drag = None;
                let last = this.tabs.len().saturating_sub(1);
                this.reorder(d.ix, last, cx);
            }))
            .children(tabs)
            .child(
                bar_button("new-tab", IconName::Plus, t!("tabs.new_tab").to_string()).on_click(
                    |_: &ClickEvent, window, cx| {
                        window.dispatch_action(Box::new(cmd::NewTab), cx);
                    },
                ),
            )
            .when_some(self.local_menu.clone(), |d, menu| {
                use super::menu::DropdownMenuExt as _;
                d.child(
                    bar_button(
                        "new-local-tab",
                        IconName::ChevronDown,
                        t!("local.new_tab_menu").to_string(),
                    )
                    .dropdown_menu(move |m, window, cx| menu(m, window, cx)),
                )
            })
            .child(
                // Wrapper: the right-click menu needs a plain element.
                div()
                    .context_menu(|menu, _, _| {
                        use super::tools::{OpenToolsBelow, OpenToolsRight};
                        menu.action(
                            t!("local.menu_split_right").to_string(),
                            IconName::PanelRight,
                            Box::new(OpenToolsRight),
                        )
                        .action(
                            t!("local.menu_split_down").to_string(),
                            IconName::PanelBottom,
                            Box::new(OpenToolsBelow),
                        )
                    })
                    .child(
                        bar_button(
                            "tab-bar-tools",
                            PaneKind::Tools.icon(),
                            t!("tools.title").to_string(),
                        )
                        .on_click(|_: &ClickEvent, window, cx| {
                            window.dispatch_action(Box::new(super::tools::OpenTools), cx)
                        }),
                    ),
            )
            .child(div().flex_1())
            .child(
                bar_button(
                    "toggle-files",
                    IconName::FolderOpen,
                    t!("files.toggle").to_string(),
                )
                .on_click(|_: &ClickEvent, window, cx| {
                    window.dispatch_action(Box::new(cmd::ToggleFiles), cx);
                }),
            )
            .child(
                bar_button("run-macro", RiftIcon::Zap, t!("macros.run").to_string()).on_click(
                    |_: &ClickEvent, window, cx| {
                        window.dispatch_action(Box::new(cmd::RunMacro), cx);
                    },
                ),
            )
    }

    /// Draws a layout from `node` down. `path` leads from the tab's root to
    /// `node` (`false` is `a`, `true` is `b`). `header`: panes get a header.
    fn render_node(
        &self,
        node: &PaneNode,
        focused: PaneId,
        path: &[bool],
        header: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            // A lone pane needs no focus ring.
            PaneNode::Leaf(pane) => {
                self.render_pane(*pane, *pane == focused, !path.is_empty(), header, cx)
            }
            PaneNode::Split { axis, ratio, a, b } => {
                let first = self.render_node(a, focused, &[path, &[false]].concat(), header, cx);
                let second = self.render_node(b, focused, &[path, &[true]].concat(), header, cx);
                self.render_split(*axis, *ratio, path, first, second, cx)
            }
        }
    }

    /// Two drawn halves with a divider between them. It can be dragged, and a
    /// double-click makes both halves equal.
    fn render_split(
        &self,
        axis: Axis,
        ratio: f32,
        path: &[bool],
        first: AnyElement,
        second: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ratio = super::panes::clamp_ratio(ratio);
        let border = super::style::surfaces(cx).layer_border;
        // The divider is a few pixels wide to grab, with a 1 px line.
        let (container, first_box, divider, line, second_box) = match axis {
            Axis::Horizontal => (
                div().h_flex(),
                div().h_full().flex_none().w(relative(ratio)),
                div().h_full().w(px(DIVIDER_GRAB)).cursor_col_resize(),
                div().h_full().w(px(1.)),
                div().h_full().flex_1().min_w_0(),
            ),
            Axis::Vertical => (
                div().v_flex(),
                div().w_full().flex_none().h(relative(ratio)),
                div().w_full().h(px(DIVIDER_GRAB)).cursor_row_resize(),
                div().w_full().h(px(1.)),
                div().w_full().flex_1().min_h_0(),
            ),
        };
        let drag = DividerDrag {
            tab: self.active,
            path: path.to_vec(),
        };
        let own_path = path.to_vec();
        let reset_path = path.to_vec();
        let tab = self.active;
        container
            .size_full()
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<DividerDrag>, _, cx| {
                    let d = ev.drag(cx);
                    // Every split on the way gets the move event of any divider
                    // drag, also the ones around and inside the dragged one.
                    if d.path != own_path {
                        return;
                    }
                    let (b, pos) = (ev.bounds, ev.event.position);
                    let ratio = match axis {
                        Axis::Horizontal => (pos.x - b.left()) / b.size.width,
                        Axis::Vertical => (pos.y - b.top()) / b.size.height,
                    };
                    let (tab, path) = (d.tab, d.path.clone());
                    this.set_ratio(tab, &path, ratio, cx);
                }),
            )
            .child(first_box.min_w_0().min_h_0().child(first))
            .child(
                divider
                    .id(("divider", path_id(path)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_drag(drag, |_, _, _, cx| cx.new(|_| DragGhost))
                    // Double-click: both sides equal again.
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.click_count() == 2 {
                            this.set_ratio(tab, &reset_path, 0.5, cx);
                        }
                    }))
                    // Shows only while hovered: the gap between the
                    // pane cards is the divider.
                    .child(line.bg(gpui::transparent_black()))
                    .hover(move |s| s.bg(border)),
            )
            .child(second_box.child(second))
            .into_any_element()
    }

    /// Sets the divider of the split at `path` in tab `tab`.
    fn set_ratio(&mut self, tab: usize, path: &[bool], ratio: f32, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(tab)
            && t.root.set_ratio(path, ratio)
        {
            cx.notify();
        }
    }

    /// Header of a pane in a tab with more than one pane: icon, title, and
    /// the drag handle for docking; maximize and close buttons.
    fn render_pane_header(
        &self,
        pane: PaneId,
        meta: &PaneMeta,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted) = (theme.foreground, theme.muted_foreground);
        let surf = super::style::surfaces(cx);
        let zoomed = self
            .tabs
            .get(self.active)
            .and_then(Tab::zoomed_pane)
            .is_some();
        let movable = self.can_detach(Detach::Pane(pane));
        let title: SharedString = meta.title.clone().into();
        let this = cx.entity().downgrade();
        let zoom_label = if zoomed {
            t!("tabs.pane_restore")
        } else {
            t!("tabs.pane_maximize")
        }
        .to_string();
        let grip_tip = t!("tabs.pane_drag").to_string();
        let log_file = self.log_file_of([pane], cx);
        let dot_color = log_dot_color(cx);
        div()
            .id(("pane-head", pane.0))
            .h_flex()
            .flex_none()
            .h(px(PANE_HEADER_H))
            .pl_2()
            .pr_0p5()
            .gap_1p5()
            .border_b_1()
            .border_color(surf.layer_border)
            .text_xs()
            .text_color(if focused { fg } else { muted })
            .cursor_grab()
            .on_drag(PaneDrag { pane }, {
                let title = title.clone();
                move |_, _, _, cx| {
                    let title = title.clone();
                    cx.new(|_| TabGhost(title))
                }
            })
            .context_menu(move |menu, _, _| Self::pane_menu(menu, &this, pane, zoomed, movable))
            .child(
                div()
                    .id(("pane-grip", pane.0))
                    .flex_none()
                    .tooltip(move |window, cx| crate::ui::menu::tip(grip_tip.clone())(window, cx))
                    .child(Icon::new(RiftIcon::GripVertical).xsmall().text_color(muted)),
            )
            .child(meta.icon_element().xsmall().flex_none())
            .child(div().flex_1().min_w_0().truncate().child(title))
            // Static: the tab already pulses.
            .when_some(log_file, |d, file| {
                d.child(log_dot(
                    ("pane-log", pane.0).into(),
                    &file,
                    false,
                    dot_color,
                ))
            })
            .child(
                Button::new(("pane-zoom", pane.0))
                    .ghost()
                    .xsmall()
                    .icon(if zoomed {
                        RiftIcon::Minimize2
                    } else {
                        RiftIcon::Maximize2
                    })
                    .tooltip(zoom_label.clone())
                    .accessibility_label(zoom_label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if this.focus_pane_id(pane, cx) {
                            this.toggle_zoom(cx);
                        }
                    })),
            )
            .child(
                Button::new(("pane-close", pane.0))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .tooltip(t!("tabs.close_pane").to_string())
                    .accessibility_label(t!("tabs.close_pane").to_string())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_pane(pane, cx);
                    })),
            )
            .into_any_element()
    }

    /// The layer over `pane` that takes the drop while a tab or pane is
    /// dragged. It marks the half of the pane where the dropped content will
    /// go. Nothing without a drag, or over the dragged content itself.
    fn render_drop_overlay(&self, pane: PaneId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (src, _) = self.drag?;
        // A pane onto itself, or a tab onto its own layout: nothing to do.
        let own = match src {
            DragSrc::Pane(p) => p == pane,
            DragSrc::Tab(ix) => self.tabs.get(ix).is_some_and(|t| t.root.contains(pane)),
        };
        if own {
            return None;
        }
        let accent = cx.theme().primary;
        let zone = self.drop_target.and_then(|(p, z)| (p == pane).then_some(z));
        let highlight = zone.map(|z| {
            let half = div()
                .absolute()
                .rounded_md()
                .border_2()
                .border_color(accent.opacity(0.8))
                .bg(accent.opacity(0.18));
            match z {
                DropZone::Left => half.left_0().top_0().h_full().w(relative(0.5)),
                DropZone::Right | DropZone::Center => {
                    half.right_0().top_0().h_full().w(relative(0.5))
                }
                DropZone::Top => half.left_0().top_0().w_full().h(relative(0.5)),
                DropZone::Bottom => half.left_0().bottom_0().w_full().h(relative(0.5)),
            }
        });
        Some(
            div()
                .id(("pane-drop", pane.0))
                .absolute()
                .inset_0()
                .occlude()
                .on_drop(cx.listener(move |this, d: &PaneDrag, _, cx| {
                    this.drop_on_pane(DragSrc::Pane(d.pane), pane, cx)
                }))
                .on_drop(cx.listener(move |this, d: &TabDrag, _, cx| {
                    this.drop_on_pane(DragSrc::Tab(d.ix), pane, cx)
                }))
                .children(highlight)
                .into_any_element(),
        )
    }

    /// One pane. In a split it is a rounded card of its own, the focused one
    /// with an accent edge; a lone pane fills the content layer. `header` can
    /// be set without `in_split`: a maximized pane keeps its header to restore
    /// it.
    fn render_pane(
        &self,
        pane: PaneId,
        focused: bool,
        in_split: bool,
        header: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let (accent, muted) = (theme.primary, theme.muted_foreground);
        // Opaque, at least 3:1 on the window (WCAG 1.4.11).
        let focus_ring =
            super::style::with_contrast(accent, super::style::window_bg(theme.is_dark()), 3.);
        let slot = self.panes.get(&pane);
        let session = slot.is_some_and(|s| s.meta.kind.is_session());
        let head = match (header, slot) {
            (true, Some(s)) => Some(self.render_pane_header(pane, &s.meta, focused, cx)),
            _ => None,
        };
        let body = match slot.and_then(|s| s.view.clone()) {
            Some(view) => div().flex_1().min_h_0().child(view),
            None => div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(muted)
                .child(t!("tabs.empty_pane").to_string()),
        };
        div()
            .id(("pane", pane.0))
            .relative()
            .size_full()
            .v_flex()
            .when(in_split, |d| {
                d.rounded_lg()
                    .overflow_hidden()
                    .border_1()
                    .border_color(if focused {
                        focus_ring
                    } else {
                        surf.layer_border
                    })
                    .bg(if session { surf.terminal } else { surf.layer })
            })
            // Capture phase: the pane takes focus first, then the clicked
            // control (an input in Tools, Files, Settings) can take it from there.
            .capture_any_mouse_down(cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                if ev.button == MouseButton::Left {
                    this.focus_pane(pane, window, cx)
                }
            }))
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<PaneDrag>, _, cx| {
                    this.track_drop(pane, ev.bounds, ev.event.position, cx)
                }),
            )
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<TabDrag>, _, cx| {
                    this.track_drop(pane, ev.bounds, ev.event.position, cx)
                }),
            )
            .children(head)
            .child(body)
            .children(self.render_drop_overlay(pane, cx))
            .into_any_element()
    }
}

/// What the window shows while no tab is open.
fn no_tabs_hint(cx: &App) -> AnyElement {
    div()
        .size_full()
        .v_flex()
        .items_center()
        .justify_center()
        .gap_2()
        // Text never touches the panel edges in a narrow window.
        .px_6()
        .text_center()
        .child(
            gpui::img(super::icons::LOGO_LARGE)
                .size(px(64.))
                .opacity(0.85)
                .mb_2(),
        )
        .child(
            div()
                .text_lg()
                .font_semibold()
                .child(t!("tabs.no_tabs").to_string()),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t!("tabs.no_tabs_hint").to_string()),
        )
        .into_any_element()
}

/// Drop zone that matches a split right (`Horizontal`) or down.
fn split_zone(axis: Axis) -> DropZone {
    match axis {
        Axis::Horizontal => DropZone::Right,
        Axis::Vertical => DropZone::Bottom,
    }
}

impl Render for TabsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) {
            // Deferred, so the focus does not change in the middle of a render.
            let focus = self.active_focus();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let surf = super::style::surfaces(cx);
        let tab = self.tabs.get(self.active);
        // What is drawn: the maximized pane alone, or the whole layout.
        let shown = tab.map(|t| match t.zoomed_pane() {
            Some(z) => PaneNode::Leaf(z),
            None => t.root.clone(),
        });
        let header = tab.is_some_and(|t| t.root.pane_count() > 1);
        let session = match &shown {
            Some(PaneNode::Leaf(p)) => self.panes.get(p).is_some_and(|s| s.meta.kind.is_session()),
            _ => false,
        };
        let split = matches!(shown, Some(PaneNode::Split { .. }));
        let body = match (&shown, tab) {
            (Some(node), Some(tab)) => {
                let focused = tab.focused;
                self.render_node(node, focused, &[], header, cx)
            }
            _ => no_tabs_hint(cx),
        };
        div()
            .id("tabs-root")
            .v_flex()
            .size_full()
            .min_w_0()
            .key_context("Tabs")
            .track_focus(&self.focus)
            .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<TabDrag>, _, cx| {
                let ix = ev.drag(cx).ix;
                this.track_drag(DragSrc::Tab(ix), ev.bounds, cx);
            }))
            .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<PaneDrag>, _, cx| {
                let pane = ev.drag(cx).pane;
                this.track_drag(DragSrc::Pane(pane), ev.bounds, cx);
            }))
            // Released outside the window (the window keeps the mouse while
            // a button is held): tear off. Runs before the capture below
            // clears the drag.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    this.released_outside(ev.position, window, cx)
                }),
            )
            // Any release ends the drag; the drop zone stays for the drop
            // handler of the pane, which runs after this.
            .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if this.drag.take().is_some() {
                    cx.notify();
                }
            }))
            .child(self.render_tab_bar(cx))
            .child(
                // The content layer on top of Mica, rounded where it meets
                // the sidebar.
                div()
                    .flex_1()
                    .min_h_0()
                    .mr_2()
                    .mb_2()
                    .when(!split, |d| {
                        d.rounded_lg()
                            .border_1()
                            .border_color(surf.layer_border)
                            .bg(if session { surf.terminal } else { surf.layer })
                            .overflow_hidden()
                    })
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    fn p(n: u64) -> PaneId {
        PaneId(n)
    }

    /// 1 | 2 in one tab.
    fn two() -> Tab {
        let mut root = PaneNode::Leaf(p(1));
        root.split(p(1), Axis::Horizontal, p(2));
        Tab::new(root, p(1))
    }

    #[test]
    fn tear_off_only_outside_the_window() {
        let view = size(px(800.), px(600.));
        assert!(!outside_window(view, point(px(10.), px(10.))));
        assert!(!outside_window(view, point(px(800.), px(600.))));
        assert!(outside_window(view, point(px(-1.), px(10.))));
        assert!(outside_window(view, point(px(10.), px(-40.))));
        assert!(outside_window(view, point(px(801.), px(10.))));
        assert!(outside_window(view, point(px(10.), px(700.))));
    }

    #[test]
    fn active_tab_follows_removal() {
        // Removing a tab left of the active one shifts it.
        assert_eq!(active_after_remove(3, 1, 4), 2);
        // Removing the active tab keeps the index (the next tab moves in)...
        assert_eq!(active_after_remove(1, 1, 3), 1);
        // ...unless it was the last one.
        assert_eq!(active_after_remove(3, 3, 3), 2);
        // Right of the active one: unchanged; the last tab: 0.
        assert_eq!(active_after_remove(0, 2, 2), 0);
        assert_eq!(active_after_remove(0, 0, 0), 0);
    }

    #[test]
    fn active_tab_follows_reorder() {
        // The moved tab itself.
        assert_eq!(index_after_move(1, 1, 3), 3);
        // Tabs between shift by one towards the gap.
        assert_eq!(index_after_move(2, 1, 3), 1);
        assert_eq!(index_after_move(1, 3, 0), 2);
        // Outside the range: unchanged.
        assert_eq!(index_after_move(4, 1, 3), 4);
        assert_eq!(index_after_move(0, 1, 3), 0);
    }

    #[test]
    fn zoom_toggles_and_ends() {
        let mut t = Tab::new(PaneNode::Leaf(p(1)), p(1));
        // One pane: nothing to maximize.
        assert!(!t.toggle_zoom());
        assert_eq!(t.zoomed_pane(), None);

        let mut t = two();
        t.focused = p(2);
        assert!(t.toggle_zoom());
        assert_eq!(t.zoomed_pane(), Some(p(2)));
        assert!(t.toggle_zoom());
        assert_eq!(t.zoomed_pane(), None);

        // Moving the focus, docking or swapping restores the layout.
        t.toggle_zoom();
        assert!(t.focus_dir(Direction::Left));
        assert_eq!(t.zoomed_pane(), None);
        t.toggle_zoom();
        assert!(t.dock(PaneNode::Leaf(p(3)), p(1), DropZone::Bottom, p(3)));
        assert_eq!(t.zoomed_pane(), None);
        assert_eq!(t.focused, p(3));
        t.toggle_zoom();
        assert!(t.swap(Direction::Up));
        assert_eq!(t.zoomed_pane(), None);

        // Removing the zoomed pane ends the zoom; a lone pane is never zoomed.
        let mut t = two();
        t.toggle_zoom();
        assert!(!t.remove(p(1)));
        assert_eq!(t.zoomed, None);
        t.zoomed = Some(p(2));
        assert_eq!(t.zoomed_pane(), None);
    }

    #[test]
    fn remove_moves_focus_to_a_neighbour() {
        let mut t = two();
        t.focused = p(2);
        assert!(!t.remove(p(2)));
        assert_eq!(t.focused, p(1));
        assert_eq!(t.root, PaneNode::Leaf(p(1)));
        // Removing an unfocused pane keeps the focus.
        let mut t = two();
        assert!(!t.remove(p(2)));
        assert_eq!(t.focused, p(1));
        // Unknown pane: nothing happens; last pane: empty.
        assert!(!t.remove(p(9)));
        assert!(t.remove(p(1)));
    }

    #[test]
    fn swap_keeps_focus_on_the_moved_content() {
        let mut t = two();
        assert!(t.swap(Direction::Right));
        assert_eq!(t.root.leaves(), vec![p(2), p(1)]);
        assert_eq!(t.focused, p(1));
        assert_eq!(t.root.neighbor(p(1), Direction::Left), Some(p(2)));
        // No neighbour that way.
        assert!(!t.swap(Direction::Right));
        assert!(!t.swap(Direction::Up));
    }
}
