//! Macro dialogs: the list editor used by Settings, the connection editor
//! and the folder dialog ([`MacroList`]), the macro editor, the "Run
//! macro" list with search, the input prompt for `{input:...}` and the
//! choice of sessions for "send to several". What runs where is decided by
//! the window (`app`); the logic is in `crate::macros`.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::dialog::Confirm;
use gpui_component::form::field;
use gpui_component::input::{
    Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState,
};
use gpui_component::switch::Switch;
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
    WindowExt as _,
};
use rust_i18n::t;

use super::icons::RiftIcon;
use super::shortcut_recorder::{Recorded, ShortcutField, ShortcutRecorder};
use super::{conn_icons, icon_picker, settings};
use crate::macros;
use crate::model::{Action, Macro};

/// Effective keymap, for the shortcut clash warning.
pub type Keymap = BTreeMap<Action, Option<String>>;

type OnChange = Rc<dyn Fn(&[Macro], &mut Window, &mut App)>;

/// Name shown for a macro (the first text line if it has no name).
pub fn label(m: &Macro) -> String {
    if !m.name.trim().is_empty() {
        return m.name.clone();
    }
    let first = m.text.lines().next().unwrap_or_default().trim();
    if first.is_empty() {
        t!("macros.unnamed").to_string()
    } else {
        first.to_string()
    }
}

/// One line preview of the text.
fn preview(text: &str) -> String {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default().to_string();
    match lines.count() {
        0 => first,
        more => t!("macros.more_lines", line = first, count = more).to_string(),
    }
}

/// Editable list of macros: add, edit, duplicate, delete, reorder.
pub struct MacroList {
    macros: Vec<Macro>,
    keymap: Keymap,
    /// Called after every change (Settings saves at once); `None`: the
    /// owner reads [`Self::macros`] when its dialog is saved.
    on_change: Option<OnChange>,
}

impl MacroList {
    pub fn new(
        macros: Vec<Macro>,
        keymap: Keymap,
        on_change: Option<impl Fn(&[Macro], &mut Window, &mut App) + 'static>,
    ) -> Self {
        Self {
            macros,
            keymap,
            on_change: on_change.map(|f| Rc::new(f) as OnChange),
        }
    }

    pub fn macros(&self) -> &[Macro] {
        &self.macros
    }

    /// Takes over a list changed elsewhere (profile switch) and the keymap.
    pub fn sync(&mut self, macros: &[Macro], keymap: Keymap, cx: &mut Context<Self>) {
        if self.macros != macros || self.keymap != keymap {
            self.macros = macros.to_vec();
            self.keymap = keymap;
            cx.notify();
        }
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = self.on_change.clone() {
            f(&self.macros, window, cx);
        }
        cx.notify();
    }

    /// Opens the editor for macro `ix`, or for a new one (`None`).
    fn open_editor(&mut self, ix: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let mac = ix
            .and_then(|i| self.macros.get(i).cloned())
            .unwrap_or_default();
        let siblings: Vec<Macro> = self
            .macros
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != ix)
            .map(|(_, m)| m.clone())
            .collect();
        let this = cx.entity().downgrade();
        open_editor(
            window,
            cx,
            mac,
            ix.is_none(),
            self.keymap.clone(),
            siblings,
            move |mac, window, cx| {
                this.update(cx, |list, cx| {
                    match ix.filter(|i| *i < list.macros.len()) {
                        Some(i) => list.macros[i] = mac,
                        None => list.macros.push(mac),
                    }
                    list.changed(window, cx);
                })
                .ok();
            },
        );
    }

    fn duplicate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.macros.get(ix) else { return };
        let copy = Macro {
            name: format!("{}{}", label(m), t!("sidebar.copy_suffix")),
            // Two macros on one key: only the first would ever run.
            shortcut: None,
            ..m.clone()
        };
        self.macros.insert(ix + 1, copy);
        self.changed(window, cx);
    }

    fn move_by(&mut self, ix: usize, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = if up { ix.checked_sub(1) } else { Some(ix + 1) };
        if let Some(to) = to.filter(|t| *t < self.macros.len()) {
            self.macros.swap(ix, to);
            self.changed(window, cx);
        }
    }

    fn ask_delete(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.macros.get(ix) else { return };
        let name = label(m);
        let this = cx.entity().downgrade();
        super::dialogs::confirm(
            window,
            cx,
            t!("macros.delete_title").to_string(),
            t!("macros.delete_body", name = name).to_string(),
            t!("common.delete").to_string(),
            move |window, cx| {
                this.update(cx, |list, cx| {
                    if ix < list.macros.len() {
                        list.macros.remove(ix);
                        list.changed(window, cx);
                    }
                })
                .ok();
            },
        );
    }
}

