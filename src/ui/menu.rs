//! Rift's own context and dropdown menus, drawn like Windows 11 flyouts:
//! 8 px corners, a 1 px hairline border, a soft shadow, a translucent surface
//! (with Mica/Acrylic), 32 px rows with icon, label and shortcut.
//!
//! Placement never touches an edge: a menu keeps [`MARGIN`] from the window
//! and from the area it opens in (pane, sidebar list, settings content). It
//! flips to the other side of the click or trigger when there is no room and
//! is clamped after that. Areas register their bounds every frame through
//! [`area`] (and every [`ContextMenuExt::context_menu`] element); [`layer`]
//! starts each frame and draws the open menu.
//!
//! One menu is open at a time. Keyboard: Up/Down/Home/End move, Enter/Space
//! activate, Esc closes; focus returns to where it was.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Action, AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, FocusHandle, Font, Global,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement,
    Pixels, Point, SharedString, Size, StatefulInteractiveElement, Styled, TextRun, Window,
    anchored, canvas, deferred, div, hsla, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::button::Button;
use gpui_component::kbd::Kbd;
use gpui_component::menu::ShowContextMenu;
use gpui_component::{ActiveTheme as _, Icon, IconName, Theme};

use crate::model::Backdrop;

/// Distance a menu keeps from the window and from its area.
pub const MARGIN: f32 = 8.;
/// Gap between a dropdown and its trigger.
const TRIGGER_GAP: f32 = 4.;
const RADIUS: f32 = 8.;
const PAD: f32 = 4.;
const BORDER: f32 = 1.;
const ITEM_H: f32 = 32.;
const SEP_H: f32 = 9.;
const LABEL_H: f32 = 28.;
const ITEM_PX: f32 = 12.;
const ICON: f32 = 16.;
const ICON_GAP: f32 = 12.;
const SHORTCUT_GAP: f32 = 32.;
const MIN_W: f32 = 180.;
const TEXT: f32 = 14.;
const TEXT_SMALL: f32 = 12.;

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// One clickable row.
pub struct MenuItem {
    icon: Option<Icon>,
    label: SharedString,
    shortcut: Option<SharedString>,
    disabled: bool,
    checked: bool,
    on_click: Option<Handler>,
    action: Option<Box<dyn Action>>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            icon: None,
            label: label.into(),
            shortcut: None,
            disabled: false,
            checked: false,
            on_click: None,
            action: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Shortcut hint shown at the right, e.g. "F2".
    pub fn shortcut(mut self, text: impl Into<SharedString>) -> Self {
        self.shortcut = Some(text.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows a check mark in the icon column.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

enum Entry {
    Item(MenuItem),
    Separator,
    Label(SharedString),
}

/// Menu contents, built when the menu opens.
#[derive(Default)]
pub struct Menu {
    entries: Vec<Entry>,
    min_w: Option<Pixels>,
    action_context: Option<FocusHandle>,
}

impl Menu {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }

    /// Separator line; leading, trailing and doubled ones are dropped.
    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Separator);
        self
    }

    /// Small heading row.
    pub fn label(mut self, text: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Label(text.into()));
        self
    }

    pub fn min_w(mut self, w: Pixels) -> Self {
        self.min_w = Some(w);
        self
    }

    /// Focus that action items dispatch to (and look their shortcut up in).
    pub fn action_context(mut self, focus: FocusHandle) -> Self {
        self.action_context = Some(focus);
        self
    }

    /// Item that dispatches `action`; its key binding is shown as shortcut.
    pub fn action(mut self, label: impl Into<SharedString>, icon: impl Into<Icon>, action: Box<dyn Action>) -> Self {
        let mut item = MenuItem::new(label).icon(icon);
        item.action = Some(action);
        self.entries.push(Entry::Item(item));
        self
    }

    fn cleaned(self) -> (Vec<Entry>, Option<Pixels>, Option<FocusHandle>) {
        let mut out: Vec<Entry> = Vec::with_capacity(self.entries.len());
        for e in self.entries {
            let sep = matches!(e, Entry::Separator);
            if sep && matches!(out.last(), None | Some(Entry::Separator)) {
                continue;
            }
            out.push(e);
        }
        if matches!(out.last(), Some(Entry::Separator)) {
            out.pop();
        }
        (out, self.min_w, self.action_context)
    }
}

