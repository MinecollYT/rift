//! Quick connect field at the top of the sidebar (`user@host:port`, Enter
//! connects without saving) with its history menu, and the confirm dialog
//! for `ssh://` links. Parsing lives in `crate::link`.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, IntoElement, ParentElement,
    Render, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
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
    ClearHistory,
}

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
            cx.observe(&workspace, |_, _, cx| cx.notify()),
        ];
        Self {
            workspace,
            input,
            locale: rust_i18n::locale().to_string(),
            _subs: subs,
        }
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.focus(window, cx));
    }
}

impl Render for QuickConnectView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if *rust_i18n::locale() != *self.locale {
            self.locale = rust_i18n::locale().to_string();
            let placeholder = t!("quick.placeholder").to_string();
            self.input
                .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        }
        let muted = cx.theme().muted_foreground;
        let history = self.workspace.read(cx).config.quick_connect_history.clone();
        let this = cx.entity().downgrade();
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
            // The slot is always there (disabled without history), so the
            // field does not jump when the first entry arrives.
            .when(history.is_empty(), |d| {
                d.child(
                    Button::new("quick-history")
                        .ghost()
                        .small()
                        .icon(RiftIcon::Clock)
                        .disabled(true)
                        .tooltip(t!("quick.history_empty").to_string())
                        .accessibility_label(t!("quick.history").to_string()),
                )
            })
            .when(!history.is_empty(), |d| {
                let history = Rc::new(history);
                d.child(
                    Button::new("quick-history")
                        .ghost()
                        .small()
                        .icon(RiftIcon::Clock)
                        .tooltip(t!("quick.history").to_string())
                        .accessibility_label(t!("quick.history").to_string())
                        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                            let mut menu =
                                menu.min_w(px(220.)).label(t!("quick.history").to_string());
                            for entry in history.iter() {
                                let (this, entry) = (this.clone(), entry.clone());
                                menu = menu.item(MenuItem::new(entry.clone()).on_click(
                                    move |_, cx| {
                                        let entry = entry.clone();
                                        this.update(cx, |_, cx| {
                                            cx.emit(QuickConnectEvent::Connect(entry))
                                        })
                                        .ok();
                                    },
                                ));
                            }
                            let this = this.clone();
                            menu.separator().item(
                                MenuItem::new(t!("quick.clear_history").to_string())
                                    .icon(RiftIcon::Trash)
                                    .on_click(move |_, cx| {
                                        this.update(cx, |_, cx| {
                                            cx.emit(QuickConnectEvent::ClearHistory)
                                        })
                                        .ok();
                                    }),
                            )
                        }),
                )
            })
    }
}

/// A saved connection a link matches.
pub struct SavedMatch {
    pub id: Uuid,
    pub name: String,
}

/// "Connect to user@host:port?" for an `ssh://` link: nothing connects
/// without a click here. With a matching saved connection, using that one
/// is the first choice. `on_quick` / `on_saved` run on the chosen button.
pub fn confirm_link(
    window: &mut Window,
    cx: &mut App,
    target: String,
    saved: Option<SavedMatch>,
    on_quick: impl Fn(&mut Window, &mut App) + 'static,
    on_saved: impl Fn(Uuid, &mut Window, &mut App) + 'static,
) {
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
