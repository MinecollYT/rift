//! Tab bar and split-pane area. Each pane hosts one view (later a terminal);
//! panes without a view show a placeholder.

use std::collections::HashMap;

use gpui::{
    AnyElement, AnyView, AppContext as _, ClickEvent, Context, FocusHandle, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _, px, relative,
    rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, IconName, Sizable as _, StyledExt as _};
use rust_i18n::t;

use super::panes::{Axis, CloseResult, Direction, PaneId, PaneNode};
use crate::keymap::cmd;
use crate::model::TagColor;
use crate::term::view::TerminalView;

/// Ratio change per resize shortcut press.
const RESIZE_STEP: f32 = 0.05;

pub struct Tab {
    pub title: String,
    pub color: Option<TagColor>,
    pub root: PaneNode,
    pub focused: PaneId,
}

pub struct TabsView {
    tabs: Vec<Tab>,
    active: usize,
    next_pane: u64,
    contents: HashMap<PaneId, AnyView>,
    /// Focus target of a pane's view (terminal), moved to on pane switches.
    pane_focus: HashMap<PaneId, FocusHandle>,
    /// The active pane changed: move keyboard focus on the next render.
    refocus: bool,
    focus: FocusHandle,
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
            tabs: Vec::new(),
            active: 0,
            next_pane: 1,
            contents: HashMap::new(),
            pane_focus: HashMap::new(),
            refocus: false,
            focus: cx.focus_handle(),
        }
    }

    /// Focus target that receives the tab/pane shortcuts.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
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
        color: Option<TagColor>,
        content: Option<AnyView>,
        cx: &mut Context<Self>,
    ) -> PaneId {
        let pane = self.alloc_pane();
        if let Some(view) = content {
            self.contents.insert(pane, view);
        }
        self.tabs.push(Tab {
            title: title.into(),
            color,
            root: PaneNode::Leaf(pane),
            focused: pane,
        });
        self.active = self.tabs.len() - 1;
        self.refocus = true;
        cx.notify();
        pane
    }

    /// Opens a new tab. Debug builds connect it to `RIFT_DEV_CONNECT` (see
    /// `term::view::dev_target`); otherwise the tab stays empty until the
    /// connection list opens sessions (Task 10).
    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx
            .try_global::<crate::ConfigLoad>()
            .map(|c| c.0.value().settings.clone())
            .unwrap_or_default();
        let Some(target) = crate::term::view::dev_target(&settings) else {
            self.open_tab(t!("tabs.new_tab"), None, None, cx);
            return;
        };
        let title = target.conn.name.clone();
        let view = cx.new(|cx| TerminalView::connect(target, &settings, window, cx));
        let focus = view.read(cx).focus_handle().clone();
        let pane = self.open_tab(title, None, Some(view.into()), cx);
        self.set_pane_focus(pane, focus);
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
        if ix >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(ix);
        for pane in tab.root.leaves() {
            self.contents.remove(&pane);
            self.pane_focus.remove(&pane);
        }
        if self.active > ix || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.refocus = true;
        cx.notify();
    }

    /// Closes the focused pane of the active tab; the last pane closes the tab.
    fn close_focused_pane(&mut self, cx: &mut Context<Self>) {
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

    fn cycle(&mut self, step: isize, cx: &mut Context<Self>) {
        let n = self.tabs.len() as isize;
        if n > 0 {
            self.activate((self.active as isize + step).rem_euclid(n) as usize, cx);
        }
    }

    fn focus_dir(&mut self, dir: Direction, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && let Some(pane) = tab.root.neighbor(tab.focused, dir)
        {
            tab.focused = pane;
            self.refocus = true;
            cx.notify();
        }
    }

    fn resize(&mut self, dir: Direction, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && tab.root.resize(tab.focused, dir, RESIZE_STEP)
        {
            cx.notify();
        }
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
        let (tab_active, tab_active_fg, tab_fg, hover) = (
            theme.tab_active,
            theme.tab_active_foreground,
            theme.tab_foreground,
            theme.secondary_hover,
        );
        let tabs = self.tabs.iter().enumerate().map(|(ix, tab)| {
            let active = ix == self.active;
            div()
                .id(("tab", ix))
                .h_flex()
                .flex_shrink(1.)
                .min_w(px(72.))
                .max_w(px(220.))
                .h(px(28.))
                .gap_1p5()
                .pl_2()
                .pr_1()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .map(|d| {
                    if active {
                        d.bg(tab_active).text_color(tab_active_fg)
                    } else {
                        d.text_color(tab_fg).hover(|s| s.bg(hover))
                    }
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.activate(ix, cx)))
                .when_some(tab.color, |d, c| {
                    d.child(
                        div()
                            .flex_none()
                            .size(px(8.))
                            .rounded_full()
                            .bg(tag_color(c)),
                    )
                })
                .child(div().flex_1().min_w_0().truncate().child(tab.title.clone()))
                .child(
                    Button::new(("close-tab", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip(t!("tabs.close_tab").to_string())
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.close_tab(ix, cx);
                        })),
                )
        });
        div()
            .h_flex()
            .flex_none()
            .min_w_0()
            .h(px(34.))
            .gap_1()
            .px_1()
            .children(tabs)
            .child(
                Button::new("new-tab")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .tooltip(t!("tabs.new_tab").to_string())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.new_tab(window, cx);
                    })),
            )
    }

    fn render_node(&self, node: &PaneNode, focused: PaneId, cx: &mut Context<Self>) -> AnyElement {
        match node {
            PaneNode::Leaf(pane) => self.render_pane(*pane, *pane == focused, cx),
            PaneNode::Split { axis, ratio, a, b } => {
                let ratio = super::panes::clamp_ratio(*ratio);
                let border = cx.theme().border;
                let first = self.render_node(a, focused, cx);
                let second = self.render_node(b, focused, cx);
                let (container, first_box, divider, second_box) = match axis {
                    Axis::Horizontal => (
                        div().h_flex(),
                        div().h_full().flex_none().w(relative(ratio)),
                        div().h_full().w(px(1.)),
                        div().h_full().flex_1().min_w_0(),
                    ),
                    Axis::Vertical => (
                        div().v_flex(),
                        div().w_full().flex_none().h(relative(ratio)),
                        div().w_full().h(px(1.)),
                        div().w_full().flex_1().min_h_0(),
                    ),
                };
                container
                    .size_full()
                    .child(first_box.min_w_0().min_h_0().child(first))
                    .child(divider.flex_none().bg(border))
                    .child(second_box.child(second))
                    .into_any_element()
            }
        }
    }

    fn render_pane(&self, pane: PaneId, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let ring = if focused {
            theme.primary
        } else {
            gpui::transparent_black()
        };
        let muted = theme.muted_foreground;
        div()
            .id(("pane", pane.0))
            .size_full()
            .border_1()
            .border_color(ring)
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
        let body = match self.tabs.get(self.active) {
            Some(tab) => self.render_node(&tab.root, tab.focused, cx),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t!("tabs.no_tabs").to_string())
                .into_any_element(),
        };
        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .key_context("Tabs")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &cmd::NewTab, window, cx| {
                this.new_tab(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &cmd::CloseTab, _, cx| this.close_tab(this.active, cx)),
            )
            .on_action(cx.listener(|this, _: &cmd::ClosePane, _, cx| this.close_focused_pane(cx)))
            .on_action(cx.listener(|this, _: &cmd::NextTab, _, cx| this.cycle(1, cx)))
            .on_action(cx.listener(|this, _: &cmd::PrevTab, _, cx| this.cycle(-1, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab1, _, cx| this.activate(0, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab2, _, cx| this.activate(1, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab3, _, cx| this.activate(2, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab4, _, cx| this.activate(3, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab5, _, cx| this.activate(4, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab6, _, cx| this.activate(5, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab7, _, cx| this.activate(6, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab8, _, cx| this.activate(7, cx)))
            .on_action(cx.listener(|this, _: &cmd::GotoTab9, _, cx| this.activate(8, cx)))
            .on_action(cx.listener(|this, _: &cmd::SplitRight, _, cx| {
                this.split_focused(Axis::Horizontal, None, cx);
            }))
            .on_action(cx.listener(|this, _: &cmd::SplitDown, _, cx| {
                this.split_focused(Axis::Vertical, None, cx);
            }))
            .on_action(
                cx.listener(|this, _: &cmd::FocusLeft, _, cx| this.focus_dir(Direction::Left, cx)),
            )
            .on_action(
                cx.listener(|this, _: &cmd::FocusRight, _, cx| {
                    this.focus_dir(Direction::Right, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &cmd::FocusUp, _, cx| this.focus_dir(Direction::Up, cx)),
            )
            .on_action(
                cx.listener(|this, _: &cmd::FocusDown, _, cx| this.focus_dir(Direction::Down, cx)),
            )
            .on_action(
                cx.listener(|this, _: &cmd::ResizePaneLeft, _, cx| {
                    this.resize(Direction::Left, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &cmd::ResizePaneRight, _, cx| {
                this.resize(Direction::Right, cx)
            }))
            .on_action(
                cx.listener(|this, _: &cmd::ResizePaneUp, _, cx| this.resize(Direction::Up, cx)),
            )
            .on_action(
                cx.listener(|this, _: &cmd::ResizePaneDown, _, cx| {
                    this.resize(Direction::Down, cx)
                }),
            )
            .on_action(
                cx.listener(|_, _: &cmd::ToggleFullscreen, window, _| window.toggle_fullscreen()),
            )
            .child(self.render_tab_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
