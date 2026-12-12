//! Settings page: every `Settings` field in grouped cards (Appearance,
//! Terminal, Connections, Identities, Keyboard, Profiles, Storage, Updates,
//! About),
//! built on gpui-component's settings layout (sidebar + search).
//!
//! [`SettingsView`] edits the app's [`Workspace`] (config.toml is saved on
//! every change) and emits [`SettingsEvent`] so the app can re-apply theme,
//! keymap and terminal look. Profiles and the config folder are changed
//! through the workspace too, so the sidebar follows on its own.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, Focusable as _,
    Hsla, IntoElement, ParentElement, PathPromptOptions, Render, SharedString, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::setting::{
    NumberFieldOptions, SelectIndex, SettingField, SettingGroup, SettingItem, SettingPage,
    Settings as SettingsPanel,
};
use gpui_component::theme::{Theme, ThemeMode};
use gpui_component::{ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _};
use rust_i18n::t;

use super::app::{self, Workspace, replace_identities};
use super::dialogs;
use super::identities::IdentitiesView;
use crate::keymap;
use crate::model::{
    Action, Bell, CopyMode, CursorStyle, KeymapPreset, Language, Rgba, Settings,
    Theme as ThemeSetting,
};
use crate::{i18n, platform, store, update};

/// Rift purple, the default accent (from the app icon, `docs/icons/final/rift.svg`).
pub const RIFT_PURPLE: u32 = 0x8344ff;

pub enum SettingsEvent {
    /// Settings changed (and were saved if possible): re-apply theme
    /// ([`apply_theme`]), key bindings and terminal look.
    Changed(Settings),
    /// "Show welcome page" on the About page.
    ShowWelcome,
}

