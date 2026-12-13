//! One look for every connection problem: a short headline in the warning
//! or error color, an optional hint, and collapsible technical details with
//! a copy button (overlay text is not selectable).

use gpui::{
    App, ClickEvent, ClipboardItem, Div, ElementId, ParentElement, SharedString, Styled, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, IconName, Sizable as _, StyledExt as _};
use rust_i18n::t;

use crate::ssh::ConnectError;

/// Color of the headline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// A normal end (disconnected, shell exited).
    Info,
    /// Something to know before going on (key login fell back to password).
    Warning,
    /// The connection failed.
    Danger,
}

/// The card every prompt and connection problem sits in, the same in the
/// terminal, the file panel and RDP: popover surface with a flyout shadow,
/// at most 520 px wide (it shrinks with a narrow pane). A failure (`Danger`)
/// gets a border in the error color.
pub fn card(tone: Option<Tone>, cx: &App) -> Div {
    let theme = cx.theme();
    let border = match tone {
        Some(Tone::Danger) => theme.danger,
        Some(Tone::Warning) => theme.warning,
        _ => theme.border,
    };
    div()
        .v_flex()
        .gap_3()
        .p_4()
        .w_full()
        .min_w_0()
        .max_w(px(520.))
        .rounded(px(8.))
        .border_1()
        .border_color(border)
        .bg(theme.popover)
        .shadow(crate::ui::menu::flyout_shadow(cx))
}

/// Headline in the tone's color and an optional sentence under it.
pub fn message(title: String, body: Option<String>, tone: Tone, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match tone {
        Tone::Info => theme.foreground,
        Tone::Warning => theme.warning,
        Tone::Danger => theme.danger,
    };
    let muted = theme.muted_foreground;
    div()
        .v_flex()
        .gap_1()
        .min_w_0()
        .child(
            div()
                .text_sm()
                .font_semibold()
                .text_color(color)
                .child(title),
        )
        .when_some(body, |d, body| {
            d.child(div().text_sm().text_color(muted).child(body))
        })
}

/// The question of a prompt card ("Password for user@host").
pub fn prompt_label(text: String) -> Div {
    div().text_sm().child(text)
}

/// A labeled field on a prompt card.
pub fn field(label: String, input: impl gpui::IntoElement) -> Div {
    div()
        .v_flex()
        .gap_1()
        .child(div().text_sm().child(label))
        .child(input)
}

/// `text` as a sentence under a headline: with a closing period when it
/// ends in a letter or digit (error messages double as short titles).
pub fn sentence(text: &str) -> String {
    let t = text.trim_end();
    if t.chars().next_back().is_some_and(char::is_alphanumeric) {
        format!("{t}.")
    } else {
        t.to_string()
    }
}

/// The buttons row at the bottom of a [`card`], right aligned.
pub fn actions() -> Div {
    div().h_flex().flex_wrap().justify_end().gap_2()
}

/// "Close" on a failure card: closes the pane. Same look on every card.
pub fn close_button(id: &'static str) -> Button {
    Button::new(id)
        .label(t!("terminal.close").to_string())
        .on_click(|_: &ClickEvent, window, cx| {
            window.dispatch_action(Box::new(crate::keymap::cmd::ClosePane), cx)
        })
}

/// "Edit connection" on a failure card: opens the connection editor.
/// Outline on every card (terminal, files, RDP).
pub fn edit_button(id: &'static str, conn: uuid::Uuid) -> Button {
    Button::new(id)
        .outline()
        .label(t!("terminal.edit_connection").to_string())
        .on_click(move |_: &ClickEvent, window, cx| {
            window.dispatch_action(Box::new(crate::term::view::EditConnection { id: conn }), cx)
        })
}

/// Headline, hint and details of `err`. `id` keeps the buttons' element ids
/// apart; `open` shows the details, `on_toggle` flips it.
pub fn notice(
    id: &str,
    err: &ConnectError,
    tone: Tone,
    open: bool,
    mono: SharedString,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    message(err.headline.clone(), err.hint.clone(), tone, cx).when(!err.details.is_empty(), |d| {
        d.child(details(
            id,
            err.details_text(),
            err.report(),
            open,
            mono,
            on_toggle,
            cx,
        ))
    })
}

/// The collapsible "Technical details" block alone. `text` is shown,
/// `copy` goes to the clipboard.
pub fn details(
    id: &str,
    text: String,
    copy: String,
    open: bool,
    mono: SharedString,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let toggle = Button::new(ElementId::Name(format!("{id}-details").into()))
        .ghost()
        .small()
        .icon(if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        })
        .label(t!("terminal.notice.details").to_string())
        .on_click(move |_: &ClickEvent, window, cx| on_toggle(window, cx));
    div()
        .v_flex()
        .gap_2()
        .child(div().h_flex().child(toggle))
        .when(open, |d| {
            d.child(
                div()
                    .p_2()
                    .rounded(px(4.))
                    .bg(cx.theme().muted)
                    .font_family(mono)
                    .text_xs()
                    .whitespace_normal()
                    .child(text),
            )
            .child(
                div().h_flex().child(
                    Button::new(ElementId::Name(format!("{id}-copy").into()))
                        .small()
                        .outline()
                        .icon(IconName::Copy)
                        .label(t!("terminal.notice.copy").to_string())
                        .on_click(move |_: &ClickEvent, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        }),
                ),
            )
        })
}
