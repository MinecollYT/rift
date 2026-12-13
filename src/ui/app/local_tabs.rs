//! Local shell tabs in the main window: open, split, duplicate and the
//! shell list of the "+" dropdown.

use std::rc::Rc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Window};
use gpui_component::{Icon, IconName, WindowExt as _};
use rust_i18n::t;

use super::{RiftApp, Workspace};
use crate::local::{self, Launch, ShellId};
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

    /// Starts `launch` in a new tab, or next to the focused pane.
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

/// The tab bar's "+" dropdown: local shells and the tools, each in a new
/// tab, split right or split down.
fn local_menu(workspace: Entity<Workspace>, app: gpui::WeakEntity<RiftApp>) -> LocalMenu {
    Rc::new(move |menu: Menu, _: &mut Window, cx: &mut App| {
        local::detect_in_background(cx);
        let mut menu = menu;
        let found = local::detected(cx);
        let shells = workspace.read(cx).config.settings.local_shells.clone();
        // One row per entry: click opens a tab, the two icons at the right
        // split right / below.
        let sides = |item: MenuItem, open: OpenAt| {
            let (a, b) = (open.clone(), open.clone());
            item.on_click(move |w, cx| open(Place::Tab, w, cx))
                .side(
                    IconName::PanelRight,
                    t!("local.menu_split_right").to_string(),
                    move |w, cx| a(Place::Split(Axis::Horizontal), w, cx),
                )
                .side(
                    IconName::PanelBottom,
                    t!("local.menu_split_down").to_string(),
                    move |w, cx| b(Place::Split(Axis::Vertical), w, cx),
                )
        };
        match &found {
            None => {
                menu = menu.item(MenuItem::new(t!("local.detecting").to_string()).disabled(true));
            }
            Some(found) => {
                let default = local::default_id(found, &shells);
                let entries = local::entries(found, &shells);
                if entries.is_empty() {
                    menu =
                        menu.item(MenuItem::new(t!("local.none_found").to_string()).disabled(true));
                }
                for (id, name) in entries {
                    let icon = local::launch(&id, found, &shells)
                        .and_then(|l| l.icon)
                        .and_then(|i| crate::ui::conn_icons::find(&i))
                        .map_or_else(|| Icon::new(IconName::SquareTerminal), |i| i.icon());
                    let mut item = MenuItem::new(name).icon(icon);
                    if Some(&id) == default.as_ref() {
                        item = item.shortcut(t!("local.default").to_string());
                    }
                    let app = app.clone();
                    menu = menu.item(sides(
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
            }
        }
        let tools_app = app.clone();
        menu = menu.separator().item(sides(
            MenuItem::new(t!("tools.title").to_string())
                .icon(crate::ui::conn_icons::connection_icon(Some("wrench"))),
            Rc::new(move |place, window, cx| {
                tools_app
                    .update(cx, |app, cx| app.open_tools_at(place, window, cx))
                    .ok();
            }),
        ));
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

/// The split axis of `place` (`None`: a new tab).
fn split_of(place: Place) -> Option<Axis> {
    match place {
        Place::Tab => None,
        Place::Split(axis) => Some(axis),
    }
}
