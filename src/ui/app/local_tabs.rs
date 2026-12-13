//! Local shell tabs in the main window: open, split, duplicate and the
//! shell list of the "+" dropdown.

use std::rc::Rc;
use std::time::Duration;

use gpui::{AnyView, App, AppContext as _, Context, Entity, Window};
use gpui_component::{Icon, IconName, WindowExt as _};
use rust_i18n::t;

use super::{RiftApp, Workspace};
use crate::keymap::cmd;
use crate::local::{self, Launch, ShellId};
use crate::term::view::TerminalView;
use crate::ui::menu::{Menu, MenuItem};
use crate::ui::panes::Axis;
use crate::ui::settings::SettingsPage;
use crate::ui::tabs::{LocalMenu, TabKind};

/// Shell detection starts this long after the window opened, so it never
/// competes with startup.
const DETECT_DELAY: Duration = Duration::from_secs(3);

impl RiftApp {
    /// Hooks local shells into the window: delayed background detection
    /// and the "+" dropdown of the tab bar.
    pub(super) fn init_local_shells(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(DETECT_DELAY).await;
            cx.update(local::detect_in_background);
        })
        .detach();
        let menu = local_menu(self.workspace.clone(), cx.weak_entity());
        self.tabs.update(cx, |tabs, _| tabs.set_local_menu(menu));
    }

    /// Opens local shell `id` (`None`: the default one) in a new tab, or
    /// next to the focused pane with `split`. Waits for shell detection if
    /// it has not finished yet.
    pub(super) fn open_local_shell(
        &mut self,
        id: Option<ShellId>,
        split: Option<Axis>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = local::when_detected(cx);
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |app, window, cx| {
                let shells = &app.workspace.read(cx).config.settings.local_shells;
                let launch = id
                    .or_else(|| local::default_id(&found, shells))
                    .and_then(|id| local::launch(&id, &found, shells));
                match launch {
                    Some(l) => app.open_local(l, split, window, cx),
                    None => window.push_notification(t!("local.not_found").to_string(), cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// Starts `launch` in a new tab, or next to the focused pane.
    pub(super) fn open_local(
        &mut self,
        launch: Launch,
        split: Option<Axis>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, color, icon) = (launch.title.clone(), launch.color, launch.icon.clone());
        let settings = self.terminal_settings(&self.workspace.read(cx).config.settings);
        let view = cx.new(|cx| TerminalView::local(launch, &settings, window, cx));
        let focus = view.read(cx).focus_handle().clone();
        let view: AnyView = view.into();
        self.tabs.update(cx, |tabs, cx| {
            let pane = match split {
                Some(axis) if !tabs.is_empty() => tabs.split_focused(axis, Some(view), cx),
                _ => Some(tabs.open_tab(title, TabKind::Terminal, color, icon, Some(view), cx)),
            };
            if let Some(pane) = pane {
                tabs.set_pane_focus(pane, focus);
            }
        });
    }

    /// The local shell in the focused pane, if any (split and duplicate
    /// open the same shell again).
    pub(super) fn focused_local(&self, cx: &App) -> Option<Launch> {
        let term = self.focused_terminal(cx)?;
        term.read(cx).local_launch().cloned()
    }
}

/// The local shell list of the tab bar's "+" dropdown.
fn local_menu(workspace: Entity<Workspace>, app: gpui::WeakEntity<RiftApp>) -> LocalMenu {
    Rc::new(move |menu: Menu, _: &mut Window, cx: &mut App| {
        local::detect_in_background(cx);
        let mut menu = menu;
        match local::detected(cx) {
            None => {
                menu = menu.item(MenuItem::new(t!("local.detecting").to_string()).disabled(true));
            }
            Some(found) => {
                let shells = workspace.read(cx).config.settings.local_shells.clone();
                let default = local::default_id(&found, &shells);
                let entries = local::entries(&found, &shells);
                if entries.is_empty() {
                    menu =
                        menu.item(MenuItem::new(t!("local.none_found").to_string()).disabled(true));
                }
                for (id, name) in entries {
                    let icon = local::launch(&id, &found, &shells)
                        .and_then(|l| l.icon)
                        .and_then(|i| crate::ui::conn_icons::find(&i))
                        .map_or_else(|| Icon::new(IconName::SquareTerminal), |i| i.icon());
                    let mut item = MenuItem::new(name).icon(icon);
                    if Some(&id) == default.as_ref() {
                        item = item.shortcut(t!("local.default").to_string());
                    }
                    let id = id.to_string();
                    menu = menu.item(item.on_click(move |window, cx| {
                        window.dispatch_action(Box::new(cmd::OpenLocalShell { id: id.clone() }), cx)
                    }));
                }
            }
        }
        let app = app.clone();
        menu.separator().item(
            MenuItem::new(t!("local.menu_settings").to_string())
                .icon(IconName::Settings)
                .on_click(move |window, cx| {
                    app.update(cx, |app, cx| {
                        app.open_settings(Some(SettingsPage::LocalShells), window, cx)
                    })
                    .ok();
                }),
        )
    })
}