/// Accent color for `settings` (Rift purple unless the user picked one).
pub fn accent_color(settings: &Settings) -> Hsla {
    match settings.accent {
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

/// Switches light/dark (System follows Windows) and applies the accent.
/// The caller re-applies its own theme tweaks (Mica translucency) afterwards.
pub fn apply_theme(settings: &Settings, window: Option<&mut Window>, cx: &mut App) {
    match settings.theme {
        ThemeSetting::System => Theme::sync_system_appearance(window, cx),
        ThemeSetting::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemeSetting::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
    let accent = accent_color(settings);
    Theme::update(cx, |theme| {
        let c = &mut theme.colors;
        c.primary = accent;
        c.primary_hover = accent.opacity(0.9);
        c.primary_active = accent.opacity(0.8);
        c.button_primary = accent;
        c.button_primary_hover = accent.opacity(0.9);
        c.button_primary_active = accent.opacity(0.8);
        c.ring = accent;
    });
}

/// Named accent choices; `None` = Rift purple.
const ACCENTS: [(&str, Option<u32>); 7] = [
    ("settings.accent.rift", None),
    ("editor.color.blue", Some(0x3b82f6)),
    ("editor.color.teal", Some(0x14b8a6)),
    ("editor.color.green", Some(0x22c55e)),
    ("editor.color.orange", Some(0xf97316)),
    ("editor.color.pink", Some(0xec4899)),
    ("editor.color.red", Some(0xef4444)),
];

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
/// `Ok(None)` = unbound, `Err(())` = not a valid key sequence.
pub fn parse_binding_input(text: &str) -> Result<Option<String>, ()> {
    let norm = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if norm.is_empty() {
        Ok(None)
    } else if keymap::is_valid_binding(&norm) {
        Ok(Some(norm))
    } else {
        Err(())
    }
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
    error: Option<String>,
    invalid: BTreeSet<Action>,
    update: UpdateState,
    /// Number of open SSH sessions, asked before an update closes Rift.
    open_sessions: Rc<dyn Fn(&App) -> usize>,
}

impl EventEmitter<SettingsEvent> for SettingsModel {}

impl SettingsModel {
    fn settings<'a>(&self, cx: &'a App) -> &'a Settings {
        &self.workspace.read(cx).config.settings
    }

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
        self.error = match result {
            Ok(()) => None,
            Err(_) if !writable => Some(t!("settings.error_not_saved").to_string()),
            Err(e) => Some(t!("settings.error_save", error = e.to_string()).to_string()),
        };
        cx.emit(SettingsEvent::Changed(settings));
        cx.notify();
    }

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

    fn move_config_dir(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("settings.storage.move").to_string().into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            // Everything is saved on change, so the files on disk are current.
            let result = cx
                .background_executor()
                .spawn({
                    let dir = dir.clone();
                    async move { platform::set_config_dir(&dir) }
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    let saved = this.workspace.update(cx, |ws, cx| {
                        cx.notify();
                        ws.moved_to(dir)
                    });
                    this.error = None;
                    if let Err(e) = saved {
                        this.fail(
                            t!("settings.storage.error", error = e.to_string()).to_string(),
                            cx,
                        );
                    }
                    cx.notify();
                }
                Err(e) => this.fail(
                    t!("settings.storage.error", error = e.to_string()).to_string(),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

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
}

/// Pages in sidebar order, for [`SettingsView::with_page`].
// Only some variants are built outside this module (e.g. `Profiles` from
// the sidebar); the others exist so `as usize` matches the page order of
// `SettingsView::render`. `expect` flags it once every variant is used.
#[expect(
    dead_code,
    reason = "variant index = page index; not every page is opened directly"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    Appearance,
    Terminal,
    Connections,
    Identities,
    Keyboard,
    Profiles,
    Storage,
    Updates,
    About,
}

pub struct SettingsView {
    model: Entity<SettingsModel>,
    identities: Entity<IdentitiesView>,
    initial_page: SettingsPage,
    bindings: BTreeMap<Action, Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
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
        let identities = {
            let ws = workspace.downgrade();
            let list = workspace.read(cx).profile.identities.clone();
            cx.new(|cx| {
                IdentitiesView::new(
                    list,
                    move |list, cx| {
                        let ws = ws
                            .upgrade()
                            .ok_or_else(|| anyhow::anyhow!("window closed"))?;
                        ws.update(cx, |ws, cx| {
                            let r = ws.edit_profile(|p| replace_identities(p, list));
                            cx.notify();
                            r
                        })?;
                        Ok(())
                    },
                    window,
                    cx,
                )
            })
        };
        let effective = keymap::effective(model.read(cx).settings(cx));
        let mut subs = Vec::new();
        let mut bindings = BTreeMap::new();
        for (action, keys) in effective {
            let input =
                cx.new(|cx| InputState::new(window, cx).default_value(keys.unwrap_or_default()));
            subs.push(
                cx.subscribe_in(&input, window, move |this, input, ev, _, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        let text = input.read(cx).value().to_string();
                        this.commit_binding(action, &text, cx);
                    }
                }),
            );
            bindings.insert(action, input);
        }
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
            let list = ws.read(cx).profile.identities.clone();
            this.identities.update(cx, |view, cx| {
                if view.identities() != list.as_slice() {
                    view.set_identities(list, cx);
                }
            });
            cx.notify();
        }));
        Self {
            model,
            identities,
            initial_page: SettingsPage::Appearance,
            bindings,
            _subscriptions: subs,
        }
    }

    /// Opens on `page` instead of Appearance.
    pub fn with_page(mut self, page: SettingsPage) -> Self {
        self.initial_page = page;
        self
    }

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
        for (action, input) in &self.bindings {
            if invalid.contains(action) || input.read(cx).focus_handle(cx).is_focused(window) {
                continue;
            }
            let want = effective.get(action).cloned().flatten().unwrap_or_default();
            if input.read(cx).value().as_ref() != want {
                input.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
    }

    fn pages(&self) -> Vec<SettingPage> {
        let m = &self.model;
        vec![
            appearance_page(m),
            terminal_page(m),
            connections_page(m),
            identities_page(&self.identities),
            keyboard_page(m, &self.bindings),
            profiles_page(m),
            storage_page(m),
            updates_page(m),
            about_page(m),
        ]
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.model.read(cx).error.clone();
        let danger = cx.theme().danger;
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
                        .border_b_1()
                        .border_color(danger)
                        .child(e),
                )
            })
            .child(
                div().flex_1().min_h_0().child(
                    SettingsPanel::new("rift-settings")
                        .default_selected_index(SelectIndex {
                            page_ix: self.initial_page as usize,
                            group_ix: None,
                        })
                        .pages(self.pages()),
                ),
            )
    }
}

