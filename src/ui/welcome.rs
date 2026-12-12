//! First-run welcome page. Self-contained view: the host (main window)
//! creates it with the current settings and two callbacks, and decides what
//! to do with the result. The view itself never writes any file.
//!
//! Enter = Get started, Esc = skip (defaults). Look changes (language, theme,
//! accent, font) are reported through `on_look` as they are picked, everything
//! else is only handed over with the final [`WelcomeOutcome`].

use std::path::PathBuf;

use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, Focusable, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, PathPromptOptions, Render,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::{ActiveTheme as _, Sizable as _, StyledExt as _};
use russh::keys::ssh_key::PublicKey;
use rust_i18n::t;

use crate::model::{
    Bell, CopyMode, CursorStyle, Identity, KeymapPreset, Language, Rgba, Settings, Theme,
};
use crate::onboarding::{Change, KeyPick, Origin, WelcomeState, discover_keys, pick_from_pub};

/// What the user chose.
pub enum WelcomeOutcome {
    /// Esc: keep the defaults. The host should still write a default
    /// `config.toml` so the page does not open again, and undo the look
    /// (the view already reported the original settings through `on_look`).
    Skipped,
    /// Get started.
    Finished(Box<Finished>),
}

pub struct Finished {
    pub settings: Settings,
    /// Identities to append to the active profile (File/Agent, no secrets).
    pub identities: Vec<Identity>,
    /// Move the config folder here (`platform::set_config_dir`) before saving.
    pub config_dir: Option<PathBuf>,
}

type DoneFn = Box<dyn Fn(WelcomeOutcome, &mut Window, &mut App)>;
type LookFn = Box<dyn Fn(&Settings, &mut Window, &mut App)>;

/// Font families that ship with Windows 11.
const FONTS: [&str; 3] = ["Cascadia Mono", "Consolas", "Courier New"];
/// Accent swatches; the first entry is Rift purple (`accent = None`).
const ACCENTS: [u32; 6] = [0x8b5cf6, 0x3b82f6, 0x14b8a6, 0x22c55e, 0xf97316, 0xec4899];

pub struct WelcomeView {
    state: WelcomeState,
    customize: bool,
    done: bool,
    agent_loaded: bool,
    focus: FocusHandle,
    on_look: LookFn,
    on_done: DoneFn,
}

impl WelcomeView {
    /// `settings` are the current settings (defaults on a first run).
    /// `on_look` is called whenever a look pick changes the settings, with the
    /// full settings so far. `on_done` is called exactly once.
    pub fn new(
        settings: Settings,
        on_look: impl Fn(&Settings, &mut Window, &mut App) + 'static,
        on_done: impl Fn(WelcomeOutcome, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self::scan_keys(window, cx);
        Self {
            state: WelcomeState::new(settings),
            customize: false,
            done: false,
            agent_loaded: false,
            focus,
            on_look: Box::new(on_look),
            on_done: Box::new(on_done),
        }
    }

    /// Reads `~/.ssh/*.pub` and asks the agents for their keys, both off the
    /// UI thread and after the first frame.
    fn scan_keys(window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async {
                    let ssh = crate::platform::known_hosts_path();
                    let dir = ssh.parent().map(std::path::Path::to_path_buf);
                    dir.map(|d| {
                        discover_keys(&d)
                            .iter()
                            .filter_map(|p| pick_from_pub(p))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.file_keys = files;
                cx.notify();
            });
            let agent = cx
                .background_executor()
                .spawn(async {
                    crate::ssh::runtime::get().block_on(crate::ssh::agent::list_keys())
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.agent_keys = agent.into_iter().map(agent_pick).collect();
                view.agent_loaded = true;
                cx.notify();
            });
        })
        .detach();
    }

