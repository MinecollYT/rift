//! "Set up shell integration" dialog: the lines for `.bashrc`, `.zshrc`,
//! `config.fish` and the PowerShell profile, each with a copy button (manual
//! mode, or for servers where Rift should not type anything).

use gpui::{
    App, ClickEvent, ClipboardItem, InteractiveElement as _, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_component::button::Button;
use gpui_component::scroll::{Scrollbar, ScrollbarMode};
use gpui_component::{ActiveTheme as _, IconName, Sizable as _, StyledExt as _, WindowExt as _};
use rust_i18n::t;

use crate::shell_integration::{POWERSHELL, Shell};

/// One shell's block: name, where it goes, the code and a copy button.
fn block(
    key: &'static str,
    title: String,
    file: String,
    code: &'static str,
    mono: SharedString,
    scroll: &ScrollHandle,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .v_flex()
        .gap_1()
        .child(
            div()
                .h_flex()
                .gap_2()
                .child(div().text_sm().font_semibold().child(title))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(file),
                )
                .child(
                    Button::new(key)
                        .small()
                        .outline()
                        .icon(IconName::Copy)
                        .label(t!("shell.help.copy").to_string())
                        .on_click(move |_: &ClickEvent, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()))
                        }),
                ),
        )
        .child(
            // Code never wraps mid-token: long lines scroll sideways, and a
            // scrollbar that stays visible says so.
            div()
                .relative()
                .rounded(px(4.))
                .bg(theme.muted)
                .child(
                    div()
                        .id(SharedString::from(format!("{key}-code")))
                        .track_scroll(scroll)
                        .overflow_x_scroll()
                        // A row whose child does not shrink: the content is
                        // as wide as its longest line, so it can scroll.
                        .flex()
                        .p_2()
                        .pb_4()
                        .font_family(mono)
                        .text_xs()
                        .child(
                            div().v_flex().flex_shrink_0().min_w_full().children(
                                code.lines()
                                    .map(|l| div().whitespace_nowrap().child(l.to_string())),
                            ),
                        ),
                )
                .child(
                    div().absolute().inset_0().child(
                        Scrollbar::horizontal(scroll)
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
                ),
        )
}

/// Opens the dialog over `window`.
pub fn open(mono: SharedString, window: &mut Window, cx: &mut App) {
    let scroll = gpui::ScrollHandle::new();
    let code_scroll: [ScrollHandle; 4] = Default::default();
    window.open_dialog(cx, move |dialog, window, cx| {
        let muted = cx.theme().muted_foreground;
        // Title and padding stay on screen in small windows.
        let max_h = (window.viewport_size().height - px(160.)).clamp(px(160.), px(560.));
        let mut body = div().v_flex().gap_4().child(
            div()
                .text_sm()
                .text_color(muted)
                .child(t!("shell.help.intro").to_string()),
        );
        for (i, (key, shell)) in [
            ("copy-bash", Shell::Bash),
            ("copy-zsh", Shell::Zsh),
            ("copy-fish", Shell::Fish),
        ]
        .into_iter()
        .enumerate()
        {
            body = body.child(block(
                key,
                shell.name().to_string(),
                t!("shell.help.add_to", file = shell.rc_file()).to_string(),
                shell.snippet(),
                mono.clone(),
                &code_scroll[i],
                cx,
            ));
        }
        body = body
            .child(block(
                "copy-pwsh",
                "PowerShell".to_string(),
                t!("shell.help.add_to", file = "$PROFILE").to_string(),
                POWERSHELL,
                mono.clone(),
                &code_scroll[3],
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(t!("shell.help.cmd_unsupported").to_string()),
            );
        dialog
            .title(t!("shell.help.title").to_string())
            .w(px(720.))
            .bg(cx.theme().popover)
            .child(crate::ui::dialogs::scroll_body(
                "shell-help-body",
                &scroll,
                max_h,
                body,
                cx,
            ))
    });
}