// ---- field helpers ----

type Get<T> = fn(&Settings) -> T;
type Set<T> = fn(&mut Settings, T);

fn switch(m: &Entity<SettingsModel>, get: Get<bool>, set: Set<bool>) -> SettingField<bool> {
    let (r, w) = (m.clone(), m.clone());
    SettingField::switch(
        move |cx| get(r.read(cx).settings(cx)),
        move |v, cx| w.update(cx, |m, cx| m.edit(|s| set(s, v), cx)),
    )
}

fn number(
    m: &Entity<SettingsModel>,
    (min, max, step): (f64, f64, f64),
    get: Get<f64>,
    set: Set<f64>,
) -> SettingField<f64> {
    let (r, w) = (m.clone(), m.clone());
    SettingField::number_input(
        NumberFieldOptions { min, max, step },
        move |cx| get(r.read(cx).settings(cx)),
        move |v, cx| {
            let v = v.clamp(min, max);
            w.update(cx, |m, cx| m.edit(|s| set(s, v), cx))
        },
    )
}

fn text(
    m: &Entity<SettingsModel>,
    get: Get<String>,
    set: Set<String>,
) -> SettingField<SharedString> {
    let (r, w) = (m.clone(), m.clone());
    SettingField::input(
        move |cx| get(r.read(cx).settings(cx)).into(),
        move |v, cx| w.update(cx, |m, cx| m.edit(|s| set(s, v.to_string()), cx)),
    )
}

/// Dropdown over `options` (value, label key); the dropdown carries indexes.
fn choice<T: Copy + PartialEq + 'static>(
    m: &Entity<SettingsModel>,
    options: &'static [(T, &'static str)],
    get: Get<T>,
    set: Set<T>,
) -> SettingField<SharedString> {
    let (r, w) = (m.clone(), m.clone());
    let items = options
        .iter()
        .enumerate()
        .map(|(i, (_, key))| (i.to_string().into(), t!(*key).to_string().into()))
        .collect();
    SettingField::dropdown(
        items,
        move |cx| {
            let v = get(r.read(cx).settings(cx));
            let ix = options.iter().position(|(o, _)| *o == v).unwrap_or(0);
            ix.to_string().into()
        },
        move |ix, cx| {
            if let Some((v, _)) = ix.parse::<usize>().ok().and_then(|i| options.get(i)) {
                let v = *v;
                w.update(cx, |m, cx| m.edit(|s| set(s, v), cx));
            }
        },
    )
}

fn item(key: &str, field: impl gpui_component::setting::AnySettingField + 'static) -> SettingItem {
    SettingItem::new(t!(key).to_string(), field)
}

// ---- pages ----

