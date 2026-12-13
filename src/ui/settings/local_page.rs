//! Settings > Local shells: the default local shell and the user's own
//! shell profiles (name, command line, start folder, environment, icon,
//! color).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Entity, IntoElement as _, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, WindowExt as _,
};
use rust_i18n::t;

use super::{Control, Field, Page, Row, Section, SettingsModel, dialogs, element, style};
use crate::local::{self, LocalProfile, LocalShellSettings, ShellId, profile};
use crate::model::TagColor;
use crate::ui::conn_icons;
use crate::ui::connection_editor::{TAG_COLORS, color_key};
use crate::ui::icon_picker;
use crate::ui::menu::{DropdownMenuExt as _, MenuItem};
use crate::ui::tabs::tag_color;

pub(super) fn local_page(m: &Entity<SettingsModel>) -> Page {
    let (dflt, list, add) = (m.clone(), m.clone(), m.clone());
    let mut profiles = Section::new()
        .title("settings.local.profiles")
        .desc("settings.local.profiles_desc");
    profiles.wide = Some(element(move |_, cx| profile_list(&list, cx)));
    profiles.bare = true;
    Page::new(vec![
        Section::new()
            .row(
                Row::new(
                    "local-default",
                    IconName::SquareTerminal,
                    "settings.local.default",
                    Control::Element(element(move |_, cx| default_button(&dflt, cx))),
                )
                .desc("settings.local.default_desc")
                .field(Some(Field {
                    changed: |s, d| s.local_shells.default != d.local_shells.default,
                    reset: |s, d| s.local_shells.default = d.local_shells.default.clone(),
                })),
            )
            .row(
                Row::new(
                    "local-pwsh-integration",
                    IconName::SquareTerminal,
                    "settings.local.powershell_integration",
                    Control::Switch(
                        |s| s.local_shells.powershell_integration,
                        |s, v| s.local_shells.powershell_integration = v,
                    ),
                )
                .desc("settings.local.powershell_integration_desc")
                .field(Some(Field {
                    changed: |s, d| {
                        s.local_shells.powershell_integration
                            != d.local_shells.powershell_integration
                    },
                    reset: |s, d| {
                        s.local_shells.powershell_integration =
                            d.local_shells.powershell_integration
                    },
                })),
            ),
        profiles,
        Section::new().row(Row::new(
            "local-add",
            IconName::Plus,
            "settings.local.add",
            Control::Element(element(move |_, _| {
                let m = add.clone();
                Button::new("local-add")
                    .label(t!("settings.local.add_button").to_string())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let m = m.clone();
                        edit_dialog(window, cx, LocalProfile::default(), true, move |p, cx| {
                            edit_shells(&m, cx, |s| s.profiles.push(p))
                        });
                    })
                    .into_any_element()
            })),
        )),
    ])
}

fn edit_shells(m: &Entity<SettingsModel>, cx: &mut App, f: impl FnOnce(&mut LocalShellSettings)) {
    m.update(cx, |m, cx| m.edit(|s| f(&mut s.local_shells), cx));
}

/// Dropdown of every shell found, plus "Automatic".
fn default_button(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    local::detect_in_background(cx);
    let shells = m.read(cx).settings(cx).local_shells.clone();
    let found = local::detected(cx);
    let current = ShellId::parse(&shells.default);
    let entries = found
        .as_deref()
        .map(|f| local::entries(f, &shells))
        .unwrap_or_default();
    let label = match (&current, &found) {
        (None, _) => t!("settings.local.default_auto").to_string(),
        (Some(id), _) => entries
            .iter()
            .find(|(e, _)| e == id)
            .map(|(_, n)| n.clone())
            .or_else(|| local::shell_name(id, &shells))
            .unwrap_or_else(|| id.to_string()),
    };
    let m = m.clone();
    let has_found = found.is_some();
    Button::new("local-default-pick")
        .outline()
        .small()
        .min_w(px(180.))
        .justify_between()
        .label(label.clone())
        .dropdown_caret(true)
        .accessibility_label(format!("{}: {label}", t!("settings.local.default")))
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
            let pick = |m: &Entity<SettingsModel>, value: String| {
                let m = m.clone();
                move |_: &mut Window, cx: &mut App| {
                    let value = value.clone();
                    edit_shells(&m, cx, |s| s.default = value)
                }
            };
            let mut menu = menu.item(
                MenuItem::new(t!("settings.local.default_auto").to_string())
                    .checked(current.is_none())
                    .on_click(pick(&m, String::new())),
            );
            if !has_found {
                menu = menu.item(MenuItem::new(t!("local.detecting").to_string()).disabled(true));
            }
            for (id, name) in &entries {
                menu = menu.item(
                    MenuItem::new(name.clone())
                        .checked(current.as_ref() == Some(id))
                        .on_click(pick(&m, id.to_string())),
                );
            }
            menu
        })
        .into_any_element()
}

