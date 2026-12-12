//! Modal dialogs: host key trust and block, password/passphrase prompt,
//! generic text prompt, confirmation (close window with open sessions).
//!
//! All of them need a window whose root is `gpui_component::Root`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, Entity, IntoElement, ParentElement, SharedString, Styled,
    Window, div, px,
};
use gpui_component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme as _, Icon, IconName, StyledExt as _, WindowExt as _};
use rust_i18n::t;
use zeroize::Zeroizing;

use crate::model::Settings;
use crate::ssh::known_hosts::{HostKeyStatus, StoredKey};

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

/// Close-window confirmation is needed: setting on and at least one session open.
pub fn should_confirm_close(settings: &Settings, open_sessions: usize) -> bool {
    settings.confirm_close && open_sessions > 0
}

fn mono(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .font_family("Cascadia Mono")
        .text_sm()
        .child(text.into())
}

fn caption(text: String, cx: &App) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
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

/// Unknown host key: shows the fingerprint, Trust or Cancel. `on_answer`
/// runs exactly once; Esc and closing count as Cancel.
pub fn host_key_unknown(
    window: &mut Window,
    cx: &mut App,
    host: &str,
    fingerprint: &str,
    on_answer: impl Fn(bool, &mut Window, &mut App) + 'static,
) {
    let answer = Rc::new(once(on_answer));
    let body = t!("terminal.host_key.unknown_body", host = host).to_string();
    let fingerprint = fingerprint.to_string();
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let (yes, no, closed) = (answer.clone(), answer.clone(), answer.clone());
        alert
            .icon(Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning))
            .title(t!("terminal.host_key.unknown_title").to_string())
            .description(body.clone())
            .width(px(520.))
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(caption(t!("terminal.host_key.fingerprint").to_string(), cx))
                    .child(mono(fingerprint.clone())),
            )
            .ok_text(t!("terminal.host_key.trust").to_string())
            .show_cancel(true)
            .cancel_text(t!("common.cancel").to_string())
            .on_ok(move |_: &ClickEvent, window, cx| {
                yes(true, window, cx);
                true
            })
            .on_cancel(move |_: &ClickEvent, window, cx| {
                no(false, window, cx);
                true
            })
            .on_close(move |_: &ClickEvent, window, cx| closed(false, window, cx))
    });
}

/// Changed or revoked host key: red warning, stored and presented
/// fingerprints, only Close. Nothing can be trusted from here.
pub fn host_key_blocked(
    window: &mut Window,
    cx: &mut App,
    host: &str,
    status: &HostKeyStatus,
    presented: &str,
) {
    let revoked = matches!(status, HostKeyStatus::Revoked { .. });
    let (title, body) = if revoked {
        (
            t!("terminal.host_key.revoked_title").to_string(),
            t!("terminal.host_key.revoked_body", host = host).to_string(),
        )
    } else {
        (
            t!("terminal.host_key.changed_title").to_string(),
            t!("terminal.host_key.changed_body", host = host).to_string(),
        )
    };
    let stored = match status {
        HostKeyStatus::Mismatch { stored } => Some(stored_key_text(stored)),
        _ => None,
    };
    let presented = presented.to_string();
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let danger = cx.theme().danger;
        let mut details = div().v_flex().gap_1();
        if let Some((label, value)) = &stored {
            details = details
                .child(caption(label.clone(), cx))
                .child(mono(value.clone()));
        }
        details = details
            .child(caption(t!("terminal.host_key.presented").to_string(), cx))
            .child(mono(presented.clone()));
        alert
            .icon(Icon::new(IconName::TriangleAlert).text_color(danger))
            .title(title.clone())
            .description(body.clone())
            .width(px(560.))
            .border_color(danger)
            .child(details)
            .ok_text(t!("common.close").to_string())
            .ok_variant(ButtonVariant::Danger)
            .show_cancel(false)
    });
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

/// Server password (`passphrase = false`, `target` = "user@host") or key
/// passphrase prompt. `None` = cancelled.
pub fn password_prompt(
    window: &mut Window,
    cx: &mut App,
    passphrase: bool,
    target: &str,
    on_answer: impl Fn(Option<Zeroizing<String>>, &mut Window, &mut App) + 'static,
) {
    let label = if passphrase {
        t!("terminal.passphrase_prompt").to_string()
    } else {
        t!("terminal.password_prompt", target = target).to_string()
    };
    text_prompt(
        window,
        cx,
        TextPrompt {
            title: t!("dialog.login_title").to_string(),
            label,
            initial: String::new(),
            masked: true,
            ok_label: t!("terminal.log_in").to_string(),
        },
        on_answer,
    );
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
    window.open_alert_dialog(cx, move |alert, _, _| {
        let ok = on_confirm.clone();
        alert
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
        t!("dialog.close_body", count = open_sessions).to_string(),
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
