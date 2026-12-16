//! Modal dialogs: generic text prompt, confirmation (close window with open
//! sessions), and the stored-key wording shared with the terminal's host
//! key prompts (those stay in the terminal pane, see `term::view`).
//!
//! All of them need a window whose root is `gpui_component::Root`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Div, ElementId, Entity, InteractiveElement as _,
    IntoElement, ParentElement, Pixels, ScrollHandle, StatefulInteractiveElement as _, Styled,
    Window, canvas, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::{Scrollbar, ScrollbarMode};
use gpui_component::{ActiveTheme as _, StyledExt as _, WindowExt as _};
use rust_i18n::t;
use zeroize::Zeroizing;

use crate::model::Settings;
use crate::ssh::known_hosts::StoredKey;

/// Label and value for what known_hosts holds on a mismatch.
pub fn stored_key_text(stored: &StoredKey) -> (String, String) {
    match stored {
        StoredKey::Plain(fp) => (t!("terminal.host_key.stored").to_string(), fp.clone()),
        StoredKey::CertAuthority(fp) => (t!("terminal.host_key.stored_ca").to_string(), fp.clone()),
        StoredKey::Unparseable(kind) => (
            t!("terminal.host_key.stored_unparseable").to_string(),
            kind.clone(),
        ),
    }
}

/// Body of a long dialog: scrolls within `max_h`, with a scrollbar that
/// stays visible while there is more to see, and a divider under the
/// header / above the footer while content is hidden above / below.
pub fn scroll_body(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    max_h: Pixels,
    content: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let edges = |h: &ScrollHandle| {
        let (offset, max) = (-h.offset().y, h.max_offset().y);
        (max > px(0.5), offset > px(0.5), offset < max - px(0.5))
    };
    let shown = edges(handle);
    let (overflows, above, below) = shown;
    let line = |on: bool| {
        div()
            .flex_none()
            .h(px(1.))
            // `border` nearly vanishes on the dark popover.
            .when(on, |d| d.bg(cx.theme().foreground.opacity(0.18)))
    };
    let watch = handle.clone();
    div()
        .v_flex()
        .child(line(above))
        .child(
            div()
                .relative()
                .child(
                    div()
                        .id(id)
                        .track_scroll(handle)
                        .max_h(max_h)
                        .overflow_y_scroll()
                        .when(overflows, |d| d.pr_3())
                        .child(content),
                )
                .when(overflows, |d| {
                    d.child(
                        div().absolute().inset_0().child(
                            Scrollbar::vertical(handle)
                                .mode(ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                    )
                }),
        )
        .child(line(below))
        // The sizes are known only after layout: draw again when they
        // differ from what this frame was built with (first frame, resize).
        .child(
            canvas(
                move |_, window, _| {
                    if edges(&watch) != shown {
                        // `refresh` does nothing while drawing.
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .size_0(),
        )
        .into_any_element()
}

/// The buttons of a dialog, right aligned: Cancel, which only closes the
/// dialog, then `ok`. `cancel_id` is the element id of the Cancel button.
pub fn footer(cancel_id: &'static str, ok: Button) -> Div {
    div()
        .h_flex()
        .justify_end()
        .gap_2()
        .child(
            Button::new(cancel_id)
                .label(t!("common.cancel").to_string())
                .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
        )
        .child(ok)
}

/// Close-window confirmation is needed: setting on and at least one session open.
pub fn should_confirm_close(settings: &Settings, open_sessions: usize) -> bool {
    settings.confirm_close && open_sessions > 0
}

/// Calls `f` at most once, however often the wrapper runs.
fn once<A: 'static>(
    f: impl Fn(A, &mut Window, &mut App) + 'static,
) -> impl Fn(A, &mut Window, &mut App) {
    let done = Cell::new(false);
    move |a, window, cx| {
        if !done.replace(true) {
            f(a, window, cx)
        }
    }
}

/// Texts and options of a [`text_prompt`].
pub struct TextPrompt {
    pub title: String,
    pub label: String,
    pub initial: String,
    pub masked: bool,
    pub ok_label: String,
}

/// Single-line text prompt. `on_answer` gets `Some(text)` on OK or Enter,
/// `None` on Cancel, Esc or close; it runs exactly once. With `masked` the
/// text is hidden (passwords). An empty answer is not accepted.
pub fn text_prompt(
    window: &mut Window,
    cx: &mut App,
    prompt: TextPrompt,
    on_answer: impl Fn(Option<Zeroizing<String>>, &mut Window, &mut App) + 'static,
) {
    let TextPrompt {
        title,
        label,
        initial,
        masked,
        ok_label,
    } = prompt;
    let input: Entity<InputState> = cx.new(|cx| {
        InputState::new(window, cx)
            .masked(masked)
            .default_value(initial)
    });
    let answer = Rc::new(once(on_answer));
    let submit = {
        let (input, answer) = (input.clone(), answer.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let text = Zeroizing::new(input.read(cx).value().to_string());
            if text.trim().is_empty() {
                return false;
            }
            answer(Some(text), window, cx);
            true
        })
    };
    window
        .subscribe(&input, cx, {
            let submit = submit.clone();
            move |_, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) && submit(window, cx) {
                    window.close_dialog(cx);
                }
            }
        })
        .detach();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            input.update(cx, |s, cx| s.focus(window, cx));
        }
        let (ok, cancel, closed) = (submit.clone(), answer.clone(), answer.clone());
        dialog
            .title(title.clone())
            .w(px(420.))
            // The theme background is cleared for Mica.
            .bg(cx.theme().popover)
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .child(div().text_sm().child(label.clone()))
                    .child(Input::new(&input).aria_label(label.clone())),
            )
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("prompt-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                cancel(None, window, cx);
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("prompt-ok")
                            .primary()
                            .label(ok_label.clone())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                if ok(window, cx) {
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
            .on_close(move |_: &ClickEvent, window, cx| closed(None, window, cx))
    });
}

