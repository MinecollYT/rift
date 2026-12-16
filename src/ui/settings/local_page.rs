//! Settings > Local shells: the default local shell and the user's own
//! shell profiles (name, command line, start folder, environment, icon,
//! color).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Div, Entity, IntoElement, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::Button;
use gpui_component::input::{InputState, Textarea, TextareaState};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, WindowExt as _,
};
use rust_i18n::t;

use super::parts::{self, Submit};
use super::{Control, Field, Page, Row, Section, SettingsModel, dialogs, element, style};
use crate::local::{self, LocalProfile, LocalShellSettings, ShellId, profile};
use crate::model::TagColor;
use crate::ui::conn_icons;
use crate::ui::connection_editor::{TAG_COLORS, color_key};
use crate::ui::icon_picker;
use crate::ui::icons::RiftIcon;
use crate::ui::menu::{DropdownMenuExt as _, MenuItem};
use crate::ui::tabs::tag_color;

/// Default shell, PowerShell integration and the user's profiles.
pub(super) fn local_page(m: &Entity<SettingsModel>) -> Page {
    let (dflt, list, add) = (m.clone(), m.clone(), m.clone());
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
        Section::new()
            .title("settings.local.profiles")
            .desc("settings.local.profiles_desc")
            .list(move |_, cx| profile_list(&list, cx)),
        Section::new().row(Row::new(
            "local-add",
            IconName::Plus,
            "settings.local.add",
            parts::button(
                "local-add",
                "settings.local.add_button",
                move |window, cx| {
                    let m = add.clone();
                    edit_dialog(window, cx, LocalProfile::default(), true, move |p, cx| {
                        edit_shells(&m, cx, |s| s.profiles.push(p))
                    });
                },
            ),
        )),
    ])
}

/// Changes the local shell settings and saves them.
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
    super::select_button("local-default-pick", &label)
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

/// The profile's own icon, or the terminal icon.
fn profile_icon(p: &LocalProfile) -> Icon {
    p.icon
        .as_deref()
        .and_then(conn_icons::find)
        .map_or_else(|| Icon::new(IconName::SquareTerminal), |i| i.icon())
}

/// One card row per profile.
fn profile_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let list = m.read(cx).settings(cx).local_shells.profiles.clone();
    if list.is_empty() {
        return parts::empty_list("settings.local.no_profiles", cx).into_any_element();
    }
    let surf = style::surfaces(cx);
    style::card(&surf)
        .w_full()
        .children(list.into_iter().enumerate().map(|(ix, p)| {
            profile_row(m, ix, p, cx).when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
        }))
        .into_any_element()
}

/// One profile: icon, name above its command line, edit and delete.
fn profile_row(m: &Entity<SettingsModel>, ix: usize, p: LocalProfile, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let id = p.id;
    let name = p.name.clone();
    let (program, args) = p.command_line();
    let command = if args.is_empty() {
        program
    } else {
        format!("{program} {args}")
    };
    let icon = profile_icon(&p).text_color(p.color.map_or(muted, tag_color));
    let edit_label = format!("{} {name}", t!("settings.local.edit"));
    let delete_label = format!("{} {name}", t!("common.delete"));
    let (edit_model, delete_model) = (m.clone(), m.clone());
    div()
        .h_flex()
        .min_h(px(52.))
        .gap_2()
        .px_4()
        .py_2()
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
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(command),
                ),
        )
        .child(
            parts::icon_button(("local-edit", ix), RiftIcon::Pencil, edit_label).on_click(
                move |_: &ClickEvent, window, cx| {
                    let m = edit_model.clone();
                    edit_dialog(window, cx, p.clone(), false, move |p, cx| {
                        edit_shells(&m, cx, |s| {
                            if let Some(old) = s.profiles.iter_mut().find(|o| o.id == p.id) {
                                *old = p;
                            }
                        })
                    });
                },
            ),
        )
        .child(
            parts::icon_button(("local-delete", ix), IconName::Delete, delete_label).on_click(
                move |_: &ClickEvent, window, cx| {
                    let m = delete_model.clone();
                    dialogs::confirm(
                        window,
                        cx,
                        t!("settings.local.delete_title").to_string(),
                        t!("settings.local.delete_body", name = name).to_string(),
                        t!("common.delete").to_string(),
                        move |_, cx| {
                            edit_shells(&m, cx, |s| {
                                s.profiles.retain(|p| p.id != id);
                                // The default shell is gone: back to automatic.
                                if ShellId::parse(&s.default) == Some(ShellId::Profile(id)) {
                                    s.default.clear();
                                }
                            })
                        },
                    );
                },
            ),
        )
}

