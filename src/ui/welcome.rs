//! First-run welcome page. Self-contained view: the host (main window)
//! creates it with the current settings and two callbacks, and decides what
//! to do with the result. The view itself never writes any file.
//!
//! Enter = Get started, Esc = skip (defaults). Look changes (language, theme,
//! accent, font) are reported through `on_look` as they are picked, everything
//! else is only handed over with the final [`WelcomeOutcome`].
//!
//! What was picked lives in [`WelcomeState`] (`onboarding`, testable without a
//! window), which also says what the picks change. This file draws it: logo and
//! title, the options behind "Customize", the summary of changes, the buttons.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, AsyncWindowContext, ClickEvent, Context, Div, Entity,
    FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, WeakEntity, Window, div, img, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{InputEvent, InputState, NumberInput};
use gpui_component::{ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _};
use russh::keys::ssh_key::PublicKey;
use rust_i18n::t;

use super::icons::RiftIcon;
use super::menu::{DropdownMenuExt as _, MenuItem};
use super::style;
use crate::import::Source;
use crate::model::{
    Auth, Bell, CopyMode, CursorStyle, Identity, KeySource, KeymapPreset, Language, Rgba, Settings,
    ShellIntegration, Theme,
};
use crate::onboarding::{Change, KeyPick, Origin, WelcomeState, discover_keys, pick_from_pub};
use crate::{platform, ssh};

/// What the user chose.
pub enum WelcomeOutcome {
    /// Esc: keep the defaults. The host should still write a default
    /// `config.toml` so the page does not open again, and undo the look
    /// (the view already reported the original settings through `on_look`).
    Skipped,
    /// Get started.
    Finished(Box<Finished>),
}

/// Everything "Get started" hands to the host.
pub struct Finished {
    /// The settings with all picks applied.
    pub settings: Settings,
    /// Identities to append to the active profile (File/Agent, no secrets).
    pub identities: Vec<Identity>,
    /// Move the config folder here (`platform::set_config_dir`) before saving.
    pub config_dir: Option<PathBuf>,
    /// Open the import preview for this source afterwards.
    pub import: Option<Source>,
}

/// Called once, with the result.
type DoneFn = Box<dyn Fn(WelcomeOutcome, &mut Window, &mut App)>;
/// Called with the settings so far whenever the look changes.
type LookFn = Box<dyn Fn(&Settings, &mut Window, &mut App)>;

/// Font families that ship with Windows 11.
const FONTS: [&str; 3] = ["Cascadia Mono", "Consolas", "Courier New"];
/// Width of the centered content column.
const CONTENT_W: f32 = 640.;
/// Widest the centered texts above and below the cards get.
const TEXT_W: f32 = 520.;
/// Smallest and largest terminal font size offered here.
const FONT_SIZE: (f32, f32) = (8., 32.);
/// Colors of the font preview. Always dark: it shows the font, not the theme.
const PREVIEW_BG: u32 = 0x1e1e2e;
const PREVIEW_TEXT: u32 = 0xcdd6f4;

