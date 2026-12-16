//! Rift, a connection manager and terminal for Windows.
//!
//! The program starts here: command line, config, language, theme and key
//! bindings, then the main window with [`ui::app::RiftApp`] in it. All of this
//! runs before the first frame, so nothing slow belongs here.

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod credentials;
// Opt-in tests against real servers in Docker (scripts/docker-tests.ps1).
#[cfg(test)]
mod docker_tests;
mod hello;
mod i18n;
mod import;
mod keymap;
mod keymgr;
mod keys;
mod link;
mod local;
mod macros;
mod model;
mod onboarding;
mod order;
mod palette;
mod platform;
mod rdp;
mod secrets;
mod share;
mod shell_integration;
mod ssh;
mod store;
mod term;
mod tools;
mod transfer;
mod ui;
mod update;
mod widgets;

use gpui::{App, AppContext, TaskExt};
use gpui_component::{Root, Theme, ThemeRegistry};

// Compiles the locale files into the program and makes `t!` available.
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

/// Adapts the surface colors of the current theme to the window backdrop.
/// gpui-component paints opaque surfaces; with Mica, Acrylic or a background
/// picture the window, title bar and (half) the sidebar become see-through so
/// the backdrop is visible. `Solid` stays opaque, in Rift's own window color. A
/// theme change (light or dark) writes the original colors back, so this must
/// run again after each one.
fn make_theme_translucent(cx: &mut App, backdrop: model::Backdrop) {
    // The style helpers pick other fills on a picture than on Mica.
    cx.set_global(ui::style::PictureBackdrop(
        backdrop == model::Backdrop::Image,
    ));
    let theme = Theme::global_mut(cx);
    if backdrop == model::Backdrop::Solid {
        // A Windows 11 like neutral instead of the theme's pure black/white.
        let bg = ui::style::window_bg(theme.mode.is_dark());
        theme.colors.background = bg;
        theme.tokens.background = bg.into();
        theme.colors.title_bar = bg;
        theme.tokens.title_bar = bg.into();
        return;
    }
    let clear = gpui::transparent_black();
    let sidebar = theme.colors.sidebar.opacity(0.5);
    theme.colors.background = clear;
    theme.tokens.background = clear.into();
    theme.colors.title_bar = clear;
    theme.tokens.title_bar = clear.into();
    theme.colors.sidebar = sidebar;
    theme.tokens.sidebar = sidebar.into();
}

/// The `ssh://` link Rift was started with. The registered link handler passes
/// it as one quoted argument, so it must be the only one. Any second argument
/// means that the command line was tampered with, and the link is ignored.
/// `args` are the arguments without the program name.
fn link_arg(mut args: impl Iterator<Item = String>) -> Option<String> {
    let first = args.next()?;
    (args.next().is_none() && link::is_link(&first) && first.len() <= link::MAX_LEN)
        .then_some(first)
}

/// Deletes every secret Rift stored in Credential Manager, for `rift.exe
/// --purge-secrets`. Returns the exit code of the process (0 = all gone), which
/// the uninstaller writes to its log on failure.
fn purge_secrets() -> i32 {
    match secrets::purge_credentials() {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("purging credentials failed: {e:#}");
            1
        }
    }
}

/// Handles the two special command lines (secret removal and `ssh://` links),
/// then starts the app with one window.
fn main() {
    // Run by the uninstaller when the user chose to remove Rift's data.
    if std::env::args().nth(1).as_deref() == Some("--purge-secrets") {
        std::process::exit(purge_secrets());
    }
    // Started from an ssh:// link: a running Rift of this user takes it.
    // Only then is the pipe touched, so normal starts pay nothing.
    let link = link_arg(std::env::args().skip(1));
    if let Some(url) = &link
        && platform::instance::send(url)
    {
        return;
    }
    gpui_platform::application()
        .with_assets(ui::icons::Assets)
        .run(move |cx: &mut App| {
            // One small TOML read; a missing or broken file falls back to defaults.
            let dir = platform::config_dir();
            let loaded = store::load::<model::Config>(&dir.join("config.toml"));
            i18n::init(i18n::code_for(loaded.value().settings.language));
            init_components(cx);
            // Windows "Show animations" off: GPUI animations render static.
            cx.set_reduce_motion(!platform::animations_enabled());
            // Must stay after every other key binding registration
            // (gpui_component::init above): `bind` snapshots them as the base
            // that `keymap::rebind` restores; later ones are dropped on a rebind.
            keymap::bind(&loaded.value().settings, cx);
            let backdrop = loaded.value().settings.backdrop;
            let options = ui::tab_window::window_options(backdrop, None);
            cx.open_window(options, move |window, cx| {
                // Theme setting (System follows Windows, which also tints
                // Mica), accent color and backdrop material.
                ui::app::apply_window_theme(&loaded.value().settings, window, cx);
                let view = cx.new(|cx| ui::app::RiftApp::new(dir, loaded, window, cx));
                if let Some(url) = link {
                    view.update(cx, |app, _| app.queue_link(url));
                }
                let focus = view.read(cx).initial_focus(cx);
                window.focus(&focus, cx);
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::link_arg;

    fn args(a: &[&str]) -> Option<String> {
        link_arg(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn only_a_lone_link_argument_counts() {
        assert_eq!(args(&["ssh://h"]), Some("ssh://h".into()));
        assert_eq!(args(&["SSH://h"]), Some("SSH://h".into()));
        assert_eq!(args(&[]), None);
        assert_eq!(args(&["--purge-secrets"]), None);
        assert_eq!(args(&["ssh://h", "--purge-secrets"]), None);
        assert_eq!(args(&["--x", "ssh://h"]), None);
        assert_eq!(args(&["C:\\file.txt"]), None);
        assert_eq!(args(&[&format!("ssh://{}", "a".repeat(600))]), None);
    }
}
