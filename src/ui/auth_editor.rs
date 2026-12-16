//! Form for a login (user name plus password, key or agent), shared by the
//! identity editor and the "own credentials" of the connection editor.
//!
//! Secrets typed or generated here stay in memory until [`AuthEditor::commit`],
//! which runs only after the profile was saved: a failed save never leaves
//! a secret behind. `commit` also deletes the secrets the old login kept and
//! the new one does not use (see [`credentials::stale_secrets`]).

use std::path::PathBuf;

use gpui::{
    App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, IntoElement, ParentElement,
    PathPromptOptions, Render, Styled, Window, div, prelude::FluentBuilder as _,
};
use gpui_component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_component::form::field;
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::switch::Switch;
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _,
};
use rust_i18n::t;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::icons::RiftIcon;
use super::identities::public_key_summary;
use crate::credentials::{self, secret_kinds};
use crate::keys;
use crate::model::{Auth, KeySource, Login};
use crate::secrets::{self, SecretKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Password,
    Key,
    Agent,
}

/// Reads the public half of the key file at `path` in the background and shows
/// it, unless another key was chosen meanwhile. Failures stay silent: the login
/// works without it, only "Copy public key" does not.
fn derive_public(path: PathBuf, allow_network: bool, cx: &mut Context<AuthEditor>) {
    cx.spawn(async move |this, cx| {
        let read = path.clone();
        let public = cx
            .background_executor()
            .spawn(async move { keys::public_from_file(&read, allow_network) })
            .await;
        if let Ok(public) = public {
            this.update(cx, |this, cx| {
                // Only if the key was not changed meanwhile.
                let same = matches!(&this.source, Some(KeySource::File { path: p }) if *p == path);
                if same && this.public_key.is_none() {
                    this.public_key = Some(public);
                    cx.notify();
                }
            })
            .ok();
        }
    })
    .detach();
}

/// A login being edited and where its secrets go.
pub struct AuthEditor {
    /// Secrets are written under this id.
    owner: Uuid,
    /// Login whose secrets already exist, and under which id (another id
    /// for a duplicated connection: they are copied on commit).
    stored: Option<(Uuid, Login)>,
    username: Entity<InputState>,
    kind: Kind,
    save_password: bool,
    password: Entity<InputState>,
    source: Option<KeySource>,
    /// Private key picked here (pasted or generated), not stored yet.
    pending_key: Option<Zeroizing<String>>,
    public_key: Option<String>,
    agent_key: Entity<InputState>,
    pasting: bool,
    paste: Entity<TextareaState>,
    save_passphrase: bool,
    passphrase: Entity<InputState>,
    /// Last key action result: (is_error, message).
    status: Option<(bool, String)>,
    /// Only the password method (FTP logins); the method buttons are hidden.
    password_only: bool,
    /// Key files on network paths may be opened to read their public half
    /// (`Settings::allow_network_key_paths`).
    allow_network: bool,
}

