//! Shell integration in the terminal view: gutter marks, the sticky command
//! header, the hover badge, jumping between commands, copying a command or
//! its output, the history picker, finish notifications and the automatic
//! setup handshake (see `crate::shell_integration`).
//!
//! Command lines are treated as sensitive: they are shown, copied and kept
//! in memory for the picker, never logged.

use std::time::{Duration, Instant};

use alacritty_terminal::index::Line;
use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Styled as _, Task, Window, div, px,
};
use gpui_component::notification::{Notification, NotificationType};
use gpui_component::{ActiveTheme as _, StyledExt as _, WindowExt as _};
use rust_i18n::t;

use super::TerminalView;
use crate::model::{Settings, ShellIntegration};
use crate::shell_integration::{self, Probe, READY, Shell};
use crate::term::blocks::{Finished, Phase, Span};
use crate::term::history;
use crate::term::input as keys;

/// How long the output must be quiet before the setup line is typed.
const QUIET: Duration = Duration::from_millis(400);
/// Give up on the automatic setup after this long.
const SETUP_DEADLINE: Duration = Duration::from_secs(20);
/// Wait this long for the probe's report, then send one empty line (so the
/// probe never hangs) and set up nothing.
const READY_DEADLINE: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(120);

/// Shell integration state of one terminal view.
pub(super) struct ShellUi {
    /// Effective mode of this tab (connection choice over the global one).
    pub(super) mode: ShellIntegration,
    pub(super) notify_secs: u32,
    /// Command text also in Windows notifications.
    pub(super) command_in_system: bool,
    /// This tab in the command history.
    pub(super) session: u64,
    /// The user typed into the current session (no automatic setup then).
    pub(super) typed: bool,
    /// The probe line typed; its report is due.
    probe: Option<Probe>,
    /// Block under the mouse (hover badge).
    hovered: Option<u64>,
    /// Block under the last right click (context menu target).
    menu_block: Option<u64>,
    /// Blocks and view of the last frame.
    spans: Vec<Span>,
    view_top: Line,
    setup: Option<Task<()>>,
}

impl ShellUi {
    pub(super) fn new(settings: &Settings) -> Self {
        Self {
            mode: settings.shell_integration,
            notify_secs: settings.command_notify_secs,
            command_in_system: settings.command_in_system_notifications,
            session: history::new_session(),
            typed: false,
            probe: None,
            hovered: None,
            menu_block: None,
            spans: Vec::new(),
            view_top: Line(0),
            setup: None,
        }
    }
}

/// "3.2 s", "4 min 5 s", "1 h 3 min".
pub fn fmt_duration(d: Duration) -> String {
    fmt_duration_in(d, crate::i18n::decimal_sep() == ",")
}

/// [`fmt_duration`] with a decimal comma (German) or point.
fn fmt_duration_in(d: Duration, comma: bool) -> String {
    let secs = d.as_secs();
    if secs < 60 {
        let tenths = d.as_millis() / 100;
        let sep = if comma { ',' } else { '.' };
        format!("{}{sep}{} s", tenths / 10, tenths % 10)
    } else if secs < 3600 {
        format!("{} min {} s", secs / 60, secs % 60)
    } else {
        format!("{} h {} min", secs / 3600, (secs % 3600) / 60)
    }
}

/// The text a gutter tooltip / badge shows for a block.
fn status_text(s: &Span) -> String {
    let status = match (s.phase, s.exit) {
        (Phase::Running, _) => t!("shell.running").to_string(),
        (_, Some(code)) => t!("shell.exit", code = code).to_string(),
        _ => t!("shell.exit_unknown").to_string(),
    };
    match s.duration {
        Some(d) => format!("{status} \u{b7} {}", fmt_duration(d)),
        None => status,
    }
}

/// One-line, shortened command for headers and notifications.
fn short(command: &str, max: usize) -> String {
    let one = command.replace('\n', " \u{23ce} ");
    if one.chars().count() <= max {
        one
    } else {
        let mut s: String = one.chars().take(max.saturating_sub(1)).collect();
        s.push('\u{2026}');
        s
    }
}

