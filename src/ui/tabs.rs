//! Tab bar and split-pane area. Each pane hosts one view (later a terminal);
//! panes without a view show a placeholder.

use std::collections::HashMap;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Bounds, ClickEvent, Context, DragMoveEvent, Entity,
    EventEmitter, FocusHandle, Hsla, InteractiveElement, IntoElement, MouseButton, MouseUpEvent,
    ParentElement, Pixels, Point, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder as _, px, relative, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _};
use rust_i18n::t;

use super::menu::{ContextMenuExt as _, Menu, MenuItem};
use super::panes::{Axis, CloseResult, Direction, PaneId, PaneNode};
use crate::keymap::cmd;
use crate::model::TagColor;
use crate::term::view::TerminalView;

/// Ratio change per resize shortcut press.
const RESIZE_STEP: f32 = 0.05;
/// Width of the grab area of a split divider.
const DIVIDER_GRAB: f32 = 6.;

/// Payload of a divider drag: the split at `path` in tab `tab`.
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

/// What follows the cursor while a tab is dragged: the tab's title.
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
            .text_sm()
            .text_color(cx.theme().foreground)
            .truncate()
            .child(self.0.clone())
    }
}

/// A tab dragged this far (px) away from the tab bar is torn off on release.
pub const TEAR_OFF: f32 = 32.;

/// Whether a tab released at `pos` (same coordinates as `bar`) leaves the bar.
pub fn tears_off(bar: Bounds<Pixels>, pos: Point<Pixels>) -> bool {
    let m = px(TEAR_OFF);
    pos.x < bar.left() - m
        || pos.x > bar.right() + m
        || pos.y < bar.top() - m
        || pos.y > bar.bottom() + m
}

