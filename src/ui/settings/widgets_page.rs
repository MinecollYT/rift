//! Settings > Widgets: poll interval, the built-in widgets (on/off, place,
//! order) and the profile's command widgets.
//!
//! The built-in widgets are part of the settings (config.toml), the command
//! widgets belong to the profile. The latter are read-only while the profile
//! file cannot be written.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Div, Entity, IntoElement as _, ParentElement,
    Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::Button;
use gpui_component::input::InputState;
use gpui_component::switch::Switch;
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
    WindowExt as _,
};
use rust_i18n::t;
use uuid::Uuid;

use super::parts::{self, Submit};
use super::{Control, Field, Page, Row, Section, SettingsModel, dialogs, element, style};
use crate::ui::icons::RiftIcon;
use crate::ui::menu::{DropdownMenuExt as _, MenuItem};
use crate::ui::widgets::{kind_icon, kind_label};
use crate::widgets::config::{
    self, CustomWidget, MAX_LINES, MIN_CUSTOM_SECS, POLL_CHOICES, WidgetKind, WidgetPlace,
    WidgetSettings, WidgetSlot,
};

/// Built-in widgets, command widgets and "Add".
pub(super) fn widgets_page(m: &Entity<SettingsModel>) -> Page {
    let builtin = m.clone();
    let custom = m.clone();
    let add = m.clone();
    let mut page = Page::new(vec![
        Section::new()
            .title("widgets.settings.builtin")
            .desc("widgets.settings.builtin_desc")
            .list(move |_, cx| builtin_list(&builtin, cx)),
        Section::new()
            .title("widgets.settings.custom")
            .desc("widgets.settings.custom_desc")
            .list(move |_, cx| custom_list(&custom, cx)),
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

/// Whether the profile, and with it the command widgets, can be changed.
fn writable(m: &Entity<SettingsModel>, cx: &App) -> bool {
    m.read(cx).workspace.read(cx).profile_writable()
}

/// Changes the command widgets and saves the profile.
fn edit_customs(m: &Entity<SettingsModel>, cx: &mut App, f: impl FnOnce(&mut Vec<CustomWidget>)) {
    m.update(cx, |m, cx| {
        m.profile_op(|ws| ws.edit_profile(|p| f(&mut p.custom_widgets)), cx)
    });
}

/// Changes command widget `id`, if it still exists.
fn edit_custom(
    m: &Entity<SettingsModel>,
    cx: &mut App,
    id: Uuid,
    f: impl FnOnce(&mut CustomWidget),
) {
    edit_customs(m, cx, |list| {
        if let Some(w) = list.iter_mut().find(|w| w.id == id) {
            f(w);
        }
    })
}

/// Changes the settings of the built-in widgets.
fn edit_widgets(m: &Entity<SettingsModel>, cx: &mut App, f: impl FnOnce(&mut WidgetSettings)) {
    m.update(cx, |m, cx| m.edit(|s| f(&mut s.widgets), cx))
}

/// Changes the built-in widget `kind`.
fn edit_slot(
    m: &Entity<SettingsModel>,
    cx: &mut App,
    kind: WidgetKind,
    f: impl FnOnce(&mut WidgetSlot),
) {
    edit_widgets(m, cx, |w| {
        if let Some(slot) = w.slot_mut(kind) {
            f(slot)
        }
    })
}

/// Name of a place in the UI language.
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

/// "5 s" or "10 min".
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

/// A card with one line per entry.
fn card(cx: &App, rows: impl IntoIterator<Item = Div>) -> AnyElement {
    let surf = style::surfaces(cx);
    style::card(&surf)
        .w_full()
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

/// Left side of a row: icon, title and `detail` (a command) below it.
fn title_block(icon: Icon, title: String, detail: Option<String>, cx: &App) -> Div {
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

/// One row per built-in widget, in the order they are shown.
fn builtin_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let items = m.read(cx).settings(cx).widgets.items.clone();
    let len = items.len();
    let rows = items
        .into_iter()
        .enumerate()
        .map(|(ix, slot)| builtin_row(m, ix, len, slot, cx));
    card(cx, rows)
}

/// Built-in widget `ix` of `len`: read interval, place, on/off and order.
fn builtin_row(
    m: &Entity<SettingsModel>,
    ix: usize,
    len: usize,
    slot: WidgetSlot,
    cx: &App,
) -> Div {
    let kind = slot.kind;
    let name = kind_label(kind);
    let (m_interval, m_place, m_on, m_move) = (m.clone(), m.clone(), m.clone(), m.clone());
    div()
        .child(title_block(kind_icon(kind), name.clone(), None, cx))
        .child(
            div()
                .h_flex()
                .gap_2()
                .child(interval_button(ix, &name, slot.secs(), move |v, cx| {
                    edit_slot(&m_interval, cx, kind, |s| s.poll_secs = v)
                }))
                .child(place_button(
                    ("widget-place", ix),
                    &name,
                    slot.place,
                    false,
                    move |p, cx| edit_slot(&m_place, cx, kind, |s| s.place = p),
                ))
                .child(
                    Switch::new(("widget-on", ix))
                        .checked(slot.enabled)
                        .accessibility_label(name.clone())
                        .on_click(move |v: &bool, _, cx| {
                            let v = *v;
                            edit_slot(&m_on, cx, kind, |s| s.enabled = v)
                        }),
                )
                .children(parts::move_buttons(
                    MOVE_IDS,
                    ix,
                    len,
                    &name,
                    false,
                    move |step, cx| edit_widgets(&m_move, cx, |w| w.shift(kind, step)),
                )),
        )
}

/// Element ids of the up and down buttons in both lists.
const MOVE_IDS: [&str; 2] = ["widget-up", "widget-down"];

/// One row per command widget of the profile.
fn custom_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let ws = m.read(cx).workspace.read(cx);
    let list = ws.profile.custom_widgets.clone();
    let read_only = !ws.profile_writable();
    if list.is_empty() {
        return parts::empty_list("widgets.settings.no_custom", cx).into_any_element();
    }
    let len = list.len();
    let rows = list
        .into_iter()
        .enumerate()
        .map(|(ix, w)| custom_row(m, ix, len, w, read_only, cx));
    card(cx, rows)
}

/// Command widget `ix` of `len`: place, on/off, order, edit and delete.
fn custom_row(
    m: &Entity<SettingsModel>,
    ix: usize,
    len: usize,
    w: CustomWidget,
    read_only: bool,
    cx: &App,
) -> Div {
    let id = w.id;
    let name = w.title.clone();
    let edit_label = format!("{} {name}", t!("widgets.settings.edit"));
    let delete_label = format!("{} {name}", t!("common.delete"));
    let (m_place, m_on, m_move, m_edit, m_delete) =
        (m.clone(), m.clone(), m.clone(), m.clone(), m.clone());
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
                    move |p, cx| edit_custom(&m_place, cx, id, |w| w.place = p),
                ))
                .child(
                    Switch::new(("custom-on", ix))
                        .checked(w.enabled)
                        .disabled(read_only)
                        .accessibility_label(name.clone())
                        .on_click(move |v: &bool, _, cx| {
                            let v = *v;
                            edit_custom(&m_on, cx, id, |w| w.enabled = v)
                        }),
                )
                .children(parts::move_buttons(
                    MOVE_IDS,
                    ix,
                    len,
                    &name,
                    read_only,
                    move |step, cx| {
                        edit_customs(&m_move, cx, |l| config::shift(l, |w| w.id == id, step))
                    },
                ))
                .child(
                    parts::icon_button(("custom-edit", ix), RiftIcon::Pencil, edit_label)
                        .disabled(read_only)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let m = m_edit.clone();
                            edit_dialog(window, cx, w.clone(), false, move |w, cx| {
                                edit_custom(&m, cx, w.id, |old| *old = w)
                            });
                        }),
                )
                .child(
                    parts::icon_button(("custom-delete", ix), IconName::Delete, delete_label)
                        .disabled(read_only)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let m = m_delete.clone();
                            dialogs::confirm(
                                window,
                                cx,
                                t!("widgets.settings.delete_title").to_string(),
                                t!("widgets.settings.delete_body", name = name).to_string(),
                                t!("common.delete").to_string(),
                                move |_, cx| edit_customs(&m, cx, |l| l.retain(|w| w.id != id)),
                            );
                        }),
                ),
        )
}

