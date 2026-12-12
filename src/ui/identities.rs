//! Identities page: list, import a key file (path only), import a pasted
//! key (stored in Credential Manager), generate Ed25519, add the SSH agent,
//! copy a public key, delete (removes the stored secret too).
//!
//! The view keeps its own copy of the identity list and hands every new list
//! to its `on_save` callback, which stores the profile. The list only
//! changes when that save worked. Private key text only passes through
//! `secrets`.

use std::path::Path;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement, PathPromptOptions, Render, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use russh::keys::ssh_key::PublicKey;
use rust_i18n::t;
use zeroize::Zeroizing;

use super::dialogs;
use crate::keys;
use crate::model::{Identity, IdentityKind};
use crate::secrets::{self, SecretKind};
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

/// Default identity name from a key file path ("id_ed25519").
pub fn name_from_path(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Removes the stored secrets of an imported identity. File and agent
/// identities have none.
pub fn delete_secrets(identity: &Identity) -> anyhow::Result<()> {
    if identity.kind == IdentityKind::Imported {
        secrets::delete(identity.id, SecretKind::PrivateKey)?;
        secrets::delete(identity.id, SecretKind::Passphrase)?;
    }
    Ok(())
}

/// Stores the full identity list (and clears references to removed ones).
type OnSave = Rc<dyn Fn(Vec<Identity>, &mut App) -> anyhow::Result<()>>;

pub struct IdentitiesView {
    identities: Vec<Identity>,
    on_save: OnSave,
    name: Entity<InputState>,
    paste: Entity<TextareaState>,
    /// Last result: (is_error, message).
    status: Option<(bool, String)>,
}

impl IdentitiesView {
    pub fn new(
        identities: Vec<Identity>,
        on_save: impl Fn(Vec<Identity>, &mut App) -> anyhow::Result<()> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("identities.name_placeholder").to_string())
        });
        let paste = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(6)
                .placeholder(t!("identities.paste_placeholder").to_string())
        });
        Self {
            identities,
            on_save: Rc::new(on_save),
            name,
            paste,
            status: None,
        }
    }

    /// Replaces the list, e.g. after a profile switch.
    pub fn set_identities(&mut self, identities: Vec<Identity>, cx: &mut Context<Self>) {
        self.identities = identities;
        cx.notify();
    }

    pub fn identities(&self) -> &[Identity] {
        &self.identities
    }

    fn report(&mut self, error: bool, msg: String, cx: &mut Context<Self>) {
        self.status = Some((error, msg));
        cx.notify();
    }

    /// Saves `list` through `on_save`; on success it becomes the shown list.
    fn save(&mut self, list: Vec<Identity>, cx: &mut Context<Self>) -> bool {
        let on_save = self.on_save.clone();
        match on_save(list.clone(), cx) {
            Ok(()) => {
                self.identities = list;
                true
            }
            Err(e) => {
                self.report(
                    true,
                    t!("identities.error_save", error = format!("{e:#}")).to_string(),
                    cx,
                );
                false
            }
        }
    }

    fn add(&mut self, identity: Identity, cx: &mut Context<Self>) {
        let msg = t!("identities.added", name = identity.name).to_string();
        let mut list = self.identities.clone();
        list.push(identity.clone());
        if self.save(list, cx) {
            self.report(false, msg, cx);
        } else if let Err(e) = delete_secrets(&identity) {
            // Not in the profile: do not leave its key behind.
            eprintln!("could not remove the key of an unsaved identity: {e:#}");
        }
    }

    /// Name typed by the user, or `fallback`.
    fn take_name(&self, fallback: String, window: &mut Window, cx: &mut Context<Self>) -> String {
        let typed = self.name.read(cx).value().trim().to_string();
        self.name.update(cx, |s, cx| s.set_value("", window, cx));
        if typed.is_empty() { fallback } else { typed }
    }

    fn import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                    async move { keys::public_from_file(&path) }
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                let name = this.take_name(name_from_path(&path), window, cx);
                let public_key = match public {
                    Ok(p) => Some(p),
                    Err(e) => {
                        // Still usable: an encrypted key without .pub gets its
                        // public half at connect time.
                        eprintln!("no public key for {}: {e:#}", path.display());
                        None
                    }
                };
                this.add(
                    Identity {
                        name,
                        kind: IdentityKind::File { path },
                        public_key,
                        ..Identity::default()
                    },
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    fn import_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = Zeroizing::new(self.paste.read(cx).value().to_string());
        if text.trim().is_empty() {
            return;
        }
        let imported = match keys::import(&text) {
            Ok(k) => k,
            Err(_) => {
                self.report(true, t!("identities.error_invalid_key").to_string(), cx);
                return;
            }
        };
        let identity = Identity {
            name: self.take_name(t!("identities.imported_name").to_string(), window, cx),
            kind: IdentityKind::Imported,
            public_key: (!imported.public_key.is_empty()).then_some(imported.public_key),
            ..Identity::default()
        };
        if let Err(e) = secrets::put(identity.id, SecretKind::PrivateKey, &text) {
            self.report(
                true,
                t!("identities.error_store", error = format!("{e:#}")).to_string(),
                cx,
            );
            return;
        }
        self.paste.update(cx, |s, cx| s.set_value("", window, cx));
        self.add(identity, cx);
    }

    fn generate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.take_name("ed25519".into(), window, cx);
        let (private, public) = keys::generate_ed25519(&name);
        let identity = Identity {
            name,
            kind: IdentityKind::Imported,
            public_key: Some(public),
            ..Identity::default()
        };
        if let Err(e) = secrets::put(identity.id, SecretKind::PrivateKey, &private) {
            self.report(
                true,
                t!("identities.error_store", error = format!("{e:#}")).to_string(),
                cx,
            );
            return;
        }
        self.add(identity, cx);
    }

    fn add_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.take_name(t!("identities.kind_agent").to_string(), window, cx);
        self.add(
            Identity {
                name,
                kind: IdentityKind::Agent,
                ..Identity::default()
            },
            cx,
        );
    }

    fn copy_public(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(key) = self.identities.get(ix).and_then(|i| i.public_key.clone()) {
            cx.write_to_clipboard(ClipboardItem::new_string(key));
            self.report(false, t!("identities.copied").to_string(), cx);
        }
    }

    fn ask_delete(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(identity) = self.identities.get(ix).cloned() else {
            return;
        };
        let this = cx.entity().downgrade();
        dialogs::confirm(
            window,
            cx,
            t!("identities.delete_title").to_string(),
            t!("identities.delete_body", name = identity.name).to_string(),
            t!("common.delete").to_string(),
            move |_, cx| {
                let id = identity.id;
                this.update(cx, |this, cx| this.delete(id, cx)).ok();
            },
        );
    }

    fn delete(&mut self, id: uuid::Uuid, cx: &mut Context<Self>) {
        let Some(identity) = self.identities.iter().find(|i| i.id == id).cloned() else {
            return;
        };
        let list = self
            .identities
            .iter()
            .filter(|i| i.id != id)
            .cloned()
            .collect();
        // Profile first: if that fails, the identity and its key both stay.
        if !self.save(list, cx) {
            return;
        }
        self.status = None;
        if let Err(e) = delete_secrets(&identity) {
            self.report(
                true,
                t!("identities.error_store", error = format!("{e:#}")).to_string(),
                cx,
            );
        }
        cx.notify();
    }

    fn kind_label(kind: &IdentityKind) -> String {
        match kind {
            IdentityKind::Imported => t!("identities.kind_imported").to_string(),
            IdentityKind::File { path } => {
                t!("identities.kind_file", path = path.display().to_string()).to_string()
            }
            IdentityKind::Agent => t!("identities.kind_agent").to_string(),
        }
    }
}