impl Render for MacroList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let muted = theme.muted_foreground;
        let count = self.macros.len();
        let rows = self.macros.iter().enumerate().map(|(ix, m)| {
            let btn = |id: &'static str, icon: Icon, key: &str| {
                let text = t!(key).to_string();
                Button::new((id, ix))
                    .xsmall()
                    .ghost()
                    .icon(icon)
                    .tooltip(text.clone())
                    .accessibility_label(text)
            };
            let detail = preview(&m.text);
            div()
                .id(("macro", ix))
                .h_flex()
                .min_h(px(48.))
                // Same icon column and text start as the "add" row below.
                .gap_3()
                .px_4()
                .py_1p5()
                .when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
                .child(
                    div()
                        .flex_none()
                        .w(px(20.))
                        .mr_1()
                        .flex()
                        .justify_center()
                        .child(conn_icons::macro_icon(m.icon.as_deref()).text_color(muted)),
                )
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().font_medium().truncate().child(label(m)))
                        .child(div().text_xs().text_color(muted).truncate().child(detail)),
                )
                .children(m.shortcut.clone().map(|k| {
                    div()
                        .flex_none()
                        .px_1p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(surf.card_border)
                        .text_xs()
                        .text_color(muted)
                        .child(super::menu::binding_label(&k))
                }))
                .child(
                    btn("macro-up", Icon::new(IconName::ArrowUp), "macros.move_up")
                        .disabled(ix == 0)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.move_by(ix, true, window, cx)
                        })),
                )
                .child(
                    btn(
                        "macro-down",
                        Icon::new(IconName::ArrowDown),
                        "macros.move_down",
                    )
                    .disabled(ix + 1 >= count)
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| this.move_by(ix, false, window, cx),
                    )),
                )
                .child(
                    btn("macro-edit", Icon::new(RiftIcon::Pencil), "macros.edit").on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_editor(Some(ix), window, cx)
                        }),
                    ),
                )
                .child(
                    btn(
                        "macro-duplicate",
                        Icon::new(RiftIcon::CopyPlus),
                        "macros.duplicate",
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| this.duplicate(ix, window, cx),
                    )),
                )
                .child(
                    btn("macro-delete", Icon::new(IconName::Delete), "common.delete").on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.ask_delete(ix, window, cx)
                        }),
                    ),
                )
        });
        div()
            .v_flex()
            .w_full()
            .gap_2()
            .map(|d| {
                if count == 0 {
                    d.child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(t!("macros.empty").to_string()),
                    )
                } else {
                    d.child(
                        div()
                            .v_flex()
                            .rounded_lg()
                            .border_1()
                            .border_color(surf.card_border)
                            .bg(surf.card)
                            .overflow_hidden()
                            .children(rows),
                    )
                }
            })
            .child(super::style::add_row(
                t!("macros.add").to_string(),
                Button::new("macro-add")
                    .label(t!("widgets.settings.add_button").to_string())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_editor(None, window, cx)
                    })),
                cx,
            ))
    }
}

// ---------------------------------------------------------------- editor

