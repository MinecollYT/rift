//! Settings page: every `Settings` field in grouped cards (Appearance,
//! Terminal, Connections, Widgets, Identities, Keyboard, Macros, Profiles,
//! Storage, Updates, About): a flat page list on the left, the page as a
//! centered column of cards with one row per setting. The search field sits
//! in the window title bar ([`SettingsView::search_input`]).
//!
//! [`SettingsView`] edits the app's [`Workspace`] (config.toml is saved on
//! every change) and emits [`SettingsEvent`] so the app can re-apply theme,
//! keymap and terminal look. Profiles and the config folder are changed
//! through the workspace too, so the sidebar follows on its own.
//!
//! How a page comes to be: a `*_page` function describes it as a [`Page`] of
//! [`Section`]s of [`Row`]s, each row with a [`Control`] that knows how to read
//! and write its setting. `render_section` and `render_row` draw that
//! description. Pages are built anew on every render, so they never hold old
//! values; the search and "Reset this page" work on the same description. To add
//! a setting, add a row (with `field!`, or it is not reset with its page).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::menu::{DropdownMenuExt as _, MenuItem};
use super::number::FONT_SIZE;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter,
    Focusable as _, Hsla, InteractiveElement as _, IntoElement, ParentElement, PathPromptOptions,
    Pixels, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, img, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::WindowExt as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState, NumberInput};
use gpui_component::slider::{Slider, SliderEvent, SliderState};
use gpui_component::switch::Switch;
use gpui_component::theme::{Theme, ThemeColor, ThemeMode};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use rust_i18n::t;

use super::app::{self, Workspace};
use super::background;
use super::dialogs;
use super::icons::{self, RiftIcon};
use super::identities::IdentitiesView;
use super::macros::MacroList;
use super::profile_share;
use super::shortcut_recorder::{Recorded, ShortcutField, ShortcutRecorder};
use super::style;
use crate::keymap;
use crate::model::{
    Action, Backdrop, Bell, CopyMode, CursorStyle, KeymapPreset, Macro, PinMode, PlainFtpWarning,
    Rgba, SearchDirection, Settings, Theme as ThemeSetting,
};
use crate::{i18n, platform, store, update};

mod local_page;
mod parts;
mod tools_page;
mod widgets_page;

/// Rift purple, the default accent (from the app icon, `docs/icons/final/rift.svg`).
pub const RIFT_PURPLE: u32 = 0x8344ff;

/// What the host of the settings page has to act on.
#[allow(clippy::large_enum_variant, reason = "rare UI event, cloned once")]
pub enum SettingsEvent {
    /// Settings changed (and were saved if possible): re-apply theme
    /// ([`apply_theme`]), key bindings and terminal look.
    Changed(Settings),
    /// "Show welcome page" on the About page.
    ShowWelcome,
}

/// Accent color for `settings` (Rift purple unless the user picked one).
pub fn accent_color(settings: &Settings) -> Hsla {
    accent_hsla(settings.accent)
}

/// An accent as a theme color, `None` = Rift purple.
fn accent_hsla(accent: Option<Rgba>) -> Hsla {
    match accent {
        None => rgb(RIFT_PURPLE).into(),
        Some(c) => gpui::Rgba {
            r: c.r as f32 / 255.,
            g: c.g as f32 / 255.,
            b: c.b as f32 / 255.,
            a: c.a as f32 / 255.,
        }
        .into(),
    }
}

/// The theme's default family: the font Windows uses for its own UI.
const SYSTEM_FONT: &str = ".SystemUIFont";

/// Switches light/dark (System follows Windows), applies the accent and sets
/// the font for the UI language.
/// The caller re-applies its own theme tweaks (Mica translucency) afterwards.
pub fn apply_theme(settings: &Settings, window: Option<&mut Window>, cx: &mut App) {
    match settings.theme {
        ThemeSetting::System => Theme::sync_system_appearance(window, cx),
        ThemeSetting::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemeSetting::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
    let accent = accent_color(settings);
    Theme::update(cx, |theme| {
        let dark = theme.mode.is_dark();
        // The same family as before costs nothing, so only the languages that
        // name a font of their own pay for loading one.
        theme.font_family = i18n::ui_font().unwrap_or(SYSTEM_FONT).into();
        set_accent(&mut theme.colors, accent);
        raise_contrast(&mut theme.colors, dark);
    });
}

/// Buttons, focus rings and everything else in the accent color.
fn set_accent(c: &mut ThemeColor, accent: Hsla) {
    // Opaque fills (a translucent accent over the light window dropped
    // white text to about 3.6:1); hover and pressed are a shade darker,
    // or lighter when the text on the accent is black (orange, green).
    let fg = style::text_on(accent);
    let toward = if fg == gpui::white() { -1. } else { 1. };
    let shade = |d: f32| Hsla {
        l: (accent.l + toward * d).clamp(0., 1.),
        a: 1.,
        ..accent
    };
    let (hover, active) = (shade(0.05), shade(0.1));
    c.primary = accent;
    c.primary_hover = hover;
    c.primary_active = active;
    c.button_primary = accent;
    c.button_primary_hover = hover;
    c.button_primary_active = active;
    c.primary_foreground = fg;
    c.button_primary_foreground = fg;
    c.ring = accent;
}

/// Replaces the gpui-component colors that have too little contrast.
fn raise_contrast(c: &mut ThemeColor, dark: bool) {
    // Secondary text (descriptions, subtitles, placeholders): at least
    // 4.5:1 on every surface, also on the hover/selected fills (#E5E5E5
    // light, #434343 dark inputs). gpui-component's #737373 / #A3A3A3
    // were 4.27:1 / 3.9:1 there.
    c.muted_foreground = rgb(if dark { 0xb4b4b4 } else { 0x616161 }).into();
    // Text fields and selects: gpui-component draws their 1 px outline in
    // `input`, whose default almost vanishes on Mica. At least 3:1 against
    // the cards (WCAG 1.4.11): about #8A8A8A on light, #6B6B6B on dark.
    c.input = if dark {
        gpui::hsla(0., 0., 1., 0.36)
    } else {
        gpui::hsla(0., 0., 0., 0.46)
    };
    // Selected row of the command palette, the command history and dropdowns:
    // gpui-component's #F5F5F5 / #262626 cannot be told from the popover.
    c.accent = rgb(if dark { 0x434343 } else { 0xe5e5e5 }).into();
    // Off switch track: same rule, the thumb (white) stays readable on it.
    c.switch = rgb(if dark { 0x808080 } else { 0x8a8a8a }).into();
}

/// Named accent choices; `None` = Rift purple.
pub const ACCENTS: [(&str, Option<u32>); 7] = [
    ("settings.accent.rift", None),
    ("editor.color.blue", Some(0x3b82f6)),
    ("editor.color.teal", Some(0x14b8a6)),
    ("editor.color.green", Some(0x22c55e)),
    ("editor.color.orange", Some(0xf97316)),
    ("editor.color.pink", Some(0xec4899)),
    ("editor.color.red", Some(0xef4444)),
];

/// An opaque color from `0xRRGGBB`.
fn rgba_of(hex: u32) -> Rgba {
    Rgba {
        r: (hex >> 16) as u8,
        g: (hex >> 8) as u8,
        b: hex as u8,
        a: 255,
    }
}

/// `t!()` key of an action's label, from its serde name ("new_tab").
pub fn action_key(action: Action) -> String {
    let name = serde_json::to_value(action)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    format!("action.{name}")
}

/// What the user typed into a shortcut field, as an override:
/// `Ok(None)` = unbound, `Err(())` = not a valid key sequence. Spellings
/// like `Strg+Alt+D` are rewritten to Rift's syntax (`ctrl-alt-d`).
pub fn parse_binding_input(text: &str) -> Result<Option<String>, ()> {
    let norm = keymap::normalize_input(text);
    if norm.is_empty() {
        Ok(None)
    } else if keymap::is_valid_binding(&norm) {
        Ok(Some(norm))
    } else {
        Err(())
    }
}

/// Warning for a shortcut whose Ctrl+Alt strokes type a character on the
/// current keyboard layout (AltGr), where that character wins over the
/// shortcut in the terminal and in text fields. `None` if none does.
pub fn altgr_note(binding: &str) -> Option<String> {
    let hits = keymap::altgr_chars(binding, keymap::layout_altgr_char);
    let (stroke, c) = hits.first()?;
    Some(
        t!(
            "settings.shortcut_altgr",
            keys = super::menu::binding_label(stroke),
            char = c.to_string()
        )
        .to_string(),
    )
}

/// Stores `value` as `action`'s override, or drops the override if `value`
/// equals the preset's binding.
pub fn set_binding(settings: &mut Settings, action: Action, value: Option<String>) {
    let preset = keymap::preset(settings.keymap_preset)
        .remove(&action)
        .flatten();
    if value == preset {
        settings.keymap_overrides.remove(&action);
    } else {
        settings.keymap_overrides.insert(action, value);
    }
}

/// Result of "Check now" on this page.
#[derive(Clone)]
enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(update::Release),
    /// The check failed (install failures live in [`Workspace::install`]).
    Failed(String),
}

/// The data behind the page. Config and profiles live in the app's
/// [`Workspace`]; every change goes through it, so the sidebar and this page
/// never save different copies. Field closures of the settings layout read
/// and write through this entity.
pub struct SettingsModel {
    workspace: Entity<Workspace>,
    /// Shown above the page until the next change succeeds.
    error: Option<String>,
    /// Actions whose field holds text that is not a shortcut. Nothing is saved
    /// for them, and the text stays so it can be corrected.
    invalid: BTreeSet<Action>,
    update: UpdateState,
    /// Number of open SSH sessions, asked before an update closes Rift.
    open_sessions: Rc<dyn Fn(&App) -> usize>,
}

impl EventEmitter<SettingsEvent> for SettingsModel {}

