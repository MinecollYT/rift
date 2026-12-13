//! First-run welcome page. Self-contained view: the host (main window)
//! creates it with the current settings and two callbacks, and decides what
//! to do with the result. The view itself never writes any file.
//!
//! Enter = Get started, Esc = skip (defaults). Look changes (language, theme,
//! accent, font) are reported through `on_look` as they are picked, everything
//! else is only handed over with the final [`WelcomeOutcome`].

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div, img,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::{ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _};
use russh::keys::ssh_key::PublicKey;
use rust_i18n::t;

use super::icons::RiftIcon;
use super::menu::{DropdownMenuExt as _, MenuItem};
use super::style;
use crate::import::Source;
use crate::model::{
    Bell, CopyMode, CursorStyle, Identity, KeymapPreset, Language, Rgba, Settings,
    ShellIntegration, Theme,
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
    /// Open the import preview for this source afterwards.
    pub import: Option<Source>,
}

type DoneFn = Box<dyn Fn(WelcomeOutcome, &mut Window, &mut App)>;
type LookFn = Box<dyn Fn(&Settings, &mut Window, &mut App)>;

/// Font families that ship with Windows 11.
const FONTS: [&str; 3] = ["Cascadia Mono", "Consolas", "Courier New"];
/// Accent swatches; the first entry is Rift purple (`accent = None`).
const ACCENTS: [u32; 6] = [0x8b5cf6, 0x3b82f6, 0x14b8a6, 0x22c55e, 0xf97316, 0xec4899];
/// Width of the centered content column.
const CONTENT_W: f32 = 640.;

pub struct WelcomeView {
    state: WelcomeState,
    customize: bool,
    done: bool,
    agent_loaded: bool,
    /// Import sources with data on this PC (found in the background).
    found: Vec<Source>,
    /// The "import connections" box for the picked origin.
    import_checked: bool,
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
            found: Vec::new(),
            import_checked: true,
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
            let found = cx
                .background_executor()
                .spawn(async { crate::platform::import_sources_found() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.found = found;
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

    /// The import offered for the picked origin, if that app's data was
    /// found on this PC.
    fn import_offer(&self) -> Option<Source> {
        self.state
            .origin
            .import_source()
            .filter(|s| self.found.contains(s))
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
            import: self.import_offer().filter(|_| self.import_checked),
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

    /// Dropdown of exclusive choices, like the settings page.
    fn dropdown<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        items: Vec<(T, String)>,
        current: T,
        set: fn(&mut WelcomeState, T),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = items
            .iter()
            .find(|(v, _)| *v == current)
            .map(|(_, l)| l.clone())
            .unwrap_or_default();
        let items = Rc::new(items);
        let this = cx.entity().downgrade();
        Button::new(id)
            .outline()
            .small()
            .min_w(px(180.))
            .justify_between()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                items.iter().fold(menu, |menu, (value, label)| {
                    let (value, this) = (*value, this.clone());
                    menu.item(
                        MenuItem::new(label.clone())
                            .checked(value == current)
                            .on_click(move |window, cx| {
                                this.update(cx, |view, cx| {
                                    set(&mut view.state, value);
                                    view.look_changed(window, cx);
                                })
                                .ok();
                            }),
                    )
                })
            })
            .into_any_element()
    }

