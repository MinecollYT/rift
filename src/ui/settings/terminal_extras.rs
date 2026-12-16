//! Settings > Terminal: the sections for shell integration, the session log and
//! the highlighting rules (with their dialog).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Div, Entity, Hsla, IntoElement, ParentElement,
    Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::InputState;
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, IconName, Sizable as _, StyledExt as _, WindowExt as _};
use rust_i18n::t;

use super::parts::{self, Submit};
use super::{Control, Field, Row, Section, SettingsModel, choice, dialogs, style};
use crate::model::{HighlightRule, HlColor, LogFormat, ShellIntegration};
use crate::term::highlight::{self, MAX_PATTERN, RuleError};
use crate::ui::icons::RiftIcon;
use crate::ui::menu::{DropdownMenuExt as _, MenuItem};

/// Formats of the session log and their labels.
const LOG_FORMATS: &[(LogFormat, &str)] = &[
    (LogFormat::Plain, "log.format.plain"),
    (LogFormat::Raw, "log.format.raw"),
];

/// Colors a rule can have and their labels.
pub(super) const COLORS: [(HlColor, &str); 9] = [
    (HlColor::Red, "editor.color.red"),
    (HlColor::Orange, "editor.color.orange"),
    (HlColor::Yellow, "editor.color.yellow"),
    (HlColor::Green, "editor.color.green"),
    (HlColor::Teal, "editor.color.teal"),
    (HlColor::Blue, "editor.color.blue"),
    (HlColor::Purple, "editor.color.purple"),
    (HlColor::Pink, "editor.color.pink"),
    (HlColor::Gray, "editor.color.gray"),
];

/// Name of a rule color in the UI language.
fn color_label(c: HlColor) -> String {
    let key = COLORS
        .iter()
        .find(|(v, _)| *v == c)
        .map_or("editor.color.red", |(_, k)| k);
    t!(key).to_string()
}

/// The rule color as the terminal shows it in the current theme.
fn shade(c: HlColor, cx: &App) -> Hsla {
    let rgb = highlight::color(c, cx.theme().is_dark());
    gpui::rgb((u32::from(rgb.r) << 16) | (u32::from(rgb.g) << 8) | u32::from(rgb.b)).into()
}

/// Terminal background of the current theme (`Palette::campbell`), so a
/// rule's sample shows the real contrast.
fn terminal_bg(cx: &App) -> Hsla {
    let p = crate::term::snapshot::Palette::campbell(cx.theme().is_dark());
    gpui::rgb((u32::from(p.bg.r) << 16) | (u32::from(p.bg.g) << 8) | u32::from(p.bg.b)).into()
}

/// Shell integration modes and their labels.
const SHELL_INTEGRATIONS: &[(ShellIntegration, &str)] = &[
    (ShellIntegration::Off, "shell.mode.off"),
    (ShellIntegration::Automatic, "shell.mode.automatic"),
    (ShellIntegration::Manual, "shell.mode.manual"),
];

/// "Shell integration" section: default mode, finish notifications and
/// the manual setup lines.
pub(super) fn shell_integration_section(m: &Entity<SettingsModel>) -> Section {
    let m = m.clone();
    Section::new()
        .title("settings.group.shell_integration")
        .desc("settings.shell_integration_hint")
        .row(
            Row::new(
                "shell-integration",
                IconName::SquareTerminal,
                "settings.shell_integration",
                choice(
                    SHELL_INTEGRATIONS,
                    |s| s.shell_integration,
                    |s, v| s.shell_integration = v,
                ),
            )
            .desc("settings.shell_integration_desc")
            .field(field!(shell_integration)),
        )
        .row(
            Row::new(
                "suggest-corrections",
                IconName::Undo2,
                "settings.suggest_corrections",
                Control::Switch(|s| s.suggest_corrections, |s, v| s.suggest_corrections = v),
            )
            .desc("settings.suggest_corrections_desc")
            .field(field!(suggest_corrections)),
        )
        .row(
            Row::new(
                "command-notify",
                IconName::Bell,
                "settings.command_notify_secs",
                Control::Number {
                    range: (0., 86_400., 5.),
                    get: |s| f64::from(s.command_notify_secs),
                    set: |s, v| s.command_notify_secs = v as u32,
                },
            )
            .desc("settings.command_notify_secs_desc")
            .field(field!(command_notify_secs)),
        )
        .row(
            Row::new(
                "command-in-system",
                IconName::Bell,
                "settings.command_in_system_notifications",
                Control::Switch(
                    |s| s.command_in_system_notifications,
                    |s, v| s.command_in_system_notifications = v,
                ),
            )
            .desc("settings.command_in_system_notifications_desc")
            .field(field!(command_in_system_notifications)),
        )
        .row(
            Row::new(
                "shell-help",
                IconName::Info,
                "settings.shell_integration_lines",
                parts::button(
                    "shell-help",
                    "settings.shell_integration_lines_button",
                    move |window, cx| {
                        let font = m.read(cx).settings(cx).font_family.clone();
                        crate::ui::shell_help::open(font.into(), window, cx)
                    },
                ),
            )
            .desc("settings.shell_integration_lines_desc"),
        )
}