impl AuthEditor {
    /// Editor for `login`, writing secrets under `owner`. `stored`: the id
    /// whose secrets belong to `login` today (`None` for a new login).
    /// `allow_network`: `Settings::allow_network_key_paths`, `false` if the
    /// caller does not know it. The editor opens the key file of `login` by
    /// itself, and that path may come from an imported profile.
    pub fn new(
        owner: Uuid,
        login: &Login,
        stored: Option<Uuid>,
        allow_network: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kinds = stored
            .map(|_| secret_kinds(&login.auth))
            .unwrap_or_default();
        let masked = |has: bool, hint: &str, window: &mut Window, cx: &mut App| {
            let hint = if has {
                t!(hint).to_string()
            } else {
                String::new()
            };
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(hint))
        };
        let password = masked(
            kinds.contains(&SecretKind::Password),
            "editor.password_unchanged",
            window,
            cx,
        );
        let passphrase = masked(
            kinds.contains(&SecretKind::Passphrase),
            "auth.passphrase_unchanged",
            window,
            cx,
        );
        let username = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(login.username.clone())
                .placeholder(t!("auth.username_placeholder").to_string())
        });
        let agent_key = cx.new(|cx| {
            let v = match login.auth {
                Auth::Agent => login.public_key.clone().unwrap_or_default(),
                _ => String::new(),
            };
            InputState::new(window, cx)
                .default_value(v)
                .placeholder(t!("auth.agent_key_placeholder").to_string())
        });
        let paste = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(5)
                .placeholder(t!("identities.paste_placeholder").to_string())
        });
        let (kind, save_password, source, save_passphrase) = match &login.auth {
            Auth::Password { save } => (Kind::Password, *save, None, false),
            Auth::Key {
                source,
                save_passphrase,
            } => (Kind::Key, false, Some(source.clone()), *save_passphrase),
            Auth::Agent => (Kind::Agent, false, None, false),
        };
        // A key file saved without its public half (set up elsewhere, or an
        // older profile): derive it now so "Copy public key" works.
        if let (Some(KeySource::File { path }), None, Auth::Key { .. }) =
            (&source, &login.public_key, &login.auth)
        {
            derive_public(path.clone(), allow_network, cx);
        }
        Self {
            owner,
            stored: stored.map(|id| (id, login.clone())),
            username,
            kind,
            save_password,
            password,
            source,
            pending_key: None,
            public_key: match login.auth {
                Auth::Key { .. } => login.public_key.clone(),
                _ => None,
            },
            agent_key,
            pasting: false,
            paste,
            save_passphrase,
            passphrase,
            status: None,
            password_only: false,
            allow_network,
        }
    }

    /// Restricts the form to a password login (FTP) or lifts that again.
    pub fn set_password_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.password_only = on;
        if on {
            self.kind = Kind::Password;
        }
        cx.notify();
    }

    /// Whether a secret of `kind` exists for the stored login.
    fn has_stored(&self, kind: SecretKind) -> bool {
        self.stored
            .as_ref()
            .is_some_and(|(_, l)| secret_kinds(&l.auth).contains(&kind))
    }

    /// Fills the user name unless something is typed already.
    pub fn prefill_username(&mut self, user: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.text(&self.username, cx).trim().is_empty() {
            self.username
                .update(cx, |s, cx| s.set_value(user, window, cx));
        }
    }

    fn text(&self, s: &Entity<InputState>, cx: &App) -> String {
        s.read(cx).value().to_string()
    }

    /// The login as entered, or the translated reason it cannot be saved.
    pub fn collect(&self, cx: &App) -> Result<Login, String> {
        let username = self.text(&self.username, cx).trim().to_string();
        let (auth, public_key) = match self.kind {
            Kind::Password => {
                if self.save_password
                    && self.text(&self.password, cx).is_empty()
                    && !self.has_stored(SecretKind::Password)
                {
                    return Err(t!("editor.error.password_required").to_string());
                }
                (
                    Auth::Password {
                        save: self.save_password,
                    },
                    None,
                )
            }
            Kind::Key => {
                let Some(source) = self.source.clone() else {
                    return Err(t!("auth.error.key_required").to_string());
                };
                if source == KeySource::Imported
                    && self.pending_key.is_none()
                    && !self.has_stored(SecretKind::PrivateKey)
                {
                    return Err(t!("auth.error.key_required").to_string());
                }
                if self.save_passphrase
                    && self.text(&self.passphrase, cx).is_empty()
                    && !self.has_stored(SecretKind::Passphrase)
                {
                    return Err(t!("auth.error.passphrase_required").to_string());
                }
                (
                    Auth::Key {
                        source,
                        save_passphrase: self.save_passphrase,
                    },
                    self.public_key.clone(),
                )
            }
            Kind::Agent => {
                let key = self.text(&self.agent_key, cx).trim().to_string();
                (Auth::Agent, (!key.is_empty()).then_some(key))
            }
        };
        Ok(Login {
            username,
            auth,
            public_key,
        })
    }

    /// Stores the secrets of `login` (as returned by [`Self::collect`] and
    /// already saved in the profile) and deletes the ones it no longer
    /// uses. Afterwards `login` counts as stored.
    pub fn commit(
        &mut self,
        login: &Login,
        window: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<()> {
        let owner = self.owner;
        let typed =
            |s: &Entity<InputState>, cx: &App| Zeroizing::new(s.read(cx).value().to_string());
        for kind in secret_kinds(&login.auth) {
            let value = match kind {
                SecretKind::Password => Some(typed(&self.password, cx)),
                SecretKind::Passphrase => Some(typed(&self.passphrase, cx)),
                SecretKind::PrivateKey => self.pending_key.clone(),
            }
            .filter(|v| !v.is_empty());
            match value {
                Some(v) => secrets::put(owner, kind, &v)?,
                // Nothing new typed: keep the stored one, copied over from a
                // duplicated connection's original if needed.
                None => {
                    if let Some((from, _)) = &self.stored
                        && *from != owner
                        && self.has_stored(kind)
                    {
                        secrets::copy_one(*from, owner, kind)?;
                    }
                }
            }
        }
        if let Some((from, old)) = &self.stored
            && *from == owner
        {
            credentials::clean_up(owner, &old.auth, Some(&login.auth))?;
        }
        // A cached unlocked key may be the old one.
        crate::ssh::key_cache::forget(owner);
        self.stored = Some((owner, login.clone()));
        self.pending_key = None;
        for s in [&self.password, &self.passphrase] {
            s.update(cx, |s, cx| s.set_value("", window, cx));
        }
        Ok(())
    }

    /// Deletes every secret the stored login kept (the login is gone, e.g.
    /// a connection switched from own credentials to an identity).
    pub fn forget_stored(&mut self) -> anyhow::Result<()> {
        if let Some((from, old)) = &self.stored
            && *from == self.owner
        {
            credentials::clean_up(self.owner, &old.auth, None)?;
        }
        self.stored = None;
        Ok(())
    }

    fn set_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.kind = kind;
        self.status = None;
        cx.notify();
    }

    fn report(&mut self, error: bool, msg: String, cx: &mut Context<Self>) {
        self.status = Some((error, msg));
        cx.notify();
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let allow_network = self.allow_network;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("identities.import_file").to_string().into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            // Reads the .pub sibling, or parses the key file once to derive it.
            let public = cx
                .background_executor()
                .spawn({
                    let path = path.clone();
                    async move { keys::public_from_file(&path, allow_network) }
                })
                .await;
            this.update(cx, |this, cx| {
                // An encrypted key without .pub still works; its public half
                // is just not shown. The same goes for a key on a network
                // path that is not allowed: it stays selected, and connecting
                // reports the blocked path.
                this.public_key = public.ok();
                this.source = Some(KeySource::File { path });
                this.pending_key = None;
                this.status = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn use_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = Zeroizing::new(self.paste.read(cx).value().to_string());
        if text.trim().is_empty() {
            return;
        }
        let Ok(imported) = keys::import(&text) else {
            self.report(true, t!("identities.error_invalid_key").to_string(), cx);
            return;
        };
        self.paste.update(cx, |s, cx| s.set_value("", window, cx));
        self.pasting = false;
        self.source = Some(KeySource::Imported);
        self.public_key = (!imported.public_key.is_empty()).then_some(imported.public_key);
        self.pending_key = Some(text);
        self.report(false, t!("auth.key_ready").to_string(), cx);
    }

    fn generate(&mut self, cx: &mut Context<Self>) {
        let user = self.text(&self.username, cx);
        let comment = if user.trim().is_empty() {
            "rift"
        } else {
            user.trim()
        };
        let (private, public) = keys::generate_ed25519(comment);
        self.source = Some(KeySource::Imported);
        self.public_key = Some(public);
        self.pending_key = Some(private);
        self.report(false, t!("auth.key_generated").to_string(), cx);
    }

    fn copy_public(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.public_key.clone() {
            cx.write_to_clipboard(ClipboardItem::new_string(key));
            self.report(false, t!("identities.copied").to_string(), cx);
        }
    }

    fn key_label(&self) -> String {
        match &self.source {
            None => t!("auth.no_key").to_string(),
            Some(KeySource::File { path }) => {
                t!("identities.kind_file", path = path.display().to_string()).to_string()
            }
            Some(KeySource::Imported) if self.pending_key.is_some() => {
                t!("auth.key_unsaved").to_string()
            }
            Some(KeySource::Imported) => t!("identities.kind_imported").to_string(),
        }
    }
}

impl Render for AuthEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let l = |key: &str| t!(key).to_string();
        let kind = self.kind;
        // The chosen method is a filled button, the others outlined.
        let tab = |id: &'static str, label: &str, icon: Icon, k: Kind| {
            let b = Button::new(id)
                .label(l(label))
                .icon(icon)
                .selected(kind == k);
            if kind == k { b.primary() } else { b.outline() }
        };
        let mut form = div()
            .v_flex()
            .gap_3()
            .child(
                field()
                    .label(l("editor.user"))
                    .description(l("auth.username_hint"))
                    .child(Input::new(&self.username).aria_label(l("editor.user"))),
            )
            .when(!self.password_only, |form| {
                form.child(
                    field().label(l("auth.method")).child(
                        ButtonGroup::new("auth-kind")
                            .small()
                            .child(tab(
                                "auth-password",
                                "auth.kind.password",
                                Icon::new(RiftIcon::Lock),
                                Kind::Password,
                            ))
                            .child(tab(
                                "auth-key",
                                "auth.kind.key",
                                Icon::new(RiftIcon::KeyRound),
                                Kind::Key,
                            ))
                            .child(tab(
                                "auth-agent",
                                "auth.kind.agent",
                                Icon::new(IconName::Bot),
                                Kind::Agent,
                            ))
                            .on_click(cx.listener(|this, clicked: &Vec<usize>, _, cx| {
                                let kind = match clicked.first() {
                                    Some(0) => Kind::Password,
                                    Some(1) => Kind::Key,
                                    _ => Kind::Agent,
                                };
                                this.set_kind(kind, cx);
                            })),
                    ),
                )
            });
        form = match self.kind {
            Kind::Password => form
                .child(
                    // The hint sits right under its switch, as a field
                    // description (not a separate form row with a full gap).
                    field()
                        .child(
                            Switch::new("save-password")
                                .checked(self.save_password)
                                .label(l("editor.save_password"))
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.save_password = *checked;
                                    cx.notify();
                                })),
                        )
                        .when(!self.save_password, |f| {
                            f.description(l("auth.password_asked"))
                        }),
                )
                .when(self.save_password, |form| {
                    form.child(
                        field().label(l("editor.password")).child(
                            div()
                                .h_flex()
                                .gap_2()
                                .child(
                                    div().flex_1().child(
                                        Input::new(&self.password)
                                            .mask_toggle()
                                            .aria_label(l("editor.password")),
                                    ),
                                )
                                .child(
                                    Button::new("password-generate")
                                        .outline()
                                        .icon(IconName::Redo)
                                        .label(l("tools.password.generate"))
                                        .tooltip(l("tools.password.generate_hint"))
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                let opts =
                                                    crate::tools::passgen::Options::default();
                                                if let Ok(pw) =
                                                    crate::tools::passgen::generate(&opts)
                                                {
                                                    this.password.update(cx, |s, cx| {
                                                        s.set_value(pw.as_str(), window, cx)
                                                    });
                                                }
                                            },
                                        )),
                                ),
                        ),
                    )
                }),
            Kind::Key => {
                let summary = self.public_key.as_deref().and_then(public_key_summary);
                form.child(
                    field().label(l("auth.key")).child(
                        div()
                            .v_flex()
                            .gap_2()
                            .child(div().text_sm().child(self.key_label()))
                            .children(
                                summary
                                    .map(|s| div().text_xs().text_color(muted).truncate().child(s)),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        Button::new("key-file")
                                            .small()
                                            .outline()
                                            .icon(Icon::new(RiftIcon::Folders))
                                            .label(l("identities.import_file"))
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, window, cx| {
                                                    this.choose_file(window, cx)
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new("key-paste")
                                            .small()
                                            .outline()
                                            .icon(Icon::new(RiftIcon::ClipboardPaste))
                                            .label(l("auth.paste_key"))
                                            .selected(self.pasting)
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.pasting = !this.pasting;
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new("key-generate")
                                            .small()
                                            .outline()
                                            .icon(Icon::new(RiftIcon::Sparkles))
                                            .label(l("identities.generate"))
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| this.generate(cx),
                                            )),
                                    )
                                    .child(
                                        Button::new("key-copy")
                                            .small()
                                            .outline()
                                            .icon(IconName::Copy)
                                            .label(l("identities.copy_public"))
                                            .disabled(self.public_key.is_none())
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| this.copy_public(cx),
                                            )),
                                    ),
                            ),
                    ),
                )
                .when(self.pasting, |form| {
                    form.child(
                        div()
                            .v_flex()
                            .gap_2()
                            .child(
                                Textarea::new(&self.paste)
                                    .aria_label(l("identities.paste_placeholder")),
                            )
                            .child(
                                div().h_flex().child(
                                    Button::new("key-use-paste")
                                        .small()
                                        .primary()
                                        .label(l("identities.import_paste"))
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.use_paste(window, cx)
                                            },
                                        )),
                                ),
                            ),
                    )
                })
                .child(
                    field().child(
                        Switch::new("save-passphrase")
                            .checked(self.save_passphrase)
                            .label(l("auth.save_passphrase"))
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.save_passphrase = *checked;
                                cx.notify();
                            })),
                    ),
                )
                .when(self.save_passphrase, |form| {
                    form.child(
                        field()
                            .label(l("auth.passphrase"))
                            .description(l("auth.passphrase_hint"))
                            .child(Input::new(&self.passphrase).aria_label(l("auth.passphrase"))),
                    )
                })
            }
            Kind::Agent => form.child(
                field()
                    .label(l("auth.agent_key"))
                    .description(l("auth.agent_key_hint"))
                    .child(Input::new(&self.agent_key).aria_label(l("auth.agent_key"))),
            ),
        };
        form.when_some(self.status.clone(), |d, (error, msg)| {
            d.child(
                div()
                    .text_xs()
                    .when(error, |d| d.text_color(danger))
                    .when(!error, |d| d.text_color(muted))
                    .child(msg),
            )
        })
    }
}