fn profile_icon(p: &LocalProfile) -> Icon {
    p.icon
        .as_deref()
        .and_then(conn_icons::find)
        .map_or_else(|| Icon::new(IconName::SquareTerminal), |i| i.icon())
}

fn profile_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let list = m.read(cx).settings(cx).local_shells.profiles.clone();
    let muted = cx.theme().muted_foreground;
    if list.is_empty() {
        return div()
            .px_1()
            .text_sm()
            .text_color(muted)
            .child(t!("settings.local.no_profiles").to_string())
            .into_any_element();
    }
    let surf = style::surfaces(cx);
    let mono = cx.theme().mono_font_family.clone();
    let rows = list.into_iter().enumerate().map(|(ix, p)| {
        let id = p.id;
        let name = p.name.clone();
        let (program, args) = p.command_line();
        let command = if args.is_empty() {
            program
        } else {
            format!("{program} {args}")
        };
        let (m1, m2) = (m.clone(), m.clone());
        let current = p.clone();
        let edit_label = format!("{} {name}", t!("settings.local.edit"));
        let delete_label = format!("{} {name}", t!("common.delete"));
        let icon = profile_icon(&p).map(|i| match p.color {
            Some(c) => i.text_color(tag_color(c)),
            None => i.text_color(muted),
        });
        div()
            .h_flex()
            .min_h(px(52.))
            .gap_2()
            .px_4()
            .py_2()
            .when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
            .child(div().flex_none().w(px(20.)).child(icon))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().truncate().child(name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(muted)
                            .font_family(mono.clone())
                            .child(command),
                    ),
            )
            .child(
                Button::new(("local-edit", ix))
                    .ghost()
                    .small()
                    .icon(crate::ui::icons::RiftIcon::Pencil)
                    .tooltip(edit_label.clone())
                    .accessibility_label(edit_label)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let m = m1.clone();
                        edit_dialog(window, cx, current.clone(), false, move |p, cx| {
                            edit_shells(&m, cx, |s| {
                                if let Some(old) = s.profiles.iter_mut().find(|o| o.id == p.id) {
                                    *old = p;
                                }
                            })
                        });
                    }),
            )
            .child(
                Button::new(("local-delete", ix))
                    .ghost()
                    .small()
                    .icon(IconName::Delete)
                    .tooltip(delete_label.clone())
                    .accessibility_label(delete_label)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let m = m2.clone();
                        dialogs::confirm(
                            window,
                            cx,
                            t!("settings.local.delete_title").to_string(),
                            t!("settings.local.delete_body", name = name).to_string(),
                            t!("common.delete").to_string(),
                            move |_, cx| {
                                edit_shells(&m, cx, |s| {
                                    s.profiles.retain(|p| p.id != id);
                                    if ShellId::parse(&s.default) == Some(ShellId::Profile(id)) {
                                        s.default.clear();
                                    }
                                })
                            },
                        );
                    }),
            )
    });
    div()
        .v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(surf.card_border)
        .bg(surf.card)
        .overflow_hidden()
        .children(rows)
        .into_any_element()
}

/// Why the dialog values cannot be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Invalid {
    Missing,
    Env(usize),
}

/// The values typed into the profile dialog, checked.
fn parse_profile(
    mut base: LocalProfile,
    name: &str,
    program: &str,
    args: &str,
    dir: &str,
    env: &str,
) -> Result<LocalProfile, Invalid> {
    let (name, program) = (name.trim(), program.trim());
    if name.is_empty() || program.is_empty() {
        return Err(Invalid::Missing);
    }
    base.env = profile::parse_env(env).map_err(Invalid::Env)?;
    base.name = name.to_string();
    base.program = program.to_string();
    base.args = args.trim().to_string();
    base.start_dir = dir.trim().to_string();
    Ok(base)
}