impl SettingsModel {
    /// The settings as they are now.
    fn settings<'a>(&self, cx: &'a App) -> &'a Settings {
        &self.workspace.read(cx).config.settings
    }

    /// Changes the settings with `f`, saves them and tells the app. If nothing
    /// changed, nothing happens. If saving is not possible, the change still
    /// applies until Rift closes, and the page says so.
    fn edit(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let language = self.settings(cx).language;
        let result = self.workspace.update(cx, |ws, cx| {
            let r = ws.edit_settings(f);
            if r.is_some() {
                cx.notify();
            }
            r.map(|r| (r, ws.config_writable()))
        });
        let Some((result, writable)) = result else {
            return;
        };
        let settings = self.settings(cx).clone();
        if settings.language != language {
            i18n::init(i18n::code_for(settings.language));
            cx.refresh_windows();
        }
        match result {
            Ok(write) => {
                self.error = None;
                self.write_in_background(write, cx);
            }
            Err(_) if !writable => self.error = Some(t!("settings.error_not_saved").to_string()),
            Err(e) => self.error = Some(save_error(&e)),
        }
        cx.emit(SettingsEvent::Changed(settings));
        cx.notify();
    }

    /// Writes config.toml off the UI thread (detached, so closing the page does
    /// not cancel it); a failure shows up on the page.
    fn write_in_background(&self, write: app::ConfigWrite, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { write.run() })
                .await;
            if let Err(e) = result {
                this.update(cx, |this, cx| this.fail(save_error(&e), cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Shows `msg` above the page.
    fn fail(&mut self, msg: String, cx: &mut Context<Self>) {
        self.error = Some(msg);
        cx.notify();
    }

    /// Runs a profile operation on the workspace and shows its error.
    fn profile_op(
        &mut self,
        op: impl FnOnce(&mut Workspace) -> std::io::Result<()>,
        cx: &mut Context<Self>,
    ) {
        let r = self.workspace.update(cx, |ws, cx| {
            let r = op(ws);
            cx.notify();
            r
        });
        match r {
            Ok(()) => {
                self.error = None;
                cx.notify();
            }
            Err(e) => self.fail(
                t!("settings.profiles.error", error = e.to_string()).to_string(),
                cx,
            ),
        }
    }

    /// "Move...": asks for a folder and moves the whole config there.
    fn move_config_dir(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("settings.storage.move").to_string().into()),
        });
        let pending = self.workspace.read(cx).pending_config_write();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            // Everything is saved on change (a settings write may still be
            // queued), so the files on disk are current.
            let result = cx
                .background_executor()
                .spawn({
                    let dir = dir.clone();
                    async move {
                        pending.run()?;
                        platform::set_config_dir(&dir)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                let moved = result.and_then(|()| {
                    this.error = None;
                    this.workspace.update(cx, |ws, cx| {
                        cx.notify();
                        ws.moved_to(dir)
                    })
                });
                match moved {
                    Ok(()) => cx.notify(),
                    Err(e) => this.fail(
                        t!("settings.storage.error", error = e.to_string()).to_string(),
                        cx,
                    ),
                }
            })
            .ok();
        })
        .detach();
    }

    /// "Choose image...": copies the picked file into the config folder
    /// (off the UI thread) and switches the window background to it.
    fn choose_background(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("settings.background.choose").to_string().into()),
        });
        let dir = self.workspace.read(cx).dir.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move { background::import(&src, &dir) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(name) => this.edit(
                    |s| {
                        s.background_image = Some(name);
                        s.backdrop = Backdrop::Image;
                    },
                    cx,
                ),
                Err(e) => this.fail(
                    t!("settings.background.error", error = format!("{e:#}")).to_string(),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

    /// "Remove image": back to Mica, the copy and the cache are deleted.
    fn remove_background(&mut self, cx: &mut Context<Self>) {
        let dir = self.workspace.read(cx).dir.clone();
        self.edit(
            |s| {
                s.background_image = None;
                s.backdrop = Backdrop::Mica;
            },
            cx,
        );
        cx.background_executor()
            .spawn(async move { background::remove(&dir) })
            .detach();
    }

    /// "Check now" on the updates page.
    fn check_updates_now(&mut self, cx: &mut Context<Self>) {
        // A failed install can be retried after a new check.
        self.workspace.update(cx, |ws, cx| {
            if matches!(ws.install, Some(app::Install::Failed(_))) {
                ws.install = None;
                cx.notify();
            }
        });
        self.update = UpdateState::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { update::check(env!("CARGO_PKG_VERSION")).await })
                .await;
            this.update(cx, |this, cx| {
                this.update = match result {
                    Ok(Some(rel)) => UpdateState::Available(rel),
                    Ok(None) => UpdateState::UpToDate,
                    Err(e) => UpdateState::Failed(format!("{e:#}")),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Install button: the shared install of the app (one at a time, also
    /// guards against the update banner starting a second one).
    fn request_install(model: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let m = model.read(cx);
        let UpdateState::Available(rel) = m.update.clone() else {
            return;
        };
        let open = (m.open_sessions)(cx);
        let workspace = m.workspace.clone();
        app::request_install(&workspace, rel, open, window, cx);
    }

    /// "Restart now" for an update that is already downloaded.
    fn request_restart(model: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let m = model.read(cx);
        let open = (m.open_sessions)(cx);
        let settings = m.workspace.read(cx).config.settings.clone();
        app::request_restart(open, &settings, window, cx);
    }
}

/// Message for a failed write of config.toml.
fn save_error(e: &std::io::Error) -> String {
    t!("settings.error_save", error = e.to_string()).to_string()
}

/// Pages in nav order, for [`SettingsView::with_page`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    Appearance,
    Terminal,
    LocalShells,
    Connections,
    Widgets,
    Identities,
    Keyboard,
    Macros,
    Profiles,
    Storage,
    Updates,
    About,
}

impl SettingsPage {
    /// All pages, in the order of the nav.
    pub(crate) const ALL: [SettingsPage; 12] = [
        SettingsPage::Appearance,
        SettingsPage::Terminal,
        SettingsPage::LocalShells,
        SettingsPage::Connections,
        SettingsPage::Widgets,
        SettingsPage::Identities,
        SettingsPage::Keyboard,
        SettingsPage::Macros,
        SettingsPage::Profiles,
        SettingsPage::Storage,
        SettingsPage::Updates,
        SettingsPage::About,
    ];

    /// Name in the nav and above the page.
    pub(crate) fn title(self) -> String {
        t!(match self {
            SettingsPage::Appearance => "settings.page.appearance",
            SettingsPage::Terminal => "settings.page.terminal",
            SettingsPage::LocalShells => "settings.page.local_shells",
            SettingsPage::Connections => "settings.page.connections",
            SettingsPage::Widgets => "settings.page.widgets",
            SettingsPage::Identities => "settings.page.identities",
            SettingsPage::Keyboard => "settings.page.keyboard",
            SettingsPage::Macros => "settings.page.macros",
            SettingsPage::Profiles => "settings.page.profiles",
            SettingsPage::Storage => "settings.page.storage",
            SettingsPage::Updates => "settings.page.updates",
            SettingsPage::About => "settings.page.about",
        })
        .to_string()
    }

    /// Icon in the nav.
    pub(crate) fn icon(self) -> Icon {
        match self {
            SettingsPage::Appearance => Icon::new(IconName::Palette),
            SettingsPage::Terminal => Icon::new(IconName::SquareTerminal),
            SettingsPage::LocalShells => Icon::new(RiftIcon::Monitor),
            SettingsPage::Connections => Icon::new(IconName::Network),
            SettingsPage::Widgets => Icon::new(RiftIcon::Gauge),
            SettingsPage::Identities => Icon::new(RiftIcon::KeyRound),
            SettingsPage::Keyboard => Icon::new(RiftIcon::Keyboard),
            SettingsPage::Macros => Icon::new(RiftIcon::Zap),
            SettingsPage::Profiles => Icon::new(RiftIcon::Users),
            SettingsPage::Storage => Icon::new(IconName::HardDrive),
            SettingsPage::Updates => Icon::new(IconName::RefreshCw),
            SettingsPage::About => Icon::new(IconName::Info),
        }
    }
}

/// The settings tab: page list on the left, the picked page on the right.
pub struct SettingsView {
    model: Entity<SettingsModel>,
    identities: Entity<IdentitiesView>,
    /// The profile's global macros.
    macros: Entity<MacroList>,
    page: SettingsPage,
    /// One shortcut field per action. Kept for the life of the view, so text
    /// and focus survive a render.
    bindings: BTreeMap<Action, Entity<ShortcutRecorder>>,
    /// Shown in the window title bar while this tab is active.
    search: Entity<InputState>,
    /// UI language the search placeholder was last set in.
    search_locale: String,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
    /// The identities page (screenshot tour).
    #[cfg(feature = "audit-tour")]
    pub fn tour_identities(&self) -> Entity<IdentitiesView> {
        self.identities.clone()
    }

    /// The recorder of the first shortcut row (screenshot tour).
    #[cfg(feature = "audit-tour")]
    pub fn tour_first_recorder(&self) -> Option<Entity<ShortcutRecorder>> {
        self.bindings.values().next().cloned()
    }

    /// Settings of `workspace` (config, profiles, identities of the active
    /// profile). `open_sessions` returns the live SSH session count;
    /// installing an update asks first when it is non-zero.
    pub fn new(
        workspace: Entity<Workspace>,
        open_sessions: impl Fn(&App) -> usize + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let model = cx.new(|_| SettingsModel {
            workspace: workspace.clone(),
            error: None,
            invalid: BTreeSet::new(),
            update: UpdateState::Idle,
            open_sessions: Rc::new(open_sessions),
        });
        let identities = cx.new(|cx| IdentitiesView::new(&workspace, cx));
        let effective = keymap::effective(model.read(cx).settings(cx));
        let macros = Self::global_macros(&model, &workspace, effective.clone(), cx);
        let mut subs = Vec::new();
        let mut bindings = BTreeMap::new();
        for (action, keys) in effective {
            let (recorder, committed) = Self::shortcut_recorder(action, keys, window, cx);
            subs.extend(committed);
            bindings.insert(action, recorder);
        }
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("settings.search_placeholder").to_string())
        });
        subs.push(cx.subscribe(&search, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&model, |_, _, ev: &SettingsEvent, cx| {
            cx.emit(match ev {
                SettingsEvent::Changed(s) => SettingsEvent::Changed(s.clone()),
                SettingsEvent::ShowWelcome => SettingsEvent::ShowWelcome,
            })
        }));
        subs.push(cx.observe_in(&model, window, |this, _, window, cx| {
            this.sync_bindings(window, cx);
            cx.notify();
        }));
        // Changes from elsewhere (sidebar profile switch, welcome page).
        subs.push(cx.observe_in(&workspace, window, |this, ws, window, cx| {
            this.sync_bindings(window, cx);
            let ws = ws.read(cx);
            let list = ws.profile.macros.clone();
            let keymap = keymap::effective(&ws.config.settings);
            this.macros.update(cx, |m, cx| m.sync(&list, keymap, cx));
            cx.notify();
        }));
        Self {
            model,
            identities,
            macros,
            page: SettingsPage::Appearance,
            bindings,
            search,
            search_locale: rust_i18n::locale().to_string(),
            scroll: ScrollHandle::new(),
            _subscriptions: subs,
        }
    }

    /// The editor for the profile's global macros; every change is saved.
    fn global_macros(
        model: &Entity<SettingsModel>,
        workspace: &Entity<Workspace>,
        keymap: super::macros::Keymap,
        cx: &mut Context<Self>,
    ) -> Entity<MacroList> {
        let model = model.downgrade();
        let initial = workspace.read(cx).profile.macros.clone();
        let save = move |list: &[Macro], _: &mut Window, cx: &mut App| {
            let list = list.to_vec();
            model
                .update(cx, |m, cx| {
                    m.profile_op(|ws| ws.set_global_macros(list), cx)
                })
                .ok();
        };
        cx.new(|_| MacroList::new(initial, keymap, Some(save)))
    }

    /// The shortcut field of `action`. A shortcut counts once it is recorded,
    /// or typed and finished with Enter or by leaving the field.
    fn shortcut_recorder(
        action: Action,
        keys: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<ShortcutRecorder>, [Subscription; 2]) {
        let input =
            cx.new(|cx| InputState::new(window, cx).default_value(keys.unwrap_or_default()));
        let typed = cx.subscribe_in(&input, window, move |this, input, ev, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let text = input.read(cx).value().to_string();
                this.commit_binding(action, &text, cx);
            }
        });
        let recorder = cx.new(|cx| ShortcutRecorder::new(input, window, cx));
        let recorded = cx.subscribe(&recorder, move |this, r, _: &Recorded, cx| {
            let text = r.read(cx).input().read(cx).value().to_string();
            this.commit_binding(action, &text, cx);
        });
        (recorder, [typed, recorded])
    }

    /// Opens on `page` instead of Appearance.
    pub fn with_page(mut self, page: SettingsPage) -> Self {
        self.page = page;
        self
    }

    /// Switches to `page` (the settings tab was already open).
    pub fn show_page(&mut self, page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != page {
            self.select_page(page, window, cx);
        }
    }

    /// The search field, rendered by the window's title bar.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    /// Saves `text` as the shortcut of `action`, or marks the field as invalid if
    /// it is not one.
    fn commit_binding(&mut self, action: Action, text: &str, cx: &mut Context<Self>) {
        self.model
            .update(cx, |m, cx| match parse_binding_input(text) {
                Ok(value) => {
                    m.invalid.remove(&action);
                    m.edit(|s| set_binding(s, action, value), cx);
                    cx.notify();
                }
                Err(()) => {
                    m.invalid.insert(action);
                    cx.notify();
                }
            });
    }

    /// Shows the effective bindings in fields the user is not editing.
    fn sync_bindings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let effective = keymap::effective(model.settings(cx));
        let invalid = model.invalid.clone();
        for (action, recorder) in &self.bindings {
            let (input, recording) = {
                let r = recorder.read(cx);
                (r.input().clone(), r.is_recording())
            };
            if invalid.contains(action)
                || recording
                || input.read(cx).focus_handle(cx).is_focused(window)
            {
                continue;
            }
            let want = effective.get(action).cloned().flatten().unwrap_or_default();
            if input.read(cx).value().as_ref() != want {
                input.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
    }

    /// The description of `page` with the current settings.
    fn build_page(&self, page: SettingsPage, cx: &App) -> Page {
        let m = &self.model;
        match page {
            SettingsPage::Appearance => appearance_page(m, cx),
            SettingsPage::Terminal => terminal_page(m, cx),
            SettingsPage::LocalShells => local_page::local_page(m),
            SettingsPage::Connections => connections_page(m, cx),
            SettingsPage::Widgets => widgets_page::widgets_page(m),
            SettingsPage::Identities => identities_page(&self.identities),
            SettingsPage::Keyboard => keyboard_page(m, &self.bindings, cx),
            SettingsPage::Macros => macros_page(&self.macros),
            SettingsPage::Profiles => profiles_page(m),
            SettingsPage::Storage => storage_page(m, cx),
            SettingsPage::Updates => updates_page(m, cx),
            SettingsPage::About => about_page(m),
        }
    }

    /// Shows `page` from the top and ends a search.
    fn select_page(&mut self, page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        if !self.search.read(cx).value().is_empty() {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();
    }

    /// The page list.
    fn render_nav(&self, width: NavWidth, cx: &mut Context<Self>) -> impl IntoElement {
        // Search results come from all pages: no entry is the current one.
        let searching = !self.search.read(cx).value().trim().is_empty();
        div()
            .id("settings-nav")
            .flex_none()
            .w(width.pixels())
            .h_full()
            .v_flex()
            .gap_0p5()
            .px_2()
            .py_3()
            .overflow_y_scroll()
            .children(
                SettingsPage::ALL
                    .into_iter()
                    .map(|page| Self::nav_entry(page, !searching && page == self.page, width, cx)),
            )
    }

    /// One entry of the page list.
    fn nav_entry(
        page: SettingsPage,
        selected: bool,
        width: NavWidth,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let (fg, muted, accent) = (theme.foreground, theme.muted_foreground, theme.primary);
        let selected_bg = style::surfaces(cx).selected;
        let title = page.title();
        div()
            .relative()
            .child(
                Button::new(("settings-nav", page as usize))
                    .ghost()
                    .w_full()
                    .h(px(36.))
                    .px_3()
                    .rounded_md()
                    .text_sm()
                    .text_color(fg)
                    .when(selected, |b| b.bg(selected_bg))
                    // A child instead of icon + label: the button
                    // centers those, the nav is left-aligned.
                    .child(
                        div()
                            .flex_1()
                            .h_flex()
                            .gap_3()
                            .child(page.icon().text_color(if selected { fg } else { muted }))
                            .when(width != NavWidth::Icons, |d| d.child(title.clone())),
                    )
                    .when(width == NavWidth::Icons, |b| b.tooltip(title.clone()))
                    .accessibility_label(title)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select_page(page, window, cx)
                    })),
            )
            .when(selected, |d| {
                // Accent pill on the selected entry, as in Windows 11.
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(10.))
                        .w(px(3.))
                        .h(px(16.))
                        .rounded_full()
                        .bg(accent),
                )
            })
    }

    /// The scrolling area right of the nav: a page, or the search results.
    fn render_content(
        &self,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let body = div().v_flex().w_full().max_w(px(CONTENT_MAX_W)).mx_auto();
        let body = if query.is_empty() {
            self.current_page(body, window, cx)
        } else {
            self.search_results(body, &query, window, cx)
        };
        // Menus opened in here keep their margin to this area.
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(super::menu::area())
            .child(
                div()
                    .id("settings-content")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(narrow, |d| d.px_4())
                    .when(!narrow, |d| d.px_8())
                    .pt_6()
                    .pb_10()
                    .child(body),
            )
            .into_any_element()
    }

    /// Adds the page picked in the nav to `body`.
    fn current_page(&self, body: Div, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let surf = style::surfaces(cx);
        let page = self.build_page(self.page, cx);
        body.child(self.page_header(&page, cx)).children(
            page.sections
                .into_iter()
                .enumerate()
                .map(|(ix, s)| render_section(&self.model, ix, s, &surf, window, cx)),
        )
    }

    /// Page title, and "Reset this page" while something on it was changed.
    fn page_header(&self, page: &Page, cx: &App) -> Div {
        let defaults = Settings::default();
        let current = self.model.read(cx).settings(cx);
        let fields: Vec<Field> = page.fields().copied().collect();
        let changed = fields
            .iter()
            .filter(|f| (f.changed)(current, &defaults))
            .count();
        let model = self.model.clone();
        div()
            .h_flex()
            // The reset button moves below the title when the
            // column is too narrow for both.
            .flex_wrap()
            .items_end()
            .justify_between()
            .gap_x_4()
            .gap_y_1()
            .pb_3()
            .child(style::page_title(self.page.title()))
            .when(changed > 0, |d| {
                d.child(
                    Button::new("reset-page")
                        .ghost()
                        .small()
                        .icon(Icon::new(RiftIcon::RotateCcw))
                        .label(t!("settings.reset_page", count = changed).to_string())
                        .on_click(move |_: &ClickEvent, _, cx| {
                            model.update(cx, |m, cx| {
                                m.invalid.clear();
                                m.edit(
                                    |s| {
                                        let d = Settings::default();
                                        for f in &fields {
                                            (f.reset)(s, &d);
                                        }
                                    },
                                    cx,
                                );
                            })
                        }),
                )
            })
    }

    /// Adds the matching rows of all pages to `body`, in their sections. A
    /// match on a page title keeps that whole page.
    fn search_results(
        &self,
        body: Div,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let surf = style::surfaces(cx);
        let mut body = body.child(style::page_title(t!("settings.search_results").to_string()));
        let mut any = false;
        for page in SettingsPage::ALL {
            let page_title = page.title();
            let page_hit = page_title.to_lowercase().contains(query);
            let sections = self.build_page(page, cx).sections;
            for (ix, mut section) in sections.into_iter().enumerate() {
                if !page_hit && !section.keep_matches(query) {
                    continue;
                }
                any = true;
                section.title = Some(match section.title {
                    Some(t) => format!("{page_title} > {t}"),
                    None => page_title.clone(),
                });
                body = body.child(render_section(
                    &self.model,
                    page as usize * SECTION_IDS_PER_PAGE + ix,
                    section,
                    &surf,
                    window,
                    cx,
                ));
            }
        }
        if any {
            return body;
        }
        body.child(
            div()
                .pt_4()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t!("settings.no_results").to_string()),
        )
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The language can change while this page is open.
        let placeholder = t!("settings.search_placeholder");
        if *rust_i18n::locale() != *self.search_locale {
            self.search_locale = rust_i18n::locale().to_string();
            self.search.update(cx, |s, cx| {
                s.set_placeholder(placeholder.to_string(), window, cx)
            });
        }
        let error = self.model.read(cx).error.clone();
        let danger = cx.theme().danger;
        let nav = NavWidth::for_window(window.viewport_size().width);
        div()
            .v_flex()
            .size_full()
            .when_some(error, |d, e| {
                d.child(
                    div()
                        .px_4()
                        .py_2()
                        .text_sm()
                        .text_color(danger)
                        .bg(danger.opacity(0.08))
                        .child(e),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .h_flex()
                    // Narrow windows give the cards more room.
                    .child(self.render_nav(nav, cx))
                    .child(self.render_content(nav == NavWidth::Icons, window, cx)),
            )
    }
}