/// The macro editor dialog's form.
pub struct MacroEditor {
    name: Entity<InputState>,
    text: Entity<TextareaState>,
    shortcut: Entity<InputState>,
    recorder: Entity<ShortcutRecorder>,
    enter: bool,
    confirm: bool,
    icon: Option<String>,
    keymap: Keymap,
    /// The other macros of the same list (shortcut clash check).
    siblings: Vec<Macro>,
    /// `t!()` key of the error shown after a failed save.
    error: Option<&'static str>,
    _subs: Vec<Subscription>,
}

/// Opens the macro editor for `mac`. `on_save` gets the finished macro;
/// it is not called on Cancel.
pub fn open_editor(
    window: &mut Window,
    cx: &mut App,
    mac: Macro,
    is_new: bool,
    keymap: Keymap,
    siblings: Vec<Macro>,
    on_save: impl Fn(Macro, &mut Window, &mut App) + 'static,
) {
    let editor = cx.new(|cx| MacroEditor::new(mac, keymap, siblings, window, cx));
    let on_save = Rc::new(on_save);
    let title = if is_new {
        t!("macros.title_new")
    } else {
        t!("macros.title_edit")
    }
    .to_string();
    let focus = editor.read(cx).name.clone();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            focus.update(cx, |s, cx| s.focus(window, cx));
        }
        let (save_editor, on_save) = (editor.clone(), on_save.clone());
        dialog
            .title(title.clone())
            .w(px(560.))
            // The theme background is cleared for Mica.
            .bg(cx.theme().popover)
            .child(editor.clone())
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("macro-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("macro-save")
                            .primary()
                            .label(t!("common.save").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                let mac = save_editor.update(cx, |e, cx| e.collect(cx));
                                if let Some(mac) = mac {
                                    window.close_dialog(cx);
                                    on_save(mac, window, cx);
                                }
                            }),
                    ),
            )
    });
}

impl MacroEditor {
    fn new(
        mac: Macro,
        keymap: Keymap,
        siblings: Vec<Macro>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(mac.name.clone()));
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 12)
                .placeholder(t!("macros.text_placeholder").to_string())
                .default_value(mac.text.clone())
        });
        let shortcut = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("ctrl-alt-1")
                .default_value(mac.shortcut.clone().unwrap_or_default())
        });
        let recorder = cx.new(|cx| ShortcutRecorder::new(shortcut.clone(), window, cx));
        // Warnings follow the typing.
        let subs = vec![
            cx.subscribe(&recorder, |this, _, _: &Recorded, cx| {
                this.error = None;
                cx.notify();
            }),
            cx.subscribe(&text, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&shortcut, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.error = None;
                    cx.notify();
                }
            }),
        ];
        Self {
            name,
            text,
            shortcut,
            recorder,
            enter: mac.enter,
            confirm: mac.confirm,
            icon: mac.icon,
            keymap,
            siblings,
            error: None,
            _subs: subs,
        }
    }

    /// The macro as entered, or `None` with the error shown.
    fn collect(&mut self, cx: &mut Context<Self>) -> Option<Macro> {
        let name = self.name.read(cx).value().trim().to_string();
        let text = self.text.read(cx).value().to_string();
        let shortcut = match settings::parse_binding_input(&self.shortcut.read(cx).value()) {
            Ok(s) => s,
            Err(()) => {
                self.error = Some("macros.error.shortcut");
                cx.notify();
                return None;
            }
        };
        if name.is_empty() && text.trim().is_empty() {
            self.error = Some("macros.error.empty");
            cx.notify();
            return None;
        }
        Some(Macro {
            name,
            text,
            enter: self.enter,
            shortcut,
            icon: self.icon.clone(),
            confirm: self.confirm,
        })
    }

    /// Warning under the shortcut field: invalid, or what it clashes with.
    fn shortcut_note(&self, cx: &App) -> Option<(String, bool)> {
        let value = self.shortcut.read(cx).value();
        let keys = match settings::parse_binding_input(&value) {
            Ok(Some(k)) => k,
            Ok(None) => return None,
            Err(()) => return Some((t!("settings.shortcut_invalid").to_string(), true)),
        };
        let others: Vec<&Macro> = self.siblings.iter().collect();
        let (actions, names) = macros::shortcut_clashes(&keys, &self.keymap, &others);
        let mut all: Vec<String> = actions
            .iter()
            .map(|a| t!(settings::action_key(*a)).to_string())
            .collect();
        all.extend(
            names
                .iter()
                .map(|n| t!("macros.clash_macro", name = n).to_string()),
        );
        if !all.is_empty() {
            return Some((
                t!("settings.shortcut_clash", actions = all.join(", ")).to_string(),
                false,
            ));
        }
        settings::altgr_note(&keys).map(|text| (text, false))
    }

    fn icon_button(&self, cx: &mut Context<Self>) -> Button {
        let label = match self.icon.as_deref().and_then(conn_icons::find) {
            Some(i) => i.label(),
            None => t!("icon_picker.default").to_string(),
        };
        let this = cx.entity().downgrade();
        let current = self.icon.clone();
        Button::new("macro-icon")
            .icon(
                conn_icons::macro_icon(self.icon.as_deref())
                    .text_color(cx.theme().muted_foreground),
            )
            .label(label)
            .accessibility_label(t!("icon_picker.choose").to_string())
            .on_click(move |_: &ClickEvent, window, cx| {
                let this = this.clone();
                icon_picker::open(
                    window,
                    cx,
                    icon_picker::Kind::Macro,
                    current.clone(),
                    move |icon, _, cx| {
                        this.update(cx, |e, cx| {
                            e.icon = icon;
                            cx.notify();
                        })
                        .ok();
                    },
                );
            })
    }
}

