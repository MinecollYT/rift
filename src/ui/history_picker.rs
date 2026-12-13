//! Command history picker (Ctrl+Shift+R): the commands that ran in this
//! connection's tabs (seen through shell integration, in memory only),
//! filtered as you type. Enter puts the command at the prompt, Shift+Enter
//! runs it too. Same list widget as the command palette.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement, Render, SharedString,
    Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::command::{Command, CommandItem, CommandState};
use gpui_component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use rust_i18n::t;

use crate::term::history::{self, Entry};

/// What happens with the picked command; `run` = Shift+Enter.
pub type OnPick = Rc<dyn Fn(String, bool, &mut Window, &mut App)>;

pub struct HistoryPicker {
    state: Entity<CommandState>,
    all: Vec<Entry>,
    session: u64,
    shown: Vec<Entry>,
    on_pick: OnPick,
}

impl HistoryPicker {
    fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.shown = history::filter(&self.all, query, self.session);
        cx.notify();
    }

    fn pick(&mut self, pos: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.shown.get(pos).cloned() else {
            return;
        };
        let run = window.modifiers().shift;
        window.close_dialog(cx);
        (self.on_pick)(e.command, run, window, cx);
    }
}

fn item(e: &Entry, mine: bool) -> CommandItem {
    // One line in the list; line breaks of multi-line commands shown as ⏎.
    let label = SharedString::from(e.command.replace('\n', " \u{23ce} "));
    let shown = label.clone();
    let detail = (!mine).then(|| t!("history.other_tab").to_string());
    CommandItem::new().label(label).child(move |_, cx| {
        let muted = cx.theme().muted_foreground;
        div()
            .h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().child(shown.clone()))
            .when_some(detail.clone(), |d, t| {
                d.child(div().flex_none().text_xs().text_color(muted).child(t))
            })
    })
}

impl Render for HistoryPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let on_confirm = this.clone();
        let max_h = (window.viewport_size().height - px(240.)).clamp(px(160.), px(420.));
        let session = self.session;
        Command::new(&self.state)
            .filterable(false)
            .bordered(false)
            .large()
            .placeholder(t!("history.placeholder").to_string())
            .aria_label(t!("history.title").to_string())
            .max_h(max_h)
            .items(self.shown.iter().map(|e| item(e, e.session == session)))
            .on_query(move |query, _, cx| {
                this.update(cx, |p, cx| p.set_query(query, cx)).ok();
            })
            .on_confirm(move |ix, window, cx| {
                on_confirm
                    .update(cx, |p, cx| p.pick(ix.row, window, cx))
                    .ok();
            })
            .empty(|_, _, cx| {
                div()
                    .py_6()
                    .px_4()
                    .w_full()
                    .text_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(t!("history.empty").to_string())
            })
            .footer(|_, _, cx| {
                div()
                    .px_3()
                    .py_1p5()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(t!("history.hint").to_string())
            })
    }
}

/// Opens the picker over the commands of `key` (a connection), this tab's
/// (`session`) first.
pub fn open(
    key: &str,
    session: u64,
    on_pick: impl Fn(String, bool, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let all = history::entries(key);
    let shown = history::filter(&all, "", session);
    let on_pick: OnPick = Rc::new(on_pick);
    let view = cx.new(|cx| HistoryPicker {
        state: cx.new(|cx| CommandState::new(window, cx)),
        all,
        session,
        shown,
        on_pick,
    });
    let state = view.read(cx).state.clone();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            state.update(cx, |s, cx| s.focus(window, cx));
        }
        dialog
            .title(t!("history.title").to_string())
            .w(px(640.))
            .bg(cx.theme().popover)
            .child(view.clone())
    });
}