    fn look_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.on_look)(&self.state.settings(), window, cx);
        cx.notify();
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.done, true) {
            return;
        }
        let out = Finished {
            settings: self.state.settings(),
            identities: self.state.identities(),
            config_dir: self.state.config_dir.clone(),
        };
        (self.on_done)(WelcomeOutcome::Finished(Box::new(out)), window, cx);
    }

    fn skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.done, true) {
            return;
        }
        (self.on_look)(self.state.base(), window, cx);
        (self.on_done)(WelcomeOutcome::Skipped, window, cx);
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(p) = paths.pop()
            {
                let _ = this.update(cx, |view, cx| {
                    view.state.config_dir = Some(p);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// A row of exclusive choices.
    fn choices<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        items: Vec<(T, String)>,
        current: T,
        set: fn(&mut WelcomeState, T),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .h_flex()
            .flex_wrap()
            .gap_2()
            .children(items.into_iter().enumerate().map(|(i, (value, label))| {
                let b = Button::new((id, i)).small().label(label);
                let b = if value == current {
                    b.primary()
                } else {
                    b.outline()
                };
                b.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    set(&mut this.state, value);
                    this.look_changed(window, cx);
                }))
            }))
            .into_any_element()
    }

    fn section(&self, title: String, body: impl IntoElement, cx: &Context<Self>) -> AnyElement {
        let surf = super::style::surfaces(cx);
        div()
            .v_flex()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(surf.card_border)
            .bg(surf.card)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(body)
            .into_any_element()
    }

    fn origin_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = Origin::ALL
            .iter()
            .map(|o| (*o, t!(o.label_key()).to_string()))
            .collect();
        let body = self.choices("origin", items, self.state.origin, |s, v| s.origin = v, cx);
        self.section(t!("welcome.origin.title").to_string(), body, cx)
    }

    fn look_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.state;
        let language = self.choices(
            "lang",
            vec![
                (Language::System, t!("welcome.value.system").to_string()),
                (Language::En, "English".into()),
                (Language::De, "Deutsch".into()),
            ],
            s.language,
            |s, v| s.language = v,
            cx,
        );
        let theme = self.choices(
            "theme",
            vec![
                (Theme::System, t!("welcome.value.system").to_string()),
                (Theme::Light, t!("welcome.value.light").to_string()),
                (Theme::Dark, t!("welcome.value.dark").to_string()),
            ],
            s.theme,
            |s, v| s.theme = v,
            cx,
        );
        let font = self.choices(
            "font",
            FONTS.iter().map(|f| (*f, (*f).to_string())).collect(),
            FONTS
                .iter()
                .find(|f| **f == s.font_family)
                .copied()
                .unwrap_or(FONTS[0]),
            |s, v| s.font_family = v.into(),
            cx,
        );
        let accent = div()
            .h_flex()
            .gap_2()
            .children(ACCENTS.iter().enumerate().map(|(i, c)| {
                let rgba = (i > 0).then(|| Rgba {
                    r: (c >> 16) as u8,
                    g: (c >> 8) as u8,
                    b: *c as u8,
                    a: 255,
                });
                let selected = s.accent == rgba;
                let ring = cx.theme().foreground;
                div()
                    .id(("accent", i))
                    .size(px(24.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(rgb(*c))
                    .border_2()
                    .border_color(if selected {
                        ring
                    } else {
                        gpui::transparent_black()
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.state.accent = rgba;
                        this.look_changed(window, cx);
                    }))
            }));
        let size = div()
            .h_flex()
            .gap_2()
            .items_center()
            .child(
                Button::new("font-smaller")
                    .small()
                    .outline()
                    .label("-")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.state.font_size = (this.state.font_size - 1.0).max(8.0);
                        this.look_changed(window, cx);
                    })),
            )
            .child(format!("{} pt", s.font_size))
            .child(
                Button::new("font-bigger")
                    .small()
                    .outline()
                    .label("+")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.state.font_size = (this.state.font_size + 1.0).min(32.0);
                        this.look_changed(window, cx);
                    })),
            );
        let preview = div()
            .p_3()
            .rounded_md()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            .font_family(s.font_family.clone())
            .text_size(px(s.font_size))
            .child("user@host:~$ ls -la")
            .child("drwxr-xr-x  rift  Ä ö ü ß")
            .child("user@host:~$ _");
        let row = |label: String, body: AnyElement| {
            div()
                .v_flex()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .child(body)
        };
        let body = div()
            .v_flex()
            .gap_3()
            .child(row(t!("welcome.look.language").to_string(), language))
            .child(row(t!("welcome.look.theme").to_string(), theme))
            .child(row(
                t!("welcome.look.accent").to_string(),
                accent.into_any_element(),
            ))
            .child(row(t!("welcome.look.font").to_string(), font))
            .child(row(
                t!("welcome.look.font_size").to_string(),
                size.into_any_element(),
            ))
            .child(row(
                t!("welcome.look.preview").to_string(),
                preview.into_any_element(),
            ));
        self.section(t!("welcome.look.title").to_string(), body, cx)
    }

    fn key_list(
        &self,
        group: &'static str,
        keys: &[KeyPick],
        select: fn(&mut WelcomeState) -> &mut Vec<KeyPick>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .v_flex()
            .gap_1()
            .children(keys.iter().enumerate().map(|(i, k)| {
                Checkbox::new((group, i))
                    .label(k.name.clone())
                    .checked(k.checked)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        if let Some(k) = select(&mut this.state).get_mut(i) {
                            k.checked = *checked;
                        }
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    fn keys_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let files: AnyElement = if self.state.file_keys.is_empty() {
            div()
                .text_sm()
                .text_color(muted)
                .child(t!("welcome.keys.none").to_string())
                .into_any_element()
        } else {
            self.key_list("file-key", &self.state.file_keys, |s| &mut s.file_keys, cx)
        };
        let agent: AnyElement = if !self.agent_loaded {
            div()
                .text_sm()
                .text_color(muted)
                .child(t!("welcome.keys.agent_loading").to_string())
                .into_any_element()
        } else if self.state.agent_keys.is_empty() {
            div()
                .text_sm()
                .text_color(muted)
                .child(t!("welcome.keys.agent_none").to_string())
                .into_any_element()
        } else {
            self.key_list(
                "agent-key",
                &self.state.agent_keys,
                |s| &mut s.agent_keys,
                cx,
            )
        };
        let body = div()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(t!("welcome.keys.files").to_string()),
            )
            .child(files)
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(t!("welcome.keys.agent").to_string()),
            )
            .child(agent);
        self.section(t!("welcome.keys.title").to_string(), body, cx)
    }

    fn storage_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let portable = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.join(crate::platform::PORTABLE_MARKER)))
            .is_some_and(|m| m.exists());
        let dir = self
            .state
            .config_dir
            .clone()
            .unwrap_or_else(crate::platform::config_dir);
        let body = div()
            .v_flex()
            .gap_2()
            .child(div().text_sm().child(dir.display().to_string()))
            .when(portable, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(t!("welcome.storage.portable").to_string()),
                )
            })
            .when(!portable, |d| {
                d.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(
                            Button::new("choose-folder")
                                .small()
                                .outline()
                                .label(t!("welcome.storage.choose").to_string())
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.choose_folder(cx)
                                })),
                        )
                        .when(self.state.config_dir.is_some(), |d| {
                            d.child(
                                Button::new("reset-folder")
                                    .small()
                                    .ghost()
                                    .label(t!("welcome.storage.reset").to_string())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.state.config_dir = None;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            });
        self.section(t!("welcome.storage.title").to_string(), body, cx)
    }

    fn summary(&self, cx: &Context<Self>) -> AnyElement {
        let lines: Vec<String> = self.state.changes().iter().map(describe).collect();
        let body = if lines.is_empty() {
            div().child(t!("welcome.summary.nothing").to_string())
        } else {
            div()
                .v_flex()
                .children(lines.into_iter().map(|l| div().child(format!("- {l}"))))
        };
        let surf = super::style::surfaces(cx);
        div()
            .v_flex()
            .gap_1()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(surf.card_border)
            .bg(surf.card)
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .text_color(cx.theme().foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("welcome.summary.title").to_string()),
            )
            .child(body)
            .into_any_element()
    }
}