impl Render for MacroEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (danger, warning, muted) = (theme.danger, theme.warning, theme.muted_foreground);
        let max_h = (window.viewport_size().height - px(180.)).max(px(160.));
        let l = |key: &str| t!(key).to_string();
        let unknown = macros::unknown_placeholders(&self.text.read(cx).value());
        let shortcut_note = self.shortcut_note(cx);
        let form = div()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .items_end()
                    .child(
                        div().flex_1().child(
                            field().label(l("macros.name")).child(
                                Input::new(&self.name)
                                    .id("macro-name")
                                    .aria_label(l("macros.name")),
                            ),
                        ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .child(field().label(l("editor.icon")).child(self.icon_button(cx))),
                    ),
            )
            .child(
                field()
                    .label(l("macros.text"))
                    .description(l("macros.placeholders_hint"))
                    .child(Textarea::new(&self.text).aria_label(l("macros.text")))
                    .when(!unknown.is_empty(), |f| {
                        f.child(div().text_xs().text_color(warning).child(
                            t!("macros.unknown_placeholders", list = unknown.join(" ")).to_string(),
                        ))
                    }),
            )
            .child(
                Switch::new("macro-enter")
                    .checked(self.enter)
                    .label(l("macros.enter"))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.enter = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("macro-confirm")
                    .checked(self.confirm)
                    .label(l("macros.confirm"))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.confirm = *checked;
                        cx.notify();
                    })),
            )
            .child(
                field()
                    .label(l("macros.shortcut"))
                    .description(l("macros.shortcut_hint"))
                    .child(
                        div()
                            .w(px(272.))
                            .child(ShortcutField::new(&self.recorder, l("macros.shortcut"))),
                    )
                    .children(shortcut_note.map(|(text, bad)| {
                        div()
                            .text_xs()
                            .text_color(if bad { danger } else { warning })
                            .child(text)
                    })),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(RiftIcon::Lock).small().flex_none())
                    .child(l("macros.no_secrets")),
            )
            .children(self.error.map(|key| {
                div()
                    .text_sm()
                    .text_color(danger)
                    .child(t!(key).to_string())
            }));
        div()
            .id("macro-editor-scroll")
            .max_h(max_h)
            .overflow_y_scroll()
            .pr_2()
            .child(form)
    }
}