const LANGUAGES: &[(Language, &str)] = &[
    (Language::System, "settings.language.system"),
    (Language::En, "settings.language.en"),
    (Language::De, "settings.language.de"),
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
const BELLS: &[(Bell, &str)] = &[
    (Bell::None, "settings.bell.none"),
    (Bell::Visual, "settings.bell.visual"),
    (Bell::Sound, "settings.bell.sound"),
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

fn accent_field(m: &Entity<SettingsModel>) -> SettingField<SharedString> {
    let (r, w) = (m.clone(), m.clone());
    let mut items: Vec<(SharedString, SharedString)> = ACCENTS
        .iter()
        .enumerate()
        .map(|(i, (key, _))| (i.to_string().into(), t!(*key).to_string().into()))
        .collect();
    items.push((
        "custom".into(),
        t!("settings.accent.custom").to_string().into(),
    ));
    SettingField::dropdown(
        items,
        move |cx| {
            let accent = r.read(cx).settings(cx).accent;
            ACCENTS
                .iter()
                .position(|(_, hex)| hex.map(rgba_of) == accent)
                .map(|i| i.to_string())
                .unwrap_or_else(|| "custom".into())
                .into()
        },
        move |ix, cx| {
            if let Some((_, hex)) = ix.parse::<usize>().ok().and_then(|i| ACCENTS.get(i)) {
                let accent = hex.map(rgba_of);
                w.update(cx, |m, cx| m.edit(|s| s.accent = accent, cx));
            }
        },
    )
}

fn appearance_page(m: &Entity<SettingsModel>) -> SettingPage {
    SettingPage::new(t!("settings.page.appearance").to_string()).group(
        SettingGroup::new()
            .item(item(
                "settings.language.label",
                choice(m, LANGUAGES, |s| s.language, |s, v| s.language = v),
            ))
            .item(item(
                "settings.theme.label",
                choice(m, THEMES, |s| s.theme, |s, v| s.theme = v),
            ))
            .item(item("settings.accent.label", accent_field(m))),
    )
}

fn terminal_page(m: &Entity<SettingsModel>) -> SettingPage {
    SettingPage::new(t!("settings.page.terminal").to_string())
        .group(
            SettingGroup::new()
                .title(t!("settings.group.font").to_string())
                .item(item(
                    "settings.font_family",
                    text(m, |s| s.font_family.clone(), |s, v| s.font_family = v),
                ))
                .item(item(
                    "settings.font_size",
                    number(
                        m,
                        (6., 72., 1.),
                        |s| s.font_size as f64,
                        |s, v| s.font_size = v as f32,
                    ),
                ))
                .item(item(
                    "settings.line_height",
                    number(
                        m,
                        (0.8, 3.0, 0.1),
                        |s| (s.line_height as f64 * 10.).round() / 10.,
                        |s, v| s.line_height = v as f32,
                    ),
                )),
        )
        .group(
            SettingGroup::new()
                .title(t!("settings.group.cursor").to_string())
                .item(item(
                    "settings.cursor.label",
                    choice(m, CURSORS, |s| s.cursor, |s, v| s.cursor = v),
                ))
                .item(item(
                    "settings.cursor_blink",
                    switch(m, |s| s.cursor_blink, |s, v| s.cursor_blink = v),
                )),
        )
        .group(
            SettingGroup::new()
                .title(t!("settings.group.behavior").to_string())
                .item(
                    item(
                        "settings.scrollback",
                        number(
                            m,
                            (0., 1_000_000., 1000.),
                            |s| s.scrollback as f64,
                            |s, v| s.scrollback = v as usize,
                        ),
                    )
                    .description(t!("settings.scrollback_hint").to_string()),
                )
                .item(
                    item(
                        "settings.copy_mode.label",
                        choice(m, COPY_MODES, |s| s.copy_mode, |s, v| s.copy_mode = v),
                    )
                    .description(t!("settings.copy_mode_hint").to_string()),
                )
                .item(item(
                    "settings.bell.label",
                    choice(m, BELLS, |s| s.bell, |s, v| s.bell = v),
                )),
        )
}

fn connections_page(m: &Entity<SettingsModel>) -> SettingPage {
    SettingPage::new(t!("settings.page.connections").to_string())
        .group(
            SettingGroup::new()
                .title(t!("settings.group.defaults").to_string())
                .description(t!("settings.defaults_hint").to_string())
                .item(item(
                    "settings.default_port",
                    number(
                        m,
                        (1., 65535., 1.),
                        |s| s.default_port as f64,
                        |s, v| s.default_port = v as u16,
                    ),
                ))
                .item(item(
                    "settings.default_user",
                    text(
                        m,
                        |s| s.default_user.clone(),
                        |s, v| s.default_user = v.trim().into(),
                    ),
                ))
                .item(
                    item(
                        "settings.default_keepalive",
                        number(
                            m,
                            (0., 3600., 5.),
                            |s| s.default_keepalive_secs as f64,
                            |s, v| s.default_keepalive_secs = v as u32,
                        ),
                    )
                    .description(t!("editor.keepalive_hint").to_string()),
                )
                .item(item(
                    "settings.connect_timeout",
                    number(
                        m,
                        (1., 300., 1.),
                        |s| s.connect_timeout_secs as f64,
                        |s, v| s.connect_timeout_secs = v as u32,
                    ),
                )),
        )
        .group(SettingGroup::new().item(item(
            "settings.confirm_close",
            switch(m, |s| s.confirm_close, |s, v| s.confirm_close = v),
        )))
}

fn keyboard_page(
    m: &Entity<SettingsModel>,
    bindings: &BTreeMap<Action, Entity<InputState>>,
) -> SettingPage {
    let rows = bindings.iter().map(|(action, input)| {
        let (action, input, m) = (*action, input.clone(), m.clone());
        SettingItem::render(move |_, _, cx| binding_row(&m, action, &input, cx))
            .keywords([t!(action_key(action)).to_string()])
    });
    SettingPage::new(t!("settings.page.keyboard").to_string())
        .group(
            SettingGroup::new().item(
                item(
                    "settings.preset.label",
                    choice(m, PRESETS, |s| s.keymap_preset, |s, v| s.keymap_preset = v),
                )
                .description(t!("settings.preset_hint").to_string()),
            ),
        )
        .group(
            SettingGroup::new()
                .title(t!("settings.group.shortcuts").to_string())
                .description(t!("settings.shortcuts_hint").to_string())
                .items(rows),
        )
}

fn binding_row(
    m: &Entity<SettingsModel>,
    action: Action,
    input: &Entity<InputState>,
    cx: &mut App,
) -> AnyElement {
    let model = m.read(cx);
    let effective = keymap::effective(model.settings(cx));
    let overridden = model.settings(cx).keymap_overrides.contains_key(&action);
    let invalid = model.invalid.contains(&action);
    let clashes = keymap::clashes_with(&effective, action);
    let theme = cx.theme();
    let (warning, danger, muted) = (theme.warning, theme.danger, theme.muted_foreground);
    let label = t!(action_key(action)).to_string();
    let clash_text = (!clashes.is_empty()).then(|| {
        let names: Vec<String> = clashes
            .iter()
            .map(|a| t!(action_key(*a)).to_string())
            .collect();
        t!("settings.shortcut_clash", actions = names.join(", ")).to_string()
    });
    let reset_model = m.clone();
    div()
        .v_flex()
        .gap_1()
        .w_full()
        .child(
            div()
                .h_flex()
                .gap_3()
                .child(div().flex_1().text_sm().child(label.clone()))
                .child(
                    div().w(gpui::px(220.)).child(
                        Input::new(input)
                            .small()
                            .aria_label(label.clone())
                            .cleanable(true),
                    ),
                )
                .child(
                    Button::new(("reset-binding", action as usize))
                        .small()
                        .ghost()
                        .label(t!("settings.reset").to_string())
                        .disabled(!overridden)
                        .on_click(move |_: &ClickEvent, _, cx| {
                            reset_model.update(cx, |m, cx| {
                                m.invalid.remove(&action);
                                m.edit(|s| drop(s.keymap_overrides.remove(&action)), cx);
                                cx.notify();
                            })
                        }),
                ),
        )
        .when(invalid, |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(danger)
                    .child(t!("settings.shortcut_invalid").to_string()),
            )
        })
        .when_some(clash_text, |d, text| {
            d.child(div().text_xs().text_color(warning).child(text))
        })
        .when(!invalid && overridden, |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(t!("settings.shortcut_custom").to_string()),
            )
        })
        .into_any_element()
}

