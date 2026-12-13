//! Settings > Widgets: poll interval, the built-in widgets (on/off, place,
//! order) and the profile's command widgets.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Entity, IntoElement as _, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::switch::Switch;
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
    WindowExt as _,
};
use rust_i18n::t;

use super::{Control, Field, Page, Row, Section, SettingsModel, dialogs, element, style};
use crate::ui::icons::RiftIcon;
use crate::ui::menu::{DropdownMenuExt as _, MenuItem};
use crate::ui::widgets::{kind_icon, kind_label};
use crate::widgets::config::{
    self, CustomWidget, MAX_LINES, MIN_CUSTOM_SECS, POLL_CHOICES, WidgetKind, WidgetPlace,
};

pub(super) fn widgets_page(m: &Entity<SettingsModel>) -> Page {
    let builtin = m.clone();
    let custom = m.clone();
    let add = m.clone();
    let mut builtins = Section::new()
        .title("widgets.settings.builtin")
        .desc("widgets.settings.builtin_desc");
    builtins.wide = Some(element(move |_, cx| builtin_list(&builtin, cx)));
    builtins.bare = true;
    let mut customs = Section::new()
        .title("widgets.settings.custom")
        .desc("widgets.settings.custom_desc");
    customs.wide = Some(element(move |_, cx| custom_list(&custom, cx)));
    customs.bare = true;
    let mut page = Page::new(vec![
        builtins,
        customs,
        Section::new().row(Row::new(
            "widgets-add",
            IconName::Plus,
            "widgets.settings.add",
            Control::Element(element(move |_, cx| {
                let m = add.clone();
                Button::new("widgets-add")
                    .label(t!("widgets.settings.add_button").to_string())
                    .disabled(!writable(&m, cx))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let m = m.clone();
                        edit_dialog(window, cx, CustomWidget::default(), true, move |w, cx| {
                            edit_customs(&m, cx, |list| list.push(w))
                        });
                    })
                    .into_any_element()
            })),
        )),
    ]);
    page.extra.push(Field {
        changed: |s, d| s.widgets.items != d.widgets.items,
        reset: |s, d| s.widgets.items = d.widgets.items.clone(),
    });
    page
}

fn writable(m: &Entity<SettingsModel>, cx: &App) -> bool {
    m.read(cx).workspace.read(cx).profile_writable()
}

fn edit_customs(m: &Entity<SettingsModel>, cx: &mut App, f: impl FnOnce(&mut Vec<CustomWidget>)) {
    m.update(cx, |m, cx| {
        m.profile_op(|ws| ws.edit_profile(|p| f(&mut p.custom_widgets)), cx)
    });
}

fn place_label(p: WidgetPlace) -> String {
    t!(match p {
        WidgetPlace::Sidebar => "widgets.place.sidebar",
        WidgetPlace::StatusBar => "widgets.place.status_bar",
    })
    .to_string()
}

/// Dropdown for a widget's place. `set` gets the picked place.
fn place_button(
    id: (&'static str, usize),
    name: &str,
    current: WidgetPlace,
    disabled: bool,
    set: impl Fn(WidgetPlace, &mut App) + 'static,
) -> AnyElement {
    let set = Rc::new(set);
    let label = place_label(current);
    Button::new(id)
        .outline()
        .small()
        .min_w(px(120.))
        .justify_between()
        .label(label.clone())
        .dropdown_caret(true)
        .disabled(disabled)
        .accessibility_label(format!("{name}: {label}"))
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
            [WidgetPlace::Sidebar, WidgetPlace::StatusBar]
                .into_iter()
                .fold(menu, |menu, p| {
                    let set = set.clone();
                    menu.item(
                        MenuItem::new(place_label(p))
                            .checked(p == current)
                            .on_click(move |_, cx| set(p, cx)),
                    )
                })
        })
        .into_any_element()
}

fn interval_label(secs: u32) -> String {
    if secs >= 60 && secs.is_multiple_of(60) {
        t!("widgets.interval.mins", n = secs / 60).to_string()
    } else {
        t!("widgets.interval.secs", n = secs).to_string()
    }
}

