//! Identities page: reusable logins (user name plus password, key or agent).
//! List with edit, duplicate, delete and copy public key; "New identity"
//! and "Edit" open [`IdentityEditor`].
//!
//! The view reads and edits the workspace profile directly. Secrets only go
//! through `secrets`, after the profile was saved (see `auth_editor`).

use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::form::field;
use gpui_component::input::{Input, InputState};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, WindowExt as _,
};
use russh::keys::ssh_key::PublicKey;
use rust_i18n::t;
use uuid::Uuid;

use super::app::Workspace;
use super::auth_editor::AuthEditor;
use super::dialogs;
use super::icons::RiftIcon;
use crate::model::{Auth, Identity, KeySource, Profile};
use crate::secrets;
use crate::ssh::known_hosts;

/// Short display form of an OpenSSH public key line: "ssh-ed25519 SHA256:...".
pub fn public_key_summary(line: &str) -> Option<String> {
    let key = PublicKey::from_openssh(line.trim()).ok()?;
    Some(format!(
        "{} {}",
        key.algorithm().as_str(),
        known_hosts::fingerprint(&key)
    ))
}

/// One-line description of how an identity logs in.
pub fn auth_label(auth: &Auth) -> String {
    match auth {
        Auth::Password { save: true } => t!("auth.summary.password_saved").to_string(),
        Auth::Password { save: false } => t!("auth.summary.password_asked").to_string(),
        Auth::Key {
            source: KeySource::Imported,
            ..
        } => t!("identities.kind_imported").to_string(),
        Auth::Key {
            source: KeySource::File { path },
            ..
        } => t!("identities.kind_file", path = path.display().to_string()).to_string(),
        Auth::Agent => t!("identities.kind_agent").to_string(),
    }
}

/// Copy of `ident` with a new id and `suffix` appended to the name. Its
/// secrets are copied by the caller after the profile is saved.
pub fn duplicate_identity(ident: &Identity, suffix: &str) -> Identity {
    Identity {
        id: Uuid::new_v4(),
        name: format!("{}{suffix}", ident.name),
        ..ident.clone()
    }
}

/// Inserts `ident` after the identity with the same id, or appends it.
pub fn upsert_identity(p: &mut Profile, ident: Identity, after: Option<Uuid>) {
    if let Some(i) = p.identities.iter_mut().find(|i| i.id == ident.id) {
        *i = ident;
        return;
    }
    match after.and_then(|a| p.identities.iter().position(|i| i.id == a)) {
        Some(ix) => p.identities.insert(ix + 1, ident),
        None => p.identities.push(ident),
    }
}

pub struct IdentitiesView {
    workspace: WeakEntity<Workspace>,
    /// Last result: (is_error, message).
    status: Option<(bool, String)>,
    /// "SSH keys" below the identities.
    keys: Entity<super::key_manager::KeyManagerView>,
    _observe: Subscription,
}

impl IdentitiesView {
    /// Shows the identities of `workspace`'s active profile and follows it
    /// (profile switch, welcome page, connection edits).
    pub fn new(workspace: &Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        Self {
            workspace: workspace.downgrade(),
            status: None,
            keys: cx.new(|_| super::key_manager::KeyManagerView::new(workspace)),
            _observe: cx.observe(workspace, |_, _, cx| cx.notify()),
        }
    }

    fn report(&mut self, error: bool, msg: String, cx: &mut Context<Self>) {
        self.status = Some((error, msg));
        cx.notify();
    }

