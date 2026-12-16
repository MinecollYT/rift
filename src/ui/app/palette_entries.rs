//! The entries of the command palette. The palette itself (list, search,
//! keyboard) is `ui::palette`; this file only says what is in it.
//!
//! Every entry calls a handler that already exists: a window method, the
//! sidebar, profile sharing or the GPUI action of a shortcut. Nothing here
//! decides what a command does. To add one, add it in
//! [`RiftApp::palette_commands`].
//!
//! The first argument of [`PaletteCommand::new`] is a key that stays the same
//! in every language. The "recently used" order is kept by it.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, Context, FocusHandle, Global, WeakEntity, Window};
use gpui_component::{ActiveTheme as _, WindowExt as _};
use rust_i18n::t;

use super::local_tabs::split_of;
use super::{RiftApp, macros_ui, origin_label};
use crate::i18n;
use crate::import::Source;
use crate::keymap;
use crate::macros;
use crate::model::{Action, Settings, Theme};
use crate::palette::Recent;
use crate::ui::conn_icons;
use crate::ui::icons::RiftIcon;
use crate::ui::palette::{self, PaletteCommand, PaletteCommands};
use crate::ui::panes::{Axis, Direction};
use crate::ui::profile_share;
use crate::ui::settings::{self, SettingsPage};
use crate::ui::sidebar::display_name;
use crate::ui::tabs::Place;

/// Shortcut actions offered in the palette, in this order. Tab numbers, pane
/// focus and resizing, and page scrolling are left out, they only make sense as
/// shortcuts.
const ACTIONS: &[Action] = &[
    Action::NewTab,
    Action::DuplicateTab,
    Action::CloseTab,
    Action::ClosePane,
    Action::NextTab,
    Action::PrevTab,
    Action::SplitRight,
    Action::SplitDown,
    Action::TogglePaneZoom,
    Action::NewConnection,
    Action::NewLocalTab,
    Action::FocusSearch,
    Action::RunMacro,
    Action::OpenSettings,
    Action::ToggleFullscreen,
    Action::ShellIntegrationHelp,
];

/// Shortcut actions that only a focused terminal handles.
const TERMINAL_ACTIONS: &[Action] = &[
    Action::ToggleFiles,
    Action::Find,
    Action::Copy,
    Action::Paste,
    Action::ZoomIn,
    Action::ZoomOut,
    Action::ZoomReset,
    Action::CommandHistory,
    Action::PrevCommand,
    Action::NextCommand,
    Action::CopyCommandOutput,
    Action::CopyCommand,
];

/// Shortcut actions that only the focused sidebar list handles.
const SIDEBAR_ACTIONS: &[Action] = &[Action::SidebarMoveUp, Action::SidebarMoveDown];

/// Where connections, shells and the tools can open from the palette.
const PLACES: [Place; 3] = [
    Place::Tab,
    Place::Split(Axis::Horizontal),
    Place::Split(Axis::Vertical),
];

/// Palette commands run during this app run, shared by every opening.
#[derive(Default)]
struct PaletteRecent(Rc<RefCell<Recent>>);

impl Global for PaletteRecent {}