    fn origin_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = Origin::ALL
            .iter()
            .map(|o| (*o, t!(o.label_key()).to_string()))
            .collect();
        let control = self.dropdown("origin", items, self.state.origin, |s, v| s.origin = v, cx);
        let import = self.import_offer().map(|source| {
            let check = Checkbox::new("import-origin")
                .checked(self.import_checked)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.import_checked = *checked;
                    cx.notify();
                }))
                .into_any_element();
            row(
                RiftIcon::Download,
                t!("welcome.origin.import", app = source.app_name()).to_string(),
                Some(t!("welcome.origin.import_desc").to_string()),
                check,
                true,
                cx,
            )
        });
        section(
            t!("welcome.origin.title").to_string(),
            card(cx)
                .child(row(
                    RiftIcon::Command,
                    t!("welcome.origin.label").to_string(),
                    Some(t!("welcome.origin.desc").to_string()),
                    control,
                    false,
                    cx,
                ))
                .children(import),
        )
    }

    fn look_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.state;
        let language = self.dropdown(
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
        let theme = self.dropdown(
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
        let font = self.dropdown(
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
        let ring = cx.theme().foreground;
        let accent = div()
            .h_flex()
            .gap_2()
            .children(ACCENTS.iter().enumerate().map(|(i, c)| {
                let rgba = (i > 0).then(|| rgba_of(*c));
                let selected = s.accent == rgba;
                div()
                    .id(("accent", i))
                    .size(px(26.))
                    .p(px(2.))
                    .rounded_full()
                    .cursor_pointer()
                    .border_2()
                    .border_color(if selected {
                        ring
                    } else {
                        gpui::transparent_black()
                    })
                    .child(div().size_full().rounded_full().bg(rgb(*c)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.state.accent = rgba;
                        this.look_changed(window, cx);
                    }))
            }))
            .into_any_element();
        let size = div()
            .h_flex()
            .gap_2()
            .items_center()
            .child(
                Button::new("font-smaller")
                    .small()
                    .outline()
                    .icon(IconName::Minus)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.state.font_size = (this.state.font_size - 1.0).max(8.0);
                        this.look_changed(window, cx);
                    })),
            )
            .child(
                div()
                    .w(px(48.))
                    .text_center()
                    .text_sm()
                    .child(format!("{} pt", s.font_size)),
            )
            .child(
                Button::new("font-bigger")
                    .small()
                    .outline()
                    .icon(IconName::Plus)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.state.font_size = (this.state.font_size + 1.0).min(32.0);
                        this.look_changed(window, cx);
                    })),
            )
            .into_any_element();
        let preview = div()
            .m_4()
            .mt_0()
            .p_3()
            .rounded_md()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            .font_family(s.font_family.clone())
            .text_size(px(s.font_size))
            .child("user@host:~$ ls -la")
            .child("drwxr-xr-x  rift  Ä ö ü ß")
            .child("user@host:~$ _");
        let body = card(cx)
            .child(row(
                RiftIcon::Languages,
                t!("welcome.look.language").to_string(),
                Some(t!("welcome.look.language_desc").to_string()),
                language,
                false,
                cx,
            ))
            .child(row(
                RiftIcon::SunMoon,
                t!("welcome.look.theme").to_string(),
                Some(t!("welcome.look.theme_desc").to_string()),
                theme,
                true,
                cx,
            ))
            .child(row(
                IconName::Palette,
                t!("welcome.look.accent").to_string(),
                Some(t!("welcome.look.accent_desc").to_string()),
                accent,
                true,
                cx,
            ))
            .child(row(
                RiftIcon::Type,
                t!("welcome.look.font").to_string(),
                Some(t!("welcome.look.font_desc").to_string()),
                font,
                true,
                cx,
            ))
            .child(row(
                RiftIcon::TextCursor,
                t!("welcome.look.font_size").to_string(),
                Some(t!("welcome.look.font_size_desc").to_string()),
                size,
                true,
                cx,
            ))
            .child(preview);
        section(t!("welcome.look.title").to_string(), body)
    }

    fn key_rows(
        &self,
        group: &'static str,
        keys: &[KeyPick],
        select: fn(&mut WelcomeState) -> &mut Vec<KeyPick>,
        first: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        keys.iter()
            .enumerate()
            .map(|(i, k)| {
                let desc = match &k.auth {
                    crate::model::Auth::Key {
                        source: crate::model::KeySource::File { path },
                        ..
                    } => path.display().to_string(),
                    _ => t!("welcome.keys.from_agent").to_string(),
                };
                let check = Checkbox::new((group, i))
                    .checked(k.checked)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        if let Some(k) = select(&mut this.state).get_mut(i) {
                            k.checked = *checked;
                        }
                        cx.notify();
                    }))
                    .into_any_element();
                row(
                    RiftIcon::KeyRound,
                    k.name.clone(),
                    Some(desc),
                    check,
                    !(first && i == 0),
                    cx,
                )
            })
            .collect()
    }

    fn keys_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = self.key_rows(
            "file-key",
            &self.state.file_keys,
            |s| &mut s.file_keys,
            true,
            cx,
        );
        if self.state.file_keys.is_empty() {
            rows.push(note_row(t!("welcome.keys.none").to_string(), false, cx));
        }
        let files_empty = rows.is_empty();
        if !self.agent_loaded {
            rows.push(note_row(
                t!("welcome.keys.agent_loading").to_string(),
                !files_empty,
                cx,
            ));
        } else if self.state.agent_keys.is_empty() {
            rows.push(note_row(
                t!("welcome.keys.agent_none").to_string(),
                !files_empty,
                cx,
            ));
        } else {
            rows.extend(self.key_rows(
                "agent-key",
                &self.state.agent_keys,
                |s| &mut s.agent_keys,
                files_empty,
                cx,
            ));
        }
        section_with_desc(
            t!("welcome.keys.title").to_string(),
            t!("welcome.keys.desc").to_string(),
            card(cx).children(rows),
            cx,
        )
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
        let control = if portable {
            div().into_any_element()
        } else {
            div()
                .h_flex()
                .gap_2()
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
                })
                .child(
                    Button::new("choose-folder")
                        .small()
                        .outline()
                        .label(t!("welcome.storage.choose").to_string())
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.choose_folder(cx)),
                        ),
                )
                .into_any_element()
        };
        let desc = if portable {
            t!("welcome.storage.portable").to_string()
        } else {
            dir.display().to_string()
        };
        section(
            t!("welcome.storage.title").to_string(),
            card(cx).child(row(
                IconName::FolderOpen,
                t!("welcome.storage.desc").to_string(),
                Some(desc),
                control,
                false,
                cx,
            )),
        )
    }

    /// "Shell integration?": asked once, sets the default for connections.
    fn shell_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = SHELL_CHOICES
            .iter()
            .map(|(v, key)| (*v, t!(*key).to_string()))
            .collect();
        let control = self.dropdown(
            "shell-integration",
            items,
            self.state.shell_integration,
            |s, v| s.shell_integration = v,
            cx,
        );
        section_with_desc(
            t!("welcome.shell.title").to_string(),
            t!("welcome.shell.explain").to_string(),
            card(cx).child(row(
                IconName::SquareTerminal,
                t!("welcome.shell.label").to_string(),
                Some(t!("welcome.shell.desc").to_string()),
                control,
                false,
                cx,
            )),
            cx,
        )
    }

    /// What Get started changes, as a card of "Setting: value" rows.
    fn summary(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        let surf = style::surfaces(cx);
        let changes = self.state.changes();
        let header = div()
            .px_4()
            .pt_3()
            .pb_2()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(t!("welcome.summary.title").to_string());
        let body: Vec<AnyElement> = if changes.is_empty() {
            vec![
                div()
                    .px_4()
                    .pb_3()
                    .text_sm()
                    .text_color(muted)
                    .child(t!("welcome.summary.nothing").to_string())
                    .into_any_element(),
            ]
        } else {
            changes
                .iter()
                .map(|c| {
                    let d = describe(c, self.state.accent);
                    div()
                        .h_flex()
                        .gap_3()
                        .min_h(px(36.))
                        .px_4()
                        .py_1p5()
                        .border_t_1()
                        .border_color(surf.divider)
                        .text_sm()
                        .child(
                            Icon::new(d.icon)
                                .size(px(16.))
                                .text_color(muted)
                                .flex_none(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(muted)
                                        .child(format!("{}:", d.label)),
                                )
                                .when_some(d.swatch, |r, c| {
                                    r.child(div().flex_none().size(px(12.)).rounded_full().bg(c))
                                })
                                .child(div().min_w_0().truncate().text_color(fg).child(d.value)),
                        )
                        .into_any_element()
                })
                .collect()
        };
        card(cx)
            .w_full()
            .child(header)
            .children(body)
            .into_any_element()
    }
}