/// The page. Enter, Esc or "Get started" ends it.
pub struct WelcomeView {
    /// What was picked so far.
    state: WelcomeState,
    /// The options are unfolded.
    customize: bool,
    /// The result was handed over; a second Enter or Esc does nothing.
    done: bool,
    /// The agents have answered (or there are none).
    agent_loaded: bool,
    /// Import sources with data on this PC (found in the background).
    found: Vec<Source>,
    /// The "import connections" box for the picked origin.
    import_checked: bool,
    /// Focus of the page itself, where Enter means "Get started".
    focus: FocusHandle,
    /// Font size stepper.
    font_input: Entity<InputState>,
    _font_sub: Subscription,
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
        let state = WelcomeState::new(settings);
        let (min, max) = FONT_SIZE;
        let font_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(state.font_size.to_string())
                .min(min.into())
                .max(max.into())
                .step(1.)
        });
        let _font_sub = cx.subscribe_in(
            &font_input,
            window,
            move |this, input, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Ok(v) = input.read(cx).value().trim().parse::<f32>()
                {
                    let v = v.clamp(min, max);
                    if v != this.state.font_size {
                        this.state.font_size = v;
                        this.look_changed(window, cx);
                    }
                }
            },
        );
        Self {
            font_input,
            _font_sub,
            state,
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

    /// Looks for keys in `~/.ssh`, for other apps to import from and for keys in
    /// the agents, off the UI thread and after the first frame. One after the
    /// other, the agents last: they may take a while to answer.
    fn scan_keys(window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let files = async { ssh_folder_keys() };
            Self::scan(&this, cx, files, |view, keys| view.state.file_keys = keys).await;
            let sources = async { platform::import_sources_found() };
            Self::scan(&this, cx, sources, |view, found| view.found = found).await;
            let agent = async { ssh::runtime::get().block_on(ssh::agent::list_keys()) };
            Self::scan(&this, cx, agent, |view, keys| {
                view.state.agent_keys = keys.into_iter().map(agent_pick).collect();
                view.agent_loaded = true;
            })
            .await;
        })
        .detach();
    }

    /// Runs `work` in the background and shows its result. If the page was
    /// closed meanwhile, the result is dropped.
    async fn scan<T: Send + 'static>(
        this: &WeakEntity<Self>,
        cx: &mut AsyncWindowContext,
        work: impl Future<Output = T> + Send + 'static,
        show: impl FnOnce(&mut Self, T),
    ) {
        let result = cx.background_executor().spawn(work).await;
        this.update(cx, |view, cx| {
            show(view, result);
            cx.notify();
        })
        .ok();
    }

    /// The import offered for the picked origin, if that app's data was
    /// found on this PC.
    fn import_offer(&self) -> Option<Source> {
        self.state
            .origin
            .import_source()
            .filter(|s| self.found.contains(s))
    }

    /// Shows the picked look in the whole window, as a preview.
    fn look_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.on_look)(&self.state.settings(), window, cx);
        cx.notify();
    }

    /// "Get started": hands over everything that was picked.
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

    /// Esc: takes back the previewed look and ends without changes.
    fn skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.done, true) {
            return;
        }
        (self.on_look)(self.state.base(), window, cx);
        (self.on_done)(WelcomeOutcome::Skipped, window, cx);
    }

    /// Asks for the config folder. It is only moved by the host, at the end.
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
                this.update(cx, |view, cx| {
                    view.state.config_dir = Some(p);
                    cx.notify();
                })
                .ok();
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
            .w(px(180.))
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

    /// "Where do you come from?", with the offer to import from that app.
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
                    RiftIcon::Keyboard,
                    t!("welcome.origin.label").to_string(),
                    Some(t!("welcome.origin.desc").to_string()),
                    control,
                    false,
                    cx,
                ))
                .children(import),
        )
    }

    /// Language, theme, accent and font.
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
        // The same picker as Settings > Appearance.
        let this = cx.entity().downgrade();
        let accent = super::settings::accent_swatches(
            s.accent,
            Rc::new(move |v, window, cx| {
                this.update(cx, |this, cx| {
                    this.state.accent = v;
                    this.look_changed(window, cx);
                })
                .ok();
            }),
            cx,
        );
        // The same stepper as the font size in the settings.
        let size = NumberInput::new(&self.font_input)
            .small()
            .w(px(140.))
            .accessibility_label(t!("welcome.look.font_size").to_string())
            .into_any_element();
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
            .child(self.font_preview());
        section(t!("welcome.look.title").to_string(), body)
    }

    /// A few terminal lines in the picked font and size.
    fn font_preview(&self) -> Div {
        div()
            .m_4()
            .mt_0()
            .p_3()
            .rounded_md()
            .bg(rgb(PREVIEW_BG))
            .text_color(rgb(PREVIEW_TEXT))
            .font_family(self.state.font_family.clone())
            .text_size(px(self.state.font_size))
            .child("user@host:~$ ls -la")
            .child("drwxr-xr-x  rift  Ä ö ü ß")
            .child("user@host:~$ _")
    }

    /// One row with a checkbox per key. `select` finds the same list in the state
    /// again when a box is clicked; `first`: these rows are at the top of the card.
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
                    Auth::Key {
                        source: KeySource::File { path },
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

    /// Keys from `~/.ssh`, then those of the agents, or a note for each.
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
        // There is a row above now, a key or the note.
        if !self.agent_loaded {
            rows.push(note_row(
                t!("welcome.keys.agent_loading").to_string(),
                true,
                cx,
            ));
        } else if self.state.agent_keys.is_empty() {
            rows.push(note_row(
                t!("welcome.keys.agent_none").to_string(),
                true,
                cx,
            ));
        } else {
            rows.extend(self.key_rows(
                "agent-key",
                &self.state.agent_keys,
                |s| &mut s.agent_keys,
                false,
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

    /// Where the config folder goes. Fixed in portable mode.
    fn storage_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let portable = platform::portable_mode();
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
            let dir = self.state.config_dir.clone();
            let dir = dir.unwrap_or_else(platform::config_dir);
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
    fn summary(&self, cx: &App) -> AnyElement {
        let changes = self.state.changes();
        let header = div()
            .px_4()
            .pt_3()
            .pb_2()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(t!("welcome.summary.title").to_string());
        card(cx)
            .w_full()
            .child(header)
            .when(changes.is_empty(), |d| {
                d.child(
                    div()
                        .px_4()
                        .pb_3()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(t!("welcome.summary.nothing").to_string()),
                )
            })
            .children(
                changes
                    .iter()
                    .map(|c| summary_row(describe(c, self.state.accent), cx)),
            )
            .into_any_element()
    }

    /// Logo, title and what this page is for.
    fn header(&self, cx: &App) -> Div {
        div()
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
                    .max_w(px(TEXT_W))
                    .text_center()
                    .text_color(cx.theme().muted_foreground)
                    .child(t!("welcome.subtitle").to_string()),
            )
    }

    /// Everything that can be customized, hidden at first.
    fn options(&self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .w_full()
            .gap_2()
            .child(self.origin_section(cx))
            .child(self.look_section(cx))
            .child(self.keys_section(cx))
            .child(self.shell_section(cx))
            .child(self.storage_section(cx))
    }

    /// "Get started", "Customize" and the hint about Esc.
    fn buttons(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        // Enter on the page = Get started: show that with a focus ring.
        let page_focused = self.focus.is_focused(window);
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
        let toggle = Button::new("customize")
            .min_w(px(140.))
            .label(if self.customize {
                t!("welcome.hide").to_string()
            } else {
                t!("welcome.customize").to_string()
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.customize = !this.customize;
                cx.notify();
            }));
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
                    .max_w(px(TEXT_W))
                    .text_xs()
                    .text_center()
                    .text_color(muted)
                    .child(t!("welcome.skip_hint").to_string()),
            )
    }
}

