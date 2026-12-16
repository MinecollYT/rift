//! What the settings pages with a list and an "add / edit" dialog share: local
//! shells, highlighting rules, widgets and profiles.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, Div, ElementId, Entity, Hsla, IntoElement, ParentElement, SharedString,
    Styled, Window, div,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
    WindowExt as _,
};
use rust_i18n::t;

use super::{Control, element, style};

/// The frame of a card: rounded, bordered, content clipped at the corners.
pub(super) fn card(surf: &style::Surfaces) -> Div {
    div()
        .v_flex()
        .rounded_lg()
        .border_1()
        .border_color(surf.card_border)
        .bg(surf.card)
        .overflow_hidden()
}

/// Shown instead of the card while a list has no entries.
pub(super) fn empty_list(key: &str, cx: &App) -> Div {
    div()
        .px_1()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(t!(key).to_string())
}

/// Control of a row that consists of one button, which shares the row's `id`.
pub(super) fn button(
    id: &'static str,
    label_key: &'static str,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Control {
    let on_click = Rc::new(on_click);
    Control::Element(element(move |_, _| {
        let on_click = on_click.clone();
        Button::new(id)
            .label(t!(label_key).to_string())
            .on_click(move |_: &ClickEvent, window, cx| on_click(window, cx))
            .into_any_element()
    }))
}

/// Icon-only button of a list entry; `label` is its tooltip and its name for
/// screen readers.
pub(super) fn icon_button(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    label: String,
) -> Button {
    let icon: Icon = icon.into();
    Button::new(id)
        .ghost()
        .small()
        .icon(icon)
        .tooltip(label.clone())
        .accessibility_label(label)
}

/// Up and down buttons of entry `ix` of `len`, called `name`. `ids` are their
/// element ids, `shift` gets -1 or 1.
pub(super) fn move_buttons(
    ids: [&'static str; 2],
    ix: usize,
    len: usize,
    name: &str,
    disabled: bool,
    shift: impl Fn(isize, &mut App) + 'static,
) -> [Button; 2] {
    let shift = Rc::new(shift);
    let button = |id: &'static str, icon: IconName, key: &str, step: isize, at_end: bool| {
        let shift = shift.clone();
        icon_button((id, ix), icon, format!("{} {name}", t!(key)))
            .disabled(disabled || at_end)
            .on_click(move |_: &ClickEvent, _, cx| shift(step, cx))
    };
    let [up, down] = ids;
    [
        button(
            up,
            IconName::ArrowUp,
            "widgets.settings.move_up",
            -1,
            ix == 0,
        ),
        button(
            down,
            IconName::ArrowDown,
            "widgets.settings.move_down",
            1,
            ix + 1 >= len,
        ),
    ]
}

/// The OK action of a dialog: checks the fields, then hands the result over
/// and closes the dialog, or shows what is wrong.
pub(super) type Submit = Rc<dyn Fn(&mut Window, &mut App)>;

/// Enter in any of the text fields does the same as OK.
pub(super) fn submit_on_enter(
    fields: &[&Entity<InputState>],
    submit: &Submit,
    window: &mut Window,
    cx: &mut App,
) {
    for field in fields {
        let submit = submit.clone();
        window
            .subscribe(*field, cx, move |_, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    submit(window, cx);
                }
            })
            .detach();
    }
}

/// "Cancel" and "OK" at the bottom of a dialog.
pub(super) fn dialog_footer(cancel_id: &'static str, ok_id: &'static str, submit: &Submit) -> Div {
    let submit = submit.clone();
    div()
        .h_flex()
        .justify_end()
        .gap_2()
        .child(
            Button::new(cancel_id)
                .label(t!("common.cancel").to_string())
                .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
        )
        .child(
            Button::new(ok_id)
                .primary()
                .label(t!("common.ok").to_string())
                .on_click(move |_: &ClickEvent, window, cx| submit(window, cx)),
        )
}

/// `control` with its label above it.
pub(super) fn labelled(label: SharedString, control: impl IntoElement) -> Div {
    div()
        .v_flex()
        .gap_1()
        .child(div().text_sm().child(label))
        .child(control)
}

/// A text field with its label above it.
pub(super) fn labelled_input(key: &str, state: &Entity<InputState>) -> Div {
    let label: SharedString = t!(key).to_string().into();
    labelled(label.clone(), Input::new(state).aria_label(label))
}

/// A line of small text in a dialog: a hint or what is wrong.
pub(super) fn small_text(text: String, color: Hsla) -> Div {
    div().text_xs().text_color(color).child(text)
}