/// Window width below which the page list shows icons only, so the cards
/// keep a readable width next to the connection sidebar.
const NAV_ICONS_BELOW: f32 = 880.;

/// Window width below which the page list gets narrower.
const NAV_COMPACT_BELOW: f32 = 1100.;

/// Widest the column of cards gets on large windows.
const CONTENT_MAX_W: f32 = 1000.;

/// Search results show sections of several pages at once. Their element ids are
/// page number times this, plus the section's place on its page.
const SECTION_IDS_PER_PAGE: usize = 100;

/// How much room the page list takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NavWidth {
    Wide,
    Compact,
    Icons,
}

impl NavWidth {
    fn for_window(width: Pixels) -> Self {
        if width < px(NAV_ICONS_BELOW) {
            NavWidth::Icons
        } else if width < px(NAV_COMPACT_BELOW) {
            NavWidth::Compact
        } else {
            NavWidth::Wide
        }
    }

    fn pixels(self) -> Pixels {
        px(match self {
            NavWidth::Wide => 232.,
            NavWidth::Compact => 184.,
            NavWidth::Icons => 52.,
        })
    }
}

// ---- page model ----

/// Reads a setting for its control.
type Get<T> = fn(&Settings) -> T;
/// Writes the value picked in a control.
type Set<T> = fn(&mut Settings, T);
/// Builds an element on every render.
type ElementFn = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
/// Index of the current option of a dropdown.
type ChoiceGet = Rc<dyn Fn(&Settings) -> usize>;
/// Picks the option with this index.
type ChoiceSet = Rc<dyn Fn(&mut Settings, usize)>;

/// One `Settings` field: whether it differs from the default, and how to
/// put the default back (for "Reset this page").
#[derive(Clone, Copy)]
struct Field {
    changed: fn(&Settings, &Settings) -> bool,
    reset: fn(&mut Settings, &Settings),
}

/// `Field` of a `Settings` member: `field!(theme)`.
macro_rules! field {
    ($f:ident) => {
        Some(Field {
            changed: |s, d| s.$f != d.$f,
            reset: |s, d| s.$f = d.$f.clone(),
        })
    };
}

// After `field!`, which it uses.
mod terminal_extras;

/// What sits at the right end of a row.
enum Control {
    /// On/off switch.
    Switch(Get<bool>, Set<bool>),
    /// Dropdown; the value is an index into the labels.
    Choice {
        labels: Vec<SharedString>,
        get: ChoiceGet,
        set: ChoiceSet,
    },
    /// Number field with stepper.
    Number {
        /// Smallest value, largest value, step.
        range: (f64, f64, f64),
        get: Get<f64>,
        set: Set<f64>,
    },
    /// Text field.
    Text(Get<String>, Set<String>),
    /// Any element (buttons, custom inputs).
    Element(ElementFn),
}