    fn profile<'a>(&self, cx: &'a App) -> Option<&'a Profile> {
        self.workspace.upgrade().map(|ws| &ws.read(cx).profile)
    }

    fn identity(&self, id: Uuid, cx: &App) -> Option<Identity> {
        self.profile(cx)?
            .identities
            .iter()
            .find(|i| i.id == id)
            .cloned()
    }

    /// Runs `f` on the profile and saves it.
    fn edit<R>(
        workspace: &WeakEntity<Workspace>,
        cx: &mut App,
        f: impl FnOnce(&mut Profile) -> R,
    ) -> anyhow::Result<R> {
        let ws = workspace
            .upgrade()
            .ok_or_else(|| anyhow::anyhow!("window closed"))?;
        Ok(ws.update(cx, |ws, cx| {
            let r = ws.edit_profile(f);
            cx.notify();
            r
        })?)
    }

    fn open_editor(
        &mut self,
        ident: Identity,
        is_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace.clone();
        let this = cx.entity().downgrade();
        let allow_network = workspace
            .upgrade()
            .is_some_and(|ws| ws.read(cx).config.settings.allow_network_key_paths);
        let on_save = move |ident: Identity, cx: &mut App| {
            let name = ident.name.clone();
            Self::edit(&workspace, cx, |p| upsert_identity(p, ident, None))?;
            this.update(cx, |this, cx| {
                this.report(false, t!("identities.saved", name = name).to_string(), cx)
            })
            .ok();
            Ok(())
        };
        IdentityEditor::open(window, cx, ident, is_new, allow_network, on_save);
    }

    /// Opens the editor of the first identity (screenshot tour).
    #[cfg(feature = "audit-tour")]
    pub fn tour_edit_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self
            .workspace
            .upgrade()
            .and_then(|ws| ws.read(cx).profile.identities.first().cloned());
        if let Some(ident) = first {
            self.open_editor(ident, false, window, cx);
        }
    }

    /// The SSH key list (screenshot tour).
    #[cfg(feature = "audit-tour")]
    pub fn tour_keys(&self) -> Entity<super::key_manager::KeyManagerView> {
        self.keys.clone()
    }

    fn new_identity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let username = self
            .workspace
            .upgrade()
            .map(|ws| ws.read(cx).config.settings.default_user.clone())
            .unwrap_or_default();
        let mut ident = Identity::default();
        ident.login.username = username;
        self.open_editor(ident, true, window, cx);
    }

    fn edit_identity(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ident) = self.identity(id, cx) {
            self.open_editor(ident, false, window, cx);
        }
    }

    fn duplicate(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(ident) = self.identity(id, cx) else {
            return;
        };
        let copy = duplicate_identity(&ident, &t!("sidebar.copy_suffix"));
        let new_id = copy.id;
        let name = copy.name.clone();
        if let Err(e) = Self::edit(&self.workspace, cx, |p| upsert_identity(p, copy, Some(id))) {
            self.report(
                true,
                t!("identities.error_save", error = format!("{e:#}")).to_string(),
                cx,
            );
            return;
        }
        // Credential Manager calls are slow: off the UI thread.
        let task = cx.background_spawn(async move { secrets::copy(id, new_id) });
        cx.spawn(async move |this, cx| {
            let msg = match task.await {
                Ok(()) => (false, t!("identities.saved", name = name).to_string()),
                Err(e) => (
                    true,
                    t!("identities.error_store", error = format!("{e:#}")).to_string(),
                ),
            };
            this.update(cx, |this, cx| this.report(msg.0, msg.1, cx))
                .ok();
        })
        .detach();
    }

    fn copy_public(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(key) = self.identity(id, cx).and_then(|i| i.login.public_key) {
            cx.write_to_clipboard(ClipboardItem::new_string(key));
            self.report(false, t!("identities.copied").to_string(), cx);
        }
    }

    fn ask_delete(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.profile(cx) else {
            return;
        };
        let Some(ident) = profile.identities.iter().find(|i| i.id == id).cloned() else {
            return;
        };
        let users = profile.users_of(id).count();
        let body = if users == 0 {
            t!("identities.delete_body", name = ident.name).to_string()
        } else {
            let key = if users == 1 {
                "identities.delete_body_used_one"
            } else {
                "identities.delete_body_used"
            };
            t!(key, name = ident.name, count = users).to_string()
        };
        let this = cx.entity().downgrade();
        dialogs::confirm(
            window,
            cx,
            t!("identities.delete_title").to_string(),
            body,
            t!("common.delete").to_string(),
            move |_, cx| {
                this.update(cx, |this, cx| this.delete(id, cx)).ok();
            },
        );
    }

    fn delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        // Profile first: if that fails, the identity and its secrets stay.
        match Self::edit(&self.workspace, cx, |p| p.remove_identity(id)) {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(e) => {
                self.report(
                    true,
                    t!("identities.error_save", error = format!("{e:#}")).to_string(),
                    cx,
                );
                return;
            }
        }
        self.status = None;
        crate::ssh::key_cache::forget(id);
        let task = cx.background_spawn(async move { secrets::delete_all(id) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                this.update(cx, |this, cx| {
                    this.report(
                        true,
                        t!("identities.error_store", error = format!("{e:#}")).to_string(),
                        cx,
                    )
                })
                .ok();
            }
        })
        .detach();
        cx.notify();
    }
}