/// Card like the settings page: translucent, rounded, bordered.
fn card(cx: &App) -> Div {
    let surf = style::surfaces(cx);
    div()
        .v_flex()
        .rounded_lg()
        .border_1()
        .border_color(surf.card_border)
        .bg(surf.card)
        .overflow_hidden()
}

fn section(title: String, body: impl IntoElement) -> AnyElement {
    div()
        .v_flex()
        .w_full()
        .child(style::section_title(title))
        .child(body)
        .into_any_element()
}

fn section_with_desc(title: String, desc: String, body: impl IntoElement, cx: &App) -> AnyElement {
    div()
        .v_flex()
        .w_full()
        .child(style::section_title(title))
        .child(
            div()
                .px_1()
                .pb_2()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(desc),
        )
        .child(body)
        .into_any_element()
}

/// Settings-style row: icon, title, description, control at the right.
fn row(
    icon: impl Into<Icon>,
    title: impl Into<SharedString>,
    desc: Option<String>,
    control: AnyElement,
    divider: bool,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    div()
        .h_flex()
        .w_full()
        .min_h(px(64.))
        .gap_4()
        .px_4()
        .py_2p5()
        .when(divider, |d| {
            d.border_t_1().border_color(style::surfaces(cx).divider)
        })
        .child(
            div()
                .flex_none()
                .w(px(20.))
                .flex()
                .justify_center()
                .child(icon.into().text_color(muted)),
        )
        .child(
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(title.into()))
                .when_some(desc, |d, t| {
                    d.child(div().text_xs().text_color(muted).child(t))
                }),
        )
        .child(div().flex_none().h_flex().gap_2().child(control))
        .into_any_element()
}