/// One setting (or button) with its icon, label and description.
struct Row {
    /// Key of the row's input state; unique within the settings view.
    id: &'static str,
    icon: Option<Icon>,
    label: String,
    description: Option<String>,
    /// Description shown as a warning (shortcut clash) or error.
    note: Option<(String, Hsla)>,
    control: Control,
    /// For "Reset this page"; `None` for rows that do not hold a setting.
    field: Option<Field>,
}

impl Row {
    /// A row labelled with the text of `label_key`.
    fn new(id: &'static str, icon: impl Into<Icon>, label_key: &str, control: Control) -> Self {
        Self {
            id,
            icon: Some(icon.into()),
            label: t!(label_key).to_string(),
            description: None,
            note: None,
            control,
            field: None,
        }
    }

    fn desc(mut self, key: &str) -> Self {
        self.description = Some(t!(key).to_string());
        self
    }

    fn field(mut self, field: Option<Field>) -> Self {
        self.field = field;
        self
    }

    /// Whether the search finds this row. `query` is lower case.
    fn matches(&self, query: &str) -> bool {
        self.label.to_lowercase().contains(query)
            || self
                .description
                .as_deref()
                .is_some_and(|d| d.to_lowercase().contains(query))
    }
}

/// A titled group of rows on one card.
#[derive(Default)]
struct Section {
    title: Option<String>,
    description: Option<String>,
    rows: Vec<Row>,
    /// Free-form card content after the rows (lists, the identities editor).
    wide: Option<ElementFn>,
    /// Draw `wide` without a card around it.
    bare: bool,
}

impl Section {
    fn new() -> Self {
        Self::default()
    }

    fn title(mut self, key: &str) -> Self {
        self.title = Some(t!(key).to_string());
        self
    }

    fn desc(mut self, key: &str) -> Self {
        self.description = Some(t!(key).to_string());
        self
    }

    fn row(mut self, row: Row) -> Self {
        self.rows.push(row);
        self
    }

    /// A list or editor that draws its own card.
    fn list(mut self, f: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.wide = Some(element(f));
        self.bare = true;
        self
    }

    /// Drops the rows that do not match `query`. False if nothing is left to
    /// show; a list has no rows and counts by the section's title.
    fn keep_matches(&mut self, query: &str) -> bool {
        self.rows.retain(|r| r.matches(query));
        let title_hit = || {
            self.title
                .as_deref()
                .is_some_and(|t| t.to_lowercase().contains(query))
        };
        !self.rows.is_empty() || (self.wide.is_some() && title_hit())
    }
}

/// Everything on one settings page.
struct Page {
    sections: Vec<Section>,
    /// Fields without a row of their own (key binding overrides).
    extra: Vec<Field>,
}

impl Page {
    fn new(sections: Vec<Section>) -> Self {
        Self {
            sections,
            extra: Vec::new(),
        }
    }

    /// The settings "Reset this page" puts back.
    fn fields(&self) -> impl Iterator<Item = &Field> {
        self.sections
            .iter()
            .flat_map(|s| s.rows.iter().filter_map(|r| r.field.as_ref()))
            .chain(&self.extra)
    }
}

// ---- rendering ----

/// Draws a section: title, description, the card with its rows, then the free
/// content. `ix` must be unique among the sections shown at once.
fn render_section(
    m: &Entity<SettingsModel>,
    ix: usize,
    section: Section,
    surf: &style::Surfaces,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let has_rows = !section.rows.is_empty();
    let rows: Vec<AnyElement> = section
        .rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| render_row(m, row, i > 0, surf, window, cx))
        .collect();
    div()
        .id(("settings-section", ix))
        .v_flex()
        .w_full()
        .pb_2()
        .when_some(section.title, |d, t| d.child(style::section_title(t)))
        .when_some(section.description, |d, t| {
            d.child(style::section_desc(t, cx))
        })
        .when(has_rows, |d| d.child(style::card(surf).children(rows)))
        .when_some(section.wide, |d, wide| {
            let inner = wide(window, cx);
            if section.bare {
                d.child(inner)
            } else {
                d.child(
                    style::card(surf)
                        .when(has_rows, |d| d.mt_2())
                        .p_4()
                        .child(inner),
                )
            }
        })
        .into_any_element()
}

/// Height of a row with a label and a one-line description; taller ones grow.
const ROW_MIN_H: f32 = 64.;

/// Width of a row's icon column including the gap to the label.
const ROW_ICON_COLUMN: f32 = 36.;

/// Draws one row, with a line above it if `divider` is set.
fn render_row(
    m: &Entity<SettingsModel>,
    row: Row,
    divider: bool,
    surf: &style::Surfaces,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let label: SharedString = row.label.clone().into();
    let control = render_control(m, row.id, &label, row.control, window, cx);
    // The control wraps below the text when the row gets too narrow. The
    // row's left padding includes the icon column so a wrapped control lines
    // up with the label; the icon group pulls itself back by that much.
    div()
        .h_flex()
        .w_full()
        .min_h(px(ROW_MIN_H))
        .flex_wrap()
        .items_center()
        .gap_x_4()
        .gap_y_2()
        .pl(px(16. + ROW_ICON_COLUMN))
        .pr_4()
        .py_2p5()
        .when(divider, |d| d.border_t_1().border_color(surf.divider))
        .child(
            div()
                .h_flex()
                .items_center()
                .flex_1()
                // Below this the control moves to its own line.
                .min_w(px(180. + ROW_ICON_COLUMN))
                .ml(px(-ROW_ICON_COLUMN))
                .child(
                    div()
                        .flex_none()
                        .w(px(ROW_ICON_COLUMN))
                        .pr(px(ROW_ICON_COLUMN - 20.))
                        .flex()
                        .justify_center()
                        .when_some(row.icon, |d, icon| d.child(icon.text_color(muted))),
                )
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().child(label))
                        .when_some(row.description, |d, t| {
                            d.child(div().text_xs().text_color(muted).child(t))
                        })
                        .when_some(row.note, |d, (t, color)| {
                            d.child(div().text_xs().text_color(color).child(t))
                        }),
                ),
        )
        .child(
            div()
                .flex_none()
                .max_w_full()
                .h_flex()
                .gap_2()
                .child(control),
        )
        .into_any_element()
}

/// Width of every settings dropdown, and about how many characters fit.
const SELECT_W: f32 = 180.;
const SELECT_CHARS: usize = 20;

/// The button of a settings dropdown: one fixed width for all of them, a
/// longer label is cut with an ellipsis and shown in full as tooltip.
pub(super) fn select_button(id: impl Into<gpui::ElementId>, current: &str) -> Button {
    Button::new(id)
        .outline()
        .small()
        .w(px(SELECT_W))
        .justify_between()
        .label(current.to_string())
        .when(current.chars().count() > SELECT_CHARS, |b| {
            b.tooltip(current.to_string())
        })
        .dropdown_caret(true)
}

/// Input state of a number or text row, kept across renders by row id.
struct FieldInput {
    input: Entity<InputState>,
    /// The setting value last shown, to pick up changes made elsewhere.
    shown: SharedString,
    _sub: Subscription,
}

/// Number or text input bound to a setting: typing commits on every
/// change, a change from elsewhere (reset) updates the field.
fn field_input(
    id: &'static str,
    value: &SharedString,
    window: &mut Window,
    cx: &mut App,
    make: impl FnOnce(&SharedString, &mut Window, &mut App) -> Entity<InputState>,
    commit: impl Fn(&str, &mut App) + 'static,
) -> Entity<InputState> {
    let state = window.use_keyed_state(
        SharedString::from(format!("settings-input-{id}")),
        cx,
        |window, cx| {
            let input = make(value, window, cx);
            let _sub = cx.subscribe(&input, move |_, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    commit(&text, cx);
                }
            });
            FieldInput {
                input,
                shown: value.clone(),
                _sub,
            }
        },
    );
    state.update(cx, |s, cx| {
        if s.shown != *value {
            s.shown = value.clone();
            let focused = s.input.read(cx).focus_handle(cx).is_focused(window);
            if !focused {
                s.input
                    .update(cx, |i, cx| i.set_value(value.clone(), window, cx));
            }
        }
    });
    state.read(cx).input.clone()
}

/// Draws the control of row `id` and connects it to its setting.
fn render_control(
    m: &Entity<SettingsModel>,
    id: &'static str,
    label: &SharedString,
    control: Control,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let m = m.clone();
    match control {
        Control::Element(f) => f(window, cx),
        Control::Switch(get, set) => {
            let on = get(m.read(cx).settings(cx));
            Switch::new(id)
                .checked(on)
                .accessibility_label(label.clone())
                .on_click(move |v: &bool, _, cx| {
                    let v = *v;
                    m.update(cx, |m, cx| m.edit(|s| set(s, v), cx))
                })
                .into_any_element()
        }
        Control::Choice { labels, get, set } => {
            let ix = get(m.read(cx).settings(cx));
            let current = labels.get(ix).cloned().unwrap_or_default();
            select_button(id, &current)
                .accessibility_label(format!("{label}: {current}"))
                .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                    labels.iter().enumerate().fold(menu, |menu, (i, l)| {
                        let (m, set) = (m.clone(), set.clone());
                        menu.item(MenuItem::new(l.clone()).checked(i == ix).on_click(
                            move |_, cx| {
                                let set = set.clone();
                                m.update(cx, |m, cx| m.edit(|s| set(s, i), cx))
                            },
                        ))
                    })
                })
                .into_any_element()
        }
        Control::Number { range, get, set } => {
            let (min, max, step) = range;
            let spec = super::number::Spec::new(min, max, step);
            let value: SharedString = spec.format(get(m.read(cx).settings(cx))).into();
            let state = field_input(
                id,
                &value,
                window,
                cx,
                move |v, window, cx| {
                    let v = spec.parse(v).unwrap_or(min);
                    super::number::state(v, spec, window, cx)
                },
                move |text, cx| {
                    if let Some(v) = spec.parse(text) {
                        m.update(cx, |m, cx| m.edit(|s| set(s, v), cx));
                    }
                },
            );
            // Dropdowns, number and text fields share one width, so their
            // rows move the control below the label at the same width.
            NumberInput::new(&state)
                .small()
                .w(px(SELECT_W))
                .accessibility_label(label.clone())
                .into_any_element()
        }
        Control::Text(get, set) => {
            let value: SharedString = get(m.read(cx).settings(cx)).into();
            let state = field_input(
                id,
                &value,
                window,
                cx,
                |v, window, cx| cx.new(|cx| InputState::new(window, cx).default_value(v.clone())),
                move |text, cx| {
                    let text = text.to_string();
                    m.update(cx, |m, cx| m.edit(|s| set(s, text), cx));
                },
            );
            Input::new(&state)
                .small()
                .w(px(SELECT_W))
                .aria_label(label.clone())
                .into_any_element()
        }
    }
}

// ---- pages ----

// The options of the dropdowns: value and `t!()` key, in menu order.