fn profiles_page(m: &Entity<SettingsModel>) -> SettingPage {
    let list = {
        let m = m.clone();
        SettingItem::render(move |_, _, cx| profile_list(&m, cx))
    };
    let new_button = {
        let m = m.clone();
        SettingItem::render(move |_, _, _| {
            let m = m.clone();
            div().h_flex().child(
                Button::new("new-profile")
                    .label(t!("settings.profiles.new").to_string())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let m = m.clone();
                        ask_profile_name(
                            window,
                            cx,
                            t!("settings.profiles.new").to_string(),
                            String::new(),
                            move |name, cx| {
                                m.update(cx, |m, cx| {
                                    m.profile_op(|ws| store::create_profile(&ws.dir, &name), cx)
                                })
                            },
                        );
                    }),
            )
        })
    };
    SettingPage::new(t!("settings.page.profiles").to_string()).group(
        SettingGroup::new()
            .description(t!("settings.profiles.hint").to_string())
            .item(list)
            .item(new_button),
    )
}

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

fn profile_list(m: &Entity<SettingsModel>, cx: &mut App) -> AnyElement {
    let ws = m.read(cx).workspace.read(cx);
    let active = ws.profile_name.clone();
    let names = ws.profile_names();
    let muted = cx.theme().muted_foreground;
    div()
        .v_flex()
        .gap_2()
        .w_full()
        .children(names.into_iter().enumerate().map(|(ix, name)| {
            let is_active = name == active;
            let btn = |id: &'static str, key: &str| {
                Button::new((id, ix)).small().label(t!(key).to_string())
            };
            let (m1, m2, m3, m4) = (m.clone(), m.clone(), m.clone(), m.clone());
            let (n1, n2, n3, n4) = (name.clone(), name.clone(), name.clone(), name.clone());
            div()
                .h_flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .when(is_active, |d| d.font_semibold())
                        .child(name.clone()),
                )
                .when(is_active, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(t!("settings.profiles.active").to_string()),
                    )
                })
                .child(
                    btn("activate", "settings.profiles.activate")
                        .disabled(is_active)
                        .on_click(move |_: &ClickEvent, _, cx| {
                            let n = n1.clone();
                            m1.update(cx, |m, cx| m.profile_op(|ws| ws.switch_profile(&n), cx))
                        }),
                )
                .child(btn("rename", "settings.profiles.rename").on_click(
                    move |_: &ClickEvent, window, cx| {
                        let (m, from) = (m2.clone(), n2.clone());
                        ask_profile_name(
                            window,
                            cx,
                            t!("settings.profiles.rename").to_string(),
                            from.clone(),
                            move |to, cx| {
                                m.update(cx, |m, cx| {
                                    m.profile_op(|ws| ws.rename_profile(&from, &to), cx)
                                })
                            },
                        );
                    },
                ))
                .child(btn("duplicate", "settings.profiles.duplicate").on_click(
                    move |_: &ClickEvent, window, cx| {
                        let (m, from) = (m3.clone(), n3.clone());
                        ask_profile_name(
                            window,
                            cx,
                            t!("settings.profiles.duplicate").to_string(),
                            format!("{from} 2"),
                            move |to, cx| {
                                m.update(cx, |m, cx| {
                                    m.profile_op(|ws| ws.duplicate_profile(&from, &to), cx)
                                })
                            },
                        );
                    },
                ))
                .child(
                    btn("delete", "common.delete")
                        .danger()
                        .disabled(is_active)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let (m, name) = (m4.clone(), n4.clone());
                            dialogs::confirm(
                                window,
                                cx,
                                t!("settings.profiles.delete_title").to_string(),
                                t!("settings.profiles.delete_body", name = name).to_string(),
                                t!("common.delete").to_string(),
                                move |_, cx| {
                                    m.update(cx, |m, cx| {
                                        m.profile_op(|ws| ws.delete_profile(&name), cx)
                                    })
                                },
                            );
                        }),
                )
        }))
        .into_any_element()
}