/// Where a menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// At a point (right-click): down and right of it, flipped if needed.
    At(Point<Pixels>),
    /// Under a trigger (dropdown), flipped above it if needed.
    Below {
        trigger: Bounds<Pixels>,
        align_right: bool,
    },
}

impl Anchor {
    fn point(&self) -> Point<Pixels> {
        match self {
            Anchor::At(p) => *p,
            Anchor::Below { trigger, .. } => trigger.center(),
        }
    }
}

struct Row {
    icon: Option<Icon>,
    label: SharedString,
    shortcut: Option<SharedString>,
    disabled: bool,
    checked: bool,
    run: Option<Handler>,
}

enum Resolved {
    Item(Row),
    Separator,
    Label(SharedString),
}

struct Open {
    entries: Rc<Vec<Resolved>>,
    origin: Point<Pixels>,
    size: Size<Pixels>,
    has_icons: bool,
    selected: Option<usize>,
    focus: FocusHandle,
    restore: Option<FocusHandle>,
}

#[derive(Default)]
struct MenuLayer {
    areas: Vec<Bounds<Pixels>>,
    open: Option<Open>,
}

impl Global for MenuLayer {}

fn state(cx: &mut App) -> &mut MenuLayer {
    cx.default_global::<MenuLayer>()
}

/// Draws the open menu and starts each frame's area list. Put it as the
/// first child of the window's root view (it takes no space).
pub fn layer(cx: &App) -> AnyElement {
    let menu = cx
        .try_global::<MenuLayer>()
        .and_then(|s| s.open.as_ref())
        .map(|o| render_open(o, cx));
    div()
        .absolute()
        .size_0()
        .child(
            canvas(
                |_, _, cx| {
                    if cx.has_global::<MenuLayer>() {
                        state(cx).areas.clear();
                    }
                },
                |_, _, _, _| {},
            )
            .size_0(),
        )
        .children(menu)
        .into_any_element()
}