// ---------------------------------------------------------------- runner

/// One entry of the "Run macro" list.
#[derive(Clone)]
pub struct RunItem {
    pub mac: Macro,
    /// Where it comes from ("Connection", folder name, "Global").
    pub origin: String,
}

type OnRun = Rc<dyn Fn(Macro, bool, &mut Window, &mut App)>;

/// Indexes of `items` whose name, text or origin contains `query`.
fn filter(items: &[RunItem], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, i)| {
            q.is_empty()
                || label(&i.mac).to_lowercase().contains(&q)
                || i.mac.text.to_lowercase().contains(&q)
                || i.origin.to_lowercase().contains(&q)
        })
        .map(|(ix, _)| ix)
        .collect()
}

/// The "Run macro" list: search, Up/Down, Enter runs in the focused
/// session, Shift+Enter (or the button) chooses sessions first.
pub struct MacroRunner {
    items: Vec<RunItem>,
    shown: Vec<usize>,
    /// Position in `shown`.
    selected: usize,
    search: Entity<InputState>,
    scroll: ScrollHandle,
    on_run: OnRun,
    _subs: Vec<Subscription>,
}

/// Opens the "Run macro" dialog. `on_run(macro, several)`: `several` asks
/// for the sessions first.
pub fn open_runner(
    window: &mut Window,
    cx: &mut App,
    items: Vec<RunItem>,
    on_run: impl Fn(Macro, bool, &mut Window, &mut App) + 'static,
) {
    let on_run: OnRun = Rc::new(on_run);
    let runner = cx.new(|cx| MacroRunner::new(items, on_run, window, cx));
    let search = runner.read(cx).search.clone();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            search.update(cx, |s, cx| s.focus(window, cx));
        }
        let (r1, r2) = (runner.clone(), runner.clone());
        let empty = runner.read(cx).shown.is_empty();
        dialog
            .title(t!("macros.run_title").to_string())
            .w(px(520.))
            .bg(cx.theme().popover)
            .child(runner.clone())
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("run-several")
                            .label(t!("macros.send_several").to_string())
                            .disabled(empty)
                            .on_click(move |_: &ClickEvent, window, cx| {
                                r1.update(cx, |r, cx| r.run(true, window, cx))
                            }),
                    )
                    .child(
                        Button::new("run-macro")
                            .primary()
                            .label(t!("macros.run_button").to_string())
                            .disabled(empty)
                            .on_click(move |_: &ClickEvent, window, cx| {
                                r2.update(cx, |r, cx| r.run(false, window, cx))
                            }),
                    ),
            )
    });
}

impl MacroRunner {
    fn new(
        items: Vec<RunItem>,
        on_run: OnRun,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("macros.search").to_string()));
        let subs = vec![cx.subscribe_in(
            &search,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let q = this.search.read(cx).value().to_string();
                    this.shown = filter(&this.items, &q);
                    this.selected = 0;
                    this.scroll.scroll_to_item(0);
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => this.run(*shift, window, cx),
                _ => {}
            },
        )];
        let shown = filter(&items, "");
        Self {
            items,
            shown,
            selected: 0,
            search,
            scroll: ScrollHandle::new(),
            on_run,
            _subs: subs,
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.shown.is_empty() {
            return;
        }
        let last = self.shown.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn run(&mut self, several: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .shown
            .get(self.selected)
            .and_then(|ix| self.items.get(*ix))
        else {
            return;
        };
        let mac = item.mac.clone();
        let on_run = self.on_run.clone();
        window.close_dialog(cx);
        on_run(mac, several, window, cx);
    }
}

