//! Draws the correction of a failed command next to the cursor: the command
//! with the changed words in colour and a "Tab" key cap behind it. Tab or a
//! click types it at the prompt, Esc hides it, and any other input does too.
//!
//! When it shows is decided in `crate::term::correction`. This part looks the
//! correction up in the background, asks the terminal for the prompt and draws.

use std::ops::Range;
use std::time::Instant;

use gpui::{
    AnyElement, AppContext as _, Context, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement as _, MouseButton, MouseDownEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledText, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{ActiveTheme as _, Icon, IconName, StyledExt as _};
use rust_i18n::t;

use super::{PAD_X, PAD_Y, TerminalView};
use crate::local::ShellId;
use crate::term::blocks::{Finished, OpenPrompt};
use crate::term::correction::{changed, place};
use crate::term::fix::{self, Failed, Shell};
use crate::term::history;
use crate::ui::{menu, style};

/// Rows of output read for a correction. Errors are at the end.
const OUTPUT_ROWS: i32 = 400;
/// Characters per line in the tooltip with the whole command.
const TIP_WIDTH: usize = 80;
/// Distance from the cursor.
const GAP: f32 = 10.;
/// Width around the text: borders and padding, and the same for the key cap.
const FRAME: f32 = 34.;
/// Width of the warning icon with its distance.
const WARNING: f32 = 20.;
/// Average width of a letter in the key cap.
const CAP_LETTER: f32 = 7.;
/// Contrast of the text with its background (WCAG AA), and of the border.
const TEXT_CONTRAST: f32 = 4.5;
const BORDER_CONTRAST: f32 = 3.;

/// `text` in lines of at most [`TIP_WIDTH`] characters.
fn wrapped(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars
        .chunks(TIP_WIDTH)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The start of `command` that fits into `cells`, with an ellipsis if that is not
/// all of it, and `mark` cut the same way.
fn fitted(command: &str, mark: Range<usize>, cells: usize) -> (String, Range<usize>) {
    if cells >= command.chars().count() {
        return (command.to_string(), mark);
    }
    // One cell is for the ellipsis.
    let cut = command.char_indices().nth(cells - 1);
    let end = cut.map_or(command.len(), |(i, _)| i);
    let shown = format!("{}\u{2026}", &command[..end]);
    (shown, mark.start.min(end)..mark.end.min(end))
}

/// The tooltip has what does not fit: the warning, the whole command if it is
/// `cut`, and what the keys do. `tab` is the label of the Tab key.
fn tooltip(fix: &fix::Fix, cut: bool, tab: &str) -> String {
    let mut tip = Vec::new();
    if fix.risky {
        tip.push(t!("shell.fix.risky").to_string());
    }
    if cut {
        tip.push(wrapped(&fix.command));
    }
    let esc = menu::binding_label("escape");
    tip.push(t!("shell.fix.keys", tab = tab, esc = esc).to_string());
    tip.join("\n")
}

impl TerminalView {
    /// A command finished. If it failed, its correction is looked up in the
    /// background; the rules read kilobytes of output, which is no work for the
    /// UI thread.
    pub(super) fn correct(&mut self, f: &Finished, cx: &mut Context<Self>) {
        if !self.shell.correction.finished(f) {
            return;
        }
        let output = {
            let mut t = self.term.ui();
            let span = t.spans().into_iter().find(|s| s.id == f.id);
            match span.and_then(|s| s.output) {
                Some((from, to)) => t.rows_text(from.max(to - OUTPUT_ROWS), to),
                None => String::new(),
            }
        };
        let shell = match self.local.as_ref().map(|l| &l.id) {
            Some(ShellId::Pwsh | ShellId::PowerShell | ShellId::Cmd) => Shell::Windows,
            // Linux, or a profile that can be anything.
            _ => Shell::Unknown,
        };
        let (id, command, exit) = (f.id, f.command.clone(), f.exit);
        let key = self.history_key();
        let search = cx.background_spawn(async move {
            let worked = history::worked(&key);
            let worked: Vec<&str> = worked.iter().map(String::as_str).collect();
            fix::suggest(&Failed {
                command: &command,
                exit,
                output: &output,
                history: &worked,
                shell,
            })
            .into_iter()
            .next()
        });
        // Kept in the view, so it ends with it. A newer one replaces it.
        self.shell.correction_task = Some(cx.spawn(async move |this, cx| {
            let fix = search.await;
            this.update(cx, |v, cx| {
                v.shell.correction.found(id, fix);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The shell's open prompt, if the view is at it. Scrolled back nobody sees
    /// the correction, so no key may take it.
    fn prompt_in_view(&self) -> Option<OpenPrompt> {
        let mut t = self.term.ui();
        (t.display_offset() == 0).then(|| t.open_prompt()).flatten()
    }

    /// Tab: types the visible correction. False when Tab is the shell's.
    pub(super) fn correction_tab(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.shell.correction.is_ready() {
            return false;
        }
        let prompt = self.prompt_in_view();
        let bracketed = self.term.ui().bracketed_paste();
        let typed = self
            .shell
            .correction
            .tab(prompt.as_ref(), bracketed, Instant::now());
        self.type_correction(typed, cx)
    }

    /// Esc: hides the visible correction. False when Esc is the shell's.
    pub(super) fn correction_esc(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.shell.correction.is_ready() {
            return false;
        }
        let prompt = self.prompt_in_view();
        let hidden = self.shell.correction.esc(prompt.as_ref(), Instant::now());
        if hidden {
            cx.notify();
        }
        hidden
    }

    /// A click on the correction.
    fn correction_click(&mut self, cx: &mut Context<Self>) {
        let prompt = self.prompt_in_view();
        let bracketed = self.term.ui().bracketed_paste();
        let typed = self
            .shell
            .correction
            .accept(prompt.as_ref(), bracketed, Instant::now());
        self.type_correction(typed, cx);
    }

    /// Types an accepted correction. False when there was none after all.
    fn type_correction(&mut self, bytes: Option<Vec<u8>>, cx: &mut Context<Self>) -> bool {
        match bytes {
            Some(bytes) => {
                self.send(bytes, cx);
                true
            }
            None => false,
        }
    }

    /// The correction beside the cursor, one grid row high.
    pub(super) fn render_correction(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.connected() || !self.shell.correction.is_ready() {
            return None;
        }
        let g = self.geometry.get()?;
        let prompt = self.prompt_in_view()?;
        // The failed command is the block right before the prompt.
        let old = self.shell.spans.iter().find(|s| s.id + 1 == prompt.id);
        let old = old.map(|s| s.command.clone()).unwrap_or_default();
        let fix = self
            .shell
            .correction
            .visible(Some(&prompt), Instant::now())?
            .clone();

        // How much of the command fits, and where.
        let cap = menu::binding_label("tab");
        let around =
            FRAME + cap.chars().count() as f32 * CAP_LETTER + if fix.risky { WARNING } else { 0. };
        // ponytail: counts a wide (CJK) character as one cell. Such a command
        // is clipped a little early; measure the text if that ever matters.
        let length = fix.command.chars().count();
        let at = place(
            (prompt.col, prompt.row),
            (g.cols, g.rows),
            length,
            px(around) / g.cell_w,
            px(GAP) / g.cell_w,
        )?;
        let (text, mark) = fitted(&fix.command, changed(&old, &fix.command), at.text);
        let tip = tooltip(&fix, at.text < length, &cap);

        let theme = cx.theme();
        let bg = Hsla {
            a: 1.,
            ..theme.popover
        };
        let accent = style::with_contrast(theme.primary, bg, TEXT_CONTRAST);
        let warning = style::with_contrast(theme.warning, bg, TEXT_CONTRAST);
        let muted = style::with_contrast(theme.muted_foreground, bg, TEXT_CONTRAST);
        let border = style::with_contrast(theme.border, bg, BORDER_CONTRAST);
        let marked = HighlightStyle {
            color: Some(accent),
            ..Default::default()
        };
        let marks = (!mark.is_empty()).then_some((mark, marked));
        Some(
            div()
                .id("correction")
                .absolute()
                .left(px(PAD_X) + g.cell_w * at.col)
                .top(px(PAD_Y) + g.line_h * at.row as f32)
                .h(g.line_h)
                .max_w(g.cell_w * g.cols as f32)
                .overflow_hidden()
                .h_flex()
                .gap_2()
                .pl(px(8.))
                .pr(px(4.))
                .rounded(px(5.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .whitespace_nowrap()
                .cursor_pointer()
                .when(fix.risky, |d| {
                    d.child(
                        Icon::new(IconName::TriangleAlert)
                            .size(px(12.))
                            .flex_none()
                            .text_color(warning),
                    )
                })
                .child(
                    div()
                        .font_family(self.look.font_family.clone())
                        .text_size(px(self.font_size))
                        .line_height(g.line_h - px(2.))
                        .text_color(theme.popover_foreground)
                        .child(StyledText::new(text).with_highlights(marks)),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(4.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(border)
                        .text_size(px((self.font_size * 0.75).max(9.)))
                        .line_height(g.line_h - px(8.))
                        .text_color(muted)
                        .child(cap),
                )
                .tooltip(menu::tip(tip))
                // Not a click into the grid below, which would select text.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus, cx);
                        this.correction_click(cx);
                    }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_commands_wrap_in_the_tooltip() {
        assert_eq!(wrapped("ls"), "ls");
        let text = wrapped(&"ä".repeat(TIP_WIDTH + 1));
        assert_eq!(text, format!("{}\nä", "ä".repeat(TIP_WIDTH)));
    }
}
