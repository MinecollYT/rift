//! More than one Rift window: tabs torn off into a new window or moved into
//! another one, and what has to reach every window (settings, session
//! counts).
//!
//! Every window is a full Rift window (`RiftApp`: title bar, sidebar, tabs,
//! status bar) sharing one `Workspace` entity. GPUI makes that the simple
//! and robust choice: a second window is one more `open_window` with the
//! same root view, and every shortcut, split, macro and sidebar action works
//! the same there without a second root view to keep in step.
//!
//! A moved tab keeps its views: the `TerminalView` entity (session, screen,
//! scrollback) only changes the window it is drawn in, see
//! `TerminalView::move_to_window`. Nothing reconnects.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Entity, Global, Pixels, Point,
    WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, point, px, size,
};
use gpui_component::{Root, TitleBar};
use rust_i18n::t;

use super::app::{RiftApp, Workspace, open_sessions};
use super::rdp_view::RdpView;
use super::tabs::{Detach, DetachedTab, DropAt, TabsView};
use crate::model::{Backdrop, Settings};
use crate::term::view::TerminalView;

/// Offset of a window opened from the context menu against its source.
const CASCADE: f32 = 32.;

/// One open Rift window.
#[derive(Clone)]
struct Entry {
    window: AnyWindowHandle,
    app: WeakEntity<RiftApp>,
    tabs: WeakEntity<TabsView>,
}

/// The open Rift windows, oldest first. Closed ones drop out on the next
/// registration (their entities are gone, see [`entries`]).
#[derive(Default)]
struct Windows(Vec<Entry>);

impl Global for Windows {}