/// Dialog for a new (`new`) or existing profile; `on_ok` gets the result.
fn edit_dialog(
    window: &mut Window,
    cx: &mut App,
    profile: LocalProfile,
    new: bool,
    on_ok: impl Fn(LocalProfile, &mut App) + 'static,
) {
    let input = |value: String, window: &mut Window, cx: &mut App| {
        cx.new(|cx| InputState::new(window, cx).default_value(value))
    };
    let name = input(profile.name.clone(), window, cx);
    let program = input(profile.program.clone(), window, cx);
    let args = input(profile.args.clone(), window, cx);
    let dir = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(t!("settings.local.dir_hint").to_string())
            .default_value(profile.start_dir.clone())
    });
    let env = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(2, 8)
            .placeholder("LANG=C.UTF-8")
            .default_value(profile::env_text(&profile.env))
    });
    // Icon and color are picked with buttons; kept here until OK.
    let draft = Rc::new(RefCell::new(profile));
    let invalid: Rc<Cell<Option<Invalid>>> = Rc::new(Cell::new(None));
    let submit = {
        let (name, program, args, dir, env) = (
            name.clone(),
            program.clone(),
            args.clone(),
            dir.clone(),
            env.clone(),
        );
        let (draft, invalid) = (draft.clone(), invalid.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let value = |s: &Entity<InputState>| s.read(cx).value().to_string();
            let env_text = env.read(cx).value().to_string();
            match parse_profile(
                draft.borrow().clone(),
                &value(&name),
                &value(&program),
                &value(&args),
                &value(&dir),
                &env_text,
            ) {
                Ok(p) => {
                    on_ok(p, cx);
                    window.close_dialog(cx);
                }
                Err(e) => {
                    invalid.set(Some(e));
                    window.refresh();
                }
            }
        })
    };
    for state in [&name, &program, &args, &dir] {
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
        t!("settings.local.add")
    } else {
        t!("settings.local.edit")
    }
    .to_string();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            name.update(cx, |s, cx| s.focus(window, cx));
        }
        let label = |key: &str| -> SharedString { t!(key).to_string().into() };
        let field = |key: &str, state: &Entity<InputState>| {
            div()
                .v_flex()
                .gap_1()
                .child(div().text_sm().child(label(key)))
                .child(Input::new(state).aria_label(label(key)))
        };
        let (icon_id, color) = {
            let d = draft.borrow();
            (d.icon.clone(), d.color)
        };
        let icon_button = {
            let draft = draft.clone();
            let shown = profile_icon(&draft.borrow());
            Button::new("local-icon")
                .outline()
                .small()
                .icon(shown)
                .label(t!("icon_picker.choose").to_string())
                .on_click(move |_: &ClickEvent, window, cx| {
                    let draft = draft.clone();
                    icon_picker::open(
                        window,
                        cx,
                        icon_picker::Kind::Connection,
                        icon_id.clone(),
                        move |icon, window, _| {
                            draft.borrow_mut().icon = icon;
                            window.refresh();
                        },
                    );
                })
        };
        let color_label = color.map_or_else(
            || t!("editor.color.none").to_string(),
            |c| t!(color_key(c)).to_string(),
        );
        let color_button = {
            let draft = draft.clone();
            Button::new("local-color")
                .outline()
                .small()
                .min_w(px(120.))
                .justify_between()
                .label(color_label.clone())
                .dropdown_caret(true)
                .accessibility_label(format!("{}: {color_label}", t!("editor.color.label")))
                .dropdown_menu(move |menu, _, _| {
                    let choices = std::iter::once(None).chain(TAG_COLORS.into_iter().map(Some));
                    choices.fold(menu, |menu, c: Option<TagColor>| {
                        let draft = draft.clone();
                        let text = c.map_or_else(
                            || t!("editor.color.none").to_string(),
                            |c| t!(color_key(c)).to_string(),
                        );
                        menu.item(MenuItem::new(text).checked(c == color).on_click(
                            move |window, _| {
                                draft.borrow_mut().color = c;
                                window.refresh();
                            },
                        ))
                    })
                })
        };
        let error = invalid.get().map(|e| match e {
            Invalid::Missing => t!("settings.local.invalid").to_string(),
            Invalid::Env(line) => t!("settings.local.invalid_env", line = line).to_string(),
        });
        let ok = submit.clone();
        dialog
            .title(heading.clone())
            .w(px(520.))
            .bg(cx.theme().popover)
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .child(field("settings.local.field_name", &name))
                    .child(field("settings.local.field_program", &program))
                    .child(field("settings.local.field_args", &args))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(t!("settings.local.command_hint").to_string()),
                    )
                    .child(field("settings.local.field_dir", &dir))
                    .child(
                        div()
                            .v_flex()
                            .gap_1()
                            .child(div().text_sm().child(label("settings.local.field_env")))
                            .child(
                                Textarea::new(&env).aria_label(label("settings.local.field_env")),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_3()
                            .child(icon_button)
                            .child(color_button),
                    )
                    .when_some(error, |d, e| {
                        d.child(div().text_xs().text_color(cx.theme().danger).child(e))
                    }),
            )
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("local-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("local-ok")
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
    fn dialog_values_are_checked() {
        let base = LocalProfile::default();
        assert_eq!(
            parse_profile(base.clone(), " ", "bash", "", "", ""),
            Err(Invalid::Missing)
        );
        assert_eq!(
            parse_profile(base.clone(), "x", " ", "", "", ""),
            Err(Invalid::Missing)
        );
        assert_eq!(
            parse_profile(base.clone(), "x", "bash", "", "", "A=1\nbroken"),
            Err(Invalid::Env(2))
        );
        let p = parse_profile(
            base.clone(),
            " Git Bash ",
            r" C:\Program Files\Git\bin\bash.exe ",
            " --login ",
            r" D:\src ",
            "LANG=C.UTF-8",
        )
        .unwrap();
        assert_eq!(p.id, base.id);
        assert_eq!(p.name, "Git Bash");
        assert_eq!(p.program, r"C:\Program Files\Git\bin\bash.exe");
        assert_eq!(p.args, "--login");
        assert_eq!(p.start_dir, r"D:\src");
        assert_eq!(p.env["LANG"], "C.UTF-8");
    }
}