impl Render for IdentitiesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let profile = self.profile(cx).cloned().unwrap_or_default();

        let rows = profile.identities.iter().enumerate().map(|(ix, ident)| {
            let id = ident.id;
            let login = &ident.login;
            let icon = match login.auth {
                Auth::Password { .. } => Icon::new(RiftIcon::Lock),
                Auth::Key { .. } => Icon::new(RiftIcon::KeyRound),
                Auth::Agent => Icon::new(IconName::Bot),
            };
            let user = if login.username.is_empty() {
                t!("identities.user_asked").to_string()
            } else {
                login.username.clone()
            };
            let users = profile.users_of(id).count();
            let detail = format!(
                "{user} · {} · {}",
                auth_label(&login.auth),
                t!("identities.used_by", count = users)
            );
            let summary: Option<SharedString> = login
                .public_key
                .as_deref()
                .and_then(public_key_summary)
                .map(Into::into);
            div()
                .id(("identity", ix))
                .h_flex()
                .min_h(px(64.))
                .gap_4()
                .px_4()
                .py_2p5()
                .when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
                .child(
                    div()
                        .flex_none()
                        .w(px(20.))
                        .flex()
                        .justify_center()
                        .child(icon.text_color(muted)),
                )
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().font_medium().child(ident.name.clone()))
                        .child(div().text_xs().text_color(muted).truncate().child(detail))
                        .children(
                            summary.map(|s| div().text_xs().text_color(muted).truncate().child(s)),
                        ),
                )
                // Password identities have no public key to copy.
                .children(login.public_key.is_some().then(|| {
                    Button::new(("copy-pub", ix))
                        .small()
                        .ghost()
                        .icon(IconName::Copy)
                        .tooltip(t!("identities.copy_public").to_string())
                        .accessibility_label(t!("identities.copy_public").to_string())
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.copy_public(id, cx)
                            }),
                        )
                }))
                .child(
                    Button::new(("edit", ix))
                        .small()
                        .ghost()
                        .icon(Icon::new(RiftIcon::Pencil))
                        .tooltip(t!("identities.edit").to_string())
                        .accessibility_label(t!("identities.edit").to_string())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.edit_identity(id, window, cx)
                        })),
                )
                .child(
                    Button::new(("duplicate", ix))
                        .small()
                        .ghost()
                        .icon(Icon::new(RiftIcon::CopyPlus))
                        .tooltip(t!("identities.duplicate").to_string())
                        .accessibility_label(t!("identities.duplicate").to_string())
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.duplicate(id, cx)),
                        ),
                )
                .child(
                    Button::new(("delete", ix))
                        .small()
                        .ghost()
                        .icon(IconName::Delete)
                        .tooltip(t!("common.delete").to_string())
                        .accessibility_label(t!("common.delete").to_string())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.ask_delete(id, window, cx)
                        })),
                )
        });

        // Embedded in the settings page, which provides title and scrolling.
        div()
            .id("identities")
            .v_flex()
            .w_full()
            .gap_2()
            // Like a settings section description; the list's gap spaces it.
            .child(super::style::section_desc(t!("identities.intro").to_string(), cx).pb_0())
            .child(
                div()
                    .v_flex()
                    .rounded_lg()
                    .border_1()
                    .border_color(surf.card_border)
                    .bg(surf.card)
                    .overflow_hidden()
                    .when(profile.identities.is_empty(), |d| {
                        d.child(
                            div()
                                .p_4()
                                .text_sm()
                                .text_color(muted)
                                .child(t!("identities.empty").to_string()),
                        )
                    })
                    .children(rows),
            )
            .child(super::style::add_row(
                t!("identities.new").to_string(),
                Button::new("new-identity")
                    .label(t!("widgets.settings.add_button").to_string())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.new_identity(window, cx)
                    })),
                cx,
            ))
            .when_some(self.status.clone(), |d, (error, msg)| {
                d.child(
                    div()
                        .text_sm()
                        .when(error, |d| d.text_color(danger))
                        .child(msg),
                )
            })
            .child(self.keys.clone())
    }
}

/// Stores the identity in the profile (upsert by id). Must be callable
/// again for the same identity after a secret error.
type OnSave = Rc<dyn Fn(Identity, &mut App) -> anyhow::Result<()>>;

/// Dialog for creating and editing an identity: name plus the login form.
pub struct IdentityEditor {
    original: Identity,
    name: Entity<InputState>,
    auth: Entity<AuthEditor>,
    error: Option<String>,
}