impl Render for MacroRunner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        let max_h = (window.viewport_size().height - px(260.)).clamp(px(120.), px(360.));
        let rows = self.shown.iter().enumerate().map(|(pos, &ix)| {
            let item = &self.items[ix];
            let selected = pos == self.selected;
            div()
                .id(("run-item", pos))
                .h_flex()
                .gap_3()
                .px_2()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .when(selected, |d| d.bg(surf.selected))
                .when(!selected, |d| d.hover(|s| s.bg(surf.hover)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.selected = pos;
                    this.run(false, window, cx);
                }))
                .child(
                    conn_icons::macro_icon(item.mac.icon.as_deref())
                        .flex_none()
                        .text_color(muted),
                )
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .text_color(fg)
                                .truncate()
                                .child(label(&item.mac)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .truncate()
                                .child(preview(&item.mac.text)),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .v_flex()
                        .items_end()
                        .text_xs()
                        .text_color(muted)
                        .child(item.origin.clone())
                        .children(item.mac.shortcut.as_deref().map(super::menu::binding_label)),
                )
        });
        let empty: Option<SharedString> = self.shown.is_empty().then(|| {
            if self.items.is_empty() {
                t!("macros.none_here").to_string().into()
            } else {
                t!("macros.no_matches").to_string().into()
            }
        });
        div()
            .v_flex()
            .gap_2()
            .child(
                div()
                    // Up/Down in the search box move the selection.
                    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                        this.step(1, cx);
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                        this.step(-1, cx);
                        cx.stop_propagation();
                    }))
                    // The dialog binds Enter to Confirm (close); run instead.
                    .capture_action(cx.listener(|this, _: &Confirm, window, cx| {
                        this.run(false, window, cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        Input::new(&self.search)
                            .cleanable(true)
                            .aria_label(t!("macros.search").to_string())
                            .prefix(Icon::new(IconName::Search).small().text_color(muted)),
                    ),
            )
            .child(
                div()
                    .id("run-list")
                    .max_h(max_h)
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .v_flex()
                    .gap_0p5()
                    .children(rows)
                    .children(empty.map(|e| div().py_2().text_sm().text_color(muted).child(e))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(t!("macros.run_hint").to_string()),
            )
    }
}

// ---------------------------------------------------------------- inputs

/// Asks for the values of `labels` (the `{input:...}` fields) in one
/// dialog. `on_done` runs on Send with label -> value; never on Cancel.
pub fn ask_inputs(
    window: &mut Window,
    cx: &mut App,
    title: String,
    labels: Vec<String>,
    on_done: impl Fn(HashMap<String, String>, &mut Window, &mut App) + 'static,
) {
    let fields: Vec<(String, Entity<InputState>)> = labels
        .into_iter()
        .map(|l| (l, cx.new(|cx| InputState::new(window, cx))))
        .collect();
    let done = Rc::new(Cell::new(false));
    let on_done = Rc::new(on_done);
    let submit = {
        let fields = fields.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            if done.replace(true) {
                return;
            }
            let values = fields
                .iter()
                .map(|(l, s)| (l.clone(), s.read(cx).value().to_string()))
                .collect();
            window.close_dialog(cx);
            on_done(values, window, cx);
        })
    };
    // Enter moves to the next field; in the last one it sends.
    for (i, (_, state)) in fields.iter().enumerate() {
        let next = fields.get(i + 1).map(|(_, s)| s.clone());
        let submit = submit.clone();
        window
            .subscribe(state, cx, move |_, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    match &next {
                        Some(n) => n.update(cx, |s, cx| s.focus(window, cx)),
                        None => submit(window, cx),
                    }
                }
            })
            .detach();
    }
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false)
            && let Some((_, s)) = fields.first()
        {
            s.update(cx, |s, cx| s.focus(window, cx));
        }
        let ok = submit.clone();
        dialog
            .title(title.clone())
            .w(px(420.))
            .bg(cx.theme().popover)
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .children(fields.iter().enumerate().map(|(i, (l, s))| {
                        field()
                            .label(l.clone())
                            .child(Input::new(s).id(("macro-input", i)).aria_label(l.clone()))
                    })),
            )
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("inputs-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("inputs-send")
                            .primary()
                            .label(t!("macros.send").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| ok(window, cx)),
                    ),
            )
    });
}