/// The active index after removing tab `removed` (`len` tabs left).
fn active_after_remove(active: usize, removed: usize, len: usize) -> usize {
    if active > removed || active >= len {
        active.saturating_sub(1)
    } else {
        active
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

/// Asks the window to move a tab elsewhere (handled by the window root).
pub enum TabsEvent {
    /// Move tab `ix` out: to the Rift window under the drop, or into a new
    /// window there. `None`: a new window next to this one (context menu).
    TearOff { ix: usize, at: Option<DropAt> },
}

/// A tab taken out of its tab bar with the views of its panes, ready to be
/// inserted into another one (the views and their sessions live on).
pub struct DetachedTab {
    tab: Tab,
    views: Vec<(PaneId, AnyView)>,
    focus: Vec<(PaneId, FocusHandle)>,
}

impl DetachedTab {
    /// Views of the tab's panes.
    pub fn views(&self) -> impl Iterator<Item = &AnyView> {
        self.views.iter().map(|(_, v)| v)
    }
}

/// Stable element id of the split at `path` (a leading 1 bit marks the length).
fn path_id(path: &[bool]) -> u64 {
    path.iter()
        .fold(1u64, |v, &b| v.wrapping_shl(1) | u64::from(b))
}

/// What a tab shows; picks its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKind {
    Terminal,
    Settings,
    Tools,
    /// FTP/FTPS file panel.
    Files,
    /// A remote desktop (`RdpView`).
    Rdp,
}

impl TabKind {
    pub fn icon(self) -> Icon {
        match self {
            TabKind::Terminal => Icon::new(IconName::SquareTerminal),
            TabKind::Settings => Icon::new(IconName::Settings),
            TabKind::Tools => super::conn_icons::connection_icon(Some("wrench")),
            TabKind::Files => Icon::new(IconName::Folder),
            TabKind::Rdp => Icon::new(super::icons::RiftIcon::Monitor),
        }
    }

    /// Session tabs: can move to another window, drawn on the terminal
    /// surface.
    pub fn is_session(self) -> bool {
        matches!(self, TabKind::Terminal | TabKind::Rdp)
    }
}

pub struct Tab {
    pub title: String,
    pub kind: TabKind,
    pub color: Option<TagColor>,
    /// Connection icon id (`conn_icons`); `None` shows the kind's icon.
    pub icon: Option<String>,
    pub root: PaneNode,
    pub focused: PaneId,
}

/// Builds the local shell dropdown next to the "+" button.
pub type LocalMenu =
    std::rc::Rc<dyn Fn(super::menu::Menu, &mut Window, &mut gpui::App) -> super::menu::Menu>;

pub struct TabsView {
    /// Local shell list of the "+" dropdown (set by the window).
    local_menu: Option<LocalMenu>,
    tabs: Vec<Tab>,
    active: usize,
    next_pane: u64,
    contents: HashMap<PaneId, AnyView>,
    /// Focus target of a pane's view (terminal), moved to on pane switches.
    pane_focus: HashMap<PaneId, FocusHandle>,
    /// The active pane changed: move keyboard focus on the next render.
    refocus: bool,
    focus: FocusHandle,
    /// Tab being dragged and the tab bar's bounds, to tell a tear-off on
    /// release.
    drag: Option<(usize, Bounds<Pixels>)>,
}

impl EventEmitter<TabsEvent> for TabsView {}

/// Tab context menu entry: start or stop the session log of `term`.
fn log_menu(menu: Menu, term: &Entity<TerminalView>, cx: &App) -> Menu {
    let key = if term.read(cx).is_logging() {
        "log.stop"
    } else {
        "log.start"
    };
    let term = term.clone();
    menu.item(
        MenuItem::new(t!(key).to_string())
            .icon(super::icons::RiftIcon::ScrollText)
            .on_click(move |_, cx| term.update(cx, |v, cx| v.toggle_log(cx))),
    )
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

impl TabsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            local_menu: None,
            tabs: Vec::new(),
            active: 0,
            next_pane: 1,
            contents: HashMap::new(),
            pane_focus: HashMap::new(),
            refocus: false,
            focus: cx.focus_handle(),
            drag: None,
        }
    }

    pub fn set_local_menu(&mut self, menu: LocalMenu) {
        self.local_menu = Some(menu);
    }

    fn alloc_pane(&mut self) -> PaneId {
        let id = PaneId(self.next_pane);
        self.next_pane += 1;
        id
    }

    /// Opens and activates a tab with one pane. `content` is the view the
    /// pane shows (a placeholder if `None`). Returns the new pane.
    pub fn open_tab(
        &mut self,
        title: impl Into<String>,
        kind: TabKind,
        color: Option<TagColor>,
        icon: Option<String>,
        content: Option<AnyView>,
        cx: &mut Context<Self>,
    ) -> PaneId {
        let pane = self.alloc_pane();
        if let Some(view) = content {
            self.contents.insert(pane, view);
        }
        self.tabs.push(Tab {
            title: title.into(),
            kind,
            color,
            icon,
            root: PaneNode::Leaf(pane),
            focused: pane,
        });
        self.active = self.tabs.len() - 1;
        self.refocus = true;
        cx.notify();
        pane
    }

    /// Registers the focus target of `pane`'s view.
    pub fn set_pane_focus(&mut self, pane: PaneId, focus: FocusHandle) {
        self.pane_focus.insert(pane, focus);
        self.refocus = true;
    }

    /// Focus target of the active tab's focused pane (the tab bar itself if
    /// that pane has no view), so shortcuts and typing keep working.
    fn active_focus(&self) -> FocusHandle {
        self.tabs
            .get(self.active)
            .and_then(|tab| self.pane_focus.get(&tab.focused))
            .unwrap_or(&self.focus)
            .clone()
    }

    /// Splits the focused pane of the active tab and focuses the new pane.
    pub fn split_focused(
        &mut self,
        axis: Axis,
        content: Option<AnyView>,
        cx: &mut Context<Self>,
    ) -> Option<PaneId> {
        let new = PaneId(self.next_pane);
        let tab = self.tabs.get_mut(self.active)?;
        if !tab.root.split(tab.focused, axis, new) {
            return None;
        }
        tab.focused = new;
        self.next_pane += 1;
        self.refocus = true;
        if let Some(view) = content {
            self.contents.insert(new, view);
        }
        cx.notify();
        Some(new)
    }

    /// Puts `view` into `pane` (replacing the placeholder or an old view).
    #[allow(dead_code, reason = "pane API for later views")]
    pub fn set_pane_content(&mut self, pane: PaneId, view: AnyView, cx: &mut Context<Self>) {
        self.contents.insert(pane, view);
        cx.notify();
    }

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

    /// Removes tab `ix` and hands it out with its views (to move it to
    /// another window).
    pub fn take_tab(&mut self, ix: usize, cx: &mut Context<Self>) -> Option<DetachedTab> {
        if ix >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(ix);
        let mut views = Vec::new();
        let mut focus = Vec::new();
        for pane in tab.root.leaves() {
            if let Some(v) = self.contents.remove(&pane) {
                views.push((pane, v));
            }
            if let Some(f) = self.pane_focus.remove(&pane) {
                focus.push((pane, f));
            }
        }
        self.active = active_after_remove(self.active, ix, self.tabs.len());
        self.refocus = true;
        cx.notify();
        Some(DetachedTab { tab, views, focus })
    }

    /// Appends and activates a tab taken out of another tab bar. Its panes
    /// get ids of this one; layout and focused pane stay.
    pub fn insert_tab(&mut self, detached: DetachedTab, cx: &mut Context<Self>) {
        let DetachedTab {
            mut tab,
            views,
            focus,
        } = detached;
        let mut ids = HashMap::new();
        tab.root.remap(&mut |old| {
            let new = PaneId(self.next_pane);
            self.next_pane += 1;
            ids.insert(old, new);
            new
        });
        tab.focused = ids.get(&tab.focused).copied().unwrap_or(tab.focused);
        for (pane, view) in views {
            if let Some(new) = ids.get(&pane) {
                self.contents.insert(*new, view);
            }
        }
        for (pane, f) in focus {
            if let Some(new) = ids.get(&pane) {
                self.pane_focus.insert(*new, f);
            }
        }
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.refocus = true;
        cx.notify();
    }

    /// Whether tab `ix` can move to another window: terminal tabs only (a
    /// terminal view re-binds to its new window, see
    /// `TerminalView::move_to_window`).
    /// Moves the active tab to a new window (palette entry); no-op if it
    /// cannot move.
    pub fn tear_off_active(&mut self, cx: &mut Context<Self>) {
        let ix = self.active;
        if self.movable(ix) {
            cx.emit(TabsEvent::TearOff { ix, at: None });
        }
    }

    pub fn movable(&self, ix: usize) -> bool {
        self.tabs.get(ix).is_some_and(|t| t.kind.is_session())
    }

    /// Closes the active tab.
    pub fn close_active_tab(&mut self, cx: &mut Context<Self>) {
        self.close_tab(self.active, cx);
    }

    /// Views of all panes in all tabs.
    pub fn views(&self) -> impl Iterator<Item = &AnyView> {
        self.contents.values()
    }

    /// Activates the tab whose pane shows `view`. False if none does.
    pub fn activate_view(&mut self, view: &AnyView, cx: &mut Context<Self>) -> bool {
        let Some((ix, pane)) = self.tab_of_view(view) else {
            return false;
        };
        self.tabs[ix].focused = pane;
        self.activate(ix, cx);
        true
    }

    /// Renames the tab whose pane shows `view` (e.g. after a language change).
    pub fn set_view_title(&mut self, view: &AnyView, title: String, cx: &mut Context<Self>) {
        if let Some((ix, _)) = self.tab_of_view(view)
            && self.tabs[ix].title != title
        {
            self.tabs[ix].title = title;
            cx.notify();
        }
    }

    /// Index of the tab and the pane that show `view`.
    fn tab_of_view(&self, view: &AnyView) -> Option<(usize, PaneId)> {
        let pane = self
            .contents
            .iter()
            .find(|(_, v)| v.entity_id() == view.entity_id())
            .map(|(p, _)| *p)?;
        let ix = self.tabs.iter().position(|t| t.root.contains(pane))?;
        Some((ix, pane))
    }

    /// Title and kind of the active tab.
    pub fn active_tab(&self) -> Option<(&str, TabKind)> {
        self.tabs
            .get(self.active)
            .map(|t| (t.title.as_str(), t.kind))
    }

    /// Whether any tab is open.
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// View in the focused pane of the active tab.
    pub fn focused_view(&self) -> Option<&AnyView> {
        let tab = self.tabs.get(self.active)?;
        self.contents.get(&tab.focused)
    }

    /// Closes the focused pane of the active tab; the last pane closes the tab.
    pub fn close_focused_pane(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let pane = tab.focused;
        // Focus moves to a neighbor, like in Windows Terminal.
        let next = [
            Direction::Left,
            Direction::Up,
            Direction::Right,
            Direction::Down,
        ]
        .into_iter()
        .find_map(|d| tab.root.neighbor(pane, d));
        match tab.root.close(pane) {
            CloseResult::Empty => {
                self.close_tab(self.active, cx);
                return;
            }
            CloseResult::Remaining(root) => {
                tab.focused = next
                    .filter(|p| root.contains(*p))
                    .or_else(|| root.leaves().first().copied())
                    .unwrap_or(pane);
            }
        }
        self.contents.remove(&pane);
        self.pane_focus.remove(&pane);
        self.refocus = true;
        cx.notify();
    }

    pub fn cycle(&mut self, step: isize, cx: &mut Context<Self>) {
        let n = self.tabs.len() as isize;
        if n > 0 {
            self.activate((self.active as isize + step).rem_euclid(n) as usize, cx);
        }
    }

    /// Moves focus to the neighbouring pane. False if there is none.
    pub fn focus_dir(&mut self, dir: Direction, cx: &mut Context<Self>) -> bool {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && let Some(pane) = tab.root.neighbor(tab.focused, dir)
        {
            tab.focused = pane;
            self.refocus = true;
            cx.notify();
            return true;
        }
        false
    }

    /// Moves the nearest divider. False if there is none on that axis.
    pub fn resize(&mut self, dir: Direction, cx: &mut Context<Self>) -> bool {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && tab.root.resize(tab.focused, dir, RESIZE_STEP)
        {
            cx.notify();
            return true;
        }
        false
    }

    /// The terminal in the tab's focused pane, if it shows one.
    fn terminal_of(&self, tab: &Tab) -> Option<Entity<TerminalView>> {
        self.contents
            .get(&tab.focused)?
            .clone()
            .downcast::<TerminalView>()
            .ok()
    }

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

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let (fg, muted) = (theme.foreground, theme.muted_foreground);
        let this = cx.entity().downgrade();
        let tabs = self.tabs.iter().enumerate().map(|(ix, tab)| {
            let active = ix == self.active;
            let movable = self.movable(ix);
            let group: gpui::SharedString = format!("tab-{ix}").into();
            let title: SharedString = tab.title.clone().into();
            let menu_tabs = this.clone();
            let log_term = self.terminal_of(tab);
            div()
                .id(("tab", ix))
                .group(group.clone())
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
                .when(movable, |d| {
                    d.on_drag(TabDrag { ix }, move |_, _, _, cx| {
                        let title = title.clone();
                        cx.new(|_| TabGhost(title))
                    })
                })
                .context_menu(move |menu, _, cx| {
                    let (move_tabs, close_tabs) = (menu_tabs.clone(), menu_tabs.clone());
                    let menu = match &log_term {
                        Some(term) => log_menu(menu, term, cx).separator(),
                        None => menu,
                    };
                    menu.item(
                        MenuItem::new(t!("tabs.move_to_new_window").to_string())
                            .icon(IconName::ExternalLink)
                            .disabled(!movable)
                            .on_click(move |_, cx| {
                                move_tabs
                                    .update(cx, |_, cx| {
                                        cx.emit(TabsEvent::TearOff { ix, at: None })
                                    })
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
                })
                .child(
                    tab.icon
                        .as_deref()
                        .and_then(super::conn_icons::find)
                        .map_or_else(|| tab.kind.icon(), |i| i.icon())
                        .small()
                        .flex_none()
                        .map(|i| match tab.color {
                            Some(c) => i.text_color(tag_color(c)),
                            None => i,
                        }),
                )
                .child(div().flex_1().min_w_0().truncate().child(tab.title.clone()))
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
        });
        div()
            .h_flex()
            .flex_none()
            .min_w_0()
            .h(px(super::style::BAR_H))
            .gap_1()
            // The first tab starts flush with the content layer below.
            .pr_1p5()
            .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<TabDrag>, _, cx| {
                this.drag = Some((ev.drag(cx).ix, ev.bounds));
            }))
            // Released away from the bar (also outside the window: the
            // window keeps the mouse while a button is held): tear off.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let Some((ix, bar)) = this.drag.take() else {
                        return;
                    };
                    // A drag that ended some other way leaves no tear-off.
                    if cx.has_active_drag() && tears_off(bar, ev.position) {
                        let at = DropAt {
                            screen: window.bounds().origin + ev.position,
                            grab: gpui::point(
                                bar.left() + px(60.),
                                bar.top() + bar.size.height / 2.,
                            ),
                        };
                        cx.emit(TabsEvent::TearOff { ix, at: Some(at) });
                    }
                }),
            )
            .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, _, _| {
                this.drag = None;
            }))
            .children(tabs)
            .child(
                Button::new("new-tab")
                    .ghost()
                    .small()
                    .size(px(super::style::BAR_CONTROL_H))
                    .icon(IconName::Plus)
                    .tooltip(t!("tabs.new_tab").to_string())
                    .accessibility_label(t!("tabs.new_tab").to_string())
                    .on_click(|_: &ClickEvent, window, cx| {
                        window.dispatch_action(Box::new(cmd::NewTab), cx);
                    }),
            )
            .when_some(self.local_menu.clone(), |d, menu| {
                use super::menu::DropdownMenuExt as _;
                d.child(
                    Button::new("new-local-tab")
                        .ghost()
                        .small()
                        .size(px(super::style::BAR_CONTROL_H))
                        .icon(IconName::ChevronDown)
                        .tooltip(t!("local.new_tab_menu").to_string())
                        .accessibility_label(t!("local.new_tab_menu").to_string())
                        .dropdown_menu(move |m, window, cx| menu(m, window, cx)),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("toggle-files")
                    .ghost()
                    .small()
                    .size(px(super::style::BAR_CONTROL_H))
                    .icon(IconName::FolderOpen)
                    .tooltip(t!("files.toggle").to_string())
                    .accessibility_label(t!("files.toggle").to_string())
                    .on_click(|_: &ClickEvent, window, cx| {
                        window.dispatch_action(Box::new(cmd::ToggleFiles), cx);
                    }),
            )
            .child(
                Button::new("run-macro")
                    .ghost()
                    .small()
                    .size(px(super::style::BAR_CONTROL_H))
                    .icon(Icon::new(super::icons::RiftIcon::Zap))
                    .tooltip(t!("macros.run").to_string())
                    .accessibility_label(t!("macros.run").to_string())
                    .on_click(|_: &ClickEvent, window, cx| {
                        window.dispatch_action(Box::new(cmd::RunMacro), cx);
                    }),
            )
    }

    /// `path` leads from the tab's root to `node` (`false` = `a`, `true` = `b`).
    fn render_node(
        &self,
        node: &PaneNode,
        focused: PaneId,
        path: &[bool],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            // A lone pane needs no focus ring.
            PaneNode::Leaf(pane) => self.render_pane(*pane, *pane == focused, !path.is_empty(), cx),
            PaneNode::Split { axis, ratio, a, b } => {
                let ratio = super::panes::clamp_ratio(*ratio);
                let border = super::style::surfaces(cx).layer_border;
                let first = self.render_node(a, focused, &[path, &[false]].concat(), cx);
                let second = self.render_node(b, focused, &[path, &[true]].concat(), cx);
                let axis = *axis;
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
                container
                    .size_full()
                    .on_drag_move(cx.listener(
                        move |this, ev: &DragMoveEvent<DividerDrag>, _, cx| {
                            let d = ev.drag(cx);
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
                        },
                    ))
                    .child(first_box.min_w_0().min_h_0().child(first))
                    .child(
                        divider
                            .id(("divider", path_id(path)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_drag(drag, |_, _, _, cx| cx.new(|_| DragGhost))
                            // Shows only while hovered: the gap between the
                            // pane cards is the divider.
                            .child(line.bg(gpui::transparent_black()))
                            .hover(move |s| s.bg(border)),
                    )
                    .child(second_box.child(second))
                    .into_any_element()
            }
        }
    }

    fn set_ratio(&mut self, tab: usize, path: &[bool], ratio: f32, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(tab)
            && t.root.set_ratio(path, ratio)
        {
            cx.notify();
        }
    }

    /// A pane of a split tab is its own rounded card (the focused one with
    /// an accent edge); a lone pane fills the content layer.
    fn render_pane(
        &self,
        pane: PaneId,
        focused: bool,
        in_split: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let (accent, muted) = (theme.primary, theme.muted_foreground);
        let terminal = self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.kind.is_session());
        div()
            .id(("pane", pane.0))
            .size_full()
            .when(in_split, |d| {
                d.rounded_lg()
                    .overflow_hidden()
                    .border_1()
                    .border_color(if focused {
                        accent.opacity(0.7)
                    } else {
                        surf.layer_border
                    })
                    .bg(if terminal { surf.terminal } else { surf.layer })
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| this.focus_pane(pane, window, cx)),
            )
            .map(|d| match self.contents.get(&pane) {
                Some(view) => d.child(view.clone()),
                None => d
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(muted)
                    .child(t!("tabs.empty_pane").to_string()),
            })
            .into_any_element()
    }
}

