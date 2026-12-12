// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod i18n;
#[allow(dead_code)] // wired up by the settings UI (Task 11)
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
mod ui;
#[allow(dead_code)] // install path is wired up by the settings UI (Task 11)
mod update;

use gpui::{App, AppContext, TaskExt, WindowBackgroundAppearance, WindowOptions, px, size};
use gpui_component::{Root, Theme, ThemeRegistry, TitleBar};
use rust_i18n::t;

rust_i18n::i18n!("locales", fallback = "en");

/// `gpui_component::init` with the theme global installed beforehand, with the
/// monospace family spelled "consolas". gpui-component probes whether its
/// default ("Consolas") is installed by also resolving a family that does not
/// exist, and on Windows every missing family makes GPUI rescan the system
/// font collection: about 370 ms of a 680 ms start. DirectWrite matches family
/// names case-insensitively, so this is the same font, ships with every
/// Windows, and the probe is skipped because the name differs from its default.
/// `init` keeps an existing theme global, so the light/dark configs are put
/// back from the registry right after it.
fn init_components(cx: &mut App) {
    let mut theme = Theme::default();
    theme.mono_font_family = "consolas".into();
    cx.set_global(theme);
    gpui_component::init(cx);
    let registry = ThemeRegistry::global(cx);
    let (light, dark) = (
        registry.default_light_theme().clone(),
        registry.default_dark_theme().clone(),
    );
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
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
            let dir = platform::config_dir();
            let loaded = store::load::<model::Config>(&dir.join("config.toml"));
            i18n::init(i18n::code_for(loaded.value().settings.language));
            init_components(cx);
            keymap::bind(&loaded.value().settings, cx);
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
                let view = cx.new(|cx| ui::app::RiftApp::new(dir, loaded, window, cx));
                let focus = view.read(cx).initial_focus(cx);
                window.focus(&focus, cx);
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
            spawn_update_check(cx);
        });
}