/// The command for a notification title: shortened, and left out of a
/// Windows notification unless `show_in_system`.
fn title_command(command: &str, system: bool, show_in_system: bool) -> Option<String> {
    (!system || show_in_system).then(|| short(command, 60))
}

/// A gutter bar: view rows `from..=to` in `color`.
pub(super) type Bar = (usize, usize, Hsla);

impl TerminalView {
    /// Effective mode for a connection opened with `settings`.
    pub(super) fn resolve_shell_mode(&mut self, settings: &Settings) {
        self.shell.mode = match &self.target {
            Some(t) => t.conn.shell_integration.resolve(settings.shell_integration),
            None => ShellIntegration::Off,
        };
        self.shell.notify_secs = settings.command_notify_secs;
        self.shell.command_in_system = settings.command_in_system_notifications;
    }

    /// Key of this tab's connection in the command history.
    fn history_key(&self) -> String {
        match (&self.target, &self.local) {
            (Some(t), _) => history::connection_key(t.conn.id),
            (None, Some(l)) => history::local_key(&l.title),
            (None, None) => format!("tab:{}", self.title),
        }
    }

    /// Takes the blocks of this frame; returns the gutter bars.
    pub(super) fn shell_frame(&mut self, cx: &Context<Self>) -> Vec<Bar> {
        let (spans, top, rows) = {
            let mut t = self.term.ui();
            if t.alt_screen() || !t.integrated() {
                (Vec::new(), Line(0), 0)
            } else {
                (t.spans(), t.view_top(), usize::from(t.size().1))
            }
        };
        let theme = cx.theme();
        let bottom = top + rows as i32 - 1;
        let bars = spans
            .iter()
            .filter(|s| s.phase != Phase::Prompt && s.end >= top && s.top <= bottom)
            .map(|s| {
                let color = match (s.phase, s.exit) {
                    (Phase::Running, _) => theme.muted_foreground.opacity(0.6),
                    (_, Some(0)) => theme.success,
                    (_, Some(_)) => theme.danger,
                    _ => theme.muted_foreground.opacity(0.6),
                };
                let from = (s.top.max(top) - top).0 as usize;
                let to = (s.end.min(bottom) - top).0 as usize;
                (from, to, color)
            })
            .collect();
        self.shell.spans = spans;
        self.shell.view_top = top;
        bars
    }

    /// Block whose rows hold grid line `line`.
    fn span_at(&self, line: Line) -> Option<&Span> {
        self.shell
            .spans
            .iter()
            .find(|s| s.phase != Phase::Prompt && s.top <= line && line <= s.end)
    }

    /// Grid line under a window position.
    fn line_at(&self, pos: gpui::Point<gpui::Pixels>) -> Option<Line> {
        let g = self.geometry.get()?;
        let (_, row, _) = g.cell_at(pos);
        Some(self.shell.view_top + row as i32)
    }

    pub(super) fn shell_hover(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let id = self
            .line_at(ev.position)
            .and_then(|l| self.span_at(l))
            .map(|s| s.id);
        if id != self.shell.hovered {
            self.shell.hovered = id;
            cx.notify();
        }
    }

    /// A click in the gutter left of the grid selects the block's output
    /// (or the whole block when it has none). True when handled.
    pub(super) fn gutter_click(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(g) = self.geometry.get() else {
            return false;
        };
        if ev.position.x >= g.origin.x {
            return false;
        }
        let Some(s) = self
            .line_at(ev.position)
            .and_then(|l| self.span_at(l))
            .cloned()
        else {
            return false;
        };
        let (from, to) = s.output.unwrap_or((s.top, s.end));
        self.term.ui().select_rows(from, to);
        cx.notify();
        true
    }