impl Render for TabsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) {
            let focus = self.active_focus();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let surf = super::style::surfaces(cx);
        let terminal = self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.kind.is_session());
        let split = self
            .tabs
            .get(self.active)
            .is_some_and(|t| !matches!(t.root, PaneNode::Leaf(_)));
        let body = match self.tabs.get(self.active) {
            Some(tab) => self.render_node(&tab.root, tab.focused, &[], cx),
            None => div()
                .size_full()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_2()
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
                .into_any_element(),
        };
        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .key_context("Tabs")
            .track_focus(&self.focus)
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
                            .bg(if terminal { surf.terminal } else { surf.layer })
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

    #[test]
    fn tear_off_needs_distance_from_the_bar() {
        let bar = Bounds::new(point(px(200.), px(0.)), size(px(600.), px(40.)));
        // On the bar and just next to it: no tear-off.
        assert!(!tears_off(bar, point(px(300.), px(20.))));
        assert!(!tears_off(bar, point(px(300.), px(40. + TEAR_OFF - 1.))));
        assert!(!tears_off(bar, point(px(200. - TEAR_OFF + 1.), px(20.))));
        // Well below, beside, or outside the window (negative).
        assert!(tears_off(bar, point(px(300.), px(40. + TEAR_OFF + 1.))));
        assert!(tears_off(bar, point(px(900.), px(20.))));
        assert!(tears_off(bar, point(px(300.), px(-80.))));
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
}