/// "Session log" section.
pub(super) fn log_section(cx: &App) -> Section {
    let default_folder = crate::platform::config_dir().join("logs");
    let mut folder = Row::new(
        "log-folder",
        IconName::FolderOpen,
        "log.settings.folder",
        Control::Text(|s| s.log_folder.clone(), |s, v| s.log_folder = v),
    )
    .field(field!(log_folder));
    folder.description = Some(
        t!(
            "log.settings.folder_desc",
            path = default_folder.display().to_string()
        )
        .to_string(),
    );
    let mut default = Row::new(
        "log-sessions",
        RiftIcon::ScrollText,
        "log.settings.default",
        Control::Switch(|s| s.log_sessions, |s, v| s.log_sessions = v),
    )
    .desc("log.settings.default_desc")
    .field(field!(log_sessions));
    default.note = Some((t!("log.settings.warning").to_string(), cx.theme().warning));
    Section::new()
        .title("log.settings.title")
        .row(default)
        .row(folder)
        .row(
            Row::new(
                "log-format",
                RiftIcon::Type,
                "log.settings.format",
                choice(LOG_FORMATS, |s| s.log_format, |s, v| s.log_format = v),
            )
            .desc("log.settings.format_desc")
            .field(field!(log_format)),
        )
}

/// Changes the highlighting rules and saves them.
fn edit_rules(m: &Entity<SettingsModel>, cx: &mut App, f: impl FnOnce(&mut Vec<HighlightRule>)) {
    m.update(cx, |m, cx| m.edit(|s| f(&mut s.highlight_rules), cx));
}

/// "Highlighting" sections: the switch, the rule list and "Add rule".
pub(super) fn highlight_sections(m: &Entity<SettingsModel>) -> Vec<Section> {
    let list = m.clone();
    let add = m.clone();
    vec![
        Section::new().title("highlight.title").row(
            Row::new(
                "highlight-enabled",
                IconName::Palette,
                "highlight.enabled",
                Control::Switch(|s| s.highlight_enabled, |s, v| s.highlight_enabled = v),
            )
            .desc("highlight.enabled_desc")
            .field(field!(highlight_enabled)),
        ),
        Section::new()
            .title("highlight.rules")
            .desc("highlight.rules_desc")
            .list(move |_, cx| rule_list(&list, cx)),
        Section::new().row(Row::new(
            "highlight-add",
            IconName::Plus,
            "highlight.add",
            parts::button(
                "highlight-add",
                "highlight.add_button",
                move |window, cx| {
                    let m = add.clone();
                    rule_dialog(window, cx, HighlightRule::default(), true, move |r, cx| {
                        edit_rules(&m, cx, |l| l.push(r))
                    });
                },
            ),
        )),
    ]
}

/// The rule list resets with the page.
pub(super) fn highlight_extra() -> Field {
    Field {
        changed: |s, d| s.highlight_rules != d.highlight_rules,
        reset: |s, d| s.highlight_rules = d.highlight_rules.clone(),
    }
}

/// Short flags of a rule ("case-sensitive, whole word, regex").
fn flags(r: &HighlightRule) -> String {
    let mut parts = Vec::new();
    if r.case_sensitive {
        parts.push(t!("highlight.case_sensitive").to_string());
    }
    if r.whole_word {
        parts.push(t!("highlight.whole_word").to_string());
    }
    if r.regex {
        parts.push(t!("highlight.regex").to_string());
    }
    parts.join(", ")
}

