//! Dev-only screenshot tour (cargo feature `audit-tour`, never shipped).
//!
//! Started when `RIFT_TOUR_OUT` names a folder: seeds a demo profile with
//! fake hosts (only if the profile is empty), then walks through the views
//! of the window and saves a PNG of the window after each step. Run it with
//! an isolated config (portable marker next to a copied exe) and an isolated
//! `USERPROFILE`; `scripts/audit-tour.ps1` does all of that.
//!
//! Optional: `RIFT_TOUR_ONLY` (comma separated step name prefixes) runs only
//! matching captures, `RIFT_TOUR_FIXTURES` names a folder with fake import
//! sources (written by the script). With `RIFT_TOUR_README` set it takes
//! the README screenshots instead (see `readme.rs`).

mod readme;

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::tools::ToolPage;
use gpui::{
    AsyncWindowContext, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, WeakEntity, point, px, size,
};
use uuid::Uuid;

use super::*;
use crate::local::{Args, ShellId};
use crate::model::{Credentials, Folder, Forward, ForwardKind, Login, Protocol, TagColor};

/// The tour is one long async function on the UI thread; this is its context.
type Cx = AsyncWindowContext;

/// Starts the tour if `RIFT_TOUR_OUT` is set.
pub(super) fn maybe_start(window: &mut Window, cx: &mut Context<RiftApp>) {
    let Some(out) = std::env::var_os("RIFT_TOUR_OUT").map(PathBuf::from) else {
        return;
    };
    let _ = std::fs::create_dir_all(&out);
    cx.spawn_in(window, async move |this, cx| {
        let t = Tour {
            this,
            out,
            only: std::env::var("RIFT_TOUR_ONLY")
                .ok()
                .map(|s| s.split(',').map(|p| p.trim().to_string()).collect())
                .unwrap_or_default(),
            fixtures: std::env::var_os("RIFT_TOUR_FIXTURES").map(PathBuf::from),
        };
        if std::env::var_os("RIFT_TOUR_README").is_some() {
            t.readme(cx).await;
        } else {
            t.run(cx).await;
        }
        let _ = cx.update(|_, cx| cx.quit());
    })
    .detach();
}

/// The running tour. Its methods are small steps (click, type, capture) and the
/// scenes built from them.
struct Tour {
    /// The main window's view.
    this: WeakEntity<RiftApp>,
    /// Folder for the PNG files.
    out: PathBuf,
    /// Name prefixes from `RIFT_TOUR_ONLY`; empty means everything.
    only: Vec<String>,
    /// Folder with the fake import sources, if given.
    fixtures: Option<PathBuf>,
}

/// Demo profile ids the steps refer to.
struct Ids {
    /// SSH with a jump host and forwards, cannot be reached.
    db: Uuid,
    /// SFTP over a jump host, cannot be reached.
    sftp: Uuid,
    /// Plain FTP, shows the warning about the missing encryption.
    ftp: Uuid,
    ftps: Uuid,
    /// RDP to a closed local port.
    rdp: Uuid,
    /// The local echo SSH server.
    echo: Uuid,
    /// SSH server whose host key differs from the known one.
    mismatch: Uuid,
    /// The local FTP server.
    local_ftp: Uuid,
    /// The echo server again, for a login that gets cancelled.
    cancel: Uuid,
}

/// Mouse events for `Window::dispatch_event`, at a position in logical pixels.
/// They only exist inside the app, the real pointer does not move.
fn mouse_move((x, y): (f32, f32), pressed_button: Option<MouseButton>) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: point(px(x), px(y)),
        pressed_button,
        modifiers: Modifiers::default(),
    })
}

fn mouse_down(button: MouseButton, (x, y): (f32, f32)) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button,
        position: point(px(x), px(y)),
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    })
}

fn mouse_up(button: MouseButton, (x, y): (f32, f32)) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button,
        position: point(px(x), px(y)),
        modifiers: Modifiers::default(),
        click_count: 1,
    })
}