const BACKDROPS: &[(Backdrop, &str)] = &[
    (Backdrop::Mica, "settings.backdrop.mica"),
    (Backdrop::Acrylic, "settings.backdrop.acrylic"),
    (Backdrop::Image, "settings.backdrop.image"),
    (Backdrop::Solid, "settings.backdrop.solid"),
];
const THEMES: &[(ThemeSetting, &str)] = &[
    (ThemeSetting::System, "settings.theme.system"),
    (ThemeSetting::Light, "settings.theme.light"),
    (ThemeSetting::Dark, "settings.theme.dark"),
];
const CURSORS: &[(CursorStyle, &str)] = &[
    (CursorStyle::Bar, "settings.cursor.bar"),
    (CursorStyle::Block, "settings.cursor.block"),
    (CursorStyle::Underline, "settings.cursor.underline"),
];
const COPY_MODES: &[(CopyMode, &str)] = &[
    (
        CopyMode::WindowsTerminal,
        "settings.copy_mode.windows_terminal",
    ),
    (CopyMode::Putty, "settings.copy_mode.putty"),
];
const SEARCH_DIRECTIONS: &[(SearchDirection, &str)] = &[
    (
        SearchDirection::NewestFirst,
        "settings.search_direction.newest_first",
    ),
    (
        SearchDirection::OldestFirst,
        "settings.search_direction.oldest_first",
    ),
];
const BELLS: &[(Bell, &str)] = &[
    (Bell::None, "settings.bell.none"),
    (Bell::Visual, "settings.bell.visual"),
    (Bell::Sound, "settings.bell.sound"),
];
const PIN_MODES: &[(PinMode, &str)] = &[
    (PinMode::Lenient, "settings.ftps_pin_mode.lenient"),
    (PinMode::Strict, "settings.ftps_pin_mode.strict"),
];
const PLAIN_FTP_WARNINGS: &[(PlainFtpWarning, &str)] = &[
    (PlainFtpWarning::Always, "settings.plain_ftp_warning.always"),
    (
        PlainFtpWarning::OncePerRun,
        "settings.plain_ftp_warning.once_per_run",
    ),
    (PlainFtpWarning::Never, "settings.plain_ftp_warning.never"),
];
const PRESETS: &[(KeymapPreset, &str)] = &[
    (
        KeymapPreset::WindowsTerminal,
        "settings.preset.windows_terminal",
    ),
    (KeymapPreset::MobaXterm, "settings.preset.mobaxterm"),
    (KeymapPreset::RoyalTs, "settings.preset.royal_ts"),
    (KeymapPreset::Putty, "settings.preset.putty"),
    (KeymapPreset::Tmux, "settings.preset.tmux"),
];

/// Dropdown over `options` (value, label key).
fn choice<T: Copy + PartialEq + 'static>(
    options: &'static [(T, &'static str)],
    get: Get<T>,
    set: Set<T>,
) -> Control {
    let options = options.iter().map(|(v, key)| (*v, t!(*key).to_string()));
    choice_of(options.collect(), get, set)
}

/// Dropdown over `options` (value, label).
fn choice_of<T: Copy + PartialEq + 'static>(
    options: Vec<(T, String)>,
    get: Get<T>,
    set: Set<T>,
) -> Control {
    let values: Rc<[T]> = options.iter().map(|(v, _)| *v).collect();
    let shown = values.clone();
    Control::Choice {
        labels: options.into_iter().map(|(_, label)| label.into()).collect(),
        get: Rc::new(move |s| {
            let v = get(s);
            shown.iter().position(|o| *o == v).unwrap_or(0)
        }),
        set: Rc::new(move |s, ix| {
            if let Some(v) = values.get(ix) {
                set(s, *v)
            }
        }),
    }
}

/// Accent row: the same swatches as on the welcome page.
fn accent_choice(m: &Entity<SettingsModel>) -> Control {
    let m = m.clone();
    Control::Element(element(move |_, cx| {
        let current = m.read(cx).settings(cx).accent;
        let m = m.clone();
        accent_swatches(
            current,
            Rc::new(move |v, _, cx| m.update(cx, |m, cx| m.edit(|s| s.accent = v, cx))),
            cx,
        )
    }))
}

/// Picks an accent (`None`: Rift purple).
pub type PickAccent = Rc<dyn Fn(Option<Rgba>, &mut Window, &mut App)>;

/// The accent picker of Settings and the welcome page: one swatch per
/// named color, plus the custom color from config.toml while it is none of
/// them. Each swatch has its name as tooltip and accessible label.
pub fn accent_swatches(current: Option<Rgba>, pick: PickAccent, cx: &App) -> AnyElement {
    let ring = cx.theme().foreground;
    let named = ACCENTS.iter().any(|(_, hex)| hex.map(rgba_of) == current);
    let custom = (!named)
        .then_some(current)
        .flatten()
        .map(|c| ("settings.accent.custom", Some(c)));
    let swatches = ACCENTS
        .iter()
        .map(|(key, hex)| (*key, hex.map(rgba_of)))
        .chain(custom);
    div()
        .h_flex()
        .flex_wrap()
        .gap_1()
        .children(swatches.enumerate().map(|(i, (key, value))| {
            // Opaque, also for a translucent custom color.
            let color = Hsla {
                a: 1.,
                ..accent_hsla(value)
            };
            let name: SharedString = t!(key).to_string().into();
            let pick = pick.clone();
            let tip = name.clone();
            div()
                .id(("accent", i))
                .size(px(28.))
                .p(px(3.))
                .rounded_full()
                .cursor_pointer()
                .border_2()
                .border_color(if value == current {
                    ring
                } else {
                    gpui::transparent_black()
                })
                .child(div().size_full().rounded_full().bg(color))
                .tooltip(move |window, cx| crate::ui::menu::tip(tip.clone())(window, cx))
                .on_click(move |_: &ClickEvent, window, cx| pick(value, window, cx))
        }))
        .into_any_element()
}