/// Longest interval of a command widget: one day.
const MAX_CUSTOM_SECS: u32 = 86_400;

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
        .clamp(MIN_CUSTOM_SECS, MAX_CUSTOM_SECS);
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
    let submit: Submit = {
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
    parts::submit_on_enter(&[&title, &command, &interval, &lines], &submit, window, cx);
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
        let theme = cx.theme();
        dialog
            .title(heading.clone())
            .w(px(480.))
            .bg(theme.popover)
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .child(parts::labelled_input(
                        "widgets.settings.field_title",
                        &title,
                    ))
                    .child(parts::labelled_input(
                        "widgets.settings.field_command",
                        &command,
                    ))
                    .child(parts::small_text(
                        t!("widgets.settings.command_hint").to_string(),
                        theme.muted_foreground,
                    ))
                    .child(
                        div()
                            .h_flex()
                            .gap_3()
                            .child(div().flex_1().child(parts::labelled_input(
                                "widgets.settings.field_interval",
                                &interval,
                            )))
                            .child(div().flex_1().child(parts::labelled_input(
                                "widgets.settings.field_lines",
                                &lines,
                            ))),
                    )
                    .when(invalid.get(), |d| {
                        d.child(parts::small_text(
                            t!("widgets.settings.invalid").to_string(),
                            theme.danger,
                        ))
                    }),
            )
            .footer(parts::dialog_footer("widget-cancel", "widget-ok", &submit))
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