impl Tour {
    /// Whether the capture `name` was asked for, see `RIFT_TOUR_ONLY`.
    fn wanted(&self, name: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|p| name.starts_with(p.as_str()))
    }

    /// Lets the app go on for `ms` milliseconds.
    async fn wait(&self, cx: &mut Cx, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    /// Runs `f` on the main view. `None` if the window is gone.
    fn app<R>(
        &self,
        cx: &mut Cx,
        f: impl FnOnce(&mut RiftApp, &mut Window, &mut Context<RiftApp>) -> R,
    ) -> Option<R> {
        self.this.update_in(cx, f).ok()
    }

    /// Runs `f` on the window without borrowing the main view, which event
    /// handlers may need for themselves. `None` if the window is gone.
    fn win<R>(&self, cx: &mut Cx, f: impl FnOnce(&mut Window, &mut App) -> R) -> Option<R> {
        cx.update(f).ok()
    }

    /// Waits for the frame to settle, then saves the window as `<name>.png`.
    async fn shot(&self, cx: &mut Cx, name: &str) {
        if !self.wanted(name) {
            return;
        }
        self.wait(cx, 700).await;
        let path = self.out.join(format!("{name}.png"));
        let r = self.win(cx, |window, _| {
            window.refresh();
            capture(platform::window_handle(window), &path)
        });
        match r {
            Some(Ok(())) => eprintln!("tour: {name}"),
            Some(Err(e)) => eprintln!("tour: {name} FAILED: {e:#}"),
            None => eprintln!("tour: {name} FAILED: window gone"),
        }
    }

    /// Closes dialogs, menus and popovers.
    async fn reset(&self, cx: &mut Cx) {
        self.win(cx, |window, cx| {
            super::super::menu::close(window, cx);
            window.close_all_dialogs(cx);
        });
        self.key(cx, "escape");
        self.wait(cx, 250).await;
    }

    /// Presses a key, written as in the keymap ("alt-enter").
    fn key(&self, cx: &mut Cx, k: &'static str) {
        let ks = Keystroke::parse(k).ok();
        self.win(cx, move |window, cx| {
            if let Some(ks) = ks {
                window.dispatch_keystroke(ks, cx);
            }
        });
    }

    /// Types `text` into the focused input, one keystroke per char.
    async fn type_text(&self, cx: &mut Cx, text: &str) {
        for c in text.chars() {
            let k = c.to_string();
            self.win(cx, move |window, cx| {
                let ks = Keystroke {
                    modifiers: Modifiers::default(),
                    key: k.to_lowercase(),
                    key_char: Some(k.clone()),
                };
                window.dispatch_keystroke(ks, cx);
            });
        }
        self.wait(cx, 200).await;
    }

    /// Clicks into a dialog input at `input`, types `text`, clicks `ok`.
    async fn fill(&self, cx: &mut Cx, input: (f32, f32), text: &str, ok: (f32, f32)) {
        self.click(cx, input.0, input.1, MouseButton::Left).await;
        self.type_text(cx, text).await;
        self.click(cx, ok.0, ok.1, MouseButton::Left).await;
    }

    /// A virtual key (`VK_RETURN` = 0x0D, `VK_ESCAPE` = 0x1B) through the
    /// window's message queue.
    async fn vk(&self, cx: &mut Cx, vk: u16) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};
        let hwnd = self
            .win(cx, |window, _| platform::window_handle(window))
            .unwrap_or(0);
        // SAFETY: posting messages to our own live window.
        unsafe {
            PostMessageW(hwnd as _, WM_KEYDOWN, vk as usize, 1);
            PostMessageW(hwnd as _, WM_KEYUP, vk as usize, 0xC000_0001u32 as isize);
        }
        self.wait(cx, 200).await;
    }

    /// Right click at `(x, y)`, capture, close the menu.
    async fn menu_at(&self, cx: &mut Cx, x: f32, y: f32, name: &str) {
        if !self.wanted(name) {
            return;
        }
        self.click(cx, x, y, MouseButton::Right).await;
        self.shot(cx, name).await;
        self.reset(cx).await;
    }

    /// Left click at `(x, y)` (a dropdown button), capture, close.
    async fn dropdown_at(&self, cx: &mut Cx, x: f32, y: f32, name: &str) {
        if !self.wanted(name) {
            return;
        }
        self.click(cx, x, y, MouseButton::Left).await;
        self.shot(cx, name).await;
        self.reset(cx).await;
    }

    /// Saves every other window of the app (torn-off tabs) as well.
    async fn shot_others(&self, cx: &mut Cx, name: &str) {
        self.wait(cx, 800).await;
        let out = self.out.clone();
        let name = name.to_string();
        self.win(cx, move |window, cx| {
            let me = window.window_handle();
            for (i, w) in cx.windows().into_iter().filter(|w| *w != me).enumerate() {
                let path = out.join(format!("{name}_{i}.png"));
                let r = w.update(cx, |_, win, _| capture(platform::window_handle(win), &path));
                eprintln!("tour: {name}_{i} {:?}", r.map(|r| r.is_ok()));
            }
        });
    }

    /// Drags from `from` to `to` with the left button and captures while
    /// hovering, then drops.
    async fn drag(&self, cx: &mut Cx, from: (f32, f32), to: (f32, f32), name: &str) {
        self.drag_to(cx, from, to).await;
        self.shot(cx, name).await;
        self.win(cx, |window, cx| {
            window.dispatch_event(mouse_up(MouseButton::Left, to), cx);
        });
        self.wait(cx, 300).await;
    }

    /// Like [`Self::drag`], but releases far away from `to` (over the tab
    /// area, where nothing takes the drop), so the capture shows the drop
    /// indicator without changing the demo profile.
    async fn drag_preview(&self, cx: &mut Cx, from: (f32, f32), to: (f32, f32), name: &str) {
        let away = (900., 600.);
        self.drag_to(cx, from, to).await;
        self.shot(cx, name).await;
        self.win(cx, |window, cx| {
            window.dispatch_event(mouse_move(away, Some(MouseButton::Left)), cx);
            window.dispatch_event(mouse_up(MouseButton::Left, away), cx);
        });
        self.wait(cx, 300).await;
    }

    /// Presses the left button at `from` and moves to `to` in ten steps,
    /// the button stays down.
    async fn drag_to(&self, cx: &mut Cx, from: (f32, f32), to: (f32, f32)) {
        self.hover(cx, from.0, from.1).await;
        self.win(cx, |window, cx| {
            window.dispatch_event(mouse_down(MouseButton::Left, from), cx);
        });
        for i in 1..=10 {
            let f = i as f32 / 10.;
            let p = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
            self.win(cx, |window, cx| {
                window.dispatch_event(mouse_move(p, Some(MouseButton::Left)), cx);
            });
            self.wait(cx, 40).await;
        }
    }

    /// A synthetic click at window position `(x, y)` (logical pixels).
    async fn click(&self, cx: &mut Cx, x: f32, y: f32, button: MouseButton) {
        self.win(cx, |window, cx| {
            window.dispatch_event(mouse_move((x, y), None), cx);
        });
        self.wait(cx, 80).await;
        self.win(cx, |window, cx| {
            window.dispatch_event(mouse_down(button, (x, y)), cx);
            window.dispatch_event(mouse_up(button, (x, y)), cx);
        });
        self.wait(cx, 150).await;
    }

    /// Moves the mouse to `(x, y)`.
    async fn hover(&self, cx: &mut Cx, x: f32, y: f32) {
        self.win(cx, |window, cx| {
            window.dispatch_event(mouse_move((x, y), None), cx);
        });
        self.wait(cx, 150).await;
    }

    /// Mouse wheel at the fraction `(fx, fy)` of the window; negative `dy`
    /// scrolls down.
    fn scroll(&self, cx: &mut Cx, fx: f32, fy: f32, dy: f32) {
        self.win(cx, |window, cx| {
            let c = window.viewport_size();
            window.dispatch_event(
                PlatformInput::Scroll(gpui::ScrollEvent {
                    position: point(c.width * fx, c.height * fy),
                    delta: gpui::ScrollDelta::Pixels(point(px(0.), px(dy))),
                    modifiers: Modifiers::default(),
                    touch_phase: gpui::TouchPhase::Moved,
                    source: Default::default(),
                }),
                cx,
            );
        });
    }

    /// Sets the size of the window in logical pixels.
    fn resize(&self, cx: &mut Cx, w: f32, h: f32) {
        self.win(cx, |window, _| window.resize(size(px(w), px(h))));
    }

    /// Opens a connection in a new tab, like a double-click in the sidebar.
    fn open_conn(&self, cx: &mut Cx, id: Uuid) {
        self.app(cx, |app, window, cx| {
            if let Some(t) = app.workspace.read(cx).target(id) {
                app.open(t, Place::Tab, window, cx);
            }
        });
    }

    /// Opens the editor for a connection.
    fn edit_conn(&self, cx: &mut Cx, id: Uuid) {
        self.app(cx, |app, window, cx| {
            if let Some(conn) = app.connection(id, cx) {
                app.open_editor(conn, false, None, Some(id), window, cx);
            }
        });
    }

    /// The window's settings page, while its tab is open.
    fn settings_view(app: &RiftApp) -> Option<Entity<SettingsView>> {
        app.settings.as_ref().and_then(WeakEntity::upgrade)
    }

    /// Opens the settings tab, or switches it, to `page`.
    fn show_settings(&self, cx: &mut Cx, page: SettingsPage) {
        self.app(cx, |app, window, cx| {
            app.open_settings(Some(page), window, cx);
            if let Some(v) = Self::settings_view(app) {
                v.update(cx, |v, cx| v.show_page(page, window, cx));
            }
        });
    }

    /// Closes all tabs.
    fn close_tabs(&self, cx: &mut Cx) {
        self.app(cx, |app, _, cx| {
            app.tabs.update(cx, |t, cx| {
                while !t.is_empty() {
                    t.close_active_tab(cx);
                }
            })
        });
    }

    /// The terminal in the focused pane.
    fn term(&self, cx: &mut Cx) -> Option<Entity<TerminalView>> {
        self.app(cx, |app, _, cx| app.focused_terminal(cx))
            .flatten()
    }

    /// Waits up to `secs` for the focused terminal to show a prompt.
    async fn wait_prompt(&self, cx: &mut Cx, secs: u64) -> bool {
        for _ in 0..secs * 5 {
            if let Some(t) = self.term(cx)
                && self.win(cx, |_, cx| t.read(cx).tour_has_prompt()) == Some(true)
            {
                return true;
            }
            self.wait(cx, 200).await;
        }
        false
    }

    /// Answers the prompt in the focused terminal; `None` cancels it.
    fn answer(&self, cx: &mut Cx, text: Option<&str>) {
        if let Some(t) = self.term(cx) {
            let text = text.map(str::to_string);
            self.win(cx, move |window, cx| {
                t.update(cx, |v, cx| v.tour_answer(text.as_deref(), window, cx))
            });
        }
    }

    /// Sends `bytes` to the focused terminal as if a macro had run.
    fn send(&self, cx: &mut Cx, bytes: &[u8]) {
        if let Some(t) = self.term(cx) {
            let b = bytes.to_vec();
            self.win(cx, move |_, cx| t.update(cx, |v, cx| v.send_macro(b, cx)));
        }
    }

    /// The whole tour. The scenes build on each other: each one leaves the
    /// window without dialogs, and most of them without tabs.
    async fn run(&self, cx: &mut Cx) {
        self.wait(cx, 1500).await;
        self.resize(cx, 1280., 820.);
        self.wait(cx, 400).await;
        let ids = self.app(cx, seed).unwrap();
        self.wait(cx, 2500).await;
        // Reachability dots: wait for the first pass to finish.
        for _ in 0..60 {
            let ready = self.app(cx, |app, _, cx| app.sidebar.read(cx).tour_reach_ready(cx));
            if ready != Some(false) {
                break;
            }
            self.wait(cx, 250).await;
        }

        self.main_window(cx).await;
        self.sidebar_drag(cx).await;
        self.settings_pages(cx).await;
        self.tools_pages(cx).await;
        self.palette_and_quick_connect(cx).await;
        self.connection_editors(cx, &ids).await;
        self.dialogs(cx, &ids).await;
        self.welcome(cx).await;
        self.sessions(cx, &ids).await;
        self.setup_hints(cx, &ids).await;
        self.corrections(cx, &ids).await;
        self.local_correction(cx).await;
        self.narrow_window(cx, &ids).await;
    }

    /// Main window, the menus of sidebar and tab bar, a tooltip and toasts.
    async fn main_window(&self, cx: &mut Cx) {
        self.shot(cx, "01_main_window").await;
        self.menu_at(cx, 130., 210., "02_menu_sidebar_connection")
            .await;
        self.menu_at(cx, 60., 165., "02_menu_sidebar_folder").await;
        self.dropdown_at(cx, 130., 54., "02_menu_profile_switcher")
            .await;
        self.dropdown_at(cx, 309., 54., "03_menu_new_tab_dropdown")
            .await;
        self.menu_at(cx, 343., 54., "03_menu_tools_button").await;
        self.hover(cx, 240., 209.).await;
        self.shot(cx, "04_tooltip_jump_warning").await;
        self.hover(cx, 600., 400.).await;
        // Update toast and a plain notification toast.
        self.app(cx, |app, window, cx| {
            window.push_notification(t!("import.done", count = 3).to_string(), cx);
            app.update_toast(
                super::UpdateToast::Offer(update::Release {
                    version: "9.9.9".into(),
                    installer_url: String::new(),
                    manifest_url: String::new(),
                    sig_url: String::new(),
                }),
                window,
                cx,
            );
        });
        self.shot(cx, "05_update_toast").await;
        self.app(cx, |app, window, cx| {
            app.update_toast(super::UpdateToast::Ready("9.9.10".into()), window, cx);
        });
        self.shot(cx, "05_update_ready_toast").await;
        self.app(cx, |_, window, cx| window.clear_notifications(cx));
        self.reset(cx).await;
    }

    /// Dragging in the sidebar. The previews are released outside, so nothing
    /// moves.
    async fn sidebar_drag(&self, cx: &mut Cx) {
        // Rows by name: Lab/ (165), broken-jump (210), files-sftp (254),
        // legacy-ftp (298). Insertion line above files-sftp, then the Lab
        // folder highlighted as the target.
        self.drag_preview(cx, (130., 298.), (130., 238.), "06_sidebar_drag_line")
            .await;
        self.drag_preview(
            cx,
            (130., 254.),
            (110., 168.),
            "06_sidebar_drag_into_folder",
        )
        .await;
        // A real drop (manual order starts, toast with Undo), then the
        // demo profile is put back as it was.
        if self.wanted("06_") {
            let before = self.app(cx, |app, _, cx| {
                crate::order::layout(&app.workspace.read(cx).profile)
            });
            self.drag(cx, (130., 298.), (130., 238.), "06_sidebar_drop_hover")
                .await;
            self.shot(cx, "06_sidebar_dropped_toast").await;
            if let Some(before) = before {
                self.app(cx, |app, _, cx| {
                    app.workspace.update(cx, |ws, cx| {
                        let _ = ws.edit_profile(|p| crate::order::restore(p, &before));
                        cx.notify();
                    });
                });
            }
            self.win(cx, |window, cx| window.clear_notifications(cx));
        }
        self.reset(cx).await;
    }

    /// Every settings page from top to bottom, plus the shortcut recorder and
    /// the editors of the identities page.
    async fn settings_pages(&self, cx: &mut Cx) {
        for (i, page) in SettingsPage::ALL.iter().enumerate() {
            let page = *page;
            self.show_settings(cx, page);
            let name = format!("10_settings_{:02}_{page:?}", i + 1).to_lowercase();
            self.shot(cx, &name).await;
            for s in 1..=3 {
                self.scroll(cx, 0.7, 0.6, -600.);
                self.shot(cx, &format!("{name}_scroll{s}")).await;
            }
            match page {
                // Through the views, not click positions: rows move with
                // the language and the window size.
                SettingsPage::Keyboard => {
                    self.scroll(cx, 0.7, 0.6, 5000.);
                    self.wait(cx, 300).await;
                    self.app(cx, |app, window, cx| {
                        let rec =
                            Self::settings_view(app).and_then(|v| v.read(cx).tour_first_recorder());
                        if let Some(rec) = rec {
                            rec.update(cx, |r, cx| r.tour_start(window, cx));
                        }
                    });
                    self.shot(cx, "11_shortcut_recorder").await;
                    self.vk(cx, 0x1B).await;
                }
                SettingsPage::Identities => {
                    let ident = self.app(cx, |app, _, cx| {
                        Self::settings_view(app).map(|v| v.read(cx).tour_identities())
                    });
                    if let Some(ident) = ident.flatten() {
                        // The key list loads in the background.
                        self.wait(cx, 1500).await;
                        let i = ident.clone();
                        self.win(cx, move |_, cx| {
                            let keys = i.read(cx).tour_keys();
                            keys.update(cx, |k, cx| k.tour_expand_first(cx));
                        });
                        self.scroll(cx, 0.7, 0.6, 5000.);
                        self.shot(cx, "12_keys_details_open").await;
                        self.win(cx, move |window, cx| {
                            ident.update(cx, |v, cx| v.tour_edit_first(window, cx))
                        });
                        self.shot(cx, "12_identity_editor").await;
                        self.reset(cx).await;
                    }
                }
                _ => {}
            }
        }
        // Opening a page again reuses the tab, so it is only closed at the end.
        self.close_tabs(cx);
    }

    /// Every tool, empty and with a result.
    async fn tools_pages(&self, cx: &mut Cx) {
        let tools = self.app(cx, |app, window, cx| app.open_tools(window, cx));
        if let Some(tools) = tools {
            for (name, page) in [
                ("20_tools_ports", ToolPage::Ports),
                ("21_tools_ping", ToolPage::Ping),
                ("22_tools_dns", ToolPage::Dns),
                ("23_tools_password", ToolPage::Password),
            ] {
                let t = tools.clone();
                self.win(cx, move |_, cx| t.update(cx, |t, cx| t.show_page(page, cx)));
                self.shot(cx, &format!("{name}_empty")).await;
                let t = tools.clone();
                self.win(cx, move |window, cx| {
                    t.update(cx, |t, cx| t.tour_run(page, window, cx))
                });
                self.wait(cx, 2500).await;
                self.shot(cx, &format!("{name}_result")).await;
            }
            let t = tools.clone();
            self.win(cx, move |_, cx| {
                t.update(cx, |t, cx| t.tour_passphrase(true, cx))
            });
            self.shot(cx, "24_tools_passphrase").await;
            self.win(cx, move |_, cx| {
                tools.update(cx, |t, cx| t.tour_passphrase(false, cx))
            });
        }
        self.close_tabs(cx);
    }

    /// Command palette, quick connect with history, `ssh://` confirmation.
    async fn palette_and_quick_connect(&self, cx: &mut Cx) {
        self.win(cx, |window, cx| {
            window.dispatch_action(Box::new(cmd::CommandPalette), cx)
        });
        self.shot(cx, "30_command_palette").await;
        self.click(cx, 640., 150., MouseButton::Left).await;
        self.type_text(cx, "set").await;
        self.shot(cx, "31_command_palette_filtered").await;
        self.reset(cx).await;
        self.win(cx, |window, cx| {
            window.dispatch_action(Box::new(cmd::QuickConnect), cx)
        });
        self.type_text(cx, "deploy@192.0.2.5:2200").await;
        self.shot(cx, "32_quick_connect").await;
        self.app(cx, |app, _, cx| {
            app.workspace.update(cx, |ws, _| {
                ws.config.quick_connect_history = vec![
                    "root@192.0.2.7".into(),
                    "admin@router.example.com:2222".into(),
                ];
            });
            app.quick.update(cx, |_, cx| cx.notify());
        });
        self.reset(cx).await;
        self.wait(cx, 300).await;
        // The history button right of the quick connect field (the sidebar
        // layout is the same in every language).
        self.click(cx, 239., 99., MouseButton::Left).await;
        self.shot(cx, "33_quick_connect_history").await;
        self.reset(cx).await;
        self.app(cx, |app, window, cx| {
            app.handle_link("ssh://deploy@192.0.2.5:2200", window, cx);
        });
        self.shot(cx, "34_ssh_link_confirm").await;
        self.reset(cx).await;
    }

    /// The connection editor for every protocol, a new one and its errors.
    async fn connection_editors(&self, cx: &mut Cx, ids: &Ids) {
        for (name, id) in [
            ("40_editor_ssh_jump_forwards", ids.db),
            ("41_editor_sftp", ids.sftp),
            ("42_editor_ftp", ids.ftp),
            ("43_editor_ftps", ids.ftps),
            ("44_editor_rdp", ids.rdp),
        ] {
            self.edit_conn(cx, id);
            self.shot(cx, name).await;
            for i in 1..=3 {
                self.scroll(cx, 0.5, 0.5, -420.);
                self.shot(cx, &format!("{name}_scroll{i}")).await;
            }
            self.reset(cx).await;
        }
        self.app(cx, |app, window, cx| app.new_connection(None, window, cx));
        self.shot(cx, "45_editor_new").await;
        // Protocol dropdown open, then validation errors after Save.
        self.click(cx, 845., 139., MouseButton::Left).await;
        self.shot(cx, "45_editor_protocol_dropdown").await;
        self.vk(cx, 0x1B).await;
        self.click(cx, 1021., 771., MouseButton::Left).await;
        self.shot(cx, "45_editor_validation").await;
        self.reset(cx).await;
    }

    /// The welcome page, folded and with all choices open.
    async fn welcome(&self, cx: &mut Cx) {
        self.app(cx, |app, window, cx| app.open_welcome(false, window, cx));
        self.shot(cx, "60_welcome_top").await;
        self.click(cx, 720., 583., MouseButton::Left).await;
        self.shot(cx, "61_welcome_customize").await;
        for i in 1..=5 {
            self.scroll(cx, 0.5, 0.5, -500.);
            self.shot(cx, &format!("61_welcome_customize_scroll{i}"))
                .await;
        }
        self.app(cx, |app, _, cx| {
            app.welcome = None;
            cx.notify();
        });
        self.wait(cx, 300).await;
    }

    /// The same views at 800 px and at the minimum window size.
    async fn narrow_window(&self, cx: &mut Cx, ids: &Ids) {
        self.close_tabs(cx);
        self.resize(cx, 800., 700.);
        self.wait(cx, 500).await;
        self.shot(cx, "90_narrow_main").await;
        self.app(cx, |app, window, cx| {
            app.open_settings(Some(SettingsPage::Connections), window, cx)
        });
        self.shot(cx, "91_narrow_settings").await;
        self.close_tabs(cx);
        self.app(cx, |app, window, cx| {
            app.open_settings(Some(SettingsPage::Identities), window, cx)
        });
        self.shot(cx, "91_narrow_settings_identities").await;
        self.close_tabs(cx);
        self.app(cx, |app, window, cx| app.open_tools(window, cx));
        self.shot(cx, "92_narrow_tools").await;
        self.close_tabs(cx);
        self.edit_conn(cx, ids.db);
        self.shot(cx, "93_narrow_editor").await;
        self.reset(cx).await;
        self.open_conn(cx, ids.local_ftp);
        self.wait(cx, 1200).await;
        self.answer_dialog_password(cx).await;
        self.wait(cx, 2000).await;
        self.shot(cx, "94_narrow_files").await;
        // Overflow menu of the file toolbar: at 800 px every tool still
        // fits, so at the minimum width.
        self.resize(cx, 640., 700.);
        self.wait(cx, 600).await;
        self.shot(cx, "95_narrow_files_min_width").await;
        self.dropdown_at(cx, 612., 91., "95_narrow_files_overflow_menu")
            .await;
        self.close_tabs(cx);
        self.resize(cx, 640., 520.);
        self.wait(cx, 500).await;
        self.shot(cx, "96_minimum_main").await;
        self.resize(cx, 1280., 820.);
        self.wait(cx, 500).await;
    }

    /// Clicks into the dialog input, types and clicks OK. The dialog is
    /// centered and sits a tenth of the viewport from the top, so the input
    /// is found at every window size.
    async fn answer_dialog_password(&self, cx: &mut Cx) {
        let (w, h) = self
            .win(cx, |window, _| {
                let s = window.viewport_size();
                (f32::from(s.width), f32::from(s.height))
            })
            .unwrap_or((1280., 820.));
        let top = h / 10.;
        self.fill(cx, (w / 2., top + 92.), "test", (w / 2. + 150., top + 140.))
            .await;
        self.wait(cx, 300).await;
    }

    /// All dialogs that need no session: imports, macros, profile sharing, keys
    /// and confirmations.
    async fn dialogs(&self, cx: &mut Cx, ids: &Ids) {
        // Import previews with fake data.
        if let Some(fx) = self.fixtures.clone() {
            let home = platform::home_dir();
            type MakePreview = Box<dyn FnOnce() -> io::Result<crate::import::Preview>>;
            let previews: Vec<(&str, MakePreview)> = vec![
                ("50_import_ssh_config", {
                    let (p, h) = (home.join(".ssh").join("config"), home.clone());
                    Box::new(move || crate::import::ssh_config(&p, &h))
                }),
                (
                    "51_import_putty",
                    Box::new(|| Ok(crate::import::putty(fake_putty()))),
                ),
                ("52_import_mobaxterm", {
                    let (p, h) = (fx.join("MobaXterm.ini"), home.clone());
                    Box::new(move || crate::import::mobaxterm_file(&p, &h))
                }),
                ("53_import_winscp", {
                    let p = fx.join("WinSCP.ini");
                    Box::new(move || {
                        let text = std::fs::read_to_string(&p)?;
                        Ok(crate::import::winscp(crate::import::winscp_ini(&text)))
                    })
                }),
                ("54_import_xpipe", {
                    let d = fx.join("xpipe");
                    Box::new(move || crate::import::xpipe(&d))
                }),
            ];
            for (name, read) in previews {
                match read() {
                    Ok(mut preview) => {
                        self.app(cx, |app, window, cx| {
                            crate::import::prepare(&mut preview, &app.workspace.read(cx).profile);
                            app.sidebar
                                .update(cx, |s, cx| s.show_import(preview, window, cx));
                        });
                        self.shot(cx, name).await;
                        self.reset(cx).await;
                    }
                    Err(e) => eprintln!("tour: {name} FAILED: {e}"),
                }
            }
        }

        // Macro editor and confirm dialog with a hidden character.
        self.app(cx, |app, window, cx| {
            let keymap = crate::keymap::effective(&app.workspace.read(cx).config.settings);
            let mac = Macro {
                name: "Restart nginx".into(),
                text: "sudo systemctl restart nginx\nsudo systemctl status nginx --no-pager".into(),
                shortcut: Some("ctrl-alt-1".into()),
                confirm: true,
                ..Default::default()
            };
            macros_ui::open_editor(window, cx, mac, false, keymap, Vec::new(), |_, _, _| {});
        });
        self.shot(cx, "55_macro_editor").await;
        self.reset(cx).await;
        self.app(cx, |app, window, cx| {
            let keymap = crate::keymap::effective(&app.workspace.read(cx).config.settings);
            macros_ui::open_editor(
                window,
                cx,
                Macro::default(),
                true,
                keymap,
                Vec::new(),
                |_, _, _| {},
            );
        });
        self.shot(cx, "55_macro_editor_new").await;
        self.reset(cx).await;
        self.win(cx, |window, cx| {
            macros_ui::confirm_run(
                window,
                cx,
                "Deploy".into(),
                vec![(
                    vec!["web-01".into(), "web-02".into()],
                    b"git pull\r./deploy.sh --prod\xe2\x80\x8b\r".to_vec(),
                )],
                |_, _| {},
            );
        });
        self.shot(cx, "56_macro_confirm_hidden_char").await;
        self.reset(cx).await;
        self.app(cx, |app, window, cx| app.run_macro_popup(window, cx));
        self.shot(cx, "57_macro_runner").await;
        self.reset(cx).await;

        // Profile export / import.
        let ws = self.app(cx, |app, _, _| app.workspace.clone());
        if let Some(ws) = ws {
            let w = ws.clone();
            self.win(cx, move |window, cx| {
                crate::ui::profile_share::export(w, "default".into(), window, cx)
            });
            self.shot(cx, "58_profile_export").await;
            self.reset(cx).await;
            let profile = self.win(cx, |_, cx| ws.read(cx).profile.clone()).unwrap();
            // The plain file holds a smaller profile than the encrypted
            // one, so the two previews differ.
            let mut small = profile.clone();
            small.connections.truncate(3);
            small.macros.clear();
            for (name, pass, src, file) in [
                ("58_profile_import_plain", None, &small, "lab-servers"),
                (
                    "58_profile_import_encrypted",
                    Some("pw"),
                    &profile,
                    "team-servers",
                ),
            ] {
                let Ok(bytes) = crate::share::export(src, pass, None) else {
                    continue;
                };
                let Ok(kind) = crate::share::kind(&bytes) else {
                    continue;
                };
                let w = ws.clone();
                self.win(cx, move |window, cx| {
                    crate::ui::profile_share::open(
                        w,
                        file.into(),
                        std::sync::Arc::new(bytes),
                        kind,
                        window,
                        cx,
                    )
                });
                self.shot(cx, name).await;
                if pass.is_some() {
                    self.fill(cx, (640., 174.), "pw", (813., 222.)).await;
                    self.wait(cx, 2500).await;
                    self.shot(cx, "58_profile_import_encrypted_preview").await;
                }
                self.reset(cx).await;
            }
            // Key manager: generate dialog.
            let w = ws.downgrade();
            self.win(cx, move |window, cx| {
                crate::ui::key_manager::generate_dialog(WeakEntity::new_invalid(), w, window, cx)
            });
            self.shot(cx, "59_keys_generate").await;
            self.reset(cx).await;
        }

        // Generic confirm, plain FTP warning, shell help.
        self.win(cx, |window, cx| {
            dialogs::confirm(
                window,
                cx,
                t!(
                    "sidebar.delete_connection_title",
                    name = "very-long-connection-name-for-overflow-testing.internal.example.com"
                )
                .to_string(),
                t!("sidebar.delete_connection_body").to_string(),
                t!("sidebar.delete").to_string(),
                |_, _| {},
            );
        });
        self.shot(cx, "59_confirm_delete").await;
        self.reset(cx).await;
        self.open_conn(cx, ids.ftp);
        self.shot(cx, "59_plain_ftp_warning").await;
        self.reset(cx).await;
        self.close_tabs(cx);
        self.win(cx, |window, cx| {
            crate::ui::shell_help::open("consolas".into(), window, cx)
        });
        self.shot(cx, "59_shell_help").await;
        for i in 1..=2 {
            self.scroll(cx, 0.5, 0.5, -600.);
            self.shot(cx, &format!("59_shell_help_scroll{i}")).await;
        }
        self.reset(cx).await;
        // The file panel's own dialog: lines that report the folder.
        self.win(cx, crate::ui::files::shell_help);
        self.shot(cx, "59_files_shell_help").await;
        self.reset(cx).await;
    }

    /// Terminals, file panel and RDP, in every state that can be reached with
    /// the local test servers.
    async fn sessions(&self, cx: &mut Cx, ids: &Ids) {
        // Unknown host key, password prompt, connected terminal.
        self.open_conn(cx, ids.echo);
        if self.wait_prompt(cx, 10).await {
            self.shot(cx, "70_term_host_key_unknown").await;
            self.answer(cx, Some(""));
        }
        if self.wait_prompt(cx, 10).await {
            self.shot(cx, "71_term_password_prompt").await;
            self.answer(cx, Some("test"));
        }
        self.wait(cx, 1500).await;
        self.shot(cx, "72_term_connected").await;
        // Shell integration marks, as if the server had sent them. Typed into
        // the echo server they would wait for the setup of the integration.
        let mut s = Vec::new();
        let cmds: [(&str, &[&str], i32); 4] = [
            (
                "ls -la /var/www",
                &[
                    "total 12",
                    "drwxr-xr-x 3 www-data www-data 4096 Dec 13 10:12 .",
                    "drwxr-xr-x 14 root root 4096 Nov  2 08:01 ..",
                    "-rw-r--r-- 1 www-data www-data  612 Dec 13 10:12 index.html",
                ],
                0,
            ),
            (
                "systemctl status nginx",
                &[
                    "nginx.service - A high performance web server",
                    "   Active: active (running) since Fri 2026-12-11",
                ],
                0,
            ),
            (
                "cat /etc/shadow",
                &["cat: /etc/shadow: Permission denied"],
                1,
            ),
            ("journalctl -u nginx -n 120", &[], 0),
        ];
        for (cmd, out, code) in cmds {
            s.extend_from_slice(b"\x1b]133;A\x07deploy@echo:~$ \x1b]133;B\x07");
            s.extend_from_slice(cmd.as_bytes());
            s.extend_from_slice(b"\x1b]133;C\x07\r\n");
            // Longer than a screen, so the sticky header has history to
            // scroll into.
            let lines: Vec<String> = if out.is_empty() {
                (1..=120)
                    .map(|i| {
                        format!(
                            "Dec 13 {:02}:{:02}:00 web-01 nginx[812]: GET /api/v1/items/{i} 200",
                            10 + i / 60,
                            i % 60
                        )
                    })
                    .collect()
            } else {
                out.iter().map(|l| l.to_string()).collect()
            };
            for l in lines {
                s.extend_from_slice(l.as_bytes());
                s.extend_from_slice(b"\r\n");
            }
            s.extend_from_slice(format!("\x1b]133;D;{code}\x07").as_bytes());
        }
        s.extend_from_slice(b"\x1b]133;A\x07deploy@echo:~$ \x1b]133;B\x07");
        self.output(cx, &s);
        self.wait(cx, 500).await;
        self.shot(cx, "73_term_shell_integration_gutter").await;
        // Scroll up into the long output: sticky header.
        self.scroll(cx, 0.6, 0.5, 300.);
        self.shot(cx, "74_term_sticky_header").await;
        // Back down by wheel: a key would go to the echo server, which echoes
        // its escape sequence and moves the cursor.
        self.scroll(cx, 0.6, 0.5, -100_000.);
        // History picker and search bar.
        if let Some(t) = self.term(cx) {
            self.win(cx, |window, cx| {
                window.focus(&t.read(cx).focus_handle().clone(), cx);
                window.dispatch_action(Box::new(cmd::CommandHistory), cx);
            });
            self.shot(cx, "75_term_history_picker").await;
            self.reset(cx).await;
            let t2 = t.clone();
            self.win(cx, move |window, cx| {
                window.focus(&t2.read(cx).focus_handle().clone(), cx);
                window.dispatch_action(Box::new(cmd::Find), cx);
            });
            self.type_text(cx, "nginx").await;
            self.shot(cx, "76_term_search_bar").await;
            self.key(cx, "escape");
            // Session log dot.
            self.win(cx, |_, cx| t.update(cx, |v, cx| v.toggle_log(cx)));
            self.shot(cx, "77_term_log_dot").await;
            self.win(cx, |_, cx| t.update(cx, |v, cx| v.toggle_log(cx)));
        }
        // File panel next to the SSH terminal (the echo server has no SFTP).
        self.app(cx, |app, window, cx| app.toggle_files(window, cx));
        self.wait(cx, 1500).await;
        self.shot(cx, "78_term_files_panel_no_sftp").await;
        // The echo server never answers the subsystem request: the panel
        // gives up after the exec timeout and shows the "no SFTP" notice.
        self.wait(cx, 16_500).await;
        self.shot(cx, "78_term_files_panel_no_sftp_failed").await;
        self.app(cx, |app, window, cx| app.toggle_files(window, cx));
        // The echo server never answers the widget reads: the tour sets the
        // "answered without data" state, in which the widgets show a dash.
        if let Some(t) = self.term(cx) {
            self.win(cx, |window, cx| {
                window.focus(&t.read(cx).focus_handle().clone(), cx)
            });
        }
        self.app(cx, |app, _, cx| {
            app.widgets.update(cx, |h, cx| h.tour_no_data(cx))
        });
        self.shot(cx, "78_term_widgets_no_data").await;
        // Split + zoom.
        self.app(cx, |app, window, cx| {
            app.open_tools_at(Place::Split(Axis::Horizontal), window, cx)
        });
        self.shot(cx, "79_split_term_tools").await;
        self.app(cx, |app, _, cx| {
            app.tabs.update(cx, |t, cx| t.toggle_zoom(cx))
        });
        self.shot(cx, "79_split_zoomed").await;
        self.app(cx, |app, _, cx| {
            app.tabs.update(cx, |t, cx| t.toggle_zoom(cx))
        });
        // Docking drop zones: drag the terminal pane header onto the tools
        // pane (a pane over itself shows no zones).
        self.drag(cx, (290., 87.), (1150., 300.), "79_dock_drop_zones")
            .await;
        self.reset(cx).await;
        // Tab context menu.
        self.menu_at(cx, 330., 54., "79_menu_tab").await;
        // Torn-off window.
        self.app(cx, |app, _, cx| {
            app.tabs.update(cx, |t, cx| t.tear_off_focused_pane(cx))
        });
        self.shot_others(cx, "79_torn_off_window").await;
        self.close_tabs(cx);

        // Host key changed.
        self.open_conn(cx, ids.mismatch);
        self.wait(cx, 2500).await;
        self.shot(cx, "80_term_host_key_changed").await;
        self.close_tabs(cx);

        // Login cancelled.
        self.open_conn(cx, ids.cancel);
        if self.wait_prompt(cx, 10).await {
            self.answer(cx, None);
        }
        self.wait(cx, 1200).await;
        self.shot(cx, "81_term_login_cancelled").await;
        self.close_tabs(cx);

        // Unreachable SSH host (connection error notice).
        self.open_conn(cx, ids.db);
        self.wait(cx, 3000).await;
        self.shot(cx, "82_term_connect_failed").await;
        self.close_tabs(cx);

        // RDP: login prompt, then a closed local port (refused at once).
        self.open_conn(cx, ids.rdp);
        self.wait(cx, 600).await;
        self.shot(cx, "83_rdp_login").await;
        // Password field of the login card.
        self.click(cx, 750., 512., MouseButton::Left).await;
        self.type_text(cx, "test").await;
        self.vk(cx, 0x0D).await;
        self.wait(cx, 4000).await;
        self.shot(cx, "84_rdp_failed").await;
        self.close_tabs(cx);

        // FTP file panel on the local server.
        self.open_conn(cx, ids.local_ftp);
        self.wait(cx, 1200).await;
        self.shot(cx, "85_files_password_prompt").await;
        self.answer_dialog_password(cx).await;
        self.wait(cx, 2000).await;
        self.shot(cx, "86_files_listing").await;
        self.key(cx, "down");
        self.key(cx, "down");
        self.shot(cx, "86_files_listing_selected").await;
        self.dropdown_at(cx, 1255., 91., "86_files_overflow_menu")
            .await;
        self.menu_at(cx, 500., 160., "86_files_context_menu").await;
        self.key(cx, "down");
        self.key(cx, "alt-enter");
        self.shot(cx, "87_files_permissions").await;
        self.reset(cx).await;
        self.key(cx, "f7");
        self.shot(cx, "88_files_new_folder").await;
        self.reset(cx).await;
        self.key(cx, "delete");
        self.shot(cx, "88_files_delete_confirm").await;
        self.reset(cx).await;
        // SFTP connection to an address that does not answer.
        self.close_tabs(cx);
        self.open_conn(cx, ids.sftp);
        self.wait(cx, 3000).await;
        self.shot(cx, "89_sftp_failed").await;
        self.close_tabs(cx);
    }

    /// Opens the local echo server and logs in. Its host key is trusted since
    /// [`Self::sessions`].
    async fn echo_shell(&self, cx: &mut Cx, ids: &Ids, place: Place) {
        self.app(cx, |app, window, cx| {
            if let Some(t) = app.workspace.read(cx).target(ids.echo) {
                app.open(t, place, window, cx);
            }
        });
        if self.wait_prompt(cx, 10).await {
            self.answer(cx, Some("test"));
        }
        self.wait(cx, 600).await;
    }

    /// Shows `bytes` in the focused terminal as if its server had sent them.
    fn output(&self, cx: &mut Cx, bytes: &[u8]) {
        if let Some(t) = self.term(cx) {
            self.win(cx, |window, cx| {
                t.update(cx, |v, cx| v.tour_output(bytes, window, cx))
            });
        }
    }

    /// The two hints of the shell integration setup: typed input waits, and
    /// typed input was not sent.
    async fn setup_hints(&self, cx: &mut Cx, ids: &Ids) {
        if !self.wanted("97_") {
            return;
        }
        // The echo server never names its login shell, so the setup waits.
        self.echo_shell(cx, ids, Place::Tab).await;
        self.send(cx, b"uptime\r");
        self.shot(cx, "97_setup_input_waiting").await;
        // The waiting input is written after three seconds at most.
        self.wait(cx, 3500).await;
        if let Some(t) = self.term(cx) {
            self.win(cx, |_, cx| t.update(cx, |v, cx| v.tour_lose_input(cx)));
        }
        self.shot(cx, "97_setup_input_not_sent").await;
        self.close_tabs(cx);
    }

    /// Hovers the correction, which is `rows` below the cursor, and captures
    /// its tooltip.
    async fn shot_tooltip(&self, cx: &mut Cx, rows: f32, name: &str) {
        let at = self.term(cx).and_then(|t| {
            self.win(cx, |_, cx| t.read(cx).tour_beside_cursor(6., rows))
                .flatten()
        });
        if let Some(at) = at {
            self.hover(cx, at.x.into(), at.y.into()).await;
            self.shot(cx, name).await;
            self.hover(cx, 600., 700.).await;
        }
    }

    /// The correction of a failed command in every place it can have.
    async fn corrections(&self, cx: &mut Cx, ids: &Ids) {
        const CLEAR: &[u8] = b"\x1b[H\x1b[2J";
        const SHORT: &str = "deploy@web-01:~$ ";
        const LONG: &str =
            "deploy@web-01:/var/www/shop/releases/2026-12-16/storage/framework/cache/data$ ";
        const GTI: &str = "-bash: gti: command not found";
        let long_command = format!(
            "gti log --oneline --graph --decorate --since=2026-01-01 -- {}",
            "app/Http/Controllers/CartController.php ".repeat(4).trim()
        );
        if !self.wanted("98_") {
            return;
        }
        self.echo_shell(cx, ids, Place::Tab).await;
        self.output(cx, CLEAR);
        self.output(cx, &failed_command(SHORT, "gti status", GTI));
        self.shot(cx, "98_fix_right").await;
        self.shot_tooltip(cx, 0., "98_fix_tooltip").await;
        self.output(cx, CLEAR);
        let denied = "cat: /etc/shadow: Permission denied";
        self.output(cx, &failed_command(SHORT, "cat /etc/shadow", denied));
        self.shot(cx, "98_fix_risky").await;
        self.shot_tooltip(cx, 0., "98_fix_risky_tooltip").await;
        self.output(cx, CLEAR);
        // Too wide for the rest of the row behind the long prompt.
        let wide = "gti commit --amend --no-edit --signoff --date=now";
        self.output(cx, &failed_command(LONG, wide, GTI));
        self.shot(cx, "98_fix_below").await;
        self.output(cx, CLEAR);
        self.output(cx, &failed_command(SHORT, &long_command, GTI));
        self.shot(cx, "98_fix_long").await;
        self.shot_tooltip(cx, 1., "98_fix_long_tooltip").await;
        // The prompt ends up on the last row.
        self.output(cx, &b"\r\n".repeat(80));
        self.output(cx, &failed_command(LONG, wide, GTI));
        self.shot(cx, "98_fix_above").await;
        // Two terminals side by side, each with a correction.
        self.output(cx, CLEAR);
        self.output(cx, &failed_command(SHORT, "gti status", GTI));
        self.echo_shell(cx, ids, Place::Split(Axis::Horizontal))
            .await;
        self.output(cx, CLEAR);
        self.output(cx, &failed_command(SHORT, &long_command, GTI));
        self.shot(cx, "98_fix_split").await;
        self.close_tabs(cx);
    }

    /// A real typo in a real PowerShell, so the marks of Rift's script are
    /// checked as well. It runs without the user's profile and leaves nothing in
    /// the user's PSReadLine history.
    async fn local_correction(&self, cx: &mut Cx) {
        if !self.wanted("99_") {
            return;
        }
        let Some(found) = self.win(cx, |_, cx| crate::local::when_detected(cx)) else {
            return;
        };
        let found = found.await;
        self.app(cx, |app, window, cx| {
            let shells = &app.workspace.read(cx).config.settings.local_shells;
            let shell = [ShellId::Pwsh, ShellId::PowerShell]
                .iter()
                .find_map(|id| crate::local::launch(id, &found, shells));
            if let Some(mut l) = shell {
                let script = format!(
                    "Set-PSReadLineOption -HistorySaveStyle SaveNothing\nSet-PSReadLineOption -PredictionSource None\n{}",
                    crate::shell_integration::POWERSHELL
                );
                l.args = Args::Escaped(
                    ["-NoLogo", "-NoProfile", "-NoExit", "-Command", &script]
                        .map(String::from)
                        .into(),
                );
                app.open_local(l, None, window, cx);
            }
        });
        self.wait(cx, 5000).await;
        self.send(cx, b"gti status\r");
        self.wait(cx, 3000).await;
        self.shot(cx, "99_local_fix").await;
        self.close_tabs(cx);
    }
}