fn note_row(text: String, divider: bool, cx: &App) -> AnyElement {
    div()
        .px_4()
        .py_3()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .when(divider, |d| {
            d.border_t_1().border_color(style::surfaces(cx).divider)
        })
        .child(text)
        .into_any_element()
}

fn rgba_of(c: u32) -> Rgba {
    Rgba {
        r: (c >> 16) as u8,
        g: (c >> 8) as u8,
        b: c as u8,
        a: 255,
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
        auth: crate::model::Auth::Agent,
        public_key: key.to_openssh().unwrap_or_default(),
        checked: true,
    }
}

/// One summary row.
struct Described {
    icon: Icon,
    label: String,
    value: String,
    swatch: Option<Hsla>,
}

fn described(icon: impl Into<Icon>, label_key: &str, value: String) -> Described {
    Described {
        icon: icon.into(),
        label: t!(label_key).to_string(),
        value,
        swatch: None,
    }
}

fn describe(c: &Change, accent: Option<Rgba>) -> Described {
    match c {
        Change::Keymap(k) => {
            described(RiftIcon::Keyboard, "welcome.change.keymap", keymap_name(*k))
        }
        Change::CopyMode(m) => described(
            RiftIcon::Clipboard,
            "welcome.change.copy_mode",
            match m {
                CopyMode::WindowsTerminal => t!("welcome.value.copy_wt"),
                CopyMode::Putty => t!("welcome.value.copy_putty"),
            }
            .to_string(),
        ),
        Change::Cursor(s) => described(
            RiftIcon::TextCursor,
            "welcome.change.cursor",
            match s {
                CursorStyle::Bar => t!("welcome.value.bar"),
                CursorStyle::Block => t!("welcome.value.block"),
                CursorStyle::Underline => t!("welcome.value.underline"),
            }
            .to_string(),
        ),
        Change::Bell(b) => described(
            IconName::Bell,
            "welcome.change.bell",
            match b {
                Bell::None => t!("welcome.value.bell_none"),
                Bell::Visual => t!("welcome.value.bell_visual"),
                Bell::Sound => t!("welcome.value.bell_sound"),
            }
            .to_string(),
        ),
        Change::Language(l) => described(
            RiftIcon::Languages,
            "welcome.change.language",
            match l {
                Language::System => t!("welcome.value.system").to_string(),
                Language::En => "English".into(),
                Language::De => "Deutsch".into(),
            },
        ),
        Change::Theme(m) => described(
            RiftIcon::SunMoon,
            "welcome.change.theme",
            match m {
                Theme::System => t!("welcome.value.system"),
                Theme::Light => t!("welcome.value.light"),
                Theme::Dark => t!("welcome.value.dark"),
            }
            .to_string(),
        ),
        Change::Accent => {
            let c = accent.map_or(ACCENTS[0], |a| {
                (u32::from(a.r) << 16) | (u32::from(a.g) << 8) | u32::from(a.b)
            });
            Described {
                swatch: Some(rgb(c).into()),
                ..described(
                    IconName::Palette,
                    "welcome.change.accent",
                    format!("#{c:06X}"),
                )
            }
        }
        Change::Font(f, size) => described(
            RiftIcon::Type,
            "welcome.change.font",
            t!("welcome.value.font", name = f, size = size).to_string(),
        ),
        Change::Identities(n) => described(
            RiftIcon::KeyRound,
            "welcome.change.identities",
            t!("welcome.value.identities", count = n).to_string(),
        ),
        Change::ConfigDir(p) => described(
            IconName::FolderOpen,
            "welcome.change.config_dir",
            p.display().to_string(),
        ),
        Change::ShellIntegration(m) => described(
            IconName::SquareTerminal,
            "welcome.change.shell",
            SHELL_CHOICES
                .iter()
                .find(|(v, _)| v == m)
                .map(|(_, key)| t!(*key).to_string())
                .unwrap_or_default(),
        ),
    }
}

