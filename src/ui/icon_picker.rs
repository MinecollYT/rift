//! Icon picker dialog for connections, folders and macros: a search field over a
//! grouped grid of [`conn_icons::CATALOG`], with a "Default" cell first.
//!
//! Keyboard: typing filters, Down (or Tab) moves into the grid, arrows,
//! Home and End move, Enter or Space picks, Esc closes. Enter in the search
//! field picks the highlighted (first) match.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::dialog::Confirm;
use gpui_component::input::{Input, InputEvent, InputState, MoveDown};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, WindowExt as _,
};
use rust_i18n::t;

use super::conn_icons::{self, CATALOG, ConnIcon, Group};

/// What the icon is for; decides the default cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Connection,
    Folder,
    Macro,
}

const COLS: usize = 10;
const CELL: f32 = 40.;
const GAP: f32 = 4.;

type OnPick = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// One grid line: a section title or up to [`COLS`] items.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Header(Group),
    Cells(Vec<usize>),
}

/// The items (`None` = default) and lines shown for `query`.
fn layout(query: &str) -> (Vec<Option<&'static ConnIcon>>, Vec<Line>) {
    let query = query.trim().to_lowercase();
    let mut items: Vec<Option<&'static ConnIcon>> = Vec::new();
    let mut lines = Vec::new();
    if query.is_empty() {
        items.push(None);
        lines.push(Line::Cells(vec![0]));
    }
    for group in Group::ALL {
        let start = items.len();
        items.extend(
            CATALOG
                .iter()
                .filter(|i| i.group == group && (query.is_empty() || i.matches(&query)))
                .map(Some),
        );
        if items.len() == start {
            continue;
        }
        lines.push(Line::Header(group));
        let ixs: Vec<usize> = (start..items.len()).collect();
        lines.extend(ixs.chunks(COLS).map(|c| Line::Cells(c.to_vec())));
    }
    (items, lines)
}

/// Line and column of item `ix`.
fn position(lines: &[Line], ix: usize) -> Option<(usize, usize)> {
    lines.iter().enumerate().find_map(|(l, line)| match line {
        Line::Cells(c) => c.iter().position(|&i| i == ix).map(|col| (l, col)),
        Line::Header(_) => None,
    })
}

/// Item one cell line up (`delta` < 0) or down, same column where possible.
fn vertical(lines: &[Line], ix: usize, delta: isize) -> usize {
    let Some((line, col)) = position(lines, ix) else {
        return ix;
    };
    let mut l = line as isize;
    loop {
        l += delta.signum();
        if l < 0 || l as usize >= lines.len() {
            return ix;
        }
        if let Line::Cells(c) = &lines[l as usize] {
            return c[col.min(c.len() - 1)];
        }
    }
}

pub struct IconPicker {
    kind: Kind,
    current: Option<String>,
    search: Entity<InputState>,
    items: Vec<Option<&'static ConnIcon>>,
    lines: Vec<Line>,
    selected: Option<usize>,
    hovered: Option<usize>,
    grid_focus: FocusHandle,
    scroll: ScrollHandle,
    on_pick: OnPick,
    _subs: Vec<Subscription>,
}

/// Opens the picker as a dialog on top of whatever is open. `on_pick` gets
/// the chosen icon id, or `None` for the default; it is not called when the
/// dialog is cancelled.
pub fn open(
    window: &mut Window,
    cx: &mut App,
    kind: Kind,
    current: Option<String>,
    on_pick: impl Fn(Option<String>, &mut Window, &mut App) + 'static,
) {
    let on_pick: OnPick = Rc::new(on_pick);
    let picker = cx.new(|cx| IconPicker::new(kind, current, on_pick, window, cx));
    let search = picker.read(cx).search.clone();
    let first = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            search.update(cx, |s, cx| s.focus(window, cx));
        }
        dialog
            .title(t!("icon_picker.title").to_string())
            .w(px(COLS as f32 * (CELL + GAP) + 56.))
            // The theme background is cleared for Mica.
            .bg(cx.theme().popover)
            .child(picker.clone())
    });
}