fn storage_page(m: &Entity<SettingsModel>) -> SettingPage {
    let m = m.clone();
    SettingPage::new(t!("settings.page.storage").to_string()).group(
        SettingGroup::new()
            .description(t!("settings.storage.hint").to_string())
            .item(SettingItem::render(move |_, _, cx| {
                let dir = m.read(cx).workspace.read(cx).dir.display().to_string();
                let m = m.clone();
                div()
                    .h_flex()
                    .gap_3()
                    .w_full()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .child(t!("settings.storage.folder").to_string()),
                            )
                            .child(div().text_xs().font_family("Cascadia Mono").child(dir)),
                    )
                    .child(
                        Button::new("move-config")
                            .label(t!("settings.storage.move").to_string())
                            .on_click(move |_: &ClickEvent, _, cx| {
                                m.update(cx, |m, cx| m.move_config_dir(cx))
                            }),
                    )
            })),
    )
}

fn updates_page(m: &Entity<SettingsModel>) -> SettingPage {
    let status = m.clone();
    SettingPage::new(t!("settings.page.updates").to_string()).group(
        SettingGroup::new()
            .item(
                item(
                    "settings.check_updates",
                    switch(m, |s| s.check_updates, |s, v| s.check_updates = v),
                )
                .description(t!("settings.check_updates_hint").to_string()),
            )
            .item(SettingItem::render(move |_, _, cx| {
                let model = status.read(cx);
                let state = model.update.clone();
                let install = model.workspace.read(cx).install.clone();
                let (m1, m2) = (status.clone(), status.clone());
                let text = match (&install, &state) {
                    (Some(app::Install::Running), _) => {
                        t!("settings.updates.installing").to_string()
                    }
                    (Some(app::Install::Failed(e)), _) | (None, UpdateState::Failed(e)) => {
                        t!("settings.updates.failed", error = e).to_string()
                    }
                    (None, UpdateState::Idle) => String::new(),
                    (None, UpdateState::Checking) => t!("settings.updates.checking").to_string(),
                    (None, UpdateState::UpToDate) => t!("settings.updates.up_to_date").to_string(),
                    (None, UpdateState::Available(rel)) => {
                        t!("settings.updates.available", version = rel.version).to_string()
                    }
                };
                let running = matches!(install, Some(app::Install::Running));
                let busy = running || matches!(state, UpdateState::Checking);
                div()
                    .h_flex()
                    .gap_3()
                    .w_full()
                    .child(div().flex_1().text_sm().child(text))
                    .when(
                        install.is_none() && matches!(state, UpdateState::Available(_)),
                        |d| {
                            d.child(
                                Button::new("install-update")
                                    .primary()
                                    .label(t!("settings.updates.install").to_string())
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        SettingsModel::request_install(&m2, window, cx)
                                    }),
                            )
                        },
                    )
                    .child(
                        Button::new("check-updates")
                            .label(t!("settings.updates.check_now").to_string())
                            .disabled(busy)
                            .on_click(move |_: &ClickEvent, _, cx| {
                                m1.update(cx, |m, cx| m.check_updates_now(cx))
                            }),
                    )
            })),
    )
}