/// Wraps a closure for [`Control::Element`] and [`Section::wide`].
fn element(f: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> ElementFn {
    Rc::new(f)
}

/// Slider state of a percentage row, kept across renders by row id.
struct SliderInput {
    state: Entity<SliderState>,
    /// The setting value last shown, to pick up changes made elsewhere.
    synced: u8,
    _sub: Subscription,
}

/// 0 to 100 slider bound to a setting. Commits when the thumb is released
/// (or moved by a key), so dragging does not write config.toml every frame.
fn percent_slider(
    m: &Entity<SettingsModel>,
    id: &'static str,
    label_key: &'static str,
    get: Get<u8>,
    set: Set<u8>,
) -> Control {
    let m = m.clone();
    Control::Element(element(move |window, cx| {
        let value = get(m.read(cx).settings(cx));
        let holder = window.use_keyed_state(
            SharedString::from(format!("settings-slider-{id}")),
            cx,
            |_, cx| {
                let state = cx.new(|_| {
                    SliderState::new()
                        .min(0.)
                        .max(100.)
                        .step(1.)
                        .default_value(f32::from(value))
                });
                let m = m.clone();
                let _sub = cx.subscribe(&state, move |_, _, ev: &SliderEvent, cx| {
                    if let SliderEvent::Release(v) = ev {
                        let v = v.start().round().clamp(0., 100.) as u8;
                        m.update(cx, |m, cx| {
                            if get(m.settings(cx)) != v {
                                m.edit(|s| set(s, v), cx)
                            }
                        });
                    }
                });
                SliderInput {
                    state,
                    synced: value,
                    _sub,
                }
            },
        );
        let state = holder.read(cx).state.clone();
        // A change from elsewhere (reset page). The thumb may be ahead of
        // the setting while it is dragged, so compare with the last sync.
        if holder.read(cx).synced != value {
            holder.update(cx, |h, _| h.synced = value);
            state.update(cx, |s, cx| s.set_value(f32::from(value), window, cx));
        }
        let shown = state.read(cx).value().start().round() as u8;
        div()
            .h_flex()
            .gap_3()
            .child(
                div()
                    .w(px(160.))
                    .child(Slider::new(&state).accessibility_label(t!(label_key).to_string())),
            )
            .child(
                div()
                    .w(px(36.))
                    .text_sm()
                    .text_right()
                    .child(shown.to_string()),
            )
            .into_any_element()
    }))
}

/// Picture row: file state, "Choose image..." and "Remove image".
fn background_image_row(m: &Entity<SettingsModel>, cx: &App) -> Row {
    let has_image = m.read(cx).settings(cx).background_image.is_some();
    let model = m.clone();
    Row::new(
        "background-image",
        RiftIcon::Image,
        "settings.background.image",
        Control::Element(element(move |_, cx| {
            let has_image = model.read(cx).settings(cx).background_image.is_some();
            let (choose, remove) = (model.clone(), model.clone());
            div()
                .h_flex()
                .gap_2()
                .when(has_image, |d| {
                    d.child(
                        Button::new("background-remove")
                            .ghost()
                            .small()
                            .label(t!("settings.background.remove").to_string())
                            .on_click(move |_: &ClickEvent, _, cx| {
                                remove.update(cx, |m, cx| m.remove_background(cx))
                            }),
                    )
                })
                .child(
                    Button::new("background-choose")
                        .outline()
                        .small()
                        .label(t!("settings.background.choose").to_string())
                        .on_click(move |_: &ClickEvent, _, cx| {
                            choose.update(cx, |m, cx| m.choose_background(cx))
                        }),
                )
                .into_any_element()
        })),
    )
    .desc(if has_image {
        "settings.background.chosen"
    } else {
        "settings.background.none"
    })
}

/// Picture, blur and dimming; shown while the window background is a picture.
fn background_section(m: &Entity<SettingsModel>, cx: &App) -> Section {
    Section::new()
        .title("settings.background.title")
        .row(background_image_row(m, cx))
        .row(
            Row::new(
                "background-blur",
                RiftIcon::Droplet,
                "settings.background.blur",
                percent_slider(
                    m,
                    "background-blur",
                    "settings.background.blur",
                    |s| s.background_blur,
                    |s, v| s.background_blur = v,
                ),
            )
            .desc("settings.background.blur_desc")
            .field(field!(background_blur)),
        )
        .row(
            Row::new(
                "background-dim",
                RiftIcon::SunDim,
                "settings.background.dim",
                percent_slider(
                    m,
                    "background-dim",
                    "settings.background.dim",
                    |s| s.background_dim,
                    |s, v| s.background_dim = v,
                ),
            )
            .desc("settings.background.dim_desc")
            .field(field!(background_dim)),
        )
}

/// Language, theme, window background and accent.
fn appearance_page(m: &Entity<SettingsModel>, cx: &App) -> Page {
    let picture = m.read(cx).settings(cx).backdrop == Backdrop::Image;
    let mut sections = vec![
        Section::new()
            .row(
                Row::new(
                    "language",
                    RiftIcon::Languages,
                    "settings.language.label",
                    choice_of(
                        i18n::choices(t!("settings.language.system").to_string()),
                        |s| s.language,
                        |s, v| s.language = v,
                    ),
                )
                .desc("settings.language.desc")
                .field(field!(language)),
            )
            .row(
                Row::new(
                    "theme",
                    RiftIcon::SunMoon,
                    "settings.theme.label",
                    choice(THEMES, |s| s.theme, |s, v| s.theme = v),
                )
                .desc("settings.theme.desc")
                .field(field!(theme)),
            )
            .row(
                Row::new(
                    "backdrop",
                    RiftIcon::Layers,
                    "settings.backdrop.label",
                    choice(BACKDROPS, |s| s.backdrop, |s, v| s.backdrop = v),
                )
                .desc("settings.backdrop.desc")
                .field(field!(backdrop)),
            )
            .row(
                Row::new(
                    "accent",
                    IconName::Palette,
                    "settings.accent.label",
                    accent_choice(m),
                )
                .desc("settings.accent.desc")
                .field(field!(accent)),
            ),
    ];
    if picture {
        sections.push(background_section(m, cx));
    }
    Page::new(sections)
}

/// Font, cursor, behavior, shell integration, session log and highlighting. The
/// last three are in `terminal_extras`.
fn terminal_page(m: &Entity<SettingsModel>, cx: &App) -> Page {
    let mut page = Page::new(vec![
        font_section(),
        cursor_section(),
        behavior_section(),
        terminal_extras::shell_integration_section(m),
        terminal_extras::log_section(cx),
    ]);
    page.sections.extend(terminal_extras::highlight_sections(m));
    page.extra.push(terminal_extras::highlight_extra());
    page
}

/// Family, size and line height.
fn font_section() -> Section {
    Section::new()
        .title("settings.group.font")
        .row(
            Row::new(
                "font-family",
                RiftIcon::Type,
                "settings.font_family",
                Control::Text(|s| s.font_family.clone(), |s, v| s.font_family = v),
            )
            .desc("settings.font_family_desc")
            .field(field!(font_family)),
        )
        .row(
            Row::new(
                "font-size",
                IconName::ALargeSmall,
                "settings.font_size",
                Control::Number {
                    range: (FONT_SIZE.min, FONT_SIZE.max, FONT_SIZE.step),
                    get: |s| s.font_size as f64,
                    set: |s, v| s.font_size = v as f32,
                },
            )
            .field(field!(font_size)),
        )
        .row(
            Row::new(
                "line-height",
                RiftIcon::MoveVertical,
                "settings.line_height",
                Control::Number {
                    range: (0.8, 3.0, 0.1),
                    get: |s| (s.line_height as f64 * 10.).round() / 10.,
                    set: |s, v| s.line_height = v as f32,
                },
            )
            .field(field!(line_height)),
        )
}

/// Cursor shape and blinking.
fn cursor_section() -> Section {
    Section::new()
        .title("settings.group.cursor")
        .row(
            Row::new(
                "cursor",
                RiftIcon::TextCursor,
                "settings.cursor.label",
                choice(CURSORS, |s| s.cursor, |s, v| s.cursor = v),
            )
            .field(field!(cursor)),
        )
        .row(
            Row::new(
                "cursor-blink",
                RiftIcon::Timer,
                "settings.cursor_blink",
                Control::Switch(|s| s.cursor_blink, |s, v| s.cursor_blink = v),
            )
            .field(field!(cursor_blink)),
        )
}

/// Scrollback, copying, search direction and bell.
fn behavior_section() -> Section {
    Section::new()
        .title("settings.group.behavior")
        .row(
            Row::new(
                "scrollback",
                RiftIcon::ScrollText,
                "settings.scrollback",
                Control::Number {
                    range: (0., 1_000_000., 1000.),
                    get: |s| s.scrollback as f64,
                    set: |s, v| s.scrollback = v as usize,
                },
            )
            .desc("settings.scrollback_hint")
            .field(field!(scrollback)),
        )
        .row(
            Row::new(
                "copy-mode",
                RiftIcon::Clipboard,
                "settings.copy_mode.label",
                choice(COPY_MODES, |s| s.copy_mode, |s, v| s.copy_mode = v),
            )
            .desc("settings.copy_mode_hint")
            .field(field!(copy_mode)),
        )
        .row(
            Row::new(
                "search-direction",
                RiftIcon::MoveVertical,
                "settings.search_direction.label",
                choice(
                    SEARCH_DIRECTIONS,
                    |s| s.search_direction,
                    |s, v| s.search_direction = v,
                ),
            )
            .desc("settings.search_direction_hint")
            .field(field!(search_direction)),
        )
        .row(
            Row::new(
                "bell",
                IconName::Bell,
                "settings.bell.label",
                choice(BELLS, |s| s.bell, |s, v| s.bell = v),
            )
            .desc("settings.bell.desc")
            .field(field!(bell)),
        )
}

/// Defaults for new connections, security, Windows Hello, file transfer, closing
/// and the network tools.
fn connections_page(m: &Entity<SettingsModel>, cx: &App) -> Page {
    Page::new(vec![
        new_connections_section(),
        security_section(),
        hello_section(m, cx),
        file_transfer_section(),
        Section::new().title("settings.group.closing").row(
            Row::new(
                "confirm-close",
                RiftIcon::ShieldAlert,
                "settings.confirm_close",
                Control::Switch(|s| s.confirm_close, |s, v| s.confirm_close = v),
            )
            .desc("settings.confirm_close_desc")
            .field(field!(confirm_close)),
        ),
        tools_page::tools_section(),
    ])
}

/// What a new connection starts with, the connect timeout and ssh:// links.
fn new_connections_section() -> Section {
    Section::new()
        .title("settings.group.defaults")
        .desc("settings.defaults_hint")
        .row(
            Row::new(
                "default-port",
                RiftIcon::Hash,
                "settings.default_port",
                Control::Number {
                    range: (1., 65535., 1.),
                    get: |s| s.default_port as f64,
                    set: |s, v| s.default_port = v as u16,
                },
            )
            .field(field!(default_port)),
        )
        .row(
            Row::new(
                "default-user",
                RiftIcon::UserRound,
                "settings.default_user",
                Control::Text(
                    |s| s.default_user.clone(),
                    |s, v| s.default_user = v.trim().into(),
                ),
            )
            .field(field!(default_user)),
        )
        .row(
            Row::new(
                "default-keepalive",
                RiftIcon::HeartPulse,
                "settings.default_keepalive",
                Control::Number {
                    range: (0., 3600., 5.),
                    get: |s| s.default_keepalive_secs as f64,
                    set: |s, v| s.default_keepalive_secs = v as u32,
                },
            )
            .desc("editor.keepalive_hint")
            .field(field!(default_keepalive_secs)),
        )
        .row(
            Row::new(
                "connect-timeout",
                RiftIcon::Hourglass,
                "settings.connect_timeout",
                Control::Number {
                    range: (1., 300., 1.),
                    get: |s| s.connect_timeout_secs as f64,
                    set: |s, v| s.connect_timeout_secs = v as u32,
                },
            )
            .field(field!(connect_timeout_secs)),
        )
        .row(
            Row::new(
                "ssh-link-handler",
                RiftIcon::Zap,
                "settings.ssh_link_handler",
                Control::Switch(|s| s.ssh_link_handler, |s, v| s.ssh_link_handler = v),
            )
            .desc("settings.ssh_link_handler_desc")
            .field(field!(ssh_link_handler)),
        )
}

/// Unlocked keys, keys on network paths and agent forwarding.
fn security_section() -> Section {
    Section::new()
        .title("settings.group.security")
        .row(
            Row::new(
                "remember-unlocked-keys",
                RiftIcon::Lock,
                "settings.remember_unlocked_keys",
                Control::Switch(
                    |s| s.remember_unlocked_keys,
                    |s, v| s.remember_unlocked_keys = v,
                ),
            )
            .desc("settings.remember_unlocked_keys_desc")
            .field(field!(remember_unlocked_keys)),
        )
        .row(
            Row::new(
                "allow-network-key-paths",
                RiftIcon::ShieldAlert,
                "settings.allow_network_key_paths",
                Control::Switch(
                    |s| s.allow_network_key_paths,
                    |s, v| s.allow_network_key_paths = v,
                ),
            )
            .desc("settings.allow_network_key_paths_desc")
            .field(field!(allow_network_key_paths)),
        )
        .row(
            Row::new(
                "forward-agent-default",
                RiftIcon::ShieldAlert,
                "settings.forward_agent_default",
                Control::Switch(
                    |s| s.forward_agent_default,
                    |s, v| s.forward_agent_default = v,
                ),
            )
            .desc("settings.forward_agent_default_desc")
            .field(field!(forward_agent_default)),
        )
}

/// FTPS certificates, the plain FTP warning and the file panel.
fn file_transfer_section() -> Section {
    Section::new()
        .title("settings.group.file_transfer")
        .row(
            Row::new(
                "ftps-pin-mode",
                RiftIcon::Lock,
                "settings.ftps_pin_mode",
                choice(PIN_MODES, |s| s.ftps_pin_mode, |s, v| s.ftps_pin_mode = v),
            )
            .desc("settings.ftps_pin_mode_desc")
            .field(field!(ftps_pin_mode)),
        )
        .row(
            Row::new(
                "plain-ftp-warning",
                RiftIcon::ShieldAlert,
                "settings.plain_ftp_warning",
                choice(
                    PLAIN_FTP_WARNINGS,
                    |s| s.plain_ftp_warning,
                    |s, v| s.plain_ftp_warning = v,
                ),
            )
            .desc("settings.plain_ftp_warning_desc")
            .field(field!(plain_ftp_warning)),
        )
        .row(
            Row::new(
                "follow-terminal-dir",
                RiftIcon::Folders,
                "settings.follow_terminal_dir",
                Control::Switch(|s| s.follow_terminal_dir, |s, v| s.follow_terminal_dir = v),
            )
            .desc("settings.follow_terminal_dir_desc")
            .field(field!(follow_terminal_dir)),
        )
        .row(
            Row::new(
                "editor-path",
                RiftIcon::SquarePen,
                "settings.editor_path",
                Control::Text(
                    |s| s.editor_path.clone(),
                    |s, v| s.editor_path = v.trim().into(),
                ),
            )
            .desc("settings.editor_path_desc")
            .field(field!(editor_path)),
        )
        .row(
            Row::new(
                "edit-max-mb",
                RiftIcon::Gauge,
                "settings.edit_max_mb",
                Control::Number {
                    range: (0., 10240., 5.),
                    get: |s| s.edit_max_mb as f64,
                    set: |s, v| s.edit_max_mb = v as u32,
                },
            )
            .desc("settings.edit_max_mb_desc")
            .field(field!(edit_max_mb)),
        )
}

/// Row of one action: the recorder and "back to the preset's shortcut".
fn shortcut_row(
    m: &Entity<SettingsModel>,
    action: Action,
    recorder: &Entity<ShortcutRecorder>,
    effective: &super::macros::Keymap,
    cx: &App,
) -> Row {
    let overridden = m
        .read(cx)
        .settings(cx)
        .keymap_overrides
        .contains_key(&action);
    let key = action_key(action);
    let label = t!(&key).to_string();
    let (recorder, m_reset) = (recorder.clone(), m.clone());
    let control = element(move |_, _| {
        let m = m_reset.clone();
        div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .w(px(232.))
                    .child(ShortcutField::new(&recorder, label.clone()).small()),
            )
            .child(
                parts::icon_button(
                    ("reset-binding", action as usize),
                    RiftIcon::RotateCcw,
                    t!("settings.reset").to_string(),
                )
                .disabled(!overridden)
                .on_click(move |_: &ClickEvent, _, cx| {
                    m.update(cx, |m, cx| {
                        m.invalid.remove(&action);
                        m.edit(|s| drop(s.keymap_overrides.remove(&action)), cx);
                        cx.notify();
                    })
                }),
            )
            .into_any_element()
    });
    let mut row = Row::new(
        "binding",
        RiftIcon::Keyboard,
        &key,
        Control::Element(control),
    );
    row.note = shortcut_note(m.read(cx), action, overridden, effective, cx);
    row
}