/// A palette action that runs `f` on the window, if it is still open.
fn on_app(
    this: &WeakEntity<RiftApp>,
    f: impl Fn(&mut RiftApp, &mut Window, &mut Context<RiftApp>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let this = this.clone();
    move |window, cx| {
        this.update(cx, |app, cx| f(app, window, cx)).ok();
    }
}

/// "Open tools" as a tab, split to the right or split below.
fn tools_commands(cmds: &mut PaletteCommands, this: &WeakEntity<RiftApp>) {
    for place in PLACES {
        let (key, label) = match place {
            Place::Tab => ("tools", t!("palette.open_tools")),
            Place::Split(Axis::Horizontal) => ("tools-split", t!("palette.tools_split")),
            Place::Split(Axis::Vertical) => ("tools-split-down", t!("palette.tools_split_down")),
        };
        cmds.add(
            PaletteCommand::new(
                key,
                label,
                on_app(this, move |app, window, cx| {
                    app.open_tools_at(place, window, cx);
                }),
            )
            .icon(gpui_component::IconName::Settings2),
        );
    }
}

/// "Quick connect: user@host" for the typed text, if it looks like a target.
/// Only with an `@` or a `ssh://` or `sftp://` prefix: almost any word is a
/// valid host name, and plain words should keep matching commands.
fn quick_connect_command(query: &str, this: &WeakEntity<RiftApp>) -> Option<PaletteCommand> {
    let query = query.trim();
    if !(query.contains('@') || query.starts_with("ssh://") || query.starts_with("sftp://")) {
        return None;
    }
    let spec = crate::link::parse(query).ok()?;
    let shown = spec.canonical();
    Some(
        PaletteCommand::new(
            format!("quick:{shown}"),
            t!("palette.quick_connect", target = shown),
            on_app(this, move |app, window, cx| {
                app.quick_connect(&spec, window, cx)
            }),
        )
        .icon(RiftIcon::Columns2),
    )
}

/// Toast for a settings change that could not be written to config.toml.
fn notify_save_failed(error: std::io::Error, window: &mut Window, cx: &mut App) {
    window.push_notification(
        t!("settings.error_save", error = error.to_string()).to_string(),
        cx,
    );
}

impl RiftApp {
    /// Opens the palette (Ctrl+Shift+P by default).
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Shortcut actions go to the element that had the focus, like the
        // shortcut itself would (the sidebar list if nothing had it).
        let focus = window
            .focused(cx)
            .unwrap_or_else(|| self.sidebar.read(cx).list_focus().clone());
        let cmds = self.palette_commands(focus, cx);
        let recent = cx.default_global::<PaletteRecent>().0.clone();
        palette::open(cmds, recent, window, cx);
    }

    /// Builds every palette entry, fresh on each opening. New commands go here:
    /// `cmds.add(...)` for a fixed entry that is matched against the query,
    /// `cmds.add_for_query(...)` for entries made from the typed text, such as
    /// quick connect.
    fn palette_commands(&self, focus: FocusHandle, cx: &mut Context<Self>) -> PaletteCommands {
        let mut cmds = PaletteCommands::default();
        let this = cx.weak_entity();
        self.connection_commands(&mut cmds, &this, cx);
        self.macro_commands(&mut cmds, &this, cx);
        self.action_commands(&mut cmds, &focus, cx);
        self.file_panel_commands(&mut cmds, cx);
        self.settings_commands(&mut cmds, &this);
        self.profile_commands(&mut cmds, cx);
        self.look_commands(&mut cmds, &this, cx);
        tools_commands(&mut cmds, &this);
        self.local_commands(&mut cmds, &this, cx);
        self.pane_commands(&mut cmds, cx);
        let tabs = self.tabs.downgrade();
        cmds.add(
            PaletteCommand::new(
                "tab:new-window",
                t!("tabs.move_to_new_window"),
                move |_, cx| {
                    tabs.update(cx, |t, cx| t.tear_off_active(cx)).ok();
                },
            )
            .icon(gpui_component::IconName::ExternalLink),
        );
        cmds.add_for_query(move |q| quick_connect_command(q, &this).into_iter().collect());
        cmds
    }

    /// Commands of the focused file panel: follow the terminal's folder
    /// (side panels of a terminal only).
    fn file_panel_commands(&self, cmds: &mut PaletteCommands, cx: &App) {
        let Some(panel) = self
            .tabs
            .read(cx)
            .focused_view()
            .and_then(|v| v.clone().downcast::<crate::ui::files::FilePanelView>().ok())
        else {
            return;
        };
        if !panel.read(cx).can_follow() {
            return;
        }
        let label = if panel.read(cx).is_following() {
            t!("palette.follow_off")
        } else {
            t!("palette.follow_on")
        };
        let weak = panel.downgrade();
        cmds.add(
            PaletteCommand::new("files-follow", label, move |_, cx| {
                weak.update(cx, |p, cx| p.toggle_follow(cx)).ok();
            })
            .icon(RiftIcon::Crosshair),
        );
    }

    /// Opens each saved connection as a tab, split to the right or split below.
    /// All tab entries come first, then the splits.
    fn connection_commands(
        &self,
        cmds: &mut PaletteCommands,
        this: &WeakEntity<RiftApp>,
        cx: &App,
    ) {
        let conns = &self.workspace.read(cx).profile.connections;
        let detail = |c: &crate::model::Connection| {
            if c.host.is_empty() {
                t!("palette.detail.connection").to_string()
            } else {
                c.host.clone()
            }
        };
        for place in PLACES {
            for c in conns {
                let (id, name) = (c.id, display_name(c));
                let (key, label, icon) = match place {
                    Place::Tab => (
                        format!("conn:{id}"),
                        t!("palette.connect", name = name),
                        conn_icons::connection_icon(c.icon.as_deref()),
                    ),
                    Place::Split(Axis::Horizontal) => (
                        format!("conn-split:{id}"),
                        t!("palette.connect_split", name = name),
                        RiftIcon::Columns2.into(),
                    ),
                    Place::Split(Axis::Vertical) => (
                        format!("conn-split-down:{id}"),
                        t!("palette.connect_split_down", name = name),
                        RiftIcon::Rows2.into(),
                    ),
                };
                cmds.add(
                    PaletteCommand::new(
                        key,
                        label,
                        on_app(this, move |app, window, cx| {
                            // Looked up when the entry runs: the connection may
                            // have been changed or deleted since the palette
                            // opened.
                            if let Some(target) = app.workspace.read(cx).target(id) {
                                app.open(target, place, window, cx);
                            }
                        }),
                    )
                    .detail(detail(c))
                    .icon(icon),
                );
            }
        }
    }

    /// The detected local shells as a tab, split to the right or split below.
    /// There are none before detection has finished. It is not started from
    /// here, because of the startup budget.
    fn local_commands(&self, cmds: &mut PaletteCommands, this: &WeakEntity<RiftApp>, cx: &App) {
        let Some(found) = crate::local::detected(cx) else {
            return;
        };
        let shells = &self.workspace.read(cx).config.settings.local_shells;
        let detail = t!("palette.detail.local").to_string();
        for place in PLACES {
            for (id, name) in crate::local::entries(&found, shells) {
                let (key, label) = match place {
                    Place::Tab => ("local", t!("palette.local_shell", name = name)),
                    Place::Split(Axis::Horizontal) => {
                        ("local-split", t!("palette.local_shell_split", name = name))
                    }
                    Place::Split(Axis::Vertical) => (
                        "local-split-down",
                        t!("palette.local_shell_split_down", name = name),
                    ),
                };
                let split = split_of(place);
                let key = format!("{key}:{id}");
                cmds.add(
                    PaletteCommand::new(
                        key,
                        label,
                        on_app(this, move |app, window, cx| {
                            app.open_local_shell(Some(id.clone()), split, window, cx)
                        }),
                    )
                    .detail(detail.clone())
                    .icon(gpui_component::IconName::SquareTerminal),
                );
            }
        }
    }

    /// Pane commands of the active tab: swap, move to a new tab or window.
    /// Only while it has more than one pane.
    fn pane_commands(&self, cmds: &mut PaletteCommands, cx: &App) {
        if !self.tabs.read(cx).active_is_split() {
            return;
        }
        let detail = t!("palette.detail.pane").to_string();
        for (dir, key) in [
            (Direction::Left, "tabs.swap_left"),
            (Direction::Right, "tabs.swap_right"),
            (Direction::Up, "tabs.swap_up"),
            (Direction::Down, "tabs.swap_down"),
        ] {
            let tabs = self.tabs.downgrade();
            cmds.add(
                PaletteCommand::new(format!("pane:{key}"), t!(key), move |_, cx| {
                    tabs.update(cx, |t, cx| t.swap(dir, cx)).ok();
                })
                .detail(detail.clone())
                .icon(RiftIcon::Columns2),
            );
        }
        let tabs = self.tabs.downgrade();
        cmds.add(
            PaletteCommand::new("pane:new-tab", t!("tabs.pane_to_new_tab"), move |_, cx| {
                tabs.update(cx, |t, cx| t.focused_pane_to_new_tab(cx)).ok();
            })
            .detail(detail.clone())
            .icon(gpui_component::IconName::Plus),
        );
        let tabs = self.tabs.downgrade();
        cmds.add(
            PaletteCommand::new(
                "pane:new-window",
                t!("tabs.pane_to_new_window"),
                move |_, cx| {
                    tabs.update(cx, |t, cx| t.tear_off_focused_pane(cx)).ok();
                },
            )
            .detail(detail)
            .icon(gpui_component::IconName::ExternalLink),
        );
    }

    /// The focused session's macros (or the global ones), run like Enter in
    /// the "Run macro" list.
    fn macro_commands(&self, cmds: &mut PaletteCommands, this: &WeakEntity<RiftApp>, cx: &App) {
        let conn = self.focused_target(cx).map(|t| t.conn.id);
        let p = &self.workspace.read(cx).profile;
        for (scope, m) in macros::for_connection(p, conn) {
            let name = macros_ui::label(m);
            let mac = m.clone();
            cmds.add(
                PaletteCommand::new(
                    format!("macro:{name}:{}", m.text),
                    t!("palette.macro", name = name),
                    on_app(this, move |app, window, cx| {
                        app.start_macro(mac.clone(), false, window, cx)
                    }),
                )
                .detail(origin_label(p, scope))
                .keys(m.shortcut.clone())
                .icon(conn_icons::macro_icon(m.icon.as_deref())),
            );
        }
    }

    /// Shortcut actions, dispatched to `focus` so their usual handlers run.
    fn action_commands(&self, cmds: &mut PaletteCommands, focus: &FocusHandle, cx: &App) {
        let keymap = keymap::effective(&self.workspace.read(cx).config.settings);
        let terminal = self.focused_terminal(cx).is_some();
        let sidebar = focus == self.sidebar.read(cx).list_focus();
        let actions = ACTIONS
            .iter()
            .chain(terminal.then_some(TERMINAL_ACTIONS).into_iter().flatten())
            .chain(sidebar.then_some(SIDEBAR_ACTIONS).into_iter().flatten());
        for &action in actions {
            let key = settings::action_key(action);
            let focus = focus.clone();
            cmds.add(
                PaletteCommand::new(
                    key.clone(),
                    t!(&key).trim_end_matches("...").to_string(),
                    move |window, cx| {
                        focus.dispatch_action(keymap::gpui_action(action).as_ref(), window, cx)
                    },
                )
                .keys(keymap.get(&action).cloned().flatten())
                .icon(RiftIcon::Command),
            );
        }
    }

    /// "Settings: page" per settings page (Identities, Macros, Profiles...).
    fn settings_commands(&self, cmds: &mut PaletteCommands, this: &WeakEntity<RiftApp>) {
        let detail = t!("palette.detail.settings").to_string();
        for page in SettingsPage::ALL {
            cmds.add(
                PaletteCommand::new(
                    format!("settings:{page:?}"),
                    t!("palette.settings_page", page = page.title()),
                    on_app(this, move |app, window, cx| {
                        app.open_settings(Some(page), window, cx)
                    }),
                )
                .detail(detail.clone())
                .icon(page.icon()),
            );
        }
    }

    /// Imports, export of the active profile, switching profiles.
    fn profile_commands(&self, cmds: &mut PaletteCommands, cx: &App) {
        let ws = self.workspace.read(cx);
        let detail = t!("palette.detail.profile").to_string();
        let sidebar = self.sidebar.downgrade();
        if ws.profile_writable() {
            // App imports only when their data was found (sidebar detection).
            let found = self.sidebar.read(cx).found_sources().to_vec();
            let sources = [Source::SshConfig, Source::Putty]
                .into_iter()
                .chain(Source::APPS.into_iter().filter(|s| found.contains(s)));
            for source in sources {
                let key = source.menu_key();
                let sidebar = sidebar.clone();
                cmds.add(
                    PaletteCommand::new(
                        format!("import:{key}"),
                        t!(key).trim_end_matches("...").to_string(),
                        move |window, cx| {
                            sidebar
                                .update(cx, |s, cx| s.start_import(source, window, cx))
                                .ok();
                        },
                    )
                    .icon(RiftIcon::Download),
                );
            }
        }
        let workspace = self.workspace.clone();
        cmds.add(
            PaletteCommand::new("profile-import", t!("share.import"), move |window, cx| {
                profile_share::import(workspace.clone(), window, cx)
            })
            .detail(detail.clone())
            .icon(RiftIcon::Download),
        );
        let (workspace, name) = (self.workspace.clone(), ws.profile_name.clone());
        cmds.add(
            PaletteCommand::new(
                "profile-export",
                t!(
                    "palette.export_profile",
                    name = crate::store::profile_label(&name)
                ),
                move |window, cx| {
                    profile_share::export(workspace.clone(), name.clone(), window, cx)
                },
            )
            .detail(detail.clone())
            .icon(RiftIcon::Users),
        );
        // Reads the profile folder: only here, never at startup.
        for name in ws.profile_names() {
            if name == ws.profile_name {
                continue;
            }
            let sidebar = sidebar.clone();
            cmds.add(
                PaletteCommand::new(
                    format!("profile:{name}"),
                    t!(
                        "palette.switch_profile",
                        name = crate::store::profile_label(&name)
                    ),
                    move |window, cx| {
                        let name = name.clone();
                        sidebar
                            .update(cx, |s, cx| s.switch_profile(name, window, cx))
                            .ok();
                    },
                )
                .detail(detail.clone())
                .icon(RiftIcon::Users),
            );
        }
    }

    /// Light/dark theme toggle and the other languages.
    fn look_commands(&self, cmds: &mut PaletteCommands, this: &WeakEntity<RiftApp>, cx: &App) {
        let dark = cx.theme().mode.is_dark();
        let (label, theme) = if dark {
            (t!("palette.theme_light"), Theme::Light)
        } else {
            (t!("palette.theme_dark"), Theme::Dark)
        };
        cmds.add(
            PaletteCommand::new(
                "look:theme",
                label,
                on_app(this, move |app, window, cx| {
                    app.palette_edit_settings(|s| s.theme = theme, window, cx)
                }),
            )
            .detail(t!("palette.detail.look"))
            .icon(RiftIcon::SunMoon),
        );
        // The detail is English on purpose: "language" or "french" finds the
        // entry even for somebody who cannot read the current language.
        let current = i18n::current().language;
        for l in i18n::LANGUAGES.iter().filter(|l| l.language != current) {
            cmds.add(
                PaletteCommand::new(
                    format!("look:language:{}", l.code),
                    t!("palette.switch_language", language = l.name),
                    on_app(this, move |app, window, cx| {
                        app.palette_edit_settings(|s| s.language = l.language, window, cx)
                    }),
                )
                .detail(format!("Language: {}", l.english))
                .icon(RiftIcon::Languages),
            );
        }
    }

    /// Changes a setting the way the settings page does: writes config.toml off
    /// the UI thread, switches the language if needed and applies the settings
    /// to all windows. Does nothing if `f` changed nothing.
    fn palette_edit_settings(
        &mut self,
        f: impl FnOnce(&mut Settings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let language = self.workspace.read(cx).config.settings.language;
        let result = self.workspace.update(cx, |ws, cx| {
            let r = ws.edit_settings(f);
            if r.is_some() {
                cx.notify();
            }
            r
        });
        let Some(result) = result else {
            return;
        };
        match result {
            Ok(write) => cx
                .spawn_in(window, async move |_, cx| {
                    let r = cx
                        .background_executor()
                        .spawn(async move { write.run() })
                        .await;
                    if let Err(e) = r {
                        cx.update(|window, cx| notify_save_failed(e, window, cx))
                            .ok();
                    }
                })
                .detach(),
            Err(e) => notify_save_failed(e, window, cx),
        }
        let s = self.workspace.read(cx).config.settings.clone();
        if s.language != language {
            i18n::init(i18n::code_for(s.language));
            // Texts are looked up while drawing, so every window has to draw
            // again.
            cx.refresh_windows();
        }
        self.apply_settings(&s, window, cx);
    }
}