/// Registers the parent's bounds as a menu area (absolute, takes no space;
/// the parent should not scroll).
pub fn area() -> impl IntoElement {
    canvas(|bounds, _, cx| state(cx).areas.push(bounds), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// Opens `menu` at `anchor`, replacing an open one.
pub fn open(menu: Menu, anchor: Anchor, window: &mut Window, cx: &mut App) {
    let (entries, min_w, ctx) = menu.cleaned();
    if !entries.iter().any(|e| matches!(e, Entry::Item(_))) {
        return;
    }
    let resolved: Vec<Resolved> = entries
        .into_iter()
        .map(|e| match e {
            Entry::Separator => Resolved::Separator,
            Entry::Label(l) => Resolved::Label(l),
            Entry::Item(item) => Resolved::Item(resolve(item, ctx.as_ref(), window)),
        })
        .collect();
    let has_icons = resolved
        .iter()
        .any(|e| matches!(e, Resolved::Item(r) if r.icon.is_some() || r.checked));
    let min_w = match anchor {
        Anchor::Below { trigger, .. } => min_w.unwrap_or(px(0.)).max(trigger.size.width),
        Anchor::At(_) => min_w.unwrap_or(px(0.)),
    };
    let natural = measure(&resolved, has_icons, min_w, window, cx);
    let viewport = window.viewport_size();
    let area = pick_area(&state(cx).areas, anchor.point(), natural);
    let (origin, size) = place(anchor, natural, area, viewport);
    let restore = window.focused(cx);
    let focus = cx.focus_handle();
    window.focus(&focus, cx);
    let first = resolved
        .iter()
        .position(|e| matches!(e, Resolved::Item(r) if !r.disabled));
    state(cx).open = Some(Open {
        entries: Rc::new(resolved),
        origin,
        size,
        has_icons,
        // Keyboard users start on the first item, like Windows menus.
        selected: window.last_input_was_keyboard().then_some(first).flatten(),
        focus,
        restore,
    });
    window.refresh();
}

/// Closes the open menu (if any) and gives the focus back.
pub fn close(window: &mut Window, cx: &mut App) {
    if let Some(open) = state(cx).open.take() {
        if let Some(f) = open.restore {
            window.focus(&f, cx);
        }
        window.refresh();
    }
}

fn resolve(item: MenuItem, ctx: Option<&FocusHandle>, window: &Window) -> Row {
    let mut shortcut = item.shortcut;
    let mut run = item.on_click;
    if let Some(action) = item.action {
        if shortcut.is_none() {
            let binding = match ctx {
                Some(f) => window.highest_precedence_binding_for_action_in(action.as_ref(), f),
                None => window.highest_precedence_binding_for_action(action.as_ref()),
            };
            shortcut = binding.and_then(|b| {
                b.keystrokes().first().map(|k| {
                    Kbd::format(&gpui::Keystroke {
                        modifiers: *k.modifiers(),
                        key: k.key().into(),
                        key_char: None,
                    })
                    .into()
                })
            });
        }
        let ctx = ctx.cloned();
        run = Some(Rc::new(move |window, cx| match &ctx {
            Some(f) => f.dispatch_action(action.as_ref(), window, cx),
            None => window.dispatch_action(action.boxed_clone(), cx),
        }));
    }
    Row {
        icon: item.icon,
        label: item.label,
        shortcut,
        disabled: item.disabled || run.is_none(),
        checked: item.checked,
        run,
    }
}

fn text_width(text: &str, size: f32, font: &Font, window: &Window) -> Pixels {
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color: hsla(0., 0., 0., 1.),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .layout_line(text, px(size), &[run], None)
        .width
}

/// Exact menu size: the rows have fixed heights, widths come from the text.
fn measure(
    entries: &[Resolved],
    has_icons: bool,
    min_w: Pixels,
    window: &Window,
    cx: &App,
) -> Size<Pixels> {
    let font = gpui::font(cx.theme().font_family.clone());
    let (mut label_w, mut key_w, mut h) = (px(0.), px(0.), 0.);
    for e in entries {
        match e {
            Resolved::Separator => h += SEP_H,
            Resolved::Label(l) => {
                h += LABEL_H;
                label_w = label_w.max(text_width(l, TEXT_SMALL, &font, window));
            }
            Resolved::Item(r) => {
                h += ITEM_H;
                label_w = label_w.max(text_width(&r.label, TEXT, &font, window));
                if let Some(s) = &r.shortcut {
                    key_w = key_w.max(text_width(s, TEXT_SMALL, &font, window));
                }
            }
        }
    }
    let mut w = 2. * (PAD + BORDER + ITEM_PX) + f32::from(label_w).ceil() + 2.;
    if has_icons {
        w += ICON + ICON_GAP;
    }
    if key_w > px(0.) {
        w += SHORTCUT_GAP + f32::from(key_w).ceil();
    }
    let w = px(w.max(MIN_W)).max(min_w);
    size(w, px(h + 2. * (PAD + BORDER)))
}

/// The smallest registered area that contains `at` and is wide enough for
/// the menu with margins on both sides.
fn pick_area(areas: &[Bounds<Pixels>], at: Point<Pixels>, menu: Size<Pixels>) -> Option<Bounds<Pixels>> {
    areas
        .iter()
        .filter(|a| a.contains(&at) && a.size.width >= menu.width + px(2. * MARGIN))
        .min_by(|a, b| {
            let area = |x: &Bounds<Pixels>| f32::from(x.size.width) * f32::from(x.size.height);
            let (sa, sb) = (area(a), area(b));
            sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
        })
        .copied()
}

/// Origin and (possibly height-capped) size of a menu of `menu` size opened
/// at `anchor`, kept [`MARGIN`] inside `area` (per axis, if it fits there)
/// and always inside the window.
pub fn place(
    anchor: Anchor,
    menu: Size<Pixels>,
    area: Option<Bounds<Pixels>>,
    window: Size<Pixels>,
) -> (Point<Pixels>, Size<Pixels>) {
    let m = px(MARGIN);
    let win = (m, m, window.width - m, window.height - m);
    let h = menu.height.min((win.3 - win.1).max(px(0.)));
    let w = menu.width.min((win.2 - win.0).max(px(0.)));
    let inner = area.map(|a| {
        (
            (a.left() + m).max(win.0),
            (a.top() + m).max(win.1),
            (a.right() - m).min(win.2),
            (a.bottom() - m).min(win.3),
        )
    });
    // Per axis: the area if the menu fits there, else the window.
    let (l, r) = match inner {
        Some((l, _, r, _)) if r - l >= w => (l, r),
        _ => (win.0, win.2),
    };
    let (t, b) = match inner {
        Some((_, t, _, b)) if b - t >= h => (t, b),
        _ => (win.1, win.3),
    };
    let clamp = |v: Pixels, lo: Pixels, hi: Pixels| v.min(hi).max(lo);
    let (x, y) = match anchor {
        Anchor::At(p) => {
            let x = if p.x + w > r { p.x - w } else { p.x };
            let y = if p.y + h > b { p.y - h } else { p.y };
            (x, y)
        }
        Anchor::Below {
            trigger,
            align_right,
        } => {
            let gap = px(TRIGGER_GAP);
            let x = if align_right {
                trigger.right() - w
            } else {
                trigger.left()
            };
            let below = trigger.bottom() + gap;
            let above = trigger.top() - gap - h;
            let y = if below + h <= b || above < t {
                below
            } else {
                above
            };
            (x, y)
        }
    };
    (
        point(clamp(x, l, r - w), clamp(y, t, b - h)),
        size(w, h),
    )
}

fn dark(cx: &App) -> bool {
    cx.theme().is_dark()
}

/// Popup surfaces for the current theme and backdrop, also used by
/// gpui-component's selects, tooltips, notifications and Rift's dialogs:
/// Windows 11 flyout gray, translucent with Mica/Acrylic, opaque with Solid.
/// Call after every theme or backdrop change.
pub fn apply_popup_theme(backdrop: Backdrop, cx: &mut App) {
    let translucent = backdrop != Backdrop::Solid;
    let theme = Theme::global_mut(cx);
    let is_dark = theme.mode.is_dark();
    let (base, alpha): (gpui::Hsla, f32) = match (is_dark, translucent) {
        (true, true) => (gpui::rgb(0x2b2b2b).into(), 0.86),
        (true, false) => (gpui::rgb(0x2c2c2c).into(), 1.),
        (false, true) => (gpui::rgb(0xf9f9f9).into(), 0.84),
        (false, false) => (gpui::rgb(0xf9f9f9).into(), 1.),
    };
    let popover = base.opacity(alpha);
    theme.colors.popover = popover;
    theme.tokens.popover = popover.into();
    theme.radius_lg = px(RADIUS);
}

fn border(cx: &App) -> gpui::Hsla {
    if dark(cx) {
        hsla(0., 0., 1., 0.09)
    } else {
        hsla(0., 0., 0., 0.1)
    }
}

/// Soft Windows 11 flyout shadow (GPUI blur is the gaussian sigma, half the
/// CSS blur).
pub fn flyout_shadow(cx: &App) -> Vec<BoxShadow> {
    let a = if dark(cx) { 0.36 } else { 0.16 };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., a),
            offset: point(px(0.), px(8.)),
            blur_radius: px(8.),
            spread_radius: px(-2.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., a * 0.5),
            offset: point(px(0.), px(1.)),
            blur_radius: px(1.5),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// Common flyout surface: rounded, bordered, shadowed, translucent.
pub fn flyout(cx: &App) -> Div {
    div()
        .bg(cx.theme().popover)
        .text_color(cx.theme().popover_foreground)
        .border_1()
        .border_color(border(cx))
        .rounded(px(RADIUS))
        .shadow(flyout_shadow(cx))
}

fn select(ix: Option<usize>, window: &mut Window, cx: &mut App) {
    if let Some(o) = state(cx).open.as_mut()
        && o.selected != ix
    {
        o.selected = ix;
        window.refresh();
    }
}

fn step(delta: isize, window: &mut Window, cx: &mut App) {
    let Some(o) = state(cx).open.as_ref() else {
        return;
    };
    let enabled: Vec<usize> = o
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, Resolved::Item(r) if !r.disabled))
        .map(|(i, _)| i)
        .collect();
    if enabled.is_empty() {
        return;
    }
    let pos = o.selected.and_then(|s| enabled.iter().position(|i| *i == s));
    let next = match (pos, delta) {
        (_, isize::MIN) => 0,
        (_, isize::MAX) => enabled.len() - 1,
        (None, d) if d > 0 => 0,
        (None, _) => enabled.len() - 1,
        (Some(p), d) => (p as isize + d).rem_euclid(enabled.len() as isize) as usize,
    };
    select(Some(enabled[next]), window, cx);
}