/// What to say about the shortcut of `action`, the most important thing only:
/// not a valid shortcut, used twice, types a character, changed by the user.
fn shortcut_note(
    model: &SettingsModel,
    action: Action,
    overridden: bool,
    effective: &super::macros::Keymap,
    cx: &App,
) -> Option<(String, Hsla)> {
    let theme = cx.theme();
    if model.invalid.contains(&action) {
        return Some((t!("settings.shortcut_invalid").to_string(), theme.danger));
    }
    let clashes = keymap::clashes_with(effective, action);
    if !clashes.is_empty() {
        let names: Vec<String> = clashes
            .iter()
            .map(|a| t!(action_key(*a)).to_string())
            .collect();
        return Some((
            t!("settings.shortcut_clash", actions = names.join(", ")).to_string(),
            theme.warning,
        ));
    }
    let keys = effective.get(&action).and_then(|k| k.as_deref());
    if let Some(text) = keys.and_then(altgr_note) {
        return Some((text, theme.warning));
    }
    overridden.then(|| {
        (
            t!("settings.shortcut_custom").to_string(),
            theme.muted_foreground,
        )
    })
}

/// Preset and one row per action. Resetting the page also drops all shortcuts the
/// user changed.
fn keyboard_page(
    m: &Entity<SettingsModel>,
    bindings: &BTreeMap<Action, Entity<ShortcutRecorder>>,
    cx: &App,
) -> Page {
    let effective = keymap::effective(m.read(cx).settings(cx));
    let mut shortcuts = Section::new()
        .title("settings.group.shortcuts")
        .desc("settings.shortcuts_hint");
    for (action, recorder) in bindings {
        shortcuts = shortcuts.row(shortcut_row(m, *action, recorder, &effective, cx));
    }
    let mut page = Page::new(vec![
        Section::new().row(
            Row::new(
                "preset",
                RiftIcon::Keyboard,
                "settings.preset.label",
                choice(PRESETS, |s| s.keymap_preset, |s, v| s.keymap_preset = v),
            )
            .desc("settings.preset_hint")
            .field(field!(keymap_preset)),
        ),
        shortcuts,
    ]);
    page.extra.push(Field {
        changed: |s, _| !s.keymap_overrides.is_empty(),
        reset: |s, _| s.keymap_overrides.clear(),
    });
    page
}

/// The profiles, "New profile" and "Import".
fn profiles_page(m: &Entity<SettingsModel>) -> Page {
    let (list, new, import) = (m.clone(), m.clone(), m.clone());
    Page::new(vec![
        Section::new()
            .desc("settings.profiles.hint")
            .list(move |_, cx| profile_list(&list, cx)),
        Section::new().row(Row::new(
            "new-profile",
            IconName::Plus,
            "settings.profiles.new",
            parts::button(
                "new-profile",
                "settings.profiles.create",
                move |window, cx| {
                    let m = new.clone();
                    ask_profile_name(
                        window,
                        cx,
                        t!("settings.profiles.new").to_string(),
                        String::new(),
                        move |name, cx| {
                            profile_op(&m, cx, |ws| store::create_profile(&ws.dir, &name))
                        },
                    );
                },
            ),
        )),
        Section::new().row(
            Row::new(
                "import-profile",
                IconName::Inbox,
                "share.import",
                parts::button(
                    "import-profile",
                    "share.import_button",
                    move |window, cx| {
                        let ws = import.read(cx).workspace.clone();
                        profile_share::import(ws, window, cx);
                    },
                ),
            )
            .desc("share.import_desc"),
        ),
    ])
}

/// [`SettingsModel::profile_op`] for click handlers.
fn profile_op(
    m: &Entity<SettingsModel>,
    cx: &mut App,
    op: impl FnOnce(&mut Workspace) -> std::io::Result<()>,
) {
    m.update(cx, |m, cx| m.profile_op(op, cx))
}

/// Asks for a profile name; `on_name` runs only on OK.
fn ask_profile_name(
    window: &mut Window,
    cx: &mut App,
    title: String,
    initial: String,
    on_name: impl Fn(String, &mut App) + 'static,
) {
    dialogs::text_prompt(
        window,
        cx,
        dialogs::TextPrompt {
            title,
            label: t!("settings.profiles.name").to_string(),
            initial,
            masked: false,
            ok_label: t!("common.ok").to_string(),
        },
        move |name, _, cx| {
            if let Some(name) = name {
                on_name(name.trim().to_string(), cx);
            }
        },
    );
}

/// One card row per profile: name, "Active" badge, actions.
fn profile_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let ws = m.read(cx).workspace.read(cx);
    let active = ws.profile_name.clone();
    let names = ws.profile_names();
    let surf = style::surfaces(cx);
    style::card(&surf)
        .w_full()
        .children(names.into_iter().enumerate().map(|(ix, name)| {
            let is_active = name == active;
            // The actions wrap below the name (and among themselves) when the
            // card gets narrow.
            div()
                .h_flex()
                .flex_wrap()
                .min_h(px(56.))
                .gap_x_2()
                .gap_y_1()
                .px_4()
                .py_2()
                .when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
                .child(profile_title(&name, is_active, cx))
                .child(profile_actions(m, ix, &name, is_active))
        }))
        .into_any_element()
}

/// Icon, name and the "Active" badge.
fn profile_title(name: &str, is_active: bool, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .h_flex()
        .flex_1()
        .min_w(px(120.))
        .gap_2()
        .child(
            div()
                .flex_none()
                .w(px(20.))
                .mr_2()
                .flex()
                .justify_center()
                .child(Icon::new(IconName::User).text_color(theme.muted_foreground)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .when(is_active, |d| d.font_semibold())
                .child(store::profile_label(name)),
        )
        .when(is_active, |d| {
            d.child(
                div()
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .text_xs()
                    .bg(theme.primary.opacity(0.15))
                    .child(t!("settings.profiles.active").to_string()),
            )
        })
}

/// Switch to, rename, duplicate, export and delete. The active profile cannot
/// be deleted.
fn profile_actions(m: &Entity<SettingsModel>, ix: usize, name: &str, is_active: bool) -> Div {
    type OnClick = fn(&Entity<SettingsModel>, &str, &mut Window, &mut App);
    let click = |action: OnClick| {
        let (m, name) = (m.clone(), name.to_string());
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| action(&m, &name, window, cx)
    };
    let icon_button = |id: &'static str, icon: Icon, key: &str, action: OnClick| {
        parts::icon_button((id, ix), icon, t!(key).to_string()).on_click(click(action))
    };
    div()
        .h_flex()
        .flex_wrap()
        .max_w_full()
        .gap_2()
        .when(!is_active, |d| {
            d.child(
                Button::new(("activate", ix))
                    .small()
                    .label(t!("settings.profiles.activate").to_string())
                    .on_click(click(|m, name, _, cx| {
                        profile_op(m, cx, |ws| ws.switch_profile(name))
                    })),
            )
        })
        .child(icon_button(
            "rename",
            Icon::new(RiftIcon::Pencil),
            "settings.profiles.rename",
            rename_profile,
        ))
        .child(icon_button(
            "duplicate",
            Icon::new(RiftIcon::CopyPlus),
            "settings.profiles.duplicate",
            duplicate_profile,
        ))
        .child(icon_button(
            "export",
            Icon::new(RiftIcon::Download),
            "share.export",
            |m, name, window, cx| {
                let ws = m.read(cx).workspace.clone();
                profile_share::export(ws, name.to_string(), window, cx);
            },
        ))
        .child(
            icon_button(
                "delete",
                Icon::new(IconName::Delete),
                "common.delete",
                delete_profile,
            )
            .disabled(is_active),
        )
}

/// Asks for the new name and renames the profile.
fn rename_profile(m: &Entity<SettingsModel>, name: &str, window: &mut Window, cx: &mut App) {
    let (m, from) = (m.clone(), name.to_string());
    ask_profile_name(
        window,
        cx,
        t!("settings.profiles.rename").to_string(),
        from.clone(),
        move |to, cx| profile_op(&m, cx, |ws| ws.rename_profile(&from, &to)),
    );
}

/// Asks for a name and copies the profile.
fn duplicate_profile(m: &Entity<SettingsModel>, name: &str, window: &mut Window, cx: &mut App) {
    let (m, from) = (m.clone(), name.to_string());
    ask_profile_name(
        window,
        cx,
        t!("settings.profiles.duplicate").to_string(),
        format!("{from} 2"),
        move |to, cx| profile_op(&m, cx, |ws| ws.duplicate_profile(&from, &to)),
    );
}

/// Deletes the profile after a confirmation.
fn delete_profile(m: &Entity<SettingsModel>, name: &str, window: &mut Window, cx: &mut App) {
    let (m, name) = (m.clone(), name.to_string());
    dialogs::confirm(
        window,
        cx,
        t!("settings.profiles.delete_title").to_string(),
        t!(
            "settings.profiles.delete_body",
            name = store::profile_label(&name)
        )
        .to_string(),
        t!("common.delete").to_string(),
        move |_, cx| profile_op(&m, cx, |ws| ws.delete_profile(&name)),
    );
}

/// Where the config folder is, and moving it.
fn storage_page(m: &Entity<SettingsModel>, cx: &App) -> Page {
    let dir = m.read(cx).workspace.read(cx).dir.display().to_string();
    let m = m.clone();
    let mut row = Row::new(
        "config-folder",
        IconName::FolderOpen,
        "settings.storage.folder",
        Control::Element(element(move |_, _| {
            let m = m.clone();
            // Portable mode keeps the config next to rift.exe; moving is refused.
            let portable = platform::portable_mode();
            Button::new("move-config")
                .label(t!("settings.storage.move").to_string())
                .disabled(portable)
                .when(portable, |b| {
                    b.tooltip(t!("settings.storage.portable").to_string())
                })
                .on_click(move |_: &ClickEvent, _, cx| m.update(cx, |m, cx| m.move_config_dir(cx)))
                .into_any_element()
        })),
    );
    // A disabled button shows no tooltip everywhere: say why in the row too.
    row.description = Some(if platform::portable_mode() {
        format!("{dir}\n{}", t!("settings.storage.portable"))
    } else {
        dir
    });
    Page::new(vec![Section::new().desc("settings.storage.hint").row(row)])
}

/// Automatic checks and installs, and the state of the current update.
fn updates_page(m: &Entity<SettingsModel>, cx: &App) -> Page {
    let status_text = update_status(m.read(cx), cx);
    let status = m.clone();
    Page::new(vec![
        Section::new()
            .row(
                Row::new(
                    "check-updates",
                    IconName::RefreshCw,
                    "settings.check_updates",
                    Control::Switch(|s| s.check_updates, |s, v| s.check_updates = v),
                )
                .desc("settings.check_updates_hint")
                .field(field!(check_updates)),
            )
            .row(
                Row::new(
                    "auto-install-updates",
                    RiftIcon::Download,
                    "settings.auto_install_updates",
                    Control::Switch(
                        |s| s.auto_install_updates,
                        |s, v| s.auto_install_updates = v,
                    ),
                )
                .desc("settings.auto_install_updates_hint")
                .field(field!(auto_install_updates)),
            )
            .row(Row {
                description: Some(status_text),
                ..Row::new(
                    "update-status",
                    RiftIcon::Download,
                    "settings.updates.status",
                    Control::Element(element(move |_, cx| update_buttons(&status, cx))),
                )
            }),
    ])
}

