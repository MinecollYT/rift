//! The connection editor's port forward list: one row per forward (type,
//! listen address and port, destination), add and remove.

use gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Render, Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::select::{Select, SelectEvent};
use gpui_component::{ActiveTheme as _, IconName, Sizable as _, StyledExt as _};
use rust_i18n::t;

use super::connection_editor::{Choice, ChoiceSelect, choice_select, parse_port};
use crate::model::{Forward, ForwardKind, is_loopback};

struct Row {
    kind: ChoiceSelect<ForwardKind>,
    bind_address: Entity<InputState>,
    bind_port: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    allow_public: bool,
    _subs: [Subscription; 3],
}

pub struct ForwardList {
    rows: Vec<Row>,
    /// Ids for element ids, stable while rows are removed.
    ids: Vec<usize>,
    next_id: usize,
    /// Mark rows with problems (after a failed save).
    show_errors: bool,
}

/// Draws again after typing (the public-bind checkbox follows the address).
fn redraw(
    _: &mut ForwardList,
    _: &Entity<InputState>,
    ev: &InputEvent,
    _: &mut Window,
    cx: &mut Context<ForwardList>,
) {
    if matches!(ev, InputEvent::Change) {
        cx.notify();
    }
}

fn kind_key(k: ForwardKind) -> &'static str {
    match k {
        ForwardKind::Local => "forward.kind.local",
        ForwardKind::Remote => "forward.kind.remote",
        ForwardKind::Dynamic => "forward.kind.dynamic",
    }
}

/// Port text to a port, 0 when invalid (reported by `Forward::problem`).
fn port_of(text: &str) -> u16 {
    parse_port(text).unwrap_or(0)
}

impl ForwardList {
    pub fn new(forwards: &[Forward], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut list = Self {
            rows: Vec::new(),
            ids: Vec::new(),
            next_id: 0,
            show_errors: false,
        };
        for f in forwards {
            list.push(f, window, cx);
        }
        list
    }

    fn push(&mut self, f: &Forward, window: &mut Window, cx: &mut Context<Self>) {
        let text = |value: String, placeholder: &str, window: &mut Window, cx: &mut App| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder)
            })
        };
        let port_text = |p: u16| if p == 0 { String::new() } else { p.to_string() };
        let kinds = [
            ForwardKind::Local,
            ForwardKind::Remote,
            ForwardKind::Dynamic,
        ]
        .into_iter()
        .map(|k| Choice {
            label: t!(kind_key(k)).to_string().into(),
            value: k,
        })
        .collect();
        let kind = choice_select(kinds, &f.kind, window, cx);
        let bind_address = text(f.bind().to_string(), crate::model::LOOPBACK, window, cx);
        let bind_port = text(port_text(f.bind_port), "8080", window, cx);
        let host = text(f.host.clone(), "localhost", window, cx);
        let port = text(port_text(f.port), "80", window, cx);
        let subs = [
            cx.subscribe_in(
                &kind,
                window,
                |_, _, _: &SelectEvent<Vec<Choice<ForwardKind>>>, _, cx| cx.notify(),
            ),
            cx.subscribe_in(&bind_address, window, redraw),
            cx.subscribe_in(&bind_port, window, redraw),
        ];
        self.rows.push(Row {
            kind,
            bind_address,
            bind_port,
            host,
            port,
            allow_public: f.allow_public,
            _subs: subs,
        });
        self.ids.push(self.next_id);
        self.next_id += 1;
    }

    fn value(row: &Row, cx: &App) -> Forward {
        let text = |s: &Entity<InputState>| s.read(cx).value().trim().to_string();
        let kind = row
            .kind
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default();
        let dynamic = kind == ForwardKind::Dynamic;
        Forward {
            kind,
            bind_address: text(&row.bind_address),
            bind_port: port_of(&text(&row.bind_port)),
            host: if dynamic {
                String::new()
            } else {
                text(&row.host)
            },
            port: if dynamic {
                0
            } else {
                port_of(&text(&row.port))
            },
            allow_public: row.allow_public && !is_loopback(&text(&row.bind_address)),
        }
    }

    /// The forwards as entered (also invalid ones; see [`Self::valid`]).
    pub fn forwards(&self, cx: &App) -> Vec<Forward> {
        self.rows.iter().map(|r| Self::value(r, cx)).collect()
    }

    /// Whether every forward can start; otherwise the rows show why.
    pub fn validate(&mut self, cx: &mut Context<Self>) -> bool {
        let ok = self.forwards(cx).iter().all(|f| f.problem().is_none());
        self.show_errors = !ok;
        cx.notify();
        ok
    }
}