/// Dropdown for a built-in widget's read interval. A value from the config
/// file that is not a choice still shows on the button.
fn interval_button(
    ix: usize,
    name: &str,
    current: u32,
    set: impl Fn(u32, &mut App) + 'static,
) -> AnyElement {
    let set = Rc::new(set);
    let label = interval_label(current);
    Button::new(("widget-interval", ix))
        .outline()
        .small()
        // Fixed: "5 s" and "10 min" rows line up.
        .w(px(104.))
        .justify_between()
        .icon(RiftIcon::Timer)
        .label(label.clone())
        .dropdown_caret(true)
        .tooltip(t!("widgets.settings.interval").to_string())
        .accessibility_label(format!(
            "{name}: {} {label}",
            t!("widgets.settings.interval")
        ))
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
            POLL_CHOICES.into_iter().fold(menu, |menu, secs| {
                let set = set.clone();
                menu.item(
                    MenuItem::new(interval_label(secs))
                        .checked(secs == current)
                        .on_click(move |_, cx| set(secs, cx)),
                )
            })
        })
        .into_any_element()
}

/// Up and down buttons that move entry `ix` of `len`.
fn move_buttons(
    ix: usize,
    len: usize,
    name: &str,
    disabled: bool,
    shift: impl Fn(isize, &mut App) + 'static,
) -> [AnyElement; 2] {
    let shift = Rc::new(shift);
    let button = |id: &'static str, icon: IconName, key: &str, step: isize, off: bool| {
        let shift = shift.clone();
        let label = format!("{} {name}", t!(key));
        Button::new((id, ix))
            .ghost()
            .small()
            .icon(icon)
            .tooltip(label.clone())
            .accessibility_label(label)
            .disabled(disabled || off)
            .on_click(move |_: &ClickEvent, _, cx| shift(step, cx))
            .into_any_element()
    };
    [
        button(
            "widget-up",
            IconName::ArrowUp,
            "widgets.settings.move_up",
            -1,
            ix == 0,
        ),
        button(
            "widget-down",
            IconName::ArrowDown,
            "widgets.settings.move_down",
            1,
            ix + 1 >= len,
        ),
    ]
}

/// A card with one line per entry.
fn card(cx: &App, rows: impl IntoIterator<Item = gpui::Div>) -> AnyElement {
    let surf = style::surfaces(cx);
    div()
        .v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(surf.card_border)
        .bg(surf.card)
        .overflow_hidden()
        .children(rows.into_iter().enumerate().map(|(ix, row)| {
            row.h_flex()
                .flex_wrap()
                .min_h(px(52.))
                .gap_x_2()
                .gap_y_1()
                .px_4()
                .py_2()
                .when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
        }))
        .into_any_element()
}

fn title_block(icon: Icon, title: String, detail: Option<String>, cx: &App) -> gpui::Div {
    let muted = cx.theme().muted_foreground;
    div()
        .h_flex()
        .flex_1()
        .min_w(px(160.))
        .gap_3()
        .child(div().flex_none().w(px(20.)).child(icon.text_color(muted)))
        .child(
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().truncate().child(title))
                .when_some(detail, |d, t| {
                    d.child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(t),
                    )
                }),
        )
}

fn builtin_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let items = m.read(cx).settings(cx).widgets.items.clone();
    let len = items.len();
    let rows: Vec<gpui::Div> = items
        .into_iter()
        .enumerate()
        .map(|(ix, slot)| {
            let kind = slot.kind;
            let name = kind_label(kind);
            let edit: EditWidgets = {
                let m = m.clone();
                Rc::new(
                    move |cx: &mut App, f: &dyn Fn(&mut config::WidgetSettings)| {
                        m.update(cx, |m, cx| m.edit(|s| f(&mut s.widgets), cx))
                    },
                )
            };
            let (e1, e2, e3, e4) = (edit.clone(), edit.clone(), edit.clone(), edit);
            div()
                .child(title_block(kind_icon(kind), name.clone(), None, cx))
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(interval_button(ix, &name, slot.secs(), move |v, cx| {
                            set_slot(&e4, cx, kind, |s| s.poll_secs = v)
                        }))
                        .child(place_button(
                            ("widget-place", ix),
                            &name,
                            slot.place,
                            false,
                            move |p, cx| set_slot(&e1, cx, kind, |s| s.place = p),
                        ))
                        .child(
                            Switch::new(("widget-on", ix))
                                .checked(slot.enabled)
                                .accessibility_label(name.clone())
                                .on_click(move |v: &bool, _, cx| {
                                    let v = *v;
                                    set_slot(&e2, cx, kind, |s| s.enabled = v)
                                }),
                        )
                        .children(move_buttons(ix, len, &name, false, move |step, cx| {
                            e3(cx, &|w| w.shift(kind, step))
                        })),
                )
        })
        .collect();
    card(cx, rows)
}