/// Yes/no confirmation with a destructive OK button. `on_confirm` runs only on OK.
pub fn confirm(
    window: &mut Window,
    cx: &mut App,
    title: String,
    body: String,
    ok_label: String,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_confirm = Rc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let ok = on_confirm.clone();
        alert
            .close_button(true)
            .bg(cx.theme().popover)
            .title(title.clone())
            .description(body.clone())
            .ok_text(ok_label.clone())
            .ok_variant(ButtonVariant::Danger)
            .show_cancel(true)
            .cancel_text(t!("common.cancel").to_string())
            .on_ok(move |_: &ClickEvent, window, cx| {
                ok(window, cx);
                true
            })
    });
}

/// Texts of a [`confirm_with_option`].
pub struct OptionConfirm {
    pub title: String,
    pub body: String,
    /// Checkbox label, unticked at first.
    pub option: String,
    pub ok_label: String,
}

/// [`confirm`] with a checkbox under the text. `on_confirm` runs only on
/// OK and gets whether the box was ticked.
pub fn confirm_with_option(
    window: &mut Window,
    cx: &mut App,
    texts: OptionConfirm,
    on_confirm: impl Fn(bool, &mut Window, &mut App) + 'static,
) {
    let ticked = Rc::new(Cell::new(false));
    let on_confirm = Rc::new(on_confirm);
    window.open_dialog(cx, move |dialog, _, cx| {
        let (ok, ticked_ok, ticked_box) = (on_confirm.clone(), ticked.clone(), ticked.clone());
        dialog
            .title(texts.title.clone())
            .w(px(460.))
            // The theme background is cleared for Mica.
            .bg(cx.theme().popover)
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .child(div().text_sm().child(texts.body.clone()))
                    .child(
                        Checkbox::new("confirm-option")
                            .label(texts.option.clone())
                            .checked(ticked.get())
                            .on_click(move |checked: &bool, window, _| {
                                ticked_box.set(*checked);
                                window.refresh();
                            }),
                    ),
            )
            .footer(footer(
                "confirm-cancel",
                Button::new("confirm-ok")
                    .danger()
                    .label(texts.ok_label.clone())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        window.close_dialog(cx);
                        ok(ticked_ok.get(), window, cx);
                    }),
            ))
    });
}

/// "Close Rift?" when `open_sessions` sessions are still open. The caller
/// checks [`should_confirm_close`] first and closes the window in `on_confirm`.
pub fn confirm_close(
    window: &mut Window,
    cx: &mut App,
    open_sessions: usize,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    confirm(
        window,
        cx,
        t!("dialog.close_title").to_string(),
        if open_sessions == 1 {
            t!("dialog.close_body_one").to_string()
        } else {
            t!("dialog.close_body", count = open_sessions).to_string()
        },
        t!("dialog.close_ok").to_string(),
        on_confirm,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_confirm_only_with_sessions_and_setting() {
        let mut s = Settings::default();
        assert!(s.confirm_close);
        assert!(!should_confirm_close(&s, 0));
        assert!(should_confirm_close(&s, 2));
        s.confirm_close = false;
        assert!(!should_confirm_close(&s, 2));
    }

    #[test]
    fn stored_key_variants_translate() {
        let (plain, fp) = stored_key_text(&StoredKey::Plain("SHA256:x".into()));
        let (ca, _) = stored_key_text(&StoredKey::CertAuthority("SHA256:y".into()));
        let (bad, kind) = stored_key_text(&StoredKey::Unparseable("ssh-foo".into()));
        assert_eq!(fp, "SHA256:x");
        assert_eq!(kind, "ssh-foo");
        for label in [&plain, &ca, &bad] {
            assert!(!label.starts_with("terminal."), "{label}");
        }
        assert_ne!(plain, ca);
        assert_ne!(plain, bad);
    }
}