fn agent_pick(entry: (PublicKey, String)) -> KeyPick {
    let (key, comment) = entry;
    let name = if comment.trim().is_empty() {
        key.fingerprint(Default::default()).to_string()
    } else {
        comment
    };
    KeyPick {
        name,
        kind: crate::model::IdentityKind::Agent,
        public_key: key.to_openssh().unwrap_or_default(),
        checked: true,
    }
}

fn describe(c: &Change) -> String {
    match c {
        Change::Keymap(k) => t!("welcome.change.keymap", name = keymap_name(*k)).to_string(),
        Change::CopyMode(m) => t!(
            "welcome.change.copy_mode",
            name = match m {
                CopyMode::WindowsTerminal => t!("welcome.value.copy_wt"),
                CopyMode::Putty => t!("welcome.value.copy_putty"),
            }
        )
        .to_string(),
        Change::Cursor(s) => t!(
            "welcome.change.cursor",
            name = match s {
                CursorStyle::Bar => t!("welcome.value.bar"),
                CursorStyle::Block => t!("welcome.value.block"),
                CursorStyle::Underline => t!("welcome.value.underline"),
            }
        )
        .to_string(),
        Change::Bell(b) => t!(
            "welcome.change.bell",
            name = match b {
                Bell::None => t!("welcome.value.bell_none"),
                Bell::Visual => t!("welcome.value.bell_visual"),
                Bell::Sound => t!("welcome.value.bell_sound"),
            }
        )
        .to_string(),
        Change::Language(l) => t!(
            "welcome.change.language",
            name = match l {
                Language::System => t!("welcome.value.system"),
                Language::En => "English".into(),
                Language::De => "Deutsch".into(),
            }
        )
        .to_string(),
        Change::Theme(m) => t!(
            "welcome.change.theme",
            name = match m {
                Theme::System => t!("welcome.value.system"),
                Theme::Light => t!("welcome.value.light"),
                Theme::Dark => t!("welcome.value.dark"),
            }
        )
        .to_string(),
        Change::Accent => t!("welcome.change.accent").to_string(),
        Change::Font(f, size) => t!("welcome.change.font", name = f, size = size).to_string(),
        Change::Identities(n) => t!("welcome.change.identities", count = n).to_string(),
        Change::ConfigDir(p) => t!("welcome.change.config_dir", path = p.display()).to_string(),
    }
}