impl Render for IdentitiesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let section = |title: String| super::style::section_title(title);

        let rows = self.identities.iter().enumerate().map(|(ix, identity)| {
            // Agent identities pick their key at connect time.
            let summary: Option<SharedString> = (identity.kind != IdentityKind::Agent).then(|| {
                identity
                    .public_key
                    .as_deref()
                    .and_then(public_key_summary)
                    .unwrap_or_else(|| t!("identities.no_public_key").to_string())
                    .into()
            });
            let icon = match identity.kind {
                IdentityKind::Agent => Icon::new(IconName::Bot),
                IdentityKind::File { .. } => Icon::new(IconName::File),
                IdentityKind::Imported => Icon::new(super::icons::RiftIcon::KeyRound),
            };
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
                        .child(div().text_sm().font_medium().child(identity.name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(Self::kind_label(&identity.kind)),
                        )
                        .children(
                            summary.map(|s| div().text_xs().text_color(muted).truncate().child(s)),
                        ),
                )
                .child(
                    Button::new(("copy-pub", ix))
                        .small()
                        .ghost()
                        .icon(IconName::Copy)
                        .label(t!("identities.copy_public").to_string())
                        .disabled(identity.public_key.is_none())
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.copy_public(ix, cx)
                            }),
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
                            this.ask_delete(ix, window, cx)
                        })),
                )
        });

        // Embedded in the settings page, which provides title and scrolling.
        let card = || {
            div()
                .v_flex()
                .rounded_lg()
                .border_1()
                .border_color(surf.card_border)
                .bg(surf.card)
                .overflow_hidden()
        };
        div()
            .id("identities")
            .v_flex()
            .w_full()
            .gap_2()
            .child(
                card()
                    .when(self.identities.is_empty(), |d| {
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
            .when_some(self.status.clone(), |d, (error, msg)| {
                d.child(
                    div()
                        .text_sm()
                        .when(error, |d| d.text_color(danger))
                        .child(msg),
                )
            })
            .child(section(t!("identities.add_title").to_string()))
            .child(
                card()
                    .p_4()
                    .gap_3()
                    .child(
                        Input::new(&self.name)
                            .aria_label(t!("identities.name_placeholder").to_string()),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("generate")
                                    .primary()
                                    .label(t!("identities.generate").to_string())
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.generate(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("import-file")
                                    .label(t!("identities.import_file").to_string())
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.import_file(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("add-agent")
                                    .label(t!("identities.add_agent").to_string())
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.add_agent(window, cx)
                                    })),
                            ),
                    ),
            )
            .child(section(t!("identities.paste_title").to_string()))
            .child(
                card()
                    .p_4()
                    .gap_3()
                    .child(
                        Textarea::new(&self.paste)
                            .aria_label(t!("identities.paste_placeholder").to_string()),
                    )
                    .child(
                        div().h_flex().child(
                            Button::new("import-paste")
                                .label(t!("identities.import_paste").to_string())
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.import_paste(window, cx)
                                })),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_of_generated_key() {
        let (_, public) = keys::generate_ed25519("me");
        let s = public_key_summary(&public).unwrap();
        assert!(s.starts_with("ssh-ed25519 SHA256:"), "{s}");
        assert_eq!(public_key_summary("not a key"), None);
    }

    #[test]
    fn name_from_key_path() {
        assert_eq!(
            name_from_path(Path::new(r"C:\Users\x\.ssh\id_ed25519")),
            "id_ed25519"
        );
    }

    #[test]
    fn file_and_agent_identities_have_no_secrets_to_delete() {
        // Must not touch the credential store at all.
        for kind in [
            IdentityKind::Agent,
            IdentityKind::File {
                path: "C:/k".into(),
            },
        ] {
            let i = Identity {
                kind,
                ..Identity::default()
            };
            delete_secrets(&i).unwrap();
        }
    }
}