// ---------------------------------------------------------------- confirm

/// "Ask before running": shows the exact bytes per group of sessions (see
/// `macros::preview`, `macros::sent_lines`) and runs `on_run` on Run (or
/// Enter). Escape and Cancel send nothing. Hidden characters show as
/// highlighted escapes, with a warning.
pub fn confirm_run(
    window: &mut Window,
    cx: &mut App,
    name: String,
    groups: Vec<(Vec<String>, Vec<u8>)>,
    on_run: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_run = Rc::new(on_run);
    let groups: Vec<(String, Vec<macros::Line>)> = groups
        .into_iter()
        .map(|(names, bytes)| (names.join(", "), macros::sent_lines(&bytes)))
        .collect();
    let hidden = groups.iter().any(|(_, l)| macros::has_hidden(l));
    window.open_alert_dialog(cx, move |alert, window, cx| {
        let run = on_run.clone();
        let theme = cx.theme();
        let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
        let (border, code_bg) = (theme.border, theme.muted);
        // Hidden characters are what this dialog is for: a solid chip with
        // text picked for contrast (>= 4.5:1), and Enter marks in the text
        // color, not muted.
        let warn_bg = gpui::Hsla {
            a: 1.,
            ..theme.warning
        };
        let warn = super::style::text_on(warn_bg);
        // The warning paragraph sits on the dialog itself, not on the chip.
        let warn_text = super::style::with_contrast(theme.warning, theme.popover, 4.5);
        let enter_fg = theme.foreground;
        // The return glyph renders as a faint font fallback; an icon stays crisp.
        let enter_icon = move || {
            gpui_component::Icon::new(super::icons::RiftIcon::CornerDownLeft)
                .size_3p5()
                .text_color(enter_fg)
        };
        let max_h =
            ((window.viewport_size().height - px(280.)) / groups.len().max(1) as f32).max(px(80.));
        let blocks = groups.iter().enumerate().map(|(i, (names, lines))| {
            let rows = lines.iter().map(|line| {
                div()
                    .h_flex()
                    .flex_wrap()
                    .min_h(px(18.))
                    .children(line.segs.iter().map(|s| {
                        // Spaces as no-break spaces so runs keep their width.
                        let text = s.shown.replace(' ', "\u{00a0}");
                        div()
                            .when(s.special, |d| {
                                d.text_color(warn).bg(warn_bg).rounded_sm().px_0p5()
                            })
                            .child(text)
                    }))
                    .when(line.enter, |d| d.child(div().ml_0p5().child(enter_icon())))
            });
            div()
                .v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(t!("macros.confirm_run_targets", list = names).to_string()),
                )
                .child(
                    div()
                        .id(("macro-preview", i))
                        .max_h(max_h)
                        .overflow_y_scroll()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .bg(code_bg)
                        .font_family(mono.clone())
                        .text_sm()
                        .v_flex()
                        .children(rows),
                )
        });
        alert
            .close_button(true)
            .confirm()
            .bg(cx.theme().popover)
            .w(px(560.))
            .title(t!("macros.confirm_run_title", name = name.clone()).to_string())
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .when(hidden, |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(warn_text)
                                .child(t!("macros.confirm_run_hidden").to_string()),
                        )
                    })
                    .children(blocks)
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(muted)
                            .items_start()
                            .child(enter_icon())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t!("macros.confirm_run_enter").to_string()),
                            ),
                    ),
            )
            .ok_text(t!("macros.run_button").to_string())
            .cancel_text(t!("common.cancel").to_string())
            .on_ok(move |_: &ClickEvent, window, cx| {
                run(window, cx);
                true
            })
    });
}