/// A command that failed with `error`, and the prompt after it, as a shell with
/// integration marks prints them.
fn failed_command(prompt: &str, command: &str, error: &str) -> Vec<u8> {
    let prompt = format!("\x1b]133;A\x07{prompt}\x1b]133;B\x07");
    format!("{prompt}{command}\x1b]133;C\x07\r\n{error}\r\n\x1b]133;D;127\x07{prompt}").into()
}

/// Made-up PuTTY sessions. The real ones would come from the registry of this
/// computer.
fn fake_putty() -> Vec<crate::import::PuttySession> {
    let s =
        |key: &str, host: &str, port: u32, user: &str, proto: &str| crate::import::PuttySession {
            key: key.into(),
            host: Some(host.into()),
            port: Some(port),
            user: Some(user.into()),
            protocol: Some(proto.into()),
            key_file: None,
            agent_fwd: None,
        };
    vec![
        s("Default%20Settings", "", 22, "", "ssh"),
        s("web%2001", "web-01.example.com", 22, "deploy", "ssh"),
        s("router", "192.0.2.1", 23, "admin", "telnet"),
        s(
            "db%20primary%20(prod)",
            "192.0.2.10",
            2222,
            "postgres",
            "ssh",
        ),
        s("serial", "COM1", 0, "", "serial"),
    ]
}

