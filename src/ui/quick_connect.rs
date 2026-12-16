//! The quick connect field at the top of the sidebar, its history menu, and the
//! question Rift asks before it follows an `ssh://` link.
//!
//! The field takes `user@host:port` and Enter connects without saving anything.
//! The view only reports the text as a [`QuickConnectEvent`]; the window
//! (`app.rs`) parses it with `crate::link`, shows errors and keeps the history.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, IntoElement,
    ParentElement, Render, Styled, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _,
};
use rust_i18n::t;
use uuid::Uuid;

use super::app::Workspace;
use super::icons::RiftIcon;
use super::menu::{DropdownMenuExt as _, MenuItem};

/// What the field asks the window to do.
pub enum QuickConnectEvent {
    /// Connect to this text (parsed by the window, which reports errors).
    Connect(String),
    /// Forget all entries of the history menu.
    ClearHistory,
}

/// The field with the history button next to it.
pub struct QuickConnectView {
    workspace: Entity<Workspace>,
    input: Entity<InputState>,
    /// UI language the placeholder was last set in.
    locale: String,
    _subs: Vec<Subscription>,
}

impl EventEmitter<QuickConnectEvent> for QuickConnectView {}

impl QuickConnectView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t!("quick.placeholder").to_string()));
        let subs = vec![
            // Enter hands the text over and empties the field for the next one.
            cx.subscribe_in(&input, window, |_, input, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let text = input.read(cx).value().trim().to_string();
                    if text.is_empty() {
                        return;
                    }
                    input.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.emit(QuickConnectEvent::Connect(text));
                }
            }),
            // The history lives in the workspace and may change in another
            // window.
            cx.observe(&workspace, |_, _, cx| cx.notify()),
        ];
        Self {
            workspace,
            input,
            locale: rust_i18n::locale().to_string(),
            _subs: subs,
        }
    }

    /// Puts the keyboard focus into the field.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.focus(window, cx));
    }
}

impl Render for QuickConnectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The input keeps its placeholder as plain text, so it has to be set
        // again after the language changed.
        if *rust_i18n::locale() != *self.locale {
            self.locale = rust_i18n::locale().to_string();
            let placeholder = t!("quick.placeholder").to_string();
            self.input
                .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        }
        let muted = cx.theme().muted_foreground;
        let history = self.workspace.read(cx).config.quick_connect_history.clone();
        div()
            .px_2()
            .h_flex()
            .gap_1()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.input)
                        .small()
                        .aria_label(t!("quick.label").to_string())
                        .prefix(Icon::new(RiftIcon::Zap).small().text_color(muted)),
                ),
            )
            .child(history_button(history, cx.entity().downgrade()))
    }
}

/// The clock button with the last targets and "Clear history". It is always
/// there, only disabled without history, so the field does not change its width
/// when the first entry arrives.
fn history_button(history: Vec<String>, this: WeakEntity<QuickConnectView>) -> AnyElement {
    let button = Button::new("quick-history")
        .ghost()
        .small()
        .icon(RiftIcon::Clock)
        .accessibility_label(t!("quick.history").to_string());
    if history.is_empty() {
        return button
            .disabled(true)
            .tooltip(t!("quick.history_empty").to_string())
            .into_any_element();
    }
    button
        .tooltip(t!("quick.history").to_string())
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
            let mut menu = menu.min_w(px(220.)).label(t!("quick.history").to_string());
            for entry in &history {
                let (this, entry) = (this.clone(), entry.clone());
                menu = menu.item(MenuItem::new(entry.clone()).on_click(move |_, cx| {
                    let entry = entry.clone();
                    this.update(cx, |_, cx| cx.emit(QuickConnectEvent::Connect(entry)))
                        .ok();
                }));
            }
            let this = this.clone();
            menu.separator().item(
                MenuItem::new(t!("quick.clear_history").to_string())
                    .icon(RiftIcon::Trash)
                    .on_click(move |_, cx| {
                        this.update(cx, |_, cx| cx.emit(QuickConnectEvent::ClearHistory))
                            .ok();
                    }),
            )
        })
        .into_any_element()
}

/// A saved connection that a link points to.
pub struct SavedMatch {
    pub id: Uuid,
    pub name: String,
}

/// Asks "Connect to user@host:port?" for an `ssh://` link. Any website can open
/// such a link, so nothing connects without a click here.
///
/// `target` is the text shown for the link. If a saved connection matches,
/// using it is the primary button. `on_quick` runs for a plain connection,
/// `on_saved` with the id of the saved one; both run after the dialog is
/// closed.
pub fn confirm_link(
    window: &mut Window,
    cx: &mut App,
    target: String,
    saved: Option<SavedMatch>,
    on_quick: impl Fn(&mut Window, &mut App) + 'static,
    on_saved: impl Fn(Uuid, &mut Window, &mut App) + 'static,
) {
    // The dialog is built again on every redraw, so its buttons need handlers
    // that can be cloned.
    let (on_quick, on_saved) = (Rc::new(on_quick), Rc::new(on_saved));
    let saved = saved.map(Rc::new);
    window.open_dialog(cx, move |dialog, _, cx| {
        let (quick, use_saved) = (on_quick.clone(), on_saved.clone());
        let body = match &saved {
            Some(m) => t!("quick.link_body_saved", target = target, name = m.name).to_string(),
            None => t!("quick.link_body", target = target).to_string(),
        };
        dialog
            .title(t!("quick.link_title", target = target).to_string())
            .w(px(460.))
            // The theme background is cleared for Mica.
            .bg(cx.theme().popover)
            .child(div().text_sm().child(body))
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("link-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("link-connect")
                            .when(saved.is_none(), |b| b.primary())
                            .label(t!("quick.link_connect").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                window.close_dialog(cx);
                                quick(window, cx);
                            }),
                    )
                    .when_some(saved.clone(), |d, m| {
                        d.child(
                            Button::new("link-use-saved")
                                .primary()
                                .label(t!("quick.link_use_saved").to_string())
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    window.close_dialog(cx);
                                    use_saved(m.id, window, cx);
                                }),
                        )
                    }),
            )
    });
}