fn keymap_name(k: KeymapPreset) -> String {
    let origin = match k {
        KeymapPreset::WindowsTerminal => Origin::WindowsTerminal,
        KeymapPreset::MobaXterm => Origin::MobaXterm,
        KeymapPreset::RoyalTs => Origin::RoyalTs,
        KeymapPreset::Putty => Origin::Putty,
        KeymapPreset::Tmux => Origin::Tmux,
    };
    t!(origin.label_key()).to_string()
}

impl Focusable for WelcomeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WelcomeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let customize = self.customize;
        let toggle = Button::new("customize")
            .outline()
            .label(if customize {
                t!("welcome.hide").to_string()
            } else {
                t!("welcome.customize").to_string()
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.customize = !this.customize;
                cx.notify();
            }));
        let start = Button::new("get-started")
            .primary()
            .label(t!("welcome.get_started").to_string())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.finish(window, cx)));
        div()
            .id("welcome")
            .track_focus(&self.focus)
            .key_context("Welcome")
            .size_full()
            .overflow_y_scroll()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    // Only on the page itself: a focused control (Customize,
                    // Choose folder, ...) clicks on Enter key-up, after this.
                    "enter" if this.focus.is_focused(window) => this.finish(window, cx),
                    "escape" => this.skip(window, cx),
                    _ => {}
                }
            }))
            .child(
                div()
                    .v_flex()
                    .gap_4()
                    .mx_auto()
                    .max_w(px(680.))
                    .px_6()
                    .pb_8()
                    // Short page: sit a bit above the middle, like a dialog.
                    .pt(px(if customize { 32. } else { 120. }))
                    .child(
                        div()
                            .h_flex()
                            .gap_5()
                            .pb_2()
                            .child(img(super::icons::LOGO_LARGE).size(px(72.)).flex_none())
                            .child(
                                div()
                                    .v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_3xl()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(t!("welcome.title").to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(t!("welcome.subtitle").to_string()),
                                    ),
                            ),
                    )
                    .when(customize, |d| {
                        d.child(self.origin_section(cx))
                            .child(self.look_section(cx))
                            .child(self.keys_section(cx))
                            .child(self.storage_section(cx))
                    })
                    .child(self.summary(cx))
                    .child(div().h_flex().gap_2().child(start).child(toggle))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(t!("welcome.skip_hint").to_string()),
                    ),
            )
    }
}