fn activate(ix: usize, window: &mut Window, cx: &mut App) {
    let run = state(cx).open.as_ref().and_then(|o| match o.entries.get(ix) {
        Some(Resolved::Item(r)) if !r.disabled => r.run.clone(),
        _ => None,
    });
    if let Some(run) = run {
        close(window, cx);
        run(window, cx);
    }
}

fn key_down(ev: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    match ev.keystroke.key.as_str() {
        "down" => step(1, window, cx),
        "up" => step(-1, window, cx),
        "home" | "pageup" => step(isize::MIN, window, cx),
        "end" | "pagedown" => step(isize::MAX, window, cx),
        "tab" => step(if ev.keystroke.modifiers.shift { -1 } else { 1 }, window, cx),
        "enter" | "space" => {
            if let Some(ix) = state(cx).open.as_ref().and_then(|o| o.selected) {
                activate(ix, window, cx);
            }
        }
        "escape" => close(window, cx),
        _ => return,
    }
    cx.stop_propagation();
}

fn render_open(o: &Open, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (fg, muted) = (theme.popover_foreground, theme.muted_foreground);
    let hover = if dark(cx) {
        hsla(0., 0., 1., 0.07)
    } else {
        hsla(0., 0., 0., 0.05)
    };
    let divider = border(cx);
    let content_h = o.size.height - px(2. * BORDER);
    let rows = o.entries.iter().enumerate().map(|(ix, e)| match e {
        Resolved::Separator => div()
            .h(px(SEP_H))
            .mx(px(-PAD))
            .flex()
            .items_center()
            .child(div().h(px(1.)).w_full().bg(divider))
            .into_any_element(),
        Resolved::Label(l) => div()
            .h(px(LABEL_H))
            .px(px(ITEM_PX))
            .flex()
            .items_end()
            .pb(px(4.))
            .text_size(px(TEXT_SMALL))
            .text_color(muted)
            .child(l.clone())
            .into_any_element(),
        Resolved::Item(r) => {
            let selected = o.selected == Some(ix);
            div()
                .id(("rift-menu-item", ix))
                .h(px(ITEM_H))
                .flex_none()
                .px(px(ITEM_PX))
                .flex()
                .items_center()
                .gap(px(ICON_GAP))
                .rounded(px(4.))
                .text_size(px(TEXT))
                .text_color(if r.disabled { muted.opacity(0.7) } else { fg })
                .when(selected, |d| d.bg(hover))
                .when(!r.disabled, |d| {
                    d.on_hover(move |hovered, window, cx| {
                        if *hovered {
                            select(Some(ix), window, cx)
                        }
                    })
                    .on_click(move |_: &ClickEvent, window, cx| activate(ix, window, cx))
                })
                .when(o.has_icons, |d| {
                    let icon = if r.checked {
                        Some(Icon::new(IconName::Check))
                    } else {
                        r.icon.clone()
                    };
                    d.child(
                        div()
                            .flex_none()
                            .size(px(ICON))
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(icon.map(|i| {
                                i.size(px(ICON)).text_color(if r.disabled || !r.checked {
                                    if r.disabled { muted.opacity(0.7) } else { muted }
                                } else {
                                    fg
                                })
                            })),
                    )
                })
                .child(div().flex_1().min_w_0().truncate().child(r.label.clone()))
                .children(r.shortcut.clone().map(|s| {
                    div()
                        .flex_none()
                        .pl(px(SHORTCUT_GAP - ICON_GAP))
                        .text_size(px(TEXT_SMALL))
                        .text_color(muted)
                        .child(s)
                }))
                .into_any_element()
        }
    });
    let surface = flyout(cx)
        .id("rift-menu")
        .track_focus(&o.focus)
        .key_context("RiftMenu")
        .on_key_down(|ev: &KeyDownEvent, window, cx| key_down(ev, window, cx))
        .on_mouse_down_out(|_: &MouseDownEvent, window, cx| close(window, cx))
        .on_hover(|hovered, window, cx| {
            if !*hovered && !window.last_input_was_keyboard() {
                select(None, window, cx)
            }
        })
        .occlude()
        .w(o.size.width)
        .h(o.size.height)
        .overflow_hidden()
        .child(
            div()
                .id("rift-menu-rows")
                .h(content_h)
                .overflow_y_scroll()
                .p(px(PAD))
                .flex()
                .flex_col()
                .children(rows),
        );
    deferred(anchored().position(o.origin).child(surface))
        .with_priority(3)
        .into_any_element()
}

