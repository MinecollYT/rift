//! Command palette dialog (Ctrl+Shift+P): a search field over every command
//! the window offers, ranked by `crate::palette`. The entries are built by
//! the window (`app::palette_entries`); this module only shows and runs them.
//!
//! The list is gpui-component's `Command` widget (list box roles, selected
//! state for screen readers, Up/Down/Enter/Esc) inside a modal dialog, which
//! keeps the focus in the palette and gives it back on close.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement, Pixels, Render,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::command::{Command, CommandItem, CommandState};
use gpui_component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _};
use rust_i18n::t;

use crate::palette::{self, Recent};

/// What a command does when run. The palette is already closed then, and
/// the focus is back where it was before the palette opened.
pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// One entry of the palette.
#[derive(Clone)]
pub struct PaletteCommand {
    /// Stable id for the recently used list, e.g. `conn:<uuid>`.
    pub id: String,
    pub label: String,
    /// Muted text after the label (host, page, origin); also searched, with
    /// less weight than the label.
    pub detail: String,
    /// Shortcut shown on the right.
    pub keys: Option<String>,
    pub icon: Option<Icon>,
    pub run: Run,
}

impl PaletteCommand {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            detail: String::new(),
            keys: None,
            icon: None,
            run: Rc::new(run),
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn keys(mut self, keys: Option<String>) -> Self {
        self.keys = keys;
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// Builds entries from the typed text (e.g. "Quick connect user@host").
pub type ForQuery = Rc<dyn Fn(&str) -> Vec<PaletteCommand>>;

/// Everything the palette can show. Fill it with [`Self::add`] (fixed
/// entries, ranked by the query) and [`Self::add_for_query`] (entries made
/// from the query itself, listed first and not filtered).
#[derive(Default, Clone)]
pub struct PaletteCommands {
    fixed: Vec<PaletteCommand>,
    for_query: Vec<ForQuery>,
}

impl PaletteCommands {
    /// Adds one entry.
    pub fn add(&mut self, cmd: PaletteCommand) -> &mut Self {
        self.fixed.push(cmd);
        self
    }

    /// Adds a source of entries that depend on the typed text; it runs on
    /// every keystroke and should return nothing for text it does not handle.
    pub fn add_for_query(
        &mut self,
        f: impl Fn(&str) -> Vec<PaletteCommand> + 'static,
    ) -> &mut Self {
        self.for_query.push(Rc::new(f));
        self
    }

    /// Entries to show for `query`, in display order.
    pub fn shown(&self, query: &str, recent: &Recent) -> Vec<PaletteCommand> {
        let items: Vec<palette::Item> = self
            .fixed
            .iter()
            .map(|c| palette::Item {
                id: &c.id,
                label: &c.label,
                detail: &c.detail,
            })
            .collect();
        let ranked = palette::rank(&items, query, recent);
        let dynamic = if query.trim().is_empty() {
            Vec::new()
        } else {
            self.for_query
                .iter()
                .flat_map(|f| f(query.trim()))
                .collect()
        };
        dynamic
            .into_iter()
            .chain(ranked.into_iter().map(|i| self.fixed[i].clone()))
            .collect()
    }
}

/// The palette's content: the search field and the ranked list.
pub struct Palette {
    state: Entity<CommandState>,
    commands: PaletteCommands,
    recent: Rc<RefCell<Recent>>,
    shown: Vec<PaletteCommand>,
}

impl Palette {
    fn new(
        commands: PaletteCommands,
        recent: Rc<RefCell<Recent>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shown = commands.shown("", &recent.borrow());
        Self {
            state: cx.new(|cx| CommandState::new(window, cx)),
            commands,
            recent,
            shown,
        }
    }

    fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.shown = self.commands.shown(query, &self.recent.borrow());
        cx.notify();
    }

    fn run(&mut self, pos: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cmd) = self.shown.get(pos).cloned() else {
            return;
        };
        self.recent.borrow_mut().touch(&cmd.id);
        // Closing gives the focus back first, so the command acts on the
        // pane or field that had it.
        window.close_dialog(cx);
        (cmd.run)(window, cx);
    }
}

/// The detail next to `label`, unless the label already says it
/// ("Settings: About" needs no "Settings" behind it). It still counts
/// for matching.
fn shown_detail<'a>(label: &str, detail: &'a str) -> &'a str {
    if !detail.is_empty() && label.to_lowercase().contains(&detail.to_lowercase()) {
        ""
    } else {
        detail
    }
}