/// Why the dialog values cannot be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Invalid {
    /// Name or program is empty.
    Missing,
    /// This line of the environment is not `NAME=value`.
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

/// The profile being edited. Icon and color are picked with buttons and kept
/// here; the text fields are read on OK.
type Draft = Rc<RefCell<LocalProfile>>;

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
    let draft: Draft = Rc::new(RefCell::new(profile));
    let invalid: Rc<Cell<Option<Invalid>>> = Rc::new(Cell::new(None));
    let submit: Submit = {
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
    parts::submit_on_enter(&[&name, &program, &args, &dir], &submit, window, cx);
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
        let error = invalid.get().map(|e| match e {
            Invalid::Missing => t!("settings.local.invalid").to_string(),
            Invalid::Env(line) => t!("settings.local.invalid_env", line = line).to_string(),
        });
        let theme = cx.theme();
        let env_label: SharedString = t!("settings.local.field_env").to_string().into();
        dialog
            .title(heading.clone())
            .w(px(520.))
            .bg(theme.popover)
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .child(parts::labelled_input("settings.local.field_name", &name))
                    .child(parts::labelled_input(
                        "settings.local.field_program",
                        &program,
                    ))
                    .child(parts::labelled_input("settings.local.field_args", &args))
                    .child(parts::small_text(
                        t!("settings.local.command_hint").to_string(),
                        theme.muted_foreground,
                    ))
                    .child(parts::labelled_input("settings.local.field_dir", &dir))
                    .child(parts::labelled(
                        env_label.clone(),
                        Textarea::new(&env).aria_label(env_label),
                    ))
                    .child(
                        div()
                            .h_flex()
                            .gap_3()
                            .child(icon_button(&draft))
                            .child(color_button(&draft)),
                    )
                    .when_some(error, |d, e| d.child(parts::small_text(e, theme.danger))),
            )
            .footer(parts::dialog_footer("local-cancel", "local-ok", &submit))
    });
}

/// Shows the icon of the draft; opens the picker.
fn icon_button(draft: &Draft) -> Button {
    let shown = profile_icon(&draft.borrow());
    let current = draft.borrow().icon.clone();
    let draft = draft.clone();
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
                current.clone(),
                move |icon, window, _| {
                    draft.borrow_mut().icon = icon;
                    window.refresh();
                },
            );
        })
}

/// Dropdown for the color of the draft, "none" first.
fn color_button(draft: &Draft) -> impl IntoElement + use<> {
    let name =
        |color: Option<TagColor>| t!(color.map_or("editor.color.none", color_key)).to_string();
    let current = draft.borrow().color;
    let label = name(current);
    let draft = draft.clone();
    Button::new("local-color")
        .outline()
        .small()
        .min_w(px(120.))
        .justify_between()
        .label(label.clone())
        .dropdown_caret(true)
        .accessibility_label(format!("{}: {label}", t!("editor.color.label")))
        .dropdown_menu(move |menu, _, _| {
            let choices = std::iter::once(None).chain(TAG_COLORS.into_iter().map(Some));
            choices.fold(menu, |menu, color| {
                let draft = draft.clone();
                menu.item(
                    MenuItem::new(name(color))
                        .checked(color == current)
                        .on_click(move |window, _| {
                            draft.borrow_mut().color = color;
                            window.refresh();
                        }),
                )
            })
        })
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