/// Options of every Rift window. `bounds`: where it opens (`None`: GPUI's
/// default, the first window).
pub fn window_options(backdrop: Backdrop, bounds: Option<Bounds<Pixels>>) -> WindowOptions {
    WindowOptions {
        // The material from the first frame avoids an opaque flash
        // at startup (Acrylic is switched on right after creation).
        window_background: match backdrop {
            Backdrop::Solid => WindowBackgroundAppearance::Opaque,
            _ => WindowBackgroundAppearance::MicaBackdrop,
        },
        window_bounds: bounds.map(WindowBounds::Windowed),
        window_min_size: Some(size(px(640.), px(400.))),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(t!("app.window_title").to_string().into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    }
}

/// Registers the window `app` is the root of.
pub fn register(window: &Window, app: WeakEntity<RiftApp>, tabs: &Entity<TabsView>, cx: &mut App) {
    let list = &mut cx.default_global::<Windows>().0;
    list.retain(|e| e.app.upgrade().is_some());
    list.push(Entry {
        window: window.window_handle(),
        app,
        tabs: tabs.downgrade(),
    });
}

/// The windows that are still open.
fn entries(cx: &App) -> Vec<Entry> {
    cx.try_global::<Windows>()
        .map(|w| {
            w.0.iter()
                .filter(|e| e.app.upgrade().is_some())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Brings the window and tab that show `view` to the front and focuses its
/// pane (a notification was clicked). False if no window shows it.
pub fn focus_view(view: &gpui::AnyView, cx: &mut App) -> bool {
    for e in entries(cx) {
        let Some(tabs) = e.tabs.upgrade() else {
            continue;
        };
        if tabs.update(cx, |t, cx| t.activate_view(view, cx)) {
            e.window
                .update(cx, |_, window, _| window.activate_window())
                .ok();
            return true;
        }
    }
    false
}

/// Live sessions in all windows (an update install ends them all).
pub fn all_open_sessions(cx: &App) -> usize {
    entries(cx)
        .iter()
        .filter_map(|e| e.tabs.upgrade())
        .map(|t| open_sessions(&t, cx))
        .sum()
}

/// Applies changed settings to every window except `except` (the one
/// whose settings tab changed them, which applies them itself).
pub fn broadcast_settings(s: &Settings, except: AnyWindowHandle, cx: &mut App) {
    for e in entries(cx) {
        if e.window == except {
            continue;
        }
        let Some(app) = e.app.upgrade() else {
            continue;
        };
        e.window
            .update(cx, |_, window, cx| {
                app.update(cx, |app, cx| app.apply_settings_here(s, window, cx))
            })
            .ok();
    }
}

/// The window other than `except` whose root has the settings tab open.
pub fn settings_window(
    except: AnyWindowHandle,
    cx: &App,
) -> Option<(AnyWindowHandle, Entity<RiftApp>)> {
    entries(cx).into_iter().find_map(|e| {
        let app = e.app.upgrade()?;
        (e.window != except && app.read(cx).has_settings()).then_some((e.window, app))
    })
}

/// Moves `what` (a tab or a pane) of `from` (in `window`) out: into the
/// Rift window under the drop, or into a new window (at the drop, or next
/// to `window` without one). Runs after the current event, outside any window update.
pub fn tear_off(
    workspace: Entity<Workspace>,
    from: &Entity<TabsView>,
    what: Detach,
    at: Option<DropAt>,
    window: &mut Window,
    cx: &mut App,
) {
    if !from.read(cx).can_detach(what) {
        return;
    }
    let source = window.window_handle();
    let source_bounds = window.bounds();
    let from = from.clone();
    cx.defer(move |cx| {
        let target = at.and_then(|at| window_at(at.screen, source, cx));
        let Some(tab) = from.update(cx, |t, cx| t.take(what, cx)) else {
            return;
        };
        match target {
            Some((handle, tabs)) => {
                let slot = Rc::new(RefCell::new(Some(tab)));
                let moved = handle.update(cx, {
                    let slot = slot.clone();
                    move |_, window, cx| {
                        if let Some(tab) = slot.borrow_mut().take() {
                            adopt(&tabs, tab, window, cx);
                        }
                        window.activate_window();
                    }
                });
                if moved.is_err() {
                    restore(&from, source, &slot, cx);
                }
                close_if_empty(&from, source, cx);
            }
            None => {
                let bounds = new_bounds(at, source_bounds);
                open_with(workspace, tab, bounds, from, source, cx);
            }
        }
    });
}

/// The other Rift window that contains the screen point `p`, with its tabs.
fn window_at(
    p: Point<Pixels>,
    except: AnyWindowHandle,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<TabsView>)> {
    entries(cx).into_iter().find_map(|e| {
        if e.window == except {
            return None;
        }
        let tabs = e.tabs.upgrade()?;
        let bounds = e.window.update(cx, |_, w, _| w.bounds()).ok()?;
        bounds.contains(&p).then_some((e.window, tabs))
    })
}

/// Where a torn-off tab's window opens: the cursor on its first tab at the
/// drop, or cascaded from the source. Same size as the source.
fn new_bounds(at: Option<DropAt>, source: Bounds<Pixels>) -> Bounds<Pixels> {
    let origin = match at {
        Some(at) => at.screen - at.grab,
        None => source.origin + point(px(CASCADE), px(CASCADE)),
    };
    Bounds::new(origin, source.size)
}

/// Puts `tab` into `tabs` of `window` and moves its terminals there.
fn adopt(tabs: &Entity<TabsView>, tab: DetachedTab, window: &mut Window, cx: &mut App) {
    let terminals: Vec<Entity<TerminalView>> = tab
        .views()
        .filter_map(|v: &AnyView| v.clone().downcast::<TerminalView>().ok())
        .collect();
    for t in terminals {
        t.update(cx, |t, cx| t.move_to_window(window, cx));
    }
    let desktops: Vec<Entity<RdpView>> = tab
        .views()
        .filter_map(|v: &AnyView| v.clone().downcast::<RdpView>().ok())
        .collect();
    for d in desktops {
        d.update(cx, |d, cx| d.move_to_window(window, cx));
    }
    tabs.update(cx, |tabs, cx| tabs.insert_tab(tab, cx));
}

/// A move failed (the target window went away): the tab goes back.
fn restore(
    from: &Entity<TabsView>,
    source: AnyWindowHandle,
    slot: &Rc<RefCell<Option<DetachedTab>>>,
    cx: &mut App,
) {
    let Some(tab) = slot.borrow_mut().take() else {
        return;
    };
    let from = from.clone();
    source
        .update(cx, move |_, window, cx| adopt(&from, tab, window, cx))
        .ok();
}

/// The last tab moved out of `source`: close it (nothing in it to confirm).
fn close_if_empty(from: &Entity<TabsView>, source: AnyWindowHandle, cx: &mut App) {
    if from.read(cx).is_empty() {
        source
            .update(cx, |_, window, _| window.remove_window())
            .ok();
    }
}

/// Opens a new Rift window at `bounds` with `tab` in it.
fn open_with(
    workspace: Entity<Workspace>,
    tab: DetachedTab,
    bounds: Bounds<Pixels>,
    from: Entity<TabsView>,
    source: AnyWindowHandle,
    cx: &mut App,
) {
    let settings = workspace.read(cx).config.settings.clone();
    let slot = Rc::new(RefCell::new(Some(tab)));
    let opening = cx.open_window(window_options(settings.backdrop, Some(bounds)), {
        let slot = slot.clone();
        move |window, cx| {
            super::app::apply_window_theme(&settings, window, cx);
            let view = cx.new(|cx| RiftApp::secondary(workspace, window, cx));
            if let Some(tab) = slot.borrow_mut().take() {
                let tabs = view.read(cx).tabs().clone();
                adopt(&tabs, tab, window, cx);
            }
            cx.new(|cx| Root::new(view, window, cx))
        }
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            if let Err(e) = opened {
                eprintln!("could not open a window for the tab: {e:#}");
                restore(&from, source, &slot, cx);
            }
            close_if_empty(&from, source, cx);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_window_puts_the_cursor_on_its_first_tab() {
        let source = Bounds::new(point(px(100.), px(50.)), size(px(1200.), px(800.)));
        let at = DropAt {
            screen: point(px(900.), px(700.)),
            grab: point(px(320.), px(20.)),
        };
        let b = new_bounds(Some(at), source);
        assert_eq!(b.origin, point(px(580.), px(680.)));
        assert_eq!(b.size, source.size);
        // From the context menu: cascaded next to the source.
        let b = new_bounds(None, source);
        assert_eq!(b.origin, point(px(132.), px(82.)));
    }
}