impl IdentityEditor {
    /// `allow_network`: `Settings::allow_network_key_paths`, see
    /// [`AuthEditor::new`].
    pub fn open(
        window: &mut Window,
        cx: &mut App,
        ident: Identity,
        is_new: bool,
        allow_network: bool,
        on_save: impl Fn(Identity, &mut App) -> anyhow::Result<()> + 'static,
    ) {
        let editor = cx.new(|cx| Self::new(ident, is_new, allow_network, window, cx));
        let on_save: OnSave = Rc::new(on_save);
        let title = if is_new {
            t!("identities.title_new")
        } else {
            t!("identities.title_edit")
        }
        .to_string();
        let focus = editor.read(cx).name.clone();
        let first = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                focus.update(cx, |s, cx| s.focus(window, cx));
            }
            let save_editor = editor.clone();
            let on_save = on_save.clone();
            let max_h = (window.viewport_size().height - px(180.)).max(px(160.));
            dialog
                .title(title.clone())
                .w(px(560.))
                .bg(cx.theme().popover)
                .child(
                    div()
                        .id("identity-editor-scroll")
                        .max_h(max_h)
                        .overflow_y_scroll()
                        .pr_2()
                        .child(editor.clone()),
                )
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("identity-cancel")
                                .label(t!("common.cancel").to_string())
                                .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("identity-save")
                                .primary()
                                .label(t!("common.save").to_string())
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    let done = save_editor
                                        .update(cx, |e, cx| e.save(&on_save, window, cx));
                                    if done {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    fn new(
        ident: Identity,
        is_new: bool,
        allow_network: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(ident.name.clone())
                .placeholder(t!("identities.name_placeholder").to_string())
        });
        let stored = (!is_new).then_some(ident.id);
        let auth =
            cx.new(|cx| AuthEditor::new(ident.id, &ident.login, stored, allow_network, window, cx));
        Self {
            original: ident,
            name,
            auth,
            error: None,
        }
    }

    /// Saves the profile, then the secrets. True when the dialog can close.
    fn save(&mut self, on_save: &OnSave, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.error = None;
        let login = match self.auth.read(cx).collect(cx) {
            Ok(l) => l,
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return false;
            }
        };
        let typed = self.name.read(cx).value().trim().to_string();
        let name = if !typed.is_empty() {
            typed
        } else if !login.username.is_empty() {
            login.username.clone()
        } else {
            t!("identities.default_name").to_string()
        };
        let ident = Identity {
            name,
            login: login.clone(),
            ..self.original.clone()
        };
        if let Err(e) = on_save(ident, cx) {
            self.error = Some(t!("identities.error_save", error = format!("{e:#}")).to_string());
            cx.notify();
            return false;
        }
        if let Err(e) = self.auth.update(cx, |a, cx| a.commit(&login, window, cx)) {
            // The error text comes from the credential store, never the secret.
            self.error = Some(t!("identities.error_store", error = format!("{e:#}")).to_string());
            cx.notify();
            return false;
        }
        true
    }
}

impl Render for IdentityEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = cx.theme().danger;
        div()
            .v_flex()
            .gap_3()
            .child(
                field()
                    .label(t!("identities.name").to_string())
                    .child(Input::new(&self.name).aria_label(t!("identities.name").to_string())),
            )
            .child(self.auth.clone())
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_xs().text_color(danger).child(e)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys;

    #[test]
    fn summary_of_generated_key() {
        let (_, public) = keys::generate_ed25519("me");
        let s = public_key_summary(&public).unwrap();
        assert!(s.starts_with("ssh-ed25519 SHA256:"), "{s}");
        assert_eq!(public_key_summary("not a key"), None);
    }

    #[test]
    fn duplicate_gets_new_id_and_keeps_the_login() {
        let mut ident = Identity {
            name: "work".into(),
            ..Identity::default()
        };
        ident.login.username = "deploy".into();
        let copy = duplicate_identity(&ident, " (copy)");
        assert_ne!(copy.id, ident.id);
        assert_eq!(copy.name, "work (copy)");
        assert_eq!(copy.login, ident.login);
        let mut p = Profile {
            identities: vec![ident.clone(), Identity::default()],
            ..Profile::default()
        };
        upsert_identity(&mut p, copy.clone(), Some(ident.id));
        assert_eq!(p.identities[1].id, copy.id);
        let mut edited = copy.clone();
        edited.name = "renamed".into();
        upsert_identity(&mut p, edited, None);
        assert_eq!(p.identities.len(), 3);
        assert_eq!(p.identities[1].name, "renamed");
    }
}