    /// Remembers the block under a right click for the context menu.
    pub(super) fn shell_menu_target(&mut self, ev: &MouseDownEvent) {
        self.shell.menu_block = self
            .line_at(ev.position)
            .and_then(|l| self.span_at(l))
            .map(|s| s.id);
    }

    /// The block an action applies to: the right-clicked one, the one the
    /// selection starts in, else the last finished one.
    fn target_span(&mut self) -> Option<Span> {
        let spans = self.term.ui().spans();
        if let Some(id) = self.shell.menu_block.take()
            && let Some(s) = spans.iter().find(|s| s.id == id)
        {
            return Some(s.clone());
        }
        if let Some(line) = self.term.ui().selection_start()
            && let Some(s) = spans
                .iter()
                .find(|s| s.phase != Phase::Prompt && s.top <= line && line <= s.end)
        {
            return Some(s.clone());
        }
        spans.into_iter().rev().find(|s| s.phase == Phase::Done)
    }

    /// Ctrl+Up / Ctrl+Down: scroll the previous / next prompt to the top.
    /// Without blocks the key goes on to the shell.
    pub(super) fn jump_command(&mut self, up: bool, cx: &mut Context<Self>) {
        let mut t = self.term.ui();
        if t.alt_screen() || !t.integrated() {
            drop(t);
            cx.propagate();
            return;
        }
        let spans = t.spans();
        let top = t.view_top();
        let target = if up {
            spans.iter().rev().find(|s| s.top < top)
        } else {
            spans.iter().find(|s| s.top > top)
        };
        match target {
            Some(s) => t.scroll_line_to_top(s.top),
            None if !up => t.scroll_to_bottom(),
            None => {}
        }
        drop(t);
        cx.notify();
    }

    /// Scrolls block `id`'s prompt to the top (sticky header click).
    fn jump_to(&mut self, id: u64, cx: &mut Context<Self>) {
        let mut t = self.term.ui();
        if let Some(s) = t.spans().into_iter().find(|s| s.id == id) {
            t.scroll_line_to_top(s.top);
        }
        drop(t);
        cx.notify();
    }

    /// Copies the target block's output (`output`) or command line.
    pub(super) fn copy_block(&mut self, output: bool, cx: &mut Context<Self>) {
        let Some(s) = self.target_span() else {
            return;
        };
        let text = if output {
            match s.output {
                Some((a, b)) => self.term.ui().rows_text(a, b),
                None => String::new(),
            }
        } else {
            s.command.clone()
        };
        if !text.is_empty() {
            self.copy_text(text, cx);
        }
    }