// ---------------------------------------------------------------- targets

/// Checkbox list of the open sessions, all checked at first.
pub struct TargetPicker {
    names: Vec<String>,
    checked: Vec<bool>,
}

impl TargetPicker {
    fn chosen(&self) -> Vec<usize> {
        (0..self.names.len()).filter(|i| self.checked[*i]).collect()
    }
}

impl Render for TargetPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let all = self.checked.iter().all(|c| *c);
        let none = self.checked.iter().all(|c| !*c);
        div()
            .v_flex()
            .gap_2()
            .child(
                Checkbox::new("targets-all")
                    .label(t!("macros.all_sessions").to_string())
                    .checked(all)
                    .indeterminate(!all && !none)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        this.checked.iter_mut().for_each(|c| *c = !all);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("targets")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .v_flex()
                    .gap_1p5()
                    .pl_6()
                    .children(self.names.iter().enumerate().map(|(i, n)| {
                        Checkbox::new(("target", i))
                            .label(n.clone())
                            .checked(self.checked[i])
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                this.checked[i] = *checked;
                                cx.notify();
                            }))
                    })),
            )
            .when(none, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(t!("macros.pick_one").to_string()),
                )
            })
    }
}

/// Lets the user pick which of `names` (open sessions) get the macro.
/// `on_send` gets the chosen indexes (never empty).
pub fn choose_targets(
    window: &mut Window,
    cx: &mut App,
    names: Vec<String>,
    on_send: impl Fn(Vec<usize>, &mut Window, &mut App) + 'static,
) {
    let checked = vec![true; names.len()];
    let picker = cx.new(|_| TargetPicker { names, checked });
    let on_send = Rc::new(on_send);
    window.open_dialog(cx, move |dialog, _, cx| {
        let (p, on_send) = (picker.clone(), on_send.clone());
        let none = picker.read(cx).chosen().is_empty();
        dialog
            .title(t!("macros.targets_title").to_string())
            .w(px(420.))
            .bg(cx.theme().popover)
            .child(picker.clone())
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("targets-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("targets-send")
                            .primary()
                            .label(t!("macros.send").to_string())
                            .disabled(none)
                            .on_click(move |_: &ClickEvent, window, cx| {
                                let chosen = p.read(cx).chosen();
                                if !chosen.is_empty() {
                                    window.close_dialog(cx);
                                    on_send(chosen, window, cx);
                                }
                            }),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, text: &str, origin: &str) -> RunItem {
        RunItem {
            mac: Macro {
                name: name.into(),
                text: text.into(),
                ..Macro::default()
            },
            origin: origin.into(),
        }
    }

    #[test]
    fn runner_filter_searches_name_text_and_origin() {
        let items = vec![
            item("Logs", "tail -f /var/log/syslog", "Global"),
            item("Update", "apt update", "web1"),
        ];
        assert_eq!(filter(&items, ""), vec![0, 1]);
        assert_eq!(filter(&items, "SYSLOG"), vec![0]);
        assert_eq!(filter(&items, "web1"), vec![1]);
        assert!(filter(&items, "zzz").is_empty());
    }

    #[test]
    fn unnamed_macro_shows_first_line() {
        let m = Macro {
            text: "  uptime \nfree -h".into(),
            ..Macro::default()
        };
        assert_eq!(label(&m), "uptime");
    }

    #[test]
    fn macro_texts_exist_in_locales() {
        for key in [
            "macros.unnamed",
            "macros.error.shortcut",
            "macros.error.empty",
            "macros.run",
            "macros.confirm",
            "macros.confirm_run_title",
            "macros.confirm_run_targets",
            "macros.confirm_run_enter",
            "macros.confirm_run_hidden",
            "action.run_macro",
        ] {
            for locale in ["en", "de"] {
                let text = t!(key, locale = locale);
                assert_ne!(text, key, "{key} missing in {locale}");
            }
        }
    }
}