impl Render for ForwardList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger, warning) = (theme.muted_foreground, theme.danger, theme.warning);
        let surf = super::style::surfaces(cx);
        let rows = self.rows.iter().enumerate().map(|(ix, row)| {
            let id = self.ids[ix];
            let f = Self::value(row, cx);
            let dynamic = f.kind == ForwardKind::Dynamic;
            let public = !is_loopback(f.bind());
            let problem = self.show_errors.then(|| f.problem()).flatten();
            let input = |id_name: &'static str, state: &Entity<InputState>, key: &str| {
                Input::new(state)
                    .id((id_name, id))
                    .small()
                    .aria_label(t!(key).to_string())
            };
            div()
                .id(("forward", id))
                .v_flex()
                .gap_1p5()
                .px_3()
                .py_2()
                .when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(
                            div().w(px(150.)).flex_none().child(
                                Select::new(&row.kind)
                                    .id(("forward-kind", id))
                                    .small()
                                    .accessibility_label(t!("forward.kind_label").to_string()),
                            ),
                        )
                        .child(div().flex_1().min_w_0().child(input(
                            "forward-bind",
                            &row.bind_address,
                            "forward.bind_address",
                        )))
                        .child(div().text_sm().text_color(muted).child(":"))
                        .child(div().w(px(72.)).flex_none().child(input(
                            "forward-bind-port",
                            &row.bind_port,
                            "forward.bind_port",
                        )))
                        .child({
                            let text = t!("forward.remove").to_string();
                            Button::new(("forward-remove", id))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Delete)
                                .tooltip(text.clone())
                                .accessibility_label(text)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if let Some(i) = this.ids.iter().position(|x| *x == id) {
                                        this.rows.remove(i);
                                        this.ids.remove(i);
                                        cx.notify();
                                    }
                                }))
                        }),
                )
                .when(!dynamic, |d| {
                    d.child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(150.))
                                    .flex_none()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(t!("forward.to").to_string()),
                            )
                            .child(div().flex_1().min_w_0().child(input(
                                "forward-host",
                                &row.host,
                                "forward.host",
                            )))
                            .child(div().text_sm().text_color(muted).child(":"))
                            .child(div().w(px(72.)).flex_none().child(input(
                                "forward-port",
                                &row.port,
                                "forward.port",
                            )))
                            // Lines up with the remove button above.
                            .child(div().w(px(24.)).flex_none()),
                    )
                })
                .when(public, |d| {
                    d.child(
                        Checkbox::new(("forward-public", id))
                            .label(t!("forward.allow_public").to_string())
                            .checked(row.allow_public)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(i) = this.ids.iter().position(|x| *x == id) {
                                    this.rows[i].allow_public = *checked;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(warning)
                            .child(t!("forward.public_warning").to_string()),
                    )
                })
                .children(problem.map(|key| {
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(t!(key).to_string())
                }))
        });
        let empty = self.rows.is_empty();
        div()
            .v_flex()
            .w_full()
            .gap_2()
            .map(|d| {
                if empty {
                    d.child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(t!("forward.empty").to_string()),
                    )
                } else {
                    d.child(
                        div()
                            .v_flex()
                            .rounded_lg()
                            .border_1()
                            .border_color(surf.card_border)
                            .bg(surf.card)
                            .children(rows),
                    )
                }
            })
            .child(
                div().h_flex().child(
                    Button::new("forward-add")
                        .small()
                        .icon(IconName::Plus)
                        .label(t!("forward.add").to_string())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.push(&Forward::default(), window, cx);
                            cx.notify();
                        })),
                ),
            )
    }
}