/// Right-click (and Shift+F10) menu on any element.
pub trait ContextMenuExt: InteractiveElement + ParentElement + Sized {
    fn context_menu(self, f: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static) -> Self {
        let f = Rc::new(f);
        let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let (f2, b2) = (f.clone(), bounds.clone());
        let mut this = self.on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            let menu = f(Menu::new(), window, cx);
            open(menu, Anchor::At(ev.position), window, cx);
        });
        this.interactivity().on_action(move |_: &ShowContextMenu, window, cx| {
            let Some(b) = b2.get() else {
                cx.propagate();
                return;
            };
            let menu = f2(Menu::new(), window, cx);
            open(menu, Anchor::At(b.origin + point(px(16.), px(16.))), window, cx);
        });
        this.child(
            canvas(
                move |b, _, cx| {
                    bounds.set(Some(b));
                    state(cx).areas.push(b);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }
}

impl<E: InteractiveElement + ParentElement + Sized> ContextMenuExt for E {}

/// Dropdown menu on a button. Returns a wrapper; size it like the button
/// should be (e.g. `.w_full()`).
pub trait DropdownMenuExt {
    fn dropdown_menu(self, f: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static) -> Div;
    fn dropdown_menu_with_anchor(
        self,
        anchor: gpui::Anchor,
        f: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Div;
}

impl DropdownMenuExt for Button {
    fn dropdown_menu(self, f: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static) -> Div {
        self.dropdown_menu_with_anchor(gpui::Anchor::TopLeft, f)
    }

    fn dropdown_menu_with_anchor(
        self,
        anchor: gpui::Anchor,
        f: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Div {
        let align_right = matches!(anchor, gpui::Anchor::TopRight | gpui::Anchor::BottomRight);
        let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let b2 = bounds.clone();
        div()
            .relative()
            .flex()
            .child(self.w_full().on_click(move |_: &ClickEvent, window, cx| {
                let Some(trigger) = b2.get() else { return };
                let menu = f(Menu::new(), window, cx);
                open(menu, Anchor::Below { trigger, align_right }, window, cx);
            }))
            .child(
                canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Bounds;

    fn win() -> Size<Pixels> {
        size(px(800.), px(600.))
    }
    fn menu() -> Size<Pixels> {
        size(px(200.), px(150.))
    }

    #[test]
    fn opens_down_right_of_the_click() {
        let (o, s) = place(Anchor::At(point(px(100.), px(100.))), menu(), None, win());
        assert_eq!(o, point(px(100.), px(100.)));
        assert_eq!(s, menu());
    }

    #[test]
    fn flips_at_right_and_bottom_window_edge() {
        let (o, _) = place(Anchor::At(point(px(790.), px(590.))), menu(), None, win());
        assert_eq!(o, point(px(590.), px(440.)));
    }

    #[test]
    fn keeps_margin_in_small_windows() {
        let small = size(px(250.), px(120.));
        let (o, s) = place(Anchor::At(point(px(200.), px(100.))), menu(), None, small);
        assert_eq!(o.x, px(MARGIN));
        assert_eq!(o.y, px(MARGIN));
        assert_eq!(s.width, px(200.));
        assert_eq!(s.height, px(120. - 2. * MARGIN));
    }

    #[test]
    fn stays_inside_its_area() {
        // Last pane: 400..800 x 40..600; click near its left edge, low.
        let area = Bounds::new(point(px(400.), px(40.)), size(px(400.), px(560.)));
        let (o, _) = place(Anchor::At(point(px(395.), px(580.))), menu(), Some(area), win());
        assert!(o.x >= px(408.));
        assert!(o.y + px(150.) <= px(592.));
    }

    #[test]
    fn dropdown_aligns_right_and_flips_above() {
        let trigger = Bounds::new(point(px(600.), px(560.)), size(px(140.), px(28.)));
        let anchor = Anchor::Below {
            trigger,
            align_right: true,
        };
        let (o, _) = place(anchor, menu(), None, win());
        assert_eq!(o.x, px(540.));
        assert_eq!(o.y, px(560. - TRIGGER_GAP - 150.));
    }

    #[test]
    fn area_too_narrow_falls_back_to_window() {
        let areas = [Bounds::new(point(px(0.), px(0.)), size(px(150.), px(600.)))];
        assert_eq!(pick_area(&areas, point(px(10.), px(10.)), menu()), None);
        let areas = [
            Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.))),
            Bounds::new(point(px(0.), px(0.)), size(px(300.), px(600.))),
        ];
        assert_eq!(pick_area(&areas, point(px(10.), px(10.)), menu()), Some(areas[1]));
    }

    #[test]
    fn separators_are_trimmed() {
        let (e, _, _) = Menu::new()
            .separator()
            .item(MenuItem::new("a"))
            .separator()
            .separator()
            .item(MenuItem::new("b"))
            .separator()
            .cleaned();
        assert_eq!(e.len(), 3);
    }
}