/// Card like the settings page.
fn card(cx: &App) -> Div {
    style::card(&style::surfaces(cx))
}

/// The line above every row of a card but the first.
fn with_divider(row: Div, divider: bool, cx: &App) -> Div {
    row.when(divider, |d| {
        d.border_t_1().border_color(style::surfaces(cx).divider)
    })
}

/// Public keys in `~/.ssh` that have their private key next to them.
fn ssh_folder_keys() -> Vec<KeyPick> {
    let known_hosts = platform::known_hosts_path();
    let Some(dir) = known_hosts.parent() else {
        return Vec::new();
    };
    discover_keys(dir)
        .iter()
        .filter_map(|p| pick_from_pub(p))
        .collect()
}

/// A title above a card.
fn section(title: String, body: impl IntoElement) -> AnyElement {
    div()
        .v_flex()
        .w_full()
        .child(style::section_title(title))
        .child(body)
        .into_any_element()
}

/// A title and a line of explanation above a card.
fn section_with_desc(title: String, desc: String, body: impl IntoElement, cx: &App) -> AnyElement {
    div()
        .v_flex()
        .w_full()
        .child(style::section_title(title))
        .child(style::section_desc(desc, cx))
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
    with_divider(div(), divider, cx)
        .h_flex()
        .w_full()
        .min_h(px(64.))
        .gap_4()
        .px_4()
        .py_2p5()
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

/// A row with nothing but a gray line of text.
fn note_row(text: String, divider: bool, cx: &App) -> AnyElement {
    // Lines up with the titles of the icon rows above (px_4 + icon + gap_4).
    with_divider(div(), divider, cx)
        .pl(px(52.))
        .pr_4()
        .py_3()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

/// A key from an agent, ticked. Without a comment it goes by its fingerprint.
fn agent_pick(entry: (PublicKey, String)) -> KeyPick {
    let (key, comment) = entry;
    let name = if comment.trim().is_empty() {
        key.fingerprint(Default::default()).to_string()
    } else {
        comment
    };
    KeyPick {
        name,
        auth: Auth::Agent,
        public_key: key.to_openssh().unwrap_or_default(),
        checked: true,
    }
}

/// One summary row.
struct Described {
    icon: Icon,
    label: String,
    value: String,
    /// Colored dot before the value.
    swatch: Option<Hsla>,
}

/// "Label: value" with an icon, and a dot in the color for the accent.
fn summary_row(d: Described, cx: &App) -> Div {
    let theme = cx.theme();
    let (muted, fg) = (theme.muted_foreground, theme.foreground);
    with_divider(div(), true, cx)
        .h_flex()
        .gap_3()
        .min_h(px(36.))
        .px_4()
        .py_1p5()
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
}

/// A summary row without a colored dot.
fn described(icon: impl Into<Icon>, label_key: &str, value: String) -> Described {
    Described {
        icon: icon.into(),
        label: t!(label_key).to_string(),
        value,
        swatch: None,
    }
}

/// How the summary puts a change into words.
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
            let c = accent.map_or(super::settings::RIFT_PURPLE, |a| {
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
            if *n == 1 {
                t!("welcome.value.identities_one").to_string()
            } else {
                t!("welcome.value.identities", count = n).to_string()
            },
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

/// Shell integration modes and their labels.
const SHELL_CHOICES: [(ShellIntegration, &str); 3] = [
    (ShellIntegration::Off, "shell.mode.off"),
    (ShellIntegration::Automatic, "shell.mode.automatic"),
    (ShellIntegration::Manual, "shell.mode.manual"),
];

/// A keymap preset goes by the name of the app it comes from.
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
                                    .child(self.header(cx))
                                    .when(self.customize, |d| d.child(self.options(cx)))
                                    .child(self.summary(cx))
                                    .child(self.buttons(window, cx)),
                            ),
                    ),
            )
    }
}
