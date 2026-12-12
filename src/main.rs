// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod i18n;
mod keymap;
#[allow(dead_code)] // consumers arrive in later tasks
mod keys;
mod model;
#[allow(dead_code)] // opened by the main window (Task 10)
mod onboarding;
mod platform;
mod secrets;
mod ssh;
mod store;
#[allow(dead_code)] // renderer and tab wiring arrive in later tasks
mod term;
#[allow(dead_code)] // pane content API is used by the terminal view and sidebar (Tasks 8, 10)
mod ui;
#[allow(dead_code)] // install path is wired up by the settings UI (Task 11)
mod update;

use gpui::{
    App, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, TaskExt, Window,
    WindowBackgroundAppearance, WindowOptions, div, px, size,
};
use gpui_component::sidebar::{Sidebar, SidebarHeader, SidebarMenu};
use gpui_component::{Root, StyledExt, Theme, TitleBar};
use rust_i18n::t;

rust_i18n::i18n!("locales", fallback = "en");

/// Startup load result of config.toml, kept whole so the UI can show the
/// corrupt/unreadable banner and refuse to save over an unreadable file.
#[allow(dead_code)] // read by the settings UI in a later task
struct ConfigLoad(store::LoadResult<model::Config>);

impl gpui::Global for ConfigLoad {}

/// Main window: title bar on top, connection sidebar on the left, tabs right.
struct RiftWindow {
    tabs: Entity<ui::tabs::TabsView>,
}

impl Render for RiftWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // No background on the root so the Mica material shows through.
        div().v_flex().size_full().child(TitleBar::new()).child(
            div()
                .h_flex()
                .flex_1()
                .min_h_0()
                .child(
                    Sidebar::<SidebarMenu>::new("connections")
                        .collapsible(false)
                        .header(SidebarHeader::new().child(t!("sidebar.placeholder").to_string()))
                        .child(SidebarMenu::new()),
                )
                .child(div().flex_1().min_w_0().h_full().child(self.tabs.clone())),
        )
    }
}

/// gpui-component themes are opaque. Clear the window surface and title bar
/// and let the sidebar tint the backdrop, so Mica shows through.
/// Must run again after every theme change (light/dark switch).
fn make_theme_translucent(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    let clear = gpui::transparent_black();
    let sidebar = theme.colors.sidebar.opacity(0.5);
    theme.colors.background = clear;
    theme.tokens.background = clear.into();
    theme.colors.title_bar = clear;
    theme.tokens.title_bar = clear.into();
    theme.colors.sidebar = sidebar;
    theme.tokens.sidebar = sidebar.into();
}

/// Looks for a newer release 5 s after start, off the startup path and on the
/// background executor. Respects `settings.check_updates`.
fn spawn_update_check(cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(5))
            .await;
        cx.background_executor()
            .spawn(async {
                if !update::updates_enabled(&platform::config_dir().join("config.toml")) {
                    return;
                }
                match update::check(env!("CARGO_PKG_VERSION")).await {
                    // TODO(Task 11): show this in settings/About with an install button
                    // that calls update::download_and_install.
                    Ok(Some(rel)) => eprintln!("update available: {}", rel.version),
                    Ok(None) => {}
                    Err(e) => eprintln!("update check skipped: {e:#}"),
                }
            })
            .await;
    })
    .detach();
}

fn main() {
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(|cx: &mut App| {
            // One small TOML read; a missing or broken file falls back to defaults.
            let loaded = store::load::<model::Config>(&platform::config_dir().join("config.toml"));
            i18n::init(i18n::code_for(loaded.value().settings.language));
            gpui_component::init(cx);
            keymap::bind(&loaded.value().settings, cx);
            cx.set_global(ConfigLoad(loaded));
            let options = WindowOptions {
                // Mica from the first frame avoids an opaque flash at startup.
                window_background: WindowBackgroundAppearance::MicaBackdrop,
                window_min_size: Some(size(px(640.), px(400.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(t!("app.window_title").to_string().into()),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            cx.open_window(options, |window, cx| {
                platform::apply_backdrop(window);
                // Follow the system light/dark mode, which also tints Mica.
                Theme::sync_system_appearance(Some(window), cx);
                make_theme_translucent(cx);
                let tabs = cx.new(ui::tabs::TabsView::new);
                let focus = tabs.read(cx).focus_handle().clone();
                window.focus(&focus, cx);
                // Debug builds: open the dev connection right away.
                if cfg!(debug_assertions) && std::env::var_os("RIFT_DEV_CONNECT").is_some() {
                    tabs.update(cx, |tabs, cx| tabs.new_tab(window, cx));
                }
                let view = cx.new(|_| RiftWindow { tabs });
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
            spawn_update_check(cx);
        });
}