const SHELL_CHOICES: [(ShellIntegration, &str); 3] = [
    (ShellIntegration::Off, "shell.mode.off"),
    (ShellIntegration::Automatic, "shell.mode.automatic"),
    (ShellIntegration::Manual, "shell.mode.manual"),
];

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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let customize = self.customize;
        let theme = cx.theme();
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        // Enter on the page = Get started: show that with a focus ring.
        let page_focused = self.focus.is_focused(window);
        let toggle = Button::new("customize")
            .min_w(px(140.))
            .label(if customize {
                t!("welcome.hide").to_string()
            } else {
                t!("welcome.customize").to_string()
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.customize = !this.customize;
                cx.notify();
            }));
        let start = div()
            .p(px(2.))
            .rounded(px(8.))
            .border_2()
            .border_color(if page_focused {
                fg
            } else {
                gpui::transparent_black()
            })
            .child(
                Button::new("get-started")
                    .primary()
                    .min_w(px(140.))
                    .label(t!("welcome.get_started").to_string())
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.finish(window, cx)),
                    ),
            );
        let header = div()
            .v_flex()
            .items_center()
            .gap_2()
            .child(img(super::icons::LOGO_LARGE).size(px(72.)).flex_none())
            .child(
                div()
                    .pt_2()
                    .text_3xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_center()
                    .child(t!("welcome.title").to_string()),
            )
            .child(
                div()
                    .max_w(px(520.))
                    .text_center()
                    .text_color(muted)
                    .child(t!("welcome.subtitle").to_string()),
            );
        div()
            .id("welcome")
            .track_focus(&self.focus)
            .key_context("Welcome")
            .relative()
            .size_full()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    // Only on the page itself: a focused control (Customize,
                    // Choose folder, ...) clicks on Enter key-up, after this.
                    "enter" if this.focus.is_focused(window) => this.finish(window, cx),
                    "escape" => this.skip(window, cx),
                    _ => {}
                }
            }))
            .child(super::menu::area())
            .child(
                div()
                    .id("welcome-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        // At least as tall as the window: the column sits in
                        // the middle, a taller one scrolls from the top.
                        div()
                            .min_h_full()
                            .w_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .px_6()
                            .py_10()
                            .child(
                                div()
                                    .v_flex()
                                    .items_center()
                                    .gap_6()
                                    .w_full()
                                    .max_w(px(CONTENT_W))
                                    .child(header)
                                    .when(customize, |d| {
                                        d.child(
                                            div()
                                                .v_flex()
                                                .w_full()
                                                .gap_2()
                                                .child(self.origin_section(cx))
                                                .child(self.look_section(cx))
                                                .child(self.keys_section(cx))
                                                .child(self.shell_section(cx))
                                                .child(self.storage_section(cx)),
                                        )
                                    })
                                    .child(self.summary(cx))
                                    .child(
                                        div()
                                            .v_flex()
                                            .items_center()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .justify_center()
                                                    .gap_3()
                                                    .child(start)
                                                    .child(toggle),
                                            )
                                            .child(
                                                div()
                                                    .max_w(px(520.))
                                                    .text_xs()
                                                    .text_center()
                                                    .text_color(muted)
                                                    .child(t!("welcome.skip_hint").to_string()),
                                            ),
                                    ),
                            ),
                    ),
            )
    }
}