/// One card row per rule. Rules have no id, so the actions address them by
/// position; the list is drawn again after every change.
fn rule_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let list = m.read(cx).settings(cx).highlight_rules.clone();
    if list.is_empty() {
        return parts::empty_list("highlight.no_rules", cx).into_any_element();
    }
    let surf = style::surfaces(cx);
    let len = list.len();
    style::card(&surf)
        .w_full()
        .children(list.into_iter().enumerate().map(|(ix, rule)| {
            div()
                .h_flex()
                .flex_wrap()
                .min_h(px(52.))
                .gap_x_2()
                .gap_y_1()
                .px_4()
                .py_2()
                .when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
                .child(rule_summary(&rule, cx))
                .child(rule_actions(m, ix, len, rule))
        }))
        .into_any_element()
}

/// `text` as a rule of this color paints it, on the terminal background.
fn sample(text: String, color: HlColor, cx: &App) -> Div {
    div()
        .truncate()
        .px_2()
        .py_0p5()
        .rounded(px(4.))
        .bg(terminal_bg(cx))
        .font_family(cx.theme().mono_font_family.clone())
        .text_sm()
        .text_color(shade(color, cx))
        .child(text)
}

/// Left side of a list entry: sample, color name, flags and whether the rule
/// is broken (a regex from the config file that does not compile).
fn rule_summary(rule: &HighlightRule, cx: &App) -> Div {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    div()
        .h_flex()
        .flex_1()
        .min_w(px(160.))
        .gap_3()
        // A fixed column, so the details line up in every row.
        .child(
            sample(rule.text.clone(), rule.color, cx)
                .flex_none()
                .w(px(180.)),
        )
        .child(
            div()
                .v_flex()
                .min_w_0()
                .child(parts::small_text(color_label(rule.color), muted))
                .child(parts::small_text(flags(rule), muted).truncate())
                .when(highlight::compile(rule).is_err(), |d| {
                    d.child(parts::small_text(
                        t!("highlight.broken").to_string(),
                        theme.danger,
                    ))
                }),
        )
}

/// Right side of entry `ix` of `len`: on/off, up, down, edit and delete.
fn rule_actions(m: &Entity<SettingsModel>, ix: usize, len: usize, rule: HighlightRule) -> Div {
    let name = rule.text.clone();
    let edit_label = format!("{} {name}", t!("highlight.edit"));
    let delete_label = format!("{} {name}", t!("common.delete"));
    let (m_on, m_move, m_edit, m_delete) = (m.clone(), m.clone(), m.clone(), m.clone());
    div()
        .h_flex()
        .gap_2()
        .child(
            Switch::new(("highlight-on", ix))
                .checked(rule.enabled)
                .accessibility_label(format!("{} {name}", t!("highlight.rule_on")))
                .on_click(move |v: &bool, _, cx| {
                    let v = *v;
                    edit_rules(&m_on, cx, |l| {
                        if let Some(r) = l.get_mut(ix) {
                            r.enabled = v;
                        }
                    })
                }),
        )
        .children(parts::move_buttons(
            ["highlight-up", "highlight-down"],
            ix,
            len,
            &name,
            false,
            move |step, cx| {
                edit_rules(&m_move, cx, |l| {
                    if let Some(to) = ix.checked_add_signed(step).filter(|to| *to < l.len()) {
                        l.swap(ix, to);
                    }
                })
            },
        ))
        .child(
            parts::icon_button(("highlight-edit", ix), RiftIcon::Pencil, edit_label).on_click(
                move |_: &ClickEvent, window, cx| {
                    let m = m_edit.clone();
                    rule_dialog(window, cx, rule.clone(), false, move |r, cx| {
                        edit_rules(&m, cx, |l| {
                            if let Some(old) = l.get_mut(ix) {
                                *old = r;
                            }
                        })
                    });
                },
            ),
        )
        .child(
            parts::icon_button(("highlight-delete", ix), IconName::Delete, delete_label).on_click(
                move |_: &ClickEvent, window, cx| {
                    let m = m_delete.clone();
                    dialogs::confirm(
                        window,
                        cx,
                        t!("highlight.delete_title").to_string(),
                        t!("highlight.delete_body", name = name).to_string(),
                        t!("common.delete").to_string(),
                        move |_, cx| {
                            edit_rules(&m, cx, |l| {
                                if ix < l.len() {
                                    l.remove(ix);
                                }
                            })
                        },
                    );
                },
            ),
        )
}

/// Translated reason a rule cannot be saved.
fn rule_error(e: &RuleError) -> String {
    match e {
        RuleError::Empty => t!("highlight.error_empty").to_string(),
        RuleError::TooLong => t!("highlight.error_too_long", max = MAX_PATTERN).to_string(),
        RuleError::Invalid(detail) => {
            // The regex crate's message spans several lines; the last one
            // says what is wrong.
            let last = detail.lines().last().unwrap_or_default().trim();
            t!("highlight.error_regex", detail = last).to_string()
        }
    }
}