    /// Opens the command history picker for this connection.
    pub(super) fn open_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        crate::ui::history_picker::open(
            &self.history_key(),
            self.shell.session,
            move |command, run, window, cx| {
                // Entries are checked when added; never type anything odd.
                if !history::is_safe(&command) {
                    return;
                }
                view.update(cx, |v, cx| {
                    window.focus(&v.focus, cx);
                    let bracketed = v.term.ui().bracketed_paste();
                    let mut bytes = keys::paste_bytes(&command, bracketed);
                    if run {
                        bytes.push(b'\r');
                    }
                    v.send(bytes, cx);
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// New output was parsed: finished commands, the probe's answer.
    pub(super) fn shell_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (finished, props) = {
            let mut t = self.term.ui();
            (t.take_finished(), t.take_properties())
        };
        if !finished.is_empty() {
            let key = self.history_key();
            for f in &finished {
                if f.record {
                    history::add(&key, self.shell.session, &f.command);
                }
                self.notify_finished(f, window, cx);
            }
        }
        for (key, value) in props {
            // Answered once per probe Rift typed itself, and only with its
            // token; a server printing the property gets nothing.
            if key != READY {
                continue;
            }
            let nonce = shell_integration::new_nonce();
            if let Some(reply) =
                shell_integration::reply_to_ready(&mut self.shell.probe, &value, &nonce)
            {
                self.term.ui().set_shell_nonce(nonce);
                self.session.write(reply.into_bytes());
            }
        }
    }

    /// Notification for a long command that finished out of sight.
    fn notify_finished(&self, f: &Finished, window: &mut Window, cx: &mut Context<Self>) {
        let secs = self.shell.notify_secs;
        let Some(d) = f.duration else {
            return;
        };
        if secs == 0 || d < Duration::from_secs(u64::from(secs)) || f.command.is_empty() {
            return;
        }
        let active = window.is_window_active();
        if active && self.focus.is_focused(window) {
            return;
        }
        let ok = f.exit == Some(0);
        let status = match f.exit {
            Some(code) => t!("shell.exit", code = code).to_string(),
            None => t!("shell.exit_unknown").to_string(),
        };
        let message = t!(
            "shell.notify.body",
            status = status,
            duration = fmt_duration(d),
            host = self.title.clone()
        )
        .to_string();
        let view = cx.entity().downgrade();
        // Out of the window it also goes to Windows (Action Center, other
        // apps): no command text there unless asked for, it may hold secrets.
        let title = match title_command(&f.command, !active, self.shell.command_in_system) {
            Some(cmd) => t!("shell.notify.title", command = cmd).to_string(),
            None => t!("shell.notify.title_plain").to_string(),
        };
        let mut n = Notification::new()
            .id1::<Self>(format!("cmd-{}-{}", self.shell.session, f.id))
            .title(title)
            .message(message)
            .with_type(if ok {
                NotificationType::Success
            } else {
                NotificationType::Warning
            })
            .on_click(move |_, _, cx| {
                if let Some(v) = view.upgrade() {
                    crate::ui::tab_window::focus_view(&v.into(), cx);
                }
            });
        // Out of the window: also a Windows notification.
        if !active {
            n = n.in_app_and_system();
        }
        window.push_notification(n, cx);
    }

    /// The command of the block whose output fills the top of the view,
    /// pinned above it. Click: scroll to that command.
    pub(super) fn render_sticky(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let top = self.shell.view_top;
        let s = self.shell.spans.iter().find(|s| {
            s.phase != Phase::Prompt
                && s.command_line < top
                && s.output.is_some_and(|(a, b)| a <= top && top < b)
        })?;
        let theme = cx.theme();
        let id = s.id;
        let color = match (s.phase, s.exit) {
            (Phase::Done, Some(0)) => theme.success,
            (Phase::Done, Some(_)) => theme.danger,
            _ => theme.muted_foreground,
        };
        // Exactly the view's top padding plus one grid row, so it hides
        // the first visible row completely and the next one is whole; opaque
        // so nothing of the hidden row shows through.
        let line_h = (px(self.font_size) * self.look.line_height).round();
        let bg = gpui::Hsla {
            a: 1.,
            ..theme.popover
        };
        Some(
            div()
                .id("sticky-command")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(6.) + line_h)
                .pt(px(2.))
                .h_flex()
                .gap_2()
                .px_2()
                .bg(bg)
                .border_b_1()
                .border_color(theme.border)
                .cursor_pointer()
                .font_family(self.look.font_family.clone())
                .text_xs()
                .child(
                    div()
                        .flex_none()
                        .w(px(3.))
                        .h(px(14.))
                        .rounded(px(1.))
                        .bg(color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.foreground)
                        .child(short(&s.command, 200)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(status_text(s)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.jump_to(id, cx);
                    }),
                )
                .into_any_element(),
        )
    }

    /// Exit code and duration of the hovered block, at the right of its
    /// command line.
    pub(super) fn render_hover_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.shell.hovered?;
        let s = self.shell.spans.iter().find(|s| s.id == id)?;
        let g = self.geometry.get()?;
        let row = (s.command_line - self.shell.view_top).0;
        if row < 0 || row as usize >= g.rows {
            return None;
        }
        let theme = cx.theme();
        // The grid sits below the view's top padding (`py_1p5`).
        let y = px(6.) + g.line_h * row as f32;
        Some(
            div()
                .absolute()
                .top(y)
                .right(px(10.))
                .px_1p5()
                .rounded(px(3.))
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(status_text(s))
                .into_any_element(),
        )
    }

    /// After login: automatic setup for bash, zsh and fish (see
    /// `crate::shell_integration`). SSH terminals only, never with a startup
    /// command, never after the user typed, never when the shell sends marks
    /// of its own.
    pub(super) fn start_shell_setup(&mut self, cx: &mut Context<Self>) {
        self.shell.setup = None;
        self.shell.typed = false;
        self.shell.probe = None;
        if self.shell.mode != ShellIntegration::Automatic || self.local.is_some() {
            return;
        }
        let Some(target) = &self.target else {
            return;
        };
        if !target.conn.protocol.is_ssh() || !target.conn.startup_command.trim().is_empty() {
            return;
        }
        // The login shell, on its own exec channel; nothing is typed yet.
        let mut rx = self.session.exec("echo $SHELL".to_string());
        self.shell.setup = Some(cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let shell = loop {
                cx.background_executor().timer(POLL).await;
                match rx.try_recv() {
                    Ok(Ok(out)) => break Shell::from_login(out.lines().next().unwrap_or("")),
                    Ok(Err(_)) | Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                        return;
                    }
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                        if started.elapsed() > SETUP_DEADLINE {
                            return;
                        }
                    }
                }
            };
            let Some(shell) = shell else {
                return;
            };
            // Wait for the prompt: output quiet for a moment.
            let mut last = None;
            let mut quiet_since = Instant::now();
            loop {
                cx.background_executor().timer(POLL).await;
                let Ok((generation, skip)) = this.update(cx, |v, _| {
                    let t = v.term.ui();
                    let skip = t.integrated() || t.alt_screen() || v.shell.typed || !v.connected();
                    (t.generation(), skip)
                }) else {
                    return;
                };
                if skip || started.elapsed() > SETUP_DEADLINE {
                    return;
                }
                if last != Some(generation) {
                    last = Some(generation);
                    quiet_since = Instant::now();
                } else if generation > 0 && quiet_since.elapsed() >= QUIET {
                    break;
                }
            }
            let sent = this.update(cx, |v, _| {
                let probe = Probe::fresh();
                let line = probe.line(shell);
                v.term.ui().arm_erase(Some((
                    line.trim_end().chars().count(),
                    probe.token().to_string(),
                )));
                v.shell.probe = Some(probe);
                // Raw keys, never a bracketed paste.
                v.session.write(line.as_bytes().to_vec());
            });
            if sent.is_err() {
                return;
            }
            cx.background_executor().timer(READY_DEADLINE).await;
            // No report in time: release the probe's `head` once, forget the
            // probe (a later report gets nothing) and keep the echo of
            // whatever ran.
            this.update(cx, |v, _| {
                if let Some(line) = shell_integration::reply_to_timeout(&mut v.shell.probe) {
                    v.session.write(line.as_bytes().to_vec());
                }
                v.term.ui().arm_erase(None);
            })
            .ok();
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_naturally() {
        assert_eq!(fmt_duration_in(Duration::from_millis(3240), false), "3.2 s");
        assert_eq!(fmt_duration_in(Duration::from_millis(3240), true), "3,2 s");
        assert_eq!(
            fmt_duration_in(Duration::from_secs(245), false),
            "4 min 5 s"
        );
        assert_eq!(
            fmt_duration_in(Duration::from_secs(3780), false),
            "1 h 3 min"
        );
        assert_eq!(short("a\nb", 10), "a \u{23ce} b");
        assert_eq!(short("abcdef", 4), "abc\u{2026}");
    }

    #[test]
    fn system_notifications_leave_out_the_command() {
        assert_eq!(title_command("mysql -pS3cret", true, false), None);
        assert_eq!(
            title_command("mysql -pS3cret", false, false).as_deref(),
            Some("mysql -pS3cret")
        );
        assert!(title_command("x", true, true).is_some());
    }
}