impl IconPicker {
    fn new(
        kind: Kind,
        current: Option<String>,
        on_pick: OnPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("icon_picker.search").to_string())
        });
        let subs = vec![cx.subscribe_in(
            &search,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => this.refilter(cx),
                InputEvent::PressEnter { .. } => {
                    if let Some(ix) = this.selected {
                        this.pick(ix, window, cx);
                    }
                }
                _ => {}
            },
        )];
        let current = current.filter(|id| conn_icons::find(id).is_some());
        let mut this = Self {
            kind,
            current,
            search,
            items: Vec::new(),
            lines: Vec::new(),
            selected: None,
            hovered: None,
            grid_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            on_pick,
            _subs: subs,
        };
        this.refilter(cx);
        this
    }

    /// Index of the current icon in `items` (the default cell if none).
    fn current_ix(&self) -> Option<usize> {
        self.items.iter().position(|i| match (i, &self.current) {
            (None, None) => true,
            (Some(i), Some(c)) => i.id == c,
            _ => false,
        })
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        (self.items, self.lines) = layout(&query);
        self.hovered = None;
        // Unfiltered: start on the current icon; filtered: the first match.
        self.selected = if query.trim().is_empty() {
            self.current_ix()
        } else if self.items.is_empty() {
            None
        } else {
            Some(0)
        };
        self.reveal();
        cx.notify();
    }

    fn reveal(&self) {
        match self.selected.and_then(|ix| position(&self.lines, ix)) {
            // Show the section title with the first line of a section.
            Some((line, _)) => {
                let line = if line > 0 && matches!(self.lines[line - 1], Line::Header(_)) {
                    line - 1
                } else {
                    line
                };
                self.scroll.scroll_to_item(line);
            }
            None => self.scroll.scroll_to_item(0),
        }
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.items.len() {
            self.selected = Some(ix);
            self.reveal();
            cx.notify();
        }
    }

    fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(ix) else {
            return;
        };
        let id = item.map(|i| i.id.to_string());
        let on_pick = self.on_pick.clone();
        window.close_dialog(cx);
        on_pick(id, window, cx);
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        if m.control || m.alt || m.platform || self.items.is_empty() {
            return;
        }
        let last = self.items.len() - 1;
        let Some(ix) = self.selected else {
            if matches!(
                ev.keystroke.key.as_str(),
                "down" | "up" | "left" | "right" | "home" | "end"
            ) {
                self.select(0, cx);
                cx.stop_propagation();
            }
            return;
        };
        match ev.keystroke.key.as_str() {
            "left" => self.select(ix.saturating_sub(1), cx),
            "right" => self.select((ix + 1).min(last), cx),
            "up" => {
                let to = vertical(&self.lines, ix, -1);
                if to == ix && position(&self.lines, ix).is_some_and(|(l, _)| l <= 1) {
                    // Top line: back to the search field.
                    self.search.update(cx, |s, cx| s.focus(window, cx));
                } else {
                    self.select(to, cx);
                }
            }
            "down" => self.select(vertical(&self.lines, ix, 1), cx),
            "home" => self.select(0, cx),
            "end" => self.select(last, cx),
            "enter" | "space" => self.pick(ix, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn default_icon(&self) -> Icon {
        match self.kind {
            Kind::Connection => conn_icons::connection_icon(None),
            Kind::Folder => conn_icons::folder_icon(None, false),
            Kind::Macro => conn_icons::macro_icon(None),
        }
    }

    fn label(&self, ix: usize) -> String {
        match self.items.get(ix) {
            Some(Some(i)) => i.label(),
            Some(None) => t!("icon_picker.default").to_string(),
            None => String::new(),
        }
    }

    fn render_cell(&self, ix: usize, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let is_current = Some(ix) == self.current_ix();
        let is_selected = Some(ix) == self.selected;
        let icon = match self.items[ix] {
            Some(i) => i.icon(),
            None => self.default_icon(),
        };
        div()
            .id(ElementId::Integer(ix as u64))
            .size(px(CELL))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .border_2()
            .cursor_pointer()
            .border_color(if is_selected && focused {
                theme.ring
            } else if is_current {
                theme.primary
            } else {
                gpui::transparent_black()
            })
            .when(is_current, |d| d.bg(surf.selected))
            .when(!is_current, |d| {
                d.when(is_selected, |d| d.bg(surf.hover))
                    .hover(|s| s.bg(surf.hover))
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let now = hovered.then_some(ix);
                if *hovered || this.hovered == Some(ix) {
                    this.hovered = now;
                    cx.notify();
                }
            }))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.pick(ix, window, cx)),
            )
            .child(icon.size(px(22.)).text_color(theme.foreground))
    }
}