type EditWidgets = Rc<dyn Fn(&mut App, &dyn Fn(&mut config::WidgetSettings))>;

fn set_slot(
    edit: &EditWidgets,
    cx: &mut App,
    kind: WidgetKind,
    f: impl Fn(&mut config::WidgetSlot),
) {
    edit(cx, &|w| {
        if let Some(slot) = w.slot_mut(kind) {
            f(slot)
        }
    })
}

fn custom_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let ws = m.read(cx).workspace.read(cx);
    let list = ws.profile.custom_widgets.clone();
    let read_only = !ws.profile_writable();
    if list.is_empty() {
        let muted = cx.theme().muted_foreground;
        return div()
            .px_1()
            .text_sm()
            .text_color(muted)
            .child(t!("widgets.settings.no_custom").to_string())
            .into_any_element();
    }
    let len = list.len();
    let rows: Vec<gpui::Div> = list
        .into_iter()
        .enumerate()
        .map(|(ix, w)| {
            let id = w.id;
            let name = w.title.clone();
            let (m1, m2, m3, m4, m5) = (m.clone(), m.clone(), m.clone(), m.clone(), m.clone());
            let current = w.clone();
            let delete_label = format!("{} {name}", t!("common.delete"));
            let edit_label = format!("{} {name}", t!("widgets.settings.edit"));
            div()
                .child(title_block(
                    Icon::new(RiftIcon::Command),
                    name.clone(),
                    Some(w.command.clone()),
                    cx,
                ))
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(place_button(
                            ("custom-place", ix),
                            &name,
                            w.place,
                            read_only,
                            move |p, cx| {
                                edit_customs(&m1, cx, |l| {
                                    if let Some(w) = l.iter_mut().find(|w| w.id == id) {
                                        w.place = p;
                                    }
                                })
                            },
                        ))
                        .child(
                            Switch::new(("custom-on", ix))
                                .checked(w.enabled)
                                .disabled(read_only)
                                .accessibility_label(name.clone())
                                .on_click(move |v: &bool, _, cx| {
                                    let v = *v;
                                    edit_customs(&m2, cx, |l| {
                                        if let Some(w) = l.iter_mut().find(|w| w.id == id) {
                                            w.enabled = v;
                                        }
                                    })
                                }),
                        )
                        .children(move_buttons(ix, len, &name, read_only, move |step, cx| {
                            edit_customs(&m3, cx, |l| config::shift(l, |w| w.id == id, step))
                        }))
                        .child(
                            Button::new(("custom-edit", ix))
                                .ghost()
                                .small()
                                .icon(RiftIcon::Pencil)
                                .tooltip(edit_label.clone())
                                .accessibility_label(edit_label)
                                .disabled(read_only)
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    let m = m4.clone();
                                    edit_dialog(
                                        window,
                                        cx,
                                        current.clone(),
                                        false,
                                        move |w, cx| {
                                            edit_customs(&m, cx, |l| {
                                                if let Some(old) =
                                                    l.iter_mut().find(|o| o.id == w.id)
                                                {
                                                    *old = w;
                                                }
                                            })
                                        },
                                    );
                                }),
                        )
                        .child(
                            Button::new(("custom-delete", ix))
                                .ghost()
                                .small()
                                .icon(IconName::Delete)
                                .tooltip(delete_label.clone())
                                .accessibility_label(delete_label)
                                .disabled(read_only)
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    let m = m5.clone();
                                    let title = t!("widgets.settings.delete_title").to_string();
                                    let body =
                                        t!("widgets.settings.delete_body", name = name).to_string();
                                    dialogs::confirm(
                                        window,
                                        cx,
                                        title,
                                        body,
                                        t!("common.delete").to_string(),
                                        move |_, cx| {
                                            edit_customs(&m, cx, |l| l.retain(|w| w.id != id))
                                        },
                                    );
                                }),
                        ),
                )
        })
        .collect();
    card(cx, rows)
}