/// The rule being edited. Color and checkboxes change it at once; the text is
/// read from its field on OK.
type Draft = Rc<RefCell<HighlightRule>>;

/// Dialog for a new (`new`) or existing rule; `on_ok` gets the edited rule.
fn rule_dialog(
    window: &mut Window,
    cx: &mut App,
    rule: HighlightRule,
    new: bool,
    on_ok: impl Fn(HighlightRule, &mut App) + 'static,
) {
    let text = cx.new(|cx| InputState::new(window, cx).default_value(rule.text.clone()));
    let draft: Draft = Rc::new(RefCell::new(rule));
    let error: Rc<RefCell<Option<String>>> = Rc::default();
    let submit: Submit = {
        let (text, draft, error) = (text.clone(), draft.clone(), error.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let mut r = draft.borrow().clone();
            r.text = text.read(cx).value().to_string();
            if !r.regex {
                r.text = r.text.trim().to_string();
            }
            match highlight::compile(&r) {
                Ok(_) => {
                    on_ok(r, cx);
                    window.close_dialog(cx);
                }
                Err(e) => {
                    *error.borrow_mut() = Some(rule_error(&e));
                    window.refresh();
                }
            }
        })
    };
    parts::submit_on_enter(&[&text], &submit, window, cx);
    let heading = if new {
        t!("highlight.add")
    } else {
        t!("highlight.edit")
    }
    .to_string();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            text.update(cx, |s, cx| s.focus(window, cx));
        }
        let current = draft.borrow().clone();
        let check = |id: &'static str, key: &str, on: bool, set: fn(&mut HighlightRule, bool)| {
            let draft = draft.clone();
            Checkbox::new(id)
                .label(t!(key).to_string())
                .checked(on)
                .on_click(move |v: &bool, window, _| {
                    set(&mut draft.borrow_mut(), *v);
                    window.refresh();
                })
        };
        let theme = cx.theme();
        let mut sample_text = text.read(cx).value().to_string();
        if sample_text.is_empty() {
            sample_text = t!("highlight.sample").to_string();
        }
        dialog
            .title(heading.clone())
            .w(px(480.))
            .bg(theme.popover)
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .child(parts::labelled_input("highlight.field_text", &text))
                    .child(
                        div()
                            .h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .text_sm()
                                    .child(t!("highlight.field_color").to_string()),
                            )
                            .child(color_button(&draft))
                            .child(sample(sample_text, current.color, cx).flex_1().min_w_0()),
                    )
                    .child(
                        div()
                            .v_flex()
                            .gap_2()
                            .child(check(
                                "highlight-case",
                                "highlight.case_sensitive",
                                current.case_sensitive,
                                |r, v| r.case_sensitive = v,
                            ))
                            .child(check(
                                "highlight-word",
                                "highlight.whole_word",
                                current.whole_word,
                                |r, v| r.whole_word = v,
                            ))
                            .child(check(
                                "highlight-regex",
                                "highlight.regex",
                                current.regex,
                                |r, v| r.regex = v,
                            )),
                    )
                    .child(parts::small_text(
                        t!("highlight.regex_hint", max = MAX_PATTERN).to_string(),
                        theme.muted_foreground,
                    ))
                    .when_some(error.borrow().clone(), |d, e| {
                        d.child(parts::small_text(e, theme.danger))
                    }),
            )
            .footer(parts::dialog_footer(
                "highlight-cancel",
                "highlight-ok",
                &submit,
            ))
    });
}

/// Dropdown for the color of the draft.
fn color_button(draft: &Draft) -> impl IntoElement + use<> {
    let picked = draft.borrow().color;
    let name = color_label(picked);
    let draft = draft.clone();
    Button::new("highlight-color")
        .outline()
        .small()
        .min_w(px(140.))
        .justify_between()
        .label(name.clone())
        .dropdown_caret(true)
        .accessibility_label(format!("{}: {name}", t!("highlight.field_color")))
        .dropdown_menu_with_anchor(gpui::Anchor::TopLeft, move |menu, _, _| {
            COLORS.iter().fold(menu, |menu, (c, key)| {
                let (draft, c) = (draft.clone(), *c);
                menu.item(
                    MenuItem::new(t!(*key).to_string())
                        .checked(c == picked)
                        .on_click(move |window, _| {
                            draft.borrow_mut().color = c;
                            window.refresh();
                        }),
                )
            })
        })
}