impl Render for IconPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let focused = self.grid_focus.is_focused(window);
        // The ring shows where Enter goes: in the grid, or while searching.
        let show_ring = focused || !self.search.read(cx).value().trim().is_empty();
        let max_h = (window.viewport_size().height - px(260.)).clamp(px(120.), px(400.));
        let mut lines = Vec::with_capacity(self.lines.len());
        for (l, line) in self.lines.iter().enumerate() {
            lines.push(match line {
                Line::Header(g) => div()
                    .pt_2()
                    .pb_1()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .child(t!(g.key()).to_string())
                    .into_any_element(),
                Line::Cells(cells) => {
                    let mut row = div().id(("icon-line", l)).h_flex().gap(px(GAP)).pb(px(GAP));
                    for &ix in cells {
                        row = row.child(self.render_cell(ix, show_ring, cx));
                    }
                    row.into_any_element()
                }
            });
        }
        let empty = self.items.is_empty();
        let footer: SharedString = match self.hovered.or(self.selected) {
            Some(ix) => self.label(ix).into(),
            None if empty => t!("icon_picker.no_matches").to_string().into(),
            None => SharedString::default(),
        };
        div()
            .v_flex()
            .gap_2()
            .child(
                div()
                    // Down in the search box moves on to the grid.
                    .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                        if this.selected.is_none() && !this.items.is_empty() {
                            this.selected = Some(0);
                        }
                        this.grid_focus.focus(window, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }))
                    .child(
                        Input::new(&self.search)
                            .cleanable(true)
                            .aria_label(t!("icon_picker.search").to_string())
                            .prefix(Icon::new(IconName::Search).small().text_color(muted)),
                    ),
            )
            .child(
                div()
                    .id("icon-grid")
                    .track_focus(&self.grid_focus)
                    .on_key_down(cx.listener(Self::key_down))
                    // The dialog binds Enter to Confirm (close); pick instead.
                    .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                        if let Some(ix) = this.selected {
                            this.pick(ix, window, cx);
                        }
                        cx.stop_propagation();
                    }))
                    .h(max_h)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(lines),
            )
            .child(
                div()
                    .h(px(20.))
                    .text_sm()
                    .text_color(muted)
                    .truncate()
                    .child(footer),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfiltered_layout_has_default_and_every_icon() {
        let (items, lines) = layout("");
        assert_eq!(items.len(), CATALOG.len() + 1);
        assert!(items[0].is_none());
        assert_eq!(lines[0], Line::Cells(vec![0]));
        let headers = lines
            .iter()
            .filter(|l| matches!(l, Line::Header(_)))
            .count();
        assert_eq!(headers, Group::ALL.len());
        for line in &lines {
            if let Line::Cells(c) = line {
                assert!(!c.is_empty() && c.len() <= COLS);
            }
        }
    }

    #[test]
    fn search_drops_default_and_empty_groups() {
        let (items, lines) = layout("Debian");
        assert!(items.iter().all(Option::is_some));
        assert!(items.iter().any(|i| i.unwrap().id == "debian"));
        assert!(lines.contains(&Line::Header(Group::Os)));
        assert!(!lines.contains(&Line::Header(Group::Cloud)));
        let (items, lines) = layout("qqqqqq");
        assert!(items.is_empty() && lines.is_empty());
    }

    #[test]
    fn vertical_moves_keep_column_and_skip_headers() {
        let (_, lines) = layout("");
        // Default (0) down: past the "General" header to its first line.
        assert_eq!(vertical(&lines, 0, 1), 1);
        assert_eq!(vertical(&lines, 1, -1), 0);
        // Second line of General, column 3.
        assert_eq!(vertical(&lines, 4, 1), 4 + COLS);
        assert_eq!(vertical(&lines, 4 + COLS, -1), 4);
        // Top stays put.
        assert_eq!(vertical(&lines, 0, -1), 0);
        // Last line of a group down to the next group's first line, column clamped.
        let general = CATALOG.iter().filter(|i| i.group == Group::General).count();
        let last_general = general; // items are 1-based after the default cell
        let next = vertical(&lines, last_general, 1);
        assert!(CATALOG[next - 1].group == Group::Hardware);
    }
}
