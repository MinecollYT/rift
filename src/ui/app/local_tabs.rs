//! Local shells (PowerShell, cmd, WSL and the like) in the main window: opening
//! one in a tab or split, and the shell list of the "+" dropdown.
//!
//! Which shells exist and how to start them is decided in `crate::local`. The
//! detection runs in the background; whoever needs its result before it is done
//! waits for it or shows "searching".

use std::rc::Rc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, WeakEntity, Window};
use gpui_component::{Icon, IconName, WindowExt as _};
use rust_i18n::t;

use super::{RiftApp, Workspace};
use crate::local::{self, Detected, Launch, LocalShellSettings, ShellId};
use crate::term::view::TerminalView;
use crate::ui::menu::{Menu, MenuItem};
use crate::ui::panes::Axis;
use crate::ui::settings::SettingsPage;
use crate::ui::tabs::{LocalMenu, PaneKind, PaneMeta, Place};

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

    /// Starts `launch` in a new tab, or next to the focused pane with `split`.
    pub(super) fn open_local(
        &mut self,
        launch: Launch,
        split: Option<Axis>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let meta = PaneMeta::new(launch.title.clone(), PaneKind::Terminal)
            .look(launch.color, launch.icon.clone());
        let settings = self.terminal_settings(&self.workspace.read(cx).config.settings);
        let view = cx.new(|cx| TerminalView::local(launch, &settings, window, cx));
        let focus = view.read(cx).focus_handle().clone();
        let place = split.map_or(Place::Tab, Place::Split);
        self.put(meta, view.into(), Some(focus), place, cx);
    }

    /// The local shell in the focused pane, if any (split and duplicate
    /// open the same shell again).
    pub(super) fn focused_local(&self, cx: &App) -> Option<Launch> {
        let term = self.focused_terminal(cx)?;
        term.read(cx).local_launch().cloned()
    }
}

/// Opens an entry of the "+" dropdown at a place.
type OpenAt = Rc<dyn Fn(Place, &mut Window, &mut App)>;

/// Content of the "+" dropdown in the tab bar: the local shells and a link to
/// their settings page. Runs each time the menu opens.
fn local_menu(workspace: Entity<Workspace>, app: WeakEntity<RiftApp>) -> LocalMenu {
    Rc::new(move |menu: Menu, _: &mut Window, cx: &mut App| {
        // Does nothing if detection already ran or is running. It is only
        // needed when the menu is opened before the delayed start.
        local::detect_in_background(cx);
        let menu = match local::detected(cx) {
            None => menu.item(MenuItem::new(t!("local.detecting").to_string()).disabled(true)),
            Some(found) => {
                let shells = &workspace.read(cx).config.settings.local_shells;
                shell_items(menu, &found, shells, &app)
            }
        };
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

/// Adds one row per shell, or a hint if none was found. The default shell (the
/// one a new local tab uses) is marked at the right.
fn shell_items(
    mut menu: Menu,
    found: &Detected,
    shells: &LocalShellSettings,
    app: &WeakEntity<RiftApp>,
) -> Menu {
    let default = local::default_id(found, shells);
    let entries = local::entries(found, shells);
    if entries.is_empty() {
        return menu.item(MenuItem::new(t!("local.none_found").to_string()).disabled(true));
    }
    for (id, name) in entries {
        let icon = local::launch(&id, found, shells)
            .and_then(|l| l.icon)
            .and_then(|i| crate::ui::conn_icons::find(&i))
            .map_or_else(|| Icon::new(IconName::SquareTerminal), |i| i.icon());
        let mut item = MenuItem::new(name).icon(icon);
        if Some(&id) == default.as_ref() {
            item = item.shortcut(t!("local.default").to_string());
        }
        let app = app.clone();
        menu = menu.item(open_anywhere(
            item,
            Rc::new(move |place, window, cx| {
                let (id, split) = (id.clone(), split_of(place));
                app.update(cx, |app, cx| {
                    app.open_local_shell(Some(id), split, window, cx)
                })
                .ok();
            }),
        ));
    }
    menu
}

/// Lets `item` open its entry in three places: a click on the row opens a tab,
/// the two icons at its right end split to the right or below.
fn open_anywhere(item: MenuItem, open: OpenAt) -> MenuItem {
    let (right, below) = (open.clone(), open.clone());
    item.on_click(move |w, cx| open(Place::Tab, w, cx))
        .side(
            IconName::PanelRight,
            t!("local.menu_split_right").to_string(),
            move |w, cx| right(Place::Split(Axis::Horizontal), w, cx),
        )
        .side(
            IconName::PanelBottom,
            t!("local.menu_split_down").to_string(),
            move |w, cx| below(Place::Split(Axis::Vertical), w, cx),
        )
}

/// The split axis of `place` (`None`: a new tab).
pub(super) fn split_of(place: Place) -> Option<Axis> {
    match place {
        Place::Tab => None,
        Place::Split(axis) => Some(axis),
    }
}