/// "Restart now" or "Install", whichever is next, and "Check now".
fn update_buttons(m: &Entity<SettingsModel>, cx: &App) -> AnyElement {
    let model = m.read(cx);
    let install = &model.workspace.read(cx).install;
    let running = matches!(install, Some(app::Install::Running));
    let busy = running || matches!(model.update, UpdateState::Checking);
    let ready = update::pending_version().is_some();
    let installable =
        !ready && install.is_none() && matches!(model.update, UpdateState::Available(_));
    let (m_restart, m_install, m_check) = (m.clone(), m.clone(), m.clone());
    div()
        .h_flex()
        .gap_2()
        .when(ready, |d| {
            d.child(
                Button::new("restart-update")
                    .primary()
                    .label(t!("settings.updates.restart_now").to_string())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        SettingsModel::request_restart(&m_restart, window, cx)
                    }),
            )
        })
        .when(installable, |d| {
            d.child(
                Button::new("install-update")
                    .primary()
                    .label(t!("settings.updates.install").to_string())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        SettingsModel::request_install(&m_install, window, cx)
                    }),
            )
        })
        .child(
            Button::new("check-updates")
                .label(t!("settings.updates.check_now").to_string())
                .disabled(busy)
                .on_click(move |_: &ClickEvent, _, cx| {
                    m_check.update(cx, |m, cx| m.check_updates_now(cx))
                }),
        )
        .into_any_element()
}

/// Text of the update status row.
fn update_status(m: &SettingsModel, cx: &App) -> String {
    if let Some(version) = update::pending_version() {
        let s = &m.workspace.read(cx).config.settings;
        let key = if s.check_updates && s.auto_install_updates {
            "settings.updates.ready"
        } else {
            "settings.updates.ready_manual"
        };
        return t!(key, version = version).to_string();
    }
    match (&m.workspace.read(cx).install, &m.update) {
        (Some(app::Install::Running), _) => t!("settings.updates.installing").to_string(),
        (Some(app::Install::Failed(e)), _) | (None, UpdateState::Failed(e)) => {
            t!("settings.updates.failed", error = e).to_string()
        }
        (None, UpdateState::Idle) => t!(
            "settings.about.version",
            version = env!("CARGO_PKG_VERSION")
        )
        .to_string(),
        (None, UpdateState::Checking) => t!("settings.updates.checking").to_string(),
        (None, UpdateState::UpToDate) => t!("settings.updates.up_to_date").to_string(),
        (None, UpdateState::Available(rel)) => {
            t!("settings.updates.available", version = rel.version).to_string()
        }
    }
}

/// The identities editor, which is a view of its own.
fn identities_page(view: &Entity<IdentitiesView>) -> Page {
    let view = view.clone();
    Page::new(vec![Section::new().list(move |_, _| {
        div().w_full().child(view.clone()).into_any_element()
    })])
}

/// The profile's global macros.
fn macros_page(list: &Entity<MacroList>) -> Page {
    let list = list.clone();
    Page::new(vec![
        Section::new()
            .title("settings.macros.title")
            .desc("settings.macros.hint")
            .list(move |_, _| div().w_full().child(list.clone()).into_any_element()),
    ])
}

/// Version, license texts and the welcome page.
fn about_page(m: &Entity<SettingsModel>) -> Page {
    let m = m.clone();
    let mut header = Section::new();
    header.wide = Some(element(|_, cx| {
        let muted = cx.theme().muted_foreground;
        div()
            .h_flex()
            .gap_4()
            .child(img(icons::LOGO_LARGE).size(px(56.)).flex_none())
            .child(
                div()
                    .v_flex()
                    .gap_0p5()
                    .child(div().text_xl().font_semibold().child("Rift"))
                    .child(
                        div().text_sm().text_color(muted).child(
                            t!(
                                "settings.about.version",
                                version = env!("CARGO_PKG_VERSION")
                            )
                            .to_string(),
                        ),
                    ),
            )
            .into_any_element()
    }));
    Page::new(vec![
        header,
        Section::new()
            .row(Row::new(
                "license",
                IconName::FileText,
                "settings.about.license",
                open_install_file("open-license", "LICENSE.txt"),
            ))
            .row(Row::new(
                "third-party",
                IconName::BookOpen,
                "settings.about.third_party",
                open_install_file("open-third-party", "THIRD_PARTY.md"),
            ))
            .row(Row::new(
                "third-party-texts",
                IconName::BookOpen,
                "settings.about.third_party_texts",
                open_install_file("open-third-party-texts", "THIRD_PARTY_LICENSES.txt"),
            ))
            .row(Row::new(
                "show-welcome",
                RiftIcon::Sparkles,
                "settings.about.show_welcome",
                parts::button("show-welcome", "settings.about.open", move |_, cx| {
                    m.update(cx, |_, cx| cx.emit(SettingsEvent::ShowWelcome))
                }),
            )),
    ])
}

/// "Open" button for a file the installer puts next to `rift.exe` (license
/// texts). Opens it in the default app; a toast if it is missing (dev builds).
fn open_install_file(id: &'static str, file: &'static str) -> Control {
    Control::Element(element(move |_, _| {
        let path = platform::exe_dir().map(|d| d.join(file));
        let shown = path
            .as_ref()
            .map_or_else(|| file.to_string(), |p| p.display().to_string());
        Button::new(id)
            .label(t!("settings.about.open").to_string())
            .tooltip(shown.clone())
            .on_click(move |_: &ClickEvent, window, cx| {
                match path.as_deref().filter(|p| p.is_file()) {
                    Some(p) => cx.open_with_system(p),
                    None => window.push_notification(
                        t!("settings.about.file_missing", path = shown).to_string(),
                        cx,
                    ),
                }
            })
            .into_any_element()
    }))
}

// ---- Windows Hello ----

/// "Require Windows Hello" and its options. The switch needs a finished
/// availability probe (never at startup, only once this page is shown) and a
/// successful Hello check to turn on or off. Not reset by "Reset this page".
fn hello_section(m: &Entity<SettingsModel>, cx: &App) -> Section {
    let switch = m.clone();
    let mut required = Row::new(
        "hello-required",
        RiftIcon::Lock,
        "settings.hello_required",
        Control::Element(element(move |_, cx| hello_switch(&switch, cx))),
    )
    .desc("settings.hello_required_desc");
    let theme = cx.theme();
    required.note = match crate::hello::availability() {
        None => Some((
            t!("settings.hello_checking").to_string(),
            theme.muted_foreground,
        )),
        Some(Err(e)) => Some((
            t!("settings.hello_unavailable", error = e).to_string(),
            theme.danger,
        )),
        Some(Ok(())) => None,
    };
    Section::new()
        .title("settings.group.hello")
        .row(required)
        .row(
            Row::new(
                "hello-on-start",
                RiftIcon::Lock,
                "settings.hello_on_start",
                Control::Switch(|s| s.hello_on_start, |s, v| s.hello_on_start = v),
            )
            .desc("settings.hello_on_start_desc")
            .field(field!(hello_on_start)),
        )
        .row(
            Row::new(
                "hello-idle-minutes",
                RiftIcon::Hourglass,
                "settings.hello_idle_minutes",
                Control::Number {
                    range: (1., 240., 1.),
                    get: |s| s.hello_idle_minutes as f64,
                    set: |s, v| s.hello_idle_minutes = v as u32,
                },
            )
            .desc("settings.hello_idle_minutes_desc")
            .field(field!(hello_idle_minutes)),
        )
}

/// The "Require Windows Hello" switch. Starts the availability probe the first
/// time it is shown; the switch is off limits until that is done.
fn hello_switch(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let on = m.read(cx).settings(cx).hello_required;
    let avail = crate::hello::availability();
    if avail.is_none() {
        let weak = m.downgrade();
        crate::hello::probe(cx, move |cx| {
            weak.update(cx, |_, cx| cx.notify()).ok();
        });
    }
    // Hello gone (PIN removed): turning it off still works, so nobody is
    // locked out of their own secrets.
    let usable = matches!(avail, Some(Ok(()))) || (on && avail.is_some());
    let m = m.clone();
    Switch::new("hello-required")
        .checked(on)
        .disabled(!usable)
        .accessibility_label(t!("settings.hello_required").to_string())
        .on_click(move |v: &bool, _, cx| hello_toggle(&m, *v, cx))
        .into_any_element()
}

/// Switches the setting after a successful Hello check (off the UI thread).
fn hello_toggle(m: &Entity<SettingsModel>, on: bool, cx: &mut App) {
    use crate::hello::Verdict;
    if !on && matches!(crate::hello::availability(), Some(Err(_))) {
        m.update(cx, |m, cx| m.edit(|s| s.hello_required = false, cx));
        return;
    }
    let message = t!("hello.prompt_setting").to_string();
    let task = cx.background_spawn(async move { crate::hello::confirm(&message) });
    let weak = m.downgrade();
    cx.spawn(async move |cx| {
        let verdict = task.await;
        weak.update(cx, |m, cx| match verdict {
            Verdict::Verified => m.edit(|s| s.hello_required = on, cx),
            Verdict::Cancelled => cx.notify(),
            Verdict::Failed(e) => m.fail(t!("settings.hello_error", error = e).to_string(), cx),
        })
        .ok();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_has_a_label() {
        for action in keymap::preset(KeymapPreset::WindowsTerminal).keys() {
            let key = action_key(*action);
            for locale in crate::i18n::codes() {
                assert_ne!(t!(&key, locale = locale), key, "{key} missing in {locale}");
            }
        }
        assert_eq!(action_key(Action::GotoTab1), "action.goto_tab_1");
    }

    #[test]
    fn binding_input_parsing() {
        assert_eq!(parse_binding_input("  "), Ok(None));
        assert_eq!(
            parse_binding_input(" ctrl-b   c "),
            Ok(Some("ctrl-b c".to_string()))
        );
        assert_eq!(parse_binding_input("ctrl-"), Err(()));
    }

    #[test]
    fn binding_equal_to_preset_drops_override() {
        let mut s = Settings::default();
        set_binding(&mut s, Action::NewTab, Some("ctrl-alt-t".into()));
        assert_eq!(
            s.keymap_overrides.get(&Action::NewTab),
            Some(&Some("ctrl-alt-t".into()))
        );
        set_binding(&mut s, Action::NewTab, Some("ctrl-shift-t".into()));
        assert!(!s.keymap_overrides.contains_key(&Action::NewTab));
        // Unbinding an action the preset binds is an override.
        set_binding(&mut s, Action::NewTab, None);
        assert_eq!(s.keymap_overrides.get(&Action::NewTab), Some(&None));
        // Unbinding one the preset leaves unbound is not.
        set_binding(&mut s, Action::NewConnection, None);
        assert!(!s.keymap_overrides.contains_key(&Action::NewConnection));
    }

    #[test]
    fn accent_defaults_to_rift_purple() {
        let mut s = Settings::default();
        assert_eq!(accent_color(&s), Hsla::from(rgb(RIFT_PURPLE)));
        s.accent = Some(rgba_of(0x3b82f6));
        assert_eq!(accent_color(&s), Hsla::from(rgb(0x3b82f6)));
    }
}