fn identities_page(view: &Entity<IdentitiesView>) -> SettingPage {
    let view = view.clone();
    SettingPage::new(t!("settings.page.identities").to_string()).group(SettingGroup::new().item(
        SettingItem::render(move |_, _, _| div().w_full().child(view.clone())),
    ))
}

fn about_page(m: &Entity<SettingsModel>) -> SettingPage {
    let m = m.clone();
    SettingPage::new(t!("settings.page.about").to_string()).group(SettingGroup::new().item(
        SettingItem::render(move |_, _, cx| {
            let m = m.clone();
            let muted = cx.theme().muted_foreground;
            div()
                .v_flex()
                .gap_1()
                .child(div().text_lg().font_semibold().child("Rift"))
                .child(
                    div().text_sm().child(
                        t!(
                            "settings.about.version",
                            version = env!("CARGO_PKG_VERSION")
                        )
                        .to_string(),
                    ),
                )
                .child(
                    div()
                        .text_sm()
                        .child(t!("settings.about.license").to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(t!("settings.about.third_party").to_string()),
                )
                .child(
                    div().h_flex().pt_2().child(
                        Button::new("show-welcome")
                            .label(t!("settings.about.show_welcome").to_string())
                            .on_click(move |_: &ClickEvent, _, cx| {
                                m.update(cx, |_, cx| cx.emit(SettingsEvent::ShowWelcome))
                            }),
                    ),
                )
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_has_a_label() {
        for action in keymap::preset(KeymapPreset::WindowsTerminal).keys() {
            let key = action_key(*action);
            for locale in ["en", "de"] {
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