/// The values typed into the command widget dialog, if they are valid.
fn parse_custom(
    mut base: CustomWidget,
    title: &str,
    command: &str,
    interval: &str,
    lines: &str,
) -> Option<CustomWidget> {
    let (title, command) = (title.trim(), command.trim());
    if title.is_empty() || command.is_empty() {
        return None;
    }
    base.title = title.to_string();
    base.command = command.to_string();
    base.interval_secs = interval
        .trim()
        .parse::<u32>()
        .ok()?
        .clamp(MIN_CUSTOM_SECS, 86_400);
    base.lines = lines.trim().parse::<u32>().ok()?.clamp(1, MAX_LINES);
    Some(base)
}

/// Dialog for a new (`new`) or existing command widget; `on_ok` gets the
/// edited widget.
fn edit_dialog(
    window: &mut Window,
    cx: &mut App,
    widget: CustomWidget,
    new: bool,
    on_ok: impl Fn(CustomWidget, &mut App) + 'static,
) {
    let input = |value: String, window: &mut Window, cx: &mut App| {
        cx.new(|cx| InputState::new(window, cx).default_value(value))
    };
    let title = input(widget.title.clone(), window, cx);
    let command = input(widget.command.clone(), window, cx);
    let interval = input(widget.interval_secs.to_string(), window, cx);
    let lines = input(widget.lines.to_string(), window, cx);
    let invalid = Rc::new(Cell::new(false));
    let submit = {
        let (title, command, interval, lines) = (
            title.clone(),
            command.clone(),
            interval.clone(),
            lines.clone(),
        );
        let invalid = invalid.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let value = |s: &Entity<InputState>| s.read(cx).value().to_string();
            match parse_custom(
                widget.clone(),
                &value(&title),
                &value(&command),
                &value(&interval),
                &value(&lines),
            ) {
                Some(w) => {
                    on_ok(w, cx);
                    window.close_dialog(cx);
                }
                None => {
                    invalid.set(true);
                    window.refresh();
                }
            }
        })
    };
    for state in [&title, &command, &interval, &lines] {
        let submit = submit.clone();
        window
            .subscribe(state, cx, move |_, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    submit(window, cx);
                }
            })
            .detach();
    }
    let heading = if new {
        t!("widgets.settings.add")
    } else {
        t!("widgets.settings.edit")
    }
    .to_string();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            title.update(cx, |s, cx| s.focus(window, cx));
        }
        let field = |key: &str, state: &Entity<InputState>| {
            let label: SharedString = t!(key).to_string().into();
            div()
                .v_flex()
                .gap_1()
                .child(div().text_sm().child(label.clone()))
                .child(Input::new(state).aria_label(label))
        };
        let ok = submit.clone();
        dialog
            .title(heading.clone())
            .w(px(480.))
            .bg(cx.theme().popover)
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .child(field("widgets.settings.field_title", &title))
                    .child(field("widgets.settings.field_command", &command))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(t!("widgets.settings.command_hint").to_string()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .child(field("widgets.settings.field_interval", &interval)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(field("widgets.settings.field_lines", &lines)),
                            ),
                    )
                    .when(invalid.get(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(t!("widgets.settings.invalid").to_string()),
                        )
                    }),
            )
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("widget-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("widget-ok")
                            .primary()
                            .label(t!("common.ok").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| ok(window, cx)),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_values_are_checked_and_clamped() {
        let base = CustomWidget::default();
        assert!(parse_custom(base.clone(), " ", "df", "10", "3").is_none());
        assert!(parse_custom(base.clone(), "x", "", "10", "3").is_none());
        assert!(parse_custom(base.clone(), "x", "df", "ten", "3").is_none());
        let w = parse_custom(base.clone(), " Disk ", " df -h ", "1", "50").unwrap();
        assert_eq!(w.title, "Disk");
        assert_eq!(w.command, "df -h");
        assert_eq!(w.interval_secs, MIN_CUSTOM_SECS);
        assert_eq!(w.lines, MAX_LINES);
        assert_eq!(w.id, base.id);
    }
}