/// Demo profile: folders, every protocol, a broken jump host, a long name,
/// macros, an identity; plus local test servers (echo SSH on 2222/2223,
/// FTP on 2121). Only written into an empty profile.
fn seed(app: &mut RiftApp, _: &mut Window, cx: &mut Context<RiftApp>) -> Ids {
    let ws = app.workspace.read(cx);
    let existing = ws.profile.connections.clone();
    let find = |name: &str| existing.iter().find(|c| c.name == name).map(|c| c.id);
    if let (
        Some(db),
        Some(sftp),
        Some(ftp),
        Some(ftps),
        Some(rdp),
        Some(echo),
        Some(mismatch),
        Some(local_ftp),
        Some(cancel),
    ) = (
        find("db-primary"),
        find("files-sftp"),
        find("legacy-ftp"),
        find("secure-ftps"),
        find("win-desktop"),
        find("echo (local)"),
        find("echo key changed"),
        find("ftp (local)"),
        find("echo cancel"),
    ) {
        // The profile was filled by an earlier run.
        return Ids {
            db,
            sftp,
            ftp,
            ftps,
            rdp,
            echo,
            mismatch,
            local_ftp,
            cancel,
        };
    }
    let prod = Folder {
        id: Uuid::new_v4(),
        name: "Production".into(),
        ..Default::default()
    };
    let web = Folder {
        id: Uuid::new_v4(),
        name: "Web servers".into(),
        parent: Some(prod.id),
        macros: vec![Macro {
            name: "Tail nginx log".into(),
            text: "sudo tail -f /var/log/nginx/access.log".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let lab = Folder {
        id: Uuid::new_v4(),
        name: "Lab".into(),
        icon: Some("flask".into()),
        ..Default::default()
    };
    let test = Folder {
        id: Uuid::new_v4(),
        name: "Local test servers".into(),
        ..Default::default()
    };
    let ident = Identity {
        id: Uuid::new_v4(),
        name: "deploy key".into(),
        login: Login {
            username: "deploy".into(),
            auth: Auth::Key {
                source: KeySource::File {
                    path: platform::home_dir().join(".ssh").join("id_ed25519"),
                },
                save_passphrase: false,
            },
            public_key: None,
        },
    };
    // Login with its own user name and a password that is not saved.
    let own = |user: &str| {
        Credentials::Own(Login {
            username: user.into(),
            auth: Auth::Password { save: false },
            public_key: None,
        })
    };
    let c =
        |name: &str, host: &str, port: u16, protocol: Protocol, folder: Option<Uuid>| Connection {
            name: name.into(),
            host: host.into(),
            port,
            protocol,
            folder,
            ..Default::default()
        };
    let bastion = Connection {
        color: Some(TagColor::Orange),
        icon: Some("shield".into()),
        credentials: Credentials::Identity { id: ident.id },
        ..c(
            "bastion",
            "bastion.example.com",
            22,
            Protocol::Ssh,
            Some(prod.id),
        )
    };
    let db = Connection {
        jump_host: Some(bastion.id),
        color: Some(TagColor::Red),
        note: "Primary PostgreSQL, maintenance window Sunday 02:00-04:00".into(),
        startup_command: "sudo -iu postgres".into(),
        forwards: vec![
            Forward {
                kind: ForwardKind::Local,
                bind_port: 15432,
                host: "127.0.0.1".into(),
                port: 5432,
                ..Default::default()
            },
            Forward {
                kind: ForwardKind::Dynamic,
                bind_port: 1080,
                ..Default::default()
            },
            Forward {
                kind: ForwardKind::Remote,
                bind_port: 9000,
                host: "localhost".into(),
                port: 3000,
                ..Default::default()
            },
        ],
        forward_agent: true,
        credentials: Credentials::Identity { id: ident.id },
        macros: vec![Macro {
            name: "Vacuum".into(),
            text: "psql -c 'VACUUM ANALYZE;'".into(),
            confirm: true,
            ..Default::default()
        }],
        ..c("db-primary", "192.0.2.10", 22, Protocol::Ssh, Some(prod.id))
    };
    let web1 = Connection {
        color: Some(TagColor::Green),
        credentials: Credentials::Identity { id: ident.id },
        ..c(
            "web-01",
            "web-01.example.com",
            22,
            Protocol::Ssh,
            Some(web.id),
        )
    };
    let web2 = Connection {
        color: Some(TagColor::Green),
        credentials: Credentials::Identity { id: ident.id },
        ..c(
            "web-02",
            "web-02.example.com",
            22,
            Protocol::Ssh,
            Some(web.id),
        )
    };
    // Shows what happens to a name that is too long for the sidebar.
    let long = Connection {
        credentials: own("administrator-with-a-long-name"),
        ..c(
            "very-long-connection-name-for-overflow-testing.internal.example.com",
            "very-long-connection-name-for-overflow-testing.internal.example.com",
            22,
            Protocol::Ssh,
            Some(web.id),
        )
    };
    // The jump host does not exist.
    let broken = Connection {
        jump_host: Some(Uuid::new_v4()),
        credentials: own("root"),
        ..c("broken-jump", "192.0.2.50", 22, Protocol::Ssh, Some(lab.id))
    };
    let sftp = Connection {
        jump_host: Some(bastion.id),
        credentials: own("upload"),
        ..c("files-sftp", "192.0.2.20", 22, Protocol::Sftp, Some(lab.id))
    };
    let ftp = Connection {
        credentials: own("anonymous"),
        ..c("legacy-ftp", "192.0.2.30", 21, Protocol::Ftp, Some(lab.id))
    };
    let ftps = Connection {
        credentials: own("ftpuser"),
        tls_pin: Some("SHA256:4f:9a:00:12".into()),
        ..c(
            "secure-ftps",
            "ftp.example.com",
            990,
            Protocol::FtpsImplicit,
            Some(lab.id),
        )
    };
    let rdp = Connection {
        credentials: own("Administrator"),
        rdp: crate::model::RdpOptions {
            domain: "EXAMPLE".into(),
            width: 1920,
            height: 1080,
            ..Default::default()
        },
        // A closed local port: the tour shows the failed state quickly.
        ..c(
            "win-desktop",
            "127.0.0.1",
            3399,
            Protocol::Rdp,
            Some(lab.id),
        )
    };
    let echo = Connection {
        credentials: own("deploy"),
        ..c(
            "echo (local)",
            "127.0.0.1",
            2222,
            Protocol::Ssh,
            Some(test.id),
        )
    };
    let mismatch = Connection {
        credentials: own("deploy"),
        ..c(
            "echo key changed",
            "127.0.0.1",
            2223,
            Protocol::Ssh,
            Some(test.id),
        )
    };
    let cancel = Connection {
        credentials: own("deploy"),
        ..c(
            "echo cancel",
            "127.0.0.1",
            2222,
            Protocol::Ssh,
            Some(test.id),
        )
    };
    let local_ftp = Connection {
        credentials: own("demo"),
        skip_plain_warning: true,
        ..c(
            "ftp (local)",
            "127.0.0.1",
            2121,
            Protocol::Ftp,
            Some(test.id),
        )
    };
    // Without a name, user and folder.
    let loose = Connection {
        credentials: own(""),
        ..c("", "192.0.2.99", 22, Protocol::Ssh, None)
    };
    let ids = Ids {
        db: db.id,
        sftp: sftp.id,
        ftp: ftp.id,
        ftps: ftps.id,
        rdp: rdp.id,
        echo: echo.id,
        mismatch: mismatch.id,
        local_ftp: local_ftp.id,
        cancel: cancel.id,
    };
    let r = app.workspace.update(cx, |ws, cx| {
        let r = ws.edit_profile(|p| {
            p.folders = vec![prod, web, lab, test];
            p.identities = vec![ident];
            p.connections = vec![
                bastion, db, web1, web2, long, broken, sftp, ftp, ftps, rdp, echo, mismatch,
                cancel, local_ftp, loose,
            ];
            p.macros = vec![
                Macro {
                    name: "Update packages".into(),
                    text: "sudo apt update && sudo apt upgrade".into(),
                    confirm: true,
                    ..Default::default()
                },
                Macro {
                    name: "Disk usage".into(),
                    text: "df -h".into(),
                    shortcut: Some("ctrl-alt-d".into()),
                    ..Default::default()
                },
            ];
        });
        // Blink off: every terminal shot shows the cursor.
        if let Some(Ok(w)) = ws.edit_settings(|s| {
            s.tools.reachability = true;
            s.cursor_blink = false;
        }) {
            let _ = w.run();
        }
        cx.notify();
        r
    });
    if let Err(e) = r {
        eprintln!("tour: seeding failed: {e}");
    }
    ids
}

/// Saves the client area of `hwnd` as a PNG. The window draws itself into a
/// bitmap (`PrintWindow`), so it may be covered by others. If that gives only
/// black, the same area is copied from the screen instead.
fn capture(hwnd: isize, path: &Path) -> anyhow::Result<()> {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
        SRCCOPY, SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    anyhow::ensure!(hwnd != 0, "no window handle");
    let hwnd = hwnd as HWND;
    // SAFETY: plain GDI calls on a live window handle; every object created
    // here is released before returning.
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        anyhow::ensure!(w > 0 && h > 0, "empty client area");
        let grab = |from_screen: bool| -> Vec<u8> {
            let src = GetDC(if from_screen {
                std::ptr::null_mut()
            } else {
                hwnd
            });
            let mdc = CreateCompatibleDC(src);
            let bmp = CreateCompatibleBitmap(src, w, h);
            let old = SelectObject(mdc, bmp);
            if from_screen {
                let mut p = POINT { x: 0, y: 0 };
                ClientToScreen(hwnd, &mut p);
                BitBlt(mdc, 0, 0, w, h, src, p.x, p.y, SRCCOPY);
            } else {
                // PW_CLIENTONLY | PW_RENDERFULLCONTENT
                PrintWindow(hwnd, mdc, 3);
            }
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            // A negative height asks for the rows from top to bottom.
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let mut buf = vec![0u8; (w * h * 4) as usize];
            GetDIBits(
                mdc,
                bmp,
                0,
                h as u32,
                buf.as_mut_ptr().cast(),
                &mut bi,
                DIB_RGB_COLORS,
            );
            SelectObject(mdc, old);
            DeleteObject(bmp);
            DeleteDC(mdc);
            ReleaseDC(
                if from_screen {
                    std::ptr::null_mut()
                } else {
                    hwnd
                },
                src,
            );
            buf
        };
        let mut buf = grab(false);
        if buf
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0)
        {
            buf = grab(true);
        }
        for p in buf.as_chunks_mut::<4>().0 {
            // Windows delivers BGRA, the PNG needs RGBA. The alpha value is not
            // set by GDI.
            p.swap(0, 2);
            p[3] = 255;
        }
        image::save_buffer(path, &buf, w as u32, h as u32, image::ColorType::Rgba8)?;
    }
    Ok(())
}