fn item(cmd: &PaletteCommand) -> CommandItem {
    let (label, detail, keys, icon) = (
        SharedString::from(cmd.label.clone()),
        shown_detail(&cmd.label, &cmd.detail).to_string(),
        cmd.keys.clone(),
        cmd.icon.clone(),
    );
    let shown_label = label.clone();
    CommandItem::new()
        // Also the row's accessible name.
        .label(label)
        .child(move |_, cx| {
            let muted = cx.theme().muted_foreground;
            div()
                .h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .when_some(icon.clone(), |d, i| {
                    d.child(i.small().flex_none().text_color(muted))
                })
                .child(
                    div()
                        .flex_none()
                        .max_w_3_4()
                        .truncate()
                        .child(shown_label.clone()),
                )
                .when(!detail.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(detail.clone()),
                    )
                })
                .when(detail.is_empty(), |d| d.child(div().flex_1()))
                .when_some(keys.clone(), |d, k| {
                    d.child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .child(super::menu::binding_label(&k)),
                    )
                })
        })
}

/// Height limit of the list in the palette and the history picker. The 240 px
/// leave room for the dialog's title, search field, hint and margins.
pub(super) fn list_max_h(window: &Window) -> Pixels {
    (window.viewport_size().height - px(240.)).clamp(px(160.), px(420.))
}

/// The line under the list that names the keys ("Enter runs, Esc closes").
pub(super) fn key_hint(text: String, cx: &App) -> Div {
    div()
        .px_3()
        .py_1p5()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let on_confirm = this.clone();
        Command::new(&self.state)
            .filterable(false)
            .bordered(false)
            .large()
            .placeholder(t!("palette.placeholder").to_string())
            .aria_label(t!("palette.title").to_string())
            .max_h(list_max_h(window))
            .items(self.shown.iter().map(item))
            .on_query(move |query, _, cx| {
                this.update(cx, |p, cx| p.set_query(query, cx)).ok();
            })
            .on_confirm(move |ix, window, cx| {
                on_confirm
                    .update(cx, |p, cx| p.run(ix.row, window, cx))
                    .ok();
            })
            .empty(|_, _, cx| {
                div()
                    .py_6()
                    .w_full()
                    .text_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(t!("palette.empty").to_string())
            })
            .footer(|_, _, cx| key_hint(t!("palette.hint").to_string(), cx))
    }
}

/// Opens the palette over the window.
pub fn open(
    commands: PaletteCommands,
    recent: Rc<RefCell<Recent>>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| Palette::new(commands, recent, window, cx));
    let state = view.read(cx).state.clone();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            state.update(cx, |s, cx| s.focus(window, cx));
        }
        dialog
            .title(t!("palette.title").to_string())
            .w(px(640.))
            .bg(cx.theme().popover)
            .child(view.clone())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(id: &str, label: &str) -> PaletteCommand {
        PaletteCommand::new(id, label, |_, _| {})
    }

    fn labels(list: &[PaletteCommand]) -> Vec<&str> {
        list.iter().map(|c| c.label.as_str()).collect()
    }

    #[test]
    fn query_entries_come_first_and_only_with_a_query() {
        let mut cmds = PaletteCommands::default();
        cmds.add(cmd("a", "New tab")).add(cmd("b", "Close tab"));
        cmds.add_for_query(|q| {
            if q.contains('@') {
                vec![cmd("quick", &format!("Quick connect {q}"))]
            } else {
                Vec::new()
            }
        });
        let r = Recent::default();
        assert_eq!(labels(&cmds.shown("", &r)), vec!["New tab", "Close tab"]);
        assert_eq!(labels(&cmds.shown("tab", &r)), vec!["New tab", "Close tab"]);
        assert_eq!(
            labels(&cmds.shown(" root@db ", &r)),
            vec!["Quick connect root@db"]
        );
    }

    #[test]
    fn recent_entries_lead_the_empty_list() {
        let mut cmds = PaletteCommands::default();
        cmds.add(cmd("a", "New tab")).add(cmd("b", "Close tab"));
        let mut r = Recent::default();
        r.touch("b");
        assert_eq!(labels(&cmds.shown("", &r)), vec!["Close tab", "New tab"]);
    }
}
