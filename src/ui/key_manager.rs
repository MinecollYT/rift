//! SSH key manager (Settings > Identities, "SSH keys"): the user's keys
//! with fingerprints and randomart, a generator, conversion between
//! OpenSSH, PuTTY and PEM, passphrase and comment changes, adding a key to
//! the agent and copying a public key to a server. Logic: `crate::keymgr`.
//!
//! Every file access, key decryption and key generation runs off the UI
//! thread. Passphrases live in `Zeroizing` buffers and never reach a
//! notification or log.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::form::field;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::select::{Select, SelectEvent};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, WindowExt as _,
};
use russh::keys::ssh_key::{PrivateKey, PublicKey};
use rust_i18n::t;
use zeroize::Zeroizing;

use super::app::Workspace;
use super::connection_editor::{Choice, ChoiceSelect, choice_select};
use super::dialogs;
use super::icons::RiftIcon;
use super::tabs::TabsView;
use crate::keymgr::inventory::{self, FileKind, KeyEntry};
use crate::keymgr::{self, KeyKind, LoadError, OutFormat, PrivateFormat, Strength, files};
use crate::model::{Auth, Identity, KeySource, Login};
use crate::ssh::SessionHandle;
use crate::term::view::TerminalView;

/// The tab strip, so the key manager can offer open sessions for "Copy to
/// server". Set once by the main window.
pub struct LiveTabs(pub WeakEntity<TabsView>);

impl gpui::Global for LiveTabs {}

/// Connected SSH sessions in the tabs: (label, handle).
fn live_sessions(cx: &App) -> Vec<(String, SessionHandle)> {
    let Some(tabs) = cx.try_global::<LiveTabs>().and_then(|t| t.0.upgrade()) else {
        return Vec::new();
    };
    tabs.read(cx)
        .views()
        .filter_map(|v| v.clone().downcast::<TerminalView>().ok())
        .filter_map(|t| {
            let t = t.read(cx);
            if !t.is_connected() {
                return None;
            }
            let handle = t.live_session()?.clone();
            let v = t.macro_vars();
            let label = if v.user.is_empty() {
                format!("{} ({})", v.name, v.host)
            } else {
                format!("{} ({}@{})", v.name, v.user, v.host)
            };
            Some((label, handle))
        })
        .collect()
}

fn ssh_dir() -> PathBuf {
    crate::platform::home_dir().join(".ssh")
}

fn notify(window: &mut Window, cx: &mut App, text: String) {
    window.push_notification(text, cx);
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn strength_text(s: Strength) -> String {
    t!(match s {
        Strength::None => "keys.strength.none",
        Strength::Weak => "keys.strength.weak",
        Strength::Fair => "keys.strength.fair",
        Strength::Strong => "keys.strength.strong",
    })
    .to_string()
}

fn load_error_text(e: &LoadError) -> String {
    match e {
        LoadError::NeedPassphrase => t!("keys.err.need_passphrase").to_string(),
        LoadError::WrongPassphrase => t!("keys.err.wrong_passphrase").to_string(),
        LoadError::Invalid(m) => t!("keys.err.invalid", error = m).to_string(),
    }
}

// ------------------------------------------------------------ unlocking

/// Gets the decrypted key and the passphrase it had (`None`: unencrypted).
type Unlocked = Rc<dyn Fn(PrivateKey, Option<Zeroizing<String>>, &mut Window, &mut App)>;

/// Reads the private key at `path`, asks for its passphrase if it has one
/// (again after a wrong one), then calls `then`.
pub fn unlock(
    path: PathBuf,
    allow_network: bool,
    window: &mut Window,
    cx: &mut App,
    then: Unlocked,
) {
    let p = path.clone();
    window
        .spawn(cx, async move |cx| {
            let text = cx
                .background_executor()
                .spawn(async move {
                    if !inventory::path_ok(&p, allow_network) {
                        return Err(t!("keys.err.network_path").to_string());
                    }
                    std::fs::read_to_string(&p)
                        .map(|t| Arc::new(Zeroizing::new(t)))
                        .map_err(|e| e.to_string())
                })
                .await;
            cx.update(|window, cx| match text {
                Ok(text) => try_unlock(path, text, None, window, cx, then),
                Err(e) => notify(window, cx, t!("keys.err.read", error = e).to_string()),
            })
            .ok();
        })
        .detach();
}

fn try_unlock(
    path: PathBuf,
    text: Arc<Zeroizing<String>>,
    pass: Option<Zeroizing<String>>,
    window: &mut Window,
    cx: &mut App,
    then: Unlocked,
) {
    if pass.is_none() && keymgr::is_encrypted(&text) {
        let (p, t, again) = (path.clone(), text.clone(), then.clone());
        dialogs::text_prompt(
            window,
            cx,
            dialogs::TextPrompt {
                title: t!("keys.unlock_title").to_string(),
                label: t!("keys.unlock_label", file = file_name(&path)).to_string(),
                initial: String::new(),
                masked: true,
                ok_label: t!("common.ok").to_string(),
            },
            move |answer, window, cx| {
                if let Some(pw) = answer {
                    try_unlock(p.clone(), t.clone(), Some(pw), window, cx, again.clone());
                }
            },
        );
        return;
    }
    window
        .spawn(cx, async move |cx| {
            let pw = pass.clone();
            let t = text.clone();
            let result = cx
                .background_executor()
                .spawn(async move { keymgr::load_private(&t, pw.as_deref().map(String::as_str)) })
                .await;
            cx.update(|window, cx| match result {
                Ok(key) => then(key, pass, window, cx),
                Err(LoadError::WrongPassphrase) => {
                    notify(window, cx, t!("keys.err.wrong_passphrase").to_string());
                    try_unlock(path, text, None, window, cx, then);
                }
                Err(e) => notify(window, cx, load_error_text(&e)),
            })
            .ok();
        })
        .detach();
}

// ------------------------------------------------------------ conversion

/// Writes `key` as `format` to `out` (private ACL), plus an OpenSSH `.pub`
/// next to an OpenSSH output if none is there. Keeps `pass`.
fn write_converted(
    key: &PrivateKey,
    format: OutFormat,
    pass: Option<&str>,
    out: &Path,
) -> anyhow::Result<()> {
    let text = keymgr::encode_private(key, format, pass)?;
    files::write_private(out, text.as_bytes(), true)?;
    if format == OutFormat::OpenSsh {
        let pub_path = files::pub_path(out);
        if !pub_path.exists() {
            files::write_public(&pub_path, &(key.public_key().to_openssh()? + "\n"), false)?;
        }
    }
    Ok(())
}

/// Default output path: `key.ppk` <-> `key`.
fn converted_path(src: &Path, format: OutFormat) -> PathBuf {
    match format {
        OutFormat::PpkV3 => {
            let mut s = src.as_os_str().to_owned();
            s.push(".ppk");
            PathBuf::from(s)
        }
        OutFormat::OpenSsh => {
            let is_ppk = src
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("ppk"));
            if is_ppk {
                src.with_extension("")
            } else {
                let mut s = src.as_os_str().to_owned();
                s.push("_openssh");
                PathBuf::from(s)
            }
        }
    }
}

/// Converts the key at `src` to `format`; asks for the passphrase and the
/// target file. The passphrase stays the same.
pub fn convert_with_dialog(
    src: PathBuf,
    format: OutFormat,
    allow_network: bool,
    window: &mut Window,
    cx: &mut App,
    done: Rc<dyn Fn(&mut App)>,
) {
    let target = src.clone();
    let then: Unlocked = Rc::new(move |key, pass, window, cx| {
        let suggested = converted_path(&target, format);
        let dir = suggested
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(ssh_dir);
        let rx = cx.prompt_for_new_path(&dir, Some(&file_name(&suggested)));
        let done = done.clone();
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(out))) = rx.await else {
                    return;
                };
                let shown = out.display().to_string();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        write_converted(&key, format, pass.as_deref().map(String::as_str), &out)
                    })
                    .await;
                cx.update(|window, cx| {
                    let text = match result {
                        Ok(()) => t!("keys.converted", path = shown),
                        Err(e) => t!("keys.err.write", error = format!("{e:#}")),
                    };
                    notify(window, cx, text.to_string());
                    done(cx);
                })
                .ok();
            })
            .detach();
    });
    unlock(src, allow_network, window, cx, then);
}

/// "Convert key file...": file picker, then OpenSSH -> PPK, anything else
/// -> OpenSSH.
fn pick_and_convert(
    allow_network: bool,
    window: &mut Window,
    cx: &mut App,
    done: Rc<dyn Fn(&mut App)>,
) {
    let rx = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(t!("keys.convert_pick").to_string().into()),
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let p = path.clone();
            let format = cx
                .background_executor()
                .spawn(async move {
                    if !inventory::path_ok(&p, allow_network) {
                        return None;
                    }
                    let text = Zeroizing::new(std::fs::read_to_string(&p).ok()?);
                    keymgr::detect(&text)
                })
                .await;
            cx.update(|window, cx| match format {
                Some(PrivateFormat::OpenSsh) => {
                    convert_with_dialog(path, OutFormat::PpkV3, allow_network, window, cx, done)
                }
                Some(_) => {
                    convert_with_dialog(path, OutFormat::OpenSsh, allow_network, window, cx, done)
                }
                None => notify(window, cx, t!("keys.err.not_a_key").to_string()),
            })
            .ok();
        })
        .detach();
}

/// Converts the PuTTY keys the PuTTY import could not use to OpenSSH files
/// next to them (`key.ppk` -> `key`), one after the other, asking each
/// passphrase. The import picks the converted files up when run again.
pub fn convert_ppk_for_import(
    mut paths: Vec<PathBuf>,
    allow_network: bool,
    window: &mut Window,
    cx: &mut App,
) {
    paths.dedup();
    // Paths come from the PuTTY registry: check them before any file access
    // (a UNC path would make Windows send NTLM credentials on exists()).
    let before = paths.len();
    paths.retain(|p| {
        inventory::path_ok(p, allow_network)
            && inventory::path_ok(&converted_path(p, OutFormat::OpenSsh), allow_network)
    });
    if paths.len() != before {
        notify(window, cx, t!("keys.err.network_path").to_string());
    }
    convert_next(paths, 0, allow_network, window, cx);
}

fn convert_next(
    paths: Vec<PathBuf>,
    converted: usize,
    allow_network: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((src, rest)) = paths.split_first() else {
        notify(
            window,
            cx,
            t!("keys.import_converted", count = converted).to_string(),
        );
        return;
    };
    let (src, rest) = (src.clone(), rest.to_vec());
    let out = converted_path(&src, OutFormat::OpenSsh);
    if out.exists() {
        convert_next(rest, converted, allow_network, window, cx);
        return;
    }
    let then: Unlocked = Rc::new(move |key, pass, window, cx| {
        let (out, rest) = (out.clone(), rest.clone());
        window
            .spawn(cx, async move |cx| {
                let o = out.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        write_converted(
                            &key,
                            OutFormat::OpenSsh,
                            pass.as_deref().map(String::as_str),
                            &o,
                        )
                    })
                    .await;
                cx.update(|window, cx| {
                    let n = match result {
                        Ok(()) => converted + 1,
                        Err(e) => {
                            let text = t!("keys.err.write", error = format!("{e:#}"));
                            notify(window, cx, text.to_string());
                            converted
                        }
                    };
                    convert_next(rest, n, allow_network, window, cx);
                })
                .ok();
            })
            .detach();
    });
    unlock(src, allow_network, window, cx, then);
}

// ------------------------------------------------------------ the list

pub struct KeyManagerView {
    workspace: WeakEntity<Workspace>,
    entries: Option<Vec<KeyEntry>>,
    loading: bool,
    /// Fingerprint (SHA256) of the expanded entry.
    expanded: Option<String>,
}

impl KeyManagerView {
    pub fn new(workspace: &Entity<Workspace>) -> Self {
        Self {
            workspace: workspace.downgrade(),
            entries: None,
            loading: false,
            expanded: None,
        }
    }

    /// Expands the first key's details (screenshot tour).
    #[cfg(feature = "audit-tour")]
    pub fn tour_expand_first(&mut self, cx: &mut Context<Self>) {
        self.expanded = self
            .entries
            .as_ref()
            .and_then(|l| l.first())
            .map(fingerprint);
        cx.notify();
    }

    /// `Settings::allow_network_key_paths` of the workspace.
    fn allow_network(&self, cx: &App) -> bool {
        self.workspace
            .upgrade()
            .is_some_and(|ws| ws.read(cx).config.settings.allow_network_key_paths)
    }

    /// Reads `~/.ssh`, the identities' key files and the agents.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let identities = self
            .workspace
            .upgrade()
            .map(|ws| ws.read(cx).profile.identities.clone())
            .unwrap_or_default();
        let allow = self.allow_network(cx);
        let task = cx.background_spawn(async move {
            let files = inventory::scan_dir(&ssh_dir(), allow);
            let agent: Vec<PublicKey> = crate::ssh::runtime::get()
                .block_on(crate::ssh::agent::list_keys())
                .into_iter()
                .map(|(k, _)| k)
                .collect();
            inventory::build(files, &identities, &agent, allow)
        });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            this.update(cx, |this, cx| {
                this.entries = Some(list);
                this.loading = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn done_callback(cx: &mut Context<Self>) -> Rc<dyn Fn(&mut App)> {
        let this = cx.entity().downgrade();
        Rc::new(move |cx: &mut App| {
            this.update(cx, |this, cx| this.refresh(cx)).ok();
        })
    }

    fn entry(&self, fp: &str) -> Option<KeyEntry> {
        self.entries
            .as_ref()?
            .iter()
            .find(|e| fingerprint(e) == fp)
            .cloned()
    }

    fn copy_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        notify(window, cx, t!("keys.copied").to_string());
    }

    fn save_public(
        &mut self,
        e: &KeyEntry,
        rfc: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = if rfc {
            keymgr::to_rfc4716(&e.public)
        } else {
            keymgr::info(&e.public).openssh + "\n"
        };
        let base = e
            .private_file()
            .map(|f| file_name(&f.path))
            .unwrap_or_else(|| "key".into());
        let name = if rfc {
            format!("{base}_ssh2.pub")
        } else {
            format!("{base}.pub")
        };
        let rx = cx.prompt_for_new_path(&ssh_dir(), Some(&name));
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let shown = path.display().to_string();
            let result = cx
                .background_executor()
                .spawn(async move { files::write_public(&path, &text, true) })
                .await;
            cx.update(|window, cx| {
                let text = match result {
                    Ok(()) => t!("keys.saved", path = shown),
                    Err(e) => t!("keys.err.write", error = e.to_string()),
                };
                notify(window, cx, text.to_string());
            })
            .ok();
        })
        .detach();
    }

    fn change_comment(
        &mut self,
        path: PathBuf,
        current: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = Self::done_callback(cx);
        let allow = self.allow_network(cx);
        dialogs::text_prompt(
            window,
            cx,
            dialogs::TextPrompt {
                title: t!("keys.comment_title").to_string(),
                label: t!("keys.comment_label").to_string(),
                initial: current,
                masked: false,
                ok_label: t!("common.save").to_string(),
            },
            move |answer, window, cx| {
                let Some(comment) = answer else {
                    return;
                };
                let comment = keymgr::clean_comment(&comment);
                let (path, done) = (path.clone(), done.clone());
                unlock(
                    path.clone(),
                    allow,
                    window,
                    cx,
                    Rc::new(move |key, pass, window, cx| {
                        let key = keymgr::recomment(&key, &comment);
                        rewrite(path.clone(), key, pass, window, cx, done.clone());
                    }),
                );
            },
        );
    }

    fn change_passphrase(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let done = Self::done_callback(cx);
        let allow = self.allow_network(cx);
        unlock(
            path.clone(),
            allow,
            window,
            cx,
            Rc::new(move |key, _, window, cx| {
                passphrase_dialog(path.clone(), key, window, cx, done.clone());
            }),
        );
    }

    fn add_to_agent(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let done = Self::done_callback(cx);
        let allow = self.allow_network(cx);
        unlock(
            path,
            allow,
            window,
            cx,
            Rc::new(move |key, _, window, cx| {
                let done = done.clone();
                window
                    .spawn(cx, async move |cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async move {
                                crate::ssh::runtime::get().block_on(inventory::add_to_agent(&key))
                            })
                            .await;
                        cx.update(|window, cx| {
                            let text = match result {
                                Ok(()) => t!("keys.agent_added"),
                                Err(e) => t!("keys.err.agent", error = format!("{e:#}")),
                            };
                            notify(window, cx, text.to_string());
                            done(cx);
                        })
                        .ok();
                    })
                    .detach();
            }),
        );
    }

    fn create_identity(&mut self, e: &KeyEntry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = e.private_file() else {
            return;
        };
        let Some(ws) = self.workspace.upgrade() else {
            return;
        };
        let ident = identity_for(
            &e.title(),
            &file.path,
            &e.public,
            &ws.read(cx).config.settings.default_user,
        );
        let name = ident.name.clone();
        let result = ws.update(cx, |ws, cx| {
            let r = ws.edit_profile(|p| super::identities::upsert_identity(p, ident, None));
            cx.notify();
            r
        });
        let text = match result {
            Ok(()) => t!("identities.saved", name = name),
            Err(e) => t!("identities.error_save", error = e.to_string()),
        };
        notify(window, cx, text.to_string());
        self.refresh(cx);
    }
}

/// SHA256 fingerprint text, the entry's id in the view.
fn fingerprint(e: &KeyEntry) -> String {
    e.public
        .fingerprint(russh::keys::ssh_key::HashAlg::Sha256)
        .to_string()
}

/// A key file identity for `path`.
fn identity_for(name: &str, path: &Path, public: &PublicKey, user: &str) -> Identity {
    Identity {
        name: name.to_string(),
        login: Login {
            username: user.to_string(),
            auth: Auth::Key {
                source: KeySource::File {
                    path: path.to_path_buf(),
                },
                save_passphrase: false,
            },
            public_key: public.to_openssh().ok(),
        },
        ..Default::default()
    }
}

/// Writes `key` back to `path` in its format family (PPK stays PPK as v3,
/// everything else becomes OpenSSH) with `pass`, and refreshes the `.pub`
/// if there is one.
fn rewrite(
    path: PathBuf,
    key: PrivateKey,
    pass: Option<Zeroizing<String>>,
    window: &mut Window,
    cx: &mut App,
    done: Rc<dyn Fn(&mut App)>,
) {
    window
        .spawn(cx, async move |cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let text = Zeroizing::new(std::fs::read_to_string(&path)?);
                    let format = if keymgr::detect(&text).is_some_and(PrivateFormat::is_ppk) {
                        OutFormat::PpkV3
                    } else {
                        OutFormat::OpenSsh
                    };
                    let out =
                        keymgr::encode_private(&key, format, pass.as_deref().map(String::as_str))?;
                    files::write_private(&path, out.as_bytes(), true)?;
                    let pub_path = files::pub_path(&path);
                    if pub_path.exists() {
                        files::write_public(
                            &pub_path,
                            &(key.public_key().to_openssh()? + "\n"),
                            true,
                        )?;
                    }
                    anyhow::Ok(())
                })
                .await;
            cx.update(|window, cx| {
                let text = match result {
                    Ok(()) => t!("keys.updated"),
                    Err(e) => t!("keys.err.write", error = format!("{e:#}")),
                };
                notify(window, cx, text.to_string());
                done(cx);
            })
            .ok();
        })
        .detach();
}

/// New passphrase twice (empty removes it), with a strength hint.
struct PassphraseForm {
    pass: Entity<InputState>,
    repeat: Entity<InputState>,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

impl PassphraseForm {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pass = cx.new(|cx| InputState::new(window, cx).masked(true));
        let repeat = cx.new(|cx| InputState::new(window, cx).masked(true));
        let subs = vec![cx.subscribe(&pass, |_, _, _: &InputEvent, cx| cx.notify())];
        Self {
            pass,
            repeat,
            error: None,
            _subs: subs,
        }
    }

    /// The new passphrase (empty: none), or `None` with an error shown.
    fn value(&mut self, cx: &mut Context<Self>) -> Option<Zeroizing<String>> {
        let a = Zeroizing::new(self.pass.read(cx).value().to_string());
        let b = Zeroizing::new(self.repeat.read(cx).value().to_string());
        if *a != *b {
            self.error = Some(t!("keys.err.mismatch").to_string());
            cx.notify();
            return None;
        }
        Some(a)
    }

    fn render_fields(&self, cx: &App) -> gpui::AnyElement {
        let theme = cx.theme();
        let typed = self.pass.read(cx).value();
        let s = keymgr::strength(&typed);
        // A hint, not an error: neutral until something is typed, then a
        // weak passphrase gets the warning color.
        let warn = !typed.is_empty() && s <= Strength::Weak;
        div()
            .v_flex()
            .gap_2()
            .child(
                field()
                    .label(t!("keys.passphrase").to_string())
                    .child(Input::new(&self.pass).aria_label(t!("keys.passphrase").to_string())),
            )
            .child(
                field()
                    .label(t!("keys.passphrase_repeat").to_string())
                    .child(
                        Input::new(&self.repeat)
                            .aria_label(t!("keys.passphrase_repeat").to_string()),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(if warn {
                        theme.warning
                    } else {
                        theme.muted_foreground
                    })
                    .child(strength_text(s)),
            )
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_xs().text_color(theme.danger).child(e)),
            )
            .into_any_element()
    }
}

impl Render for PassphraseForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_fields(cx)
    }
}

fn passphrase_dialog(
    path: PathBuf,
    key: PrivateKey,
    window: &mut Window,
    cx: &mut App,
    done: Rc<dyn Fn(&mut App)>,
) {
    let form = cx.new(|cx| PassphraseForm::new(window, cx));
    let key = Rc::new(key);
    let title = t!("keys.passphrase_title", file = file_name(&path)).to_string();
    window.open_dialog(cx, move |dialog, _, cx| {
        let (form2, key, path, done) = (form.clone(), key.clone(), path.clone(), done.clone());
        dialog
            .title(title.clone())
            .w(px(440.))
            .bg(cx.theme().popover)
            .child(form.clone())
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("pass-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("pass-save")
                            .primary()
                            .label(t!("common.save").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                let Some(pass) = form2.update(cx, |f, cx| f.value(cx)) else {
                                    return;
                                };
                                window.close_dialog(cx);
                                let pass = (!pass.is_empty()).then_some(pass);
                                rewrite(
                                    path.clone(),
                                    (*key).clone(),
                                    pass,
                                    window,
                                    cx,
                                    done.clone(),
                                );
                            }),
                    ),
            )
    });
}

// ------------------------------------------------------------ generate

struct GenerateForm {
    kind: ChoiceSelect<KeyKind>,
    comment: Entity<InputState>,
    path: Entity<InputState>,
    pass: Entity<PassphraseForm>,
    save_ppk: bool,
    add_agent: bool,
    create_identity: bool,
    busy: bool,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

fn default_key_path(kind: KeyKind) -> String {
    ssh_dir()
        .join(kind.default_file_name())
        .display()
        .to_string()
}

impl GenerateForm {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let choices = KeyKind::ALL
            .iter()
            .map(|k| Choice {
                label: if k.is_weak() {
                    t!("keys.kind_weak", kind = k.label()).to_string().into()
                } else {
                    SharedString::from(k.label())
                },
                value: *k,
            })
            .collect();
        let kind = choice_select(choices, &KeyKind::Ed25519, window, cx);
        let user = std::env::var("USERNAME").unwrap_or_default();
        let host = std::env::var("COMPUTERNAME").unwrap_or_default();
        let comment = cx.new(|cx| {
            InputState::new(window, cx).default_value(format!("{user}@{host}").to_lowercase())
        });
        let path = cx.new(|cx| {
            InputState::new(window, cx).default_value(default_key_path(KeyKind::Ed25519))
        });
        let pass = cx.new(|cx| PassphraseForm::new(window, cx));
        let subs = vec![cx.subscribe_in(
            &kind,
            window,
            |this, _, _: &SelectEvent<Vec<Choice<KeyKind>>>, window, cx| {
                // Follow the type while the path is still a default one.
                let now = this.kind(cx);
                let current = this.path.read(cx).value().to_string();
                if KeyKind::ALL.iter().any(|k| default_key_path(*k) == current) {
                    this.path
                        .update(cx, |s, cx| s.set_value(default_key_path(now), window, cx));
                }
                cx.notify();
            },
        )];
        Self {
            kind,
            comment,
            path,
            pass,
            save_ppk: false,
            add_agent: false,
            create_identity: true,
            busy: false,
            error: None,
            _subs: subs,
        }
    }

    fn kind(&self, cx: &App) -> KeyKind {
        self.kind
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(KeyKind::Ed25519)
    }

    /// Checks the form and starts generating. True when it started.
    fn start(
        &mut self,
        view: WeakEntity<KeyManagerView>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy {
            return false;
        }
        self.error = None;
        let Some(pass) = self.pass.update(cx, |f, cx| f.value(cx)) else {
            return false;
        };
        let path = PathBuf::from(self.path.read(cx).value().trim());
        let allow = workspace
            .upgrade()
            .is_some_and(|ws| ws.read(cx).config.settings.allow_network_key_paths);
        if path.as_os_str().is_empty() || !path.is_absolute() || !inventory::path_ok(&path, allow) {
            self.error = Some(t!("keys.err.path").to_string());
            cx.notify();
            return false;
        }
        if path.exists() {
            self.error = Some(t!("keys.err.exists", path = path.display().to_string()).to_string());
            cx.notify();
            return false;
        }
        let kind = self.kind(cx);
        let comment = self.comment.read(cx).value().to_string();
        let (save_ppk, add_agent, create_identity) =
            (self.save_ppk, self.add_agent, self.create_identity);
        self.busy = true;
        cx.notify();
        let task = cx.background_spawn({
            let path = path.clone();
            async move {
                let pass = (!pass.is_empty()).then_some(pass);
                let p = pass.as_deref().map(String::as_str);
                let key = keymgr::generate(kind, &comment)?;
                let text = keymgr::encode_private(&key, OutFormat::OpenSsh, p)?;
                files::write_private(&path, text.as_bytes(), false)?;
                let public = key.public_key().to_openssh()?;
                files::write_public(&files::pub_path(&path), &(public.clone() + "\n"), true)?;
                if save_ppk {
                    let ppk = keymgr::encode_private(&key, OutFormat::PpkV3, p)?;
                    files::write_private(
                        &converted_path(&path, OutFormat::PpkV3),
                        ppk.as_bytes(),
                        false,
                    )?;
                }
                let agent = if add_agent {
                    Some(
                        crate::ssh::runtime::get()
                            .block_on(inventory::add_to_agent(&key))
                            .map_err(|e| format!("{e:#}")),
                    )
                } else {
                    None
                };
                anyhow::Ok((key.public_key().clone(), agent))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok((public, agent)) => {
                        let fp = keymgr::info(&public).sha256;
                        let mut msg = t!(
                            "keys.generated",
                            path = path.display().to_string(),
                            fingerprint = fp
                        )
                        .to_string();
                        if let Some(Err(e)) = agent {
                            msg.push(' ');
                            msg.push_str(&t!("keys.err.agent", error = e));
                        }
                        if create_identity && let Some(ws) = workspace.upgrade() {
                            let name = file_name(&path);
                            let user = ws.read(cx).config.settings.default_user.clone();
                            let ident = identity_for(&name, &path, &public, &user);
                            let saved = ws.update(cx, |ws, cx| {
                                let r = ws.edit_profile(|p| {
                                    super::identities::upsert_identity(p, ident, None)
                                });
                                cx.notify();
                                r
                            });
                            if let Err(e) = saved {
                                msg.push(' ');
                                msg.push_str(&t!("identities.error_save", error = e.to_string()));
                            }
                        }
                        notify(window, cx, msg);
                        view.update(cx, |v, cx| v.refresh(cx)).ok();
                        window.close_dialog(cx);
                    }
                    Err(e) => {
                        this.error =
                            Some(t!("keys.err.generate", error = format!("{e:#}")).to_string());
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
        true
    }
}

impl Render for GenerateForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let kind = self.kind(cx);
        div()
            .v_flex()
            .gap_3()
            .child(
                field()
                    .label(t!("keys.type").to_string())
                    .child(Select::new(&self.kind)),
            )
            .when(kind.is_weak(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(t!("keys.rsa2048_warning").to_string()),
                )
            })
            .when(matches!(kind, KeyKind::Rsa3072 | KeyKind::Rsa4096), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(t!("keys.rsa_slow").to_string()),
                )
            })
            .child(
                field()
                    .label(t!("keys.comment").to_string())
                    .child(Input::new(&self.comment).aria_label(t!("keys.comment").to_string())),
            )
            .child(
                field()
                    .label(t!("keys.file").to_string())
                    .child(Input::new(&self.path).aria_label(t!("keys.file").to_string())),
            )
            .child(self.pass.clone())
            .child(
                Checkbox::new("gen-ppk")
                    .label(t!("keys.also_ppk").to_string())
                    .checked(self.save_ppk)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.save_ppk = *on;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("gen-agent")
                    .label(t!("keys.also_agent").to_string())
                    .checked(self.add_agent)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.add_agent = *on;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("gen-identity")
                    .label(t!("keys.also_identity").to_string())
                    .checked(self.create_identity)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.create_identity = *on;
                        cx.notify();
                    })),
            )
            .when(self.busy, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(t!("keys.generating").to_string()),
                )
            })
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_xs().text_color(danger).child(e)),
            )
    }
}

pub(crate) fn generate_dialog(
    view: WeakEntity<KeyManagerView>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let form = cx.new(|cx| GenerateForm::new(window, cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let (f, view, workspace) = (form.clone(), view.clone(), workspace.clone());
        let max_h = (window.viewport_size().height - px(180.)).max(px(160.));
        dialog
            .title(t!("keys.generate_title").to_string())
            .w(px(520.))
            .bg(cx.theme().popover)
            .child(
                div()
                    .id("keygen-scroll")
                    .max_h(max_h)
                    .overflow_y_scroll()
                    .pr_2()
                    .child(form.clone()),
            )
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("gen-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("gen-ok")
                            .primary()
                            .label(t!("keys.generate").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                // The dialog closes when the key is written.
                                f.update(cx, |f, cx| {
                                    f.start(view.clone(), workspace.clone(), window, cx)
                                });
                            }),
                    ),
            )
    });
}

// ------------------------------------------------------------ copy to server

fn copy_to_server_dialog(public: PublicKey, window: &mut Window, cx: &mut App) {
    let sessions = live_sessions(cx);
    if sessions.is_empty() {
        notify(window, cx, t!("keys.copy_id_no_sessions").to_string());
        return;
    }
    let choices: Vec<Choice<usize>> = sessions
        .iter()
        .enumerate()
        .map(|(i, (label, _))| Choice {
            label: label.clone().into(),
            value: i,
        })
        .collect();
    let select = choice_select(choices, &0, window, cx);
    let sessions = Rc::new(sessions);
    let fp = keymgr::info(&public).sha256;
    window.open_dialog(cx, move |dialog, _, cx| {
        let (select2, sessions, public) = (select.clone(), sessions.clone(), public.clone());
        dialog
            .title(t!("keys.copy_id_title").to_string())
            .w(px(480.))
            .bg(cx.theme().popover)
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .child(t!("keys.copy_id_body", fingerprint = fp.clone()).to_string()),
                    )
                    .child(
                        field()
                            .label(t!("keys.copy_id_session").to_string())
                            .child(Select::new(&select)),
                    ),
            )
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("copyid-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("copyid-ok")
                            .primary()
                            .label(t!("keys.copy_id").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                let ix = select2.read(cx).selected_value().copied().unwrap_or(0);
                                let Some((label, handle)) = sessions.get(ix).cloned() else {
                                    return;
                                };
                                window.close_dialog(cx);
                                let key = public.clone();
                                window
                                    .spawn(cx, async move |cx| {
                                        let result = cx
                                            .background_executor()
                                            .spawn(async move {
                                                crate::ssh::runtime::get().block_on(
                                                    keymgr::copy_id::install(&handle, &key),
                                                )
                                            })
                                            .await;
                                        cx.update(|window, cx| {
                                            use keymgr::copy_id::Installed;
                                            let text = match result {
                                                Ok(Installed::Added) => {
                                                    t!("keys.copy_id_added", server = label)
                                                }
                                                Ok(Installed::AlreadyThere) => {
                                                    t!("keys.copy_id_present", server = label)
                                                }
                                                Err(e) => t!(
                                                    "keys.copy_id_failed",
                                                    server = label,
                                                    error = e.to_string()
                                                ),
                                            };
                                            notify(window, cx, text.to_string());
                                        })
                                        .ok();
                                    })
                                    .detach();
                            }),
                    ),
            )
    });
}

// ------------------------------------------------------------ render

fn format_label(kind: &FileKind) -> String {
    match kind {
        FileKind::PublicOnly => t!("keys.public_only").to_string(),
        FileKind::Private { format, encrypted } => {
            if *encrypted {
                t!("keys.format_encrypted", format = format.label()).to_string()
            } else {
                t!("keys.format_plain", format = format.label()).to_string()
            }
        }
    }
}

impl KeyManagerView {
    fn details(&self, e: &KeyEntry, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let info = keymgr::info(&e.public);
        let line = |label: String, value: String| {
            div()
                .h_flex()
                .gap_2()
                .text_xs()
                .child(div().w(px(120.)).flex_none().text_color(muted).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let fp = fingerprint(e);
        let private = e.private_file().map(|f| (f.path.clone(), f.kind.clone()));
        let mut actions = div().h_flex().flex_wrap().gap_2().pt_1();
        let button = |id: &'static str, label: String| {
            Button::new(SharedString::from(format!("{id}-{fp}")))
                .small()
                .label(label)
        };
        {
            let text = keymgr::to_rfc4716(&e.public);
            actions = actions.child(button("rfc", t!("keys.copy_rfc4716").to_string()).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.copy_text(text.clone(), window, cx)
                }),
            ));
        }
        for (id, rfc, label) in [
            ("savepub", false, t!("keys.save_public")),
            ("saverfc", true, t!("keys.save_rfc4716")),
        ] {
            let fp = fp.clone();
            actions = actions.child(button(id, label.to_string()).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    if let Some(e) = this.entry(&fp) {
                        this.save_public(&e, rfc, window, cx);
                    }
                },
            )));
        }
        if let Some((path, kind)) = private.clone() {
            let is_ppk = matches!(kind, FileKind::Private { format, .. } if format.is_ppk());
            let is_pem = matches!(
                kind,
                FileKind::Private {
                    format: PrivateFormat::Pem,
                    ..
                }
            );
            for (id, format, label) in [
                ("toppk", OutFormat::PpkV3, t!("keys.export_ppk")),
                ("toopenssh", OutFormat::OpenSsh, t!("keys.export_openssh")),
            ] {
                if (format == OutFormat::PpkV3 && is_ppk)
                    || (format == OutFormat::OpenSsh && !is_ppk && !is_pem)
                {
                    continue;
                }
                let path = path.clone();
                actions = actions.child(button(id, label.to_string()).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        let done = Self::done_callback(cx);
                        let allow = this.allow_network(cx);
                        convert_with_dialog(path.clone(), format, allow, window, cx, done);
                    },
                )));
            }
            if !is_pem {
                let p = path.clone();
                actions = actions.child(
                    button("pass", t!("keys.change_passphrase").to_string()).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.change_passphrase(p.clone(), window, cx)
                        },
                    )),
                );
                let (p, c) = (path.clone(), info.comment.clone());
                actions = actions.child(
                    button("comment", t!("keys.change_comment").to_string()).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.change_comment(p.clone(), c.clone(), window, cx)
                        },
                    )),
                );
            }
            if !e.in_agent {
                let p = path.clone();
                actions =
                    actions.child(button("agent", t!("keys.add_agent").to_string()).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.add_to_agent(p.clone(), window, cx)
                        }),
                    ));
            }
            if e.used_by.is_empty() {
                let fp = fp.clone();
                actions = actions.child(
                    button("ident", t!("keys.create_identity").to_string()).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            if let Some(e) = this.entry(&fp) {
                                this.create_identity(&e, window, cx);
                            }
                        },
                    )),
                );
            }
        }
        {
            let public = e.public.clone();
            actions = actions.child(
                button("copyid", t!("keys.copy_id_button").to_string()).on_click(
                    move |_: &ClickEvent, window, cx| {
                        copy_to_server_dialog(public.clone(), window, cx)
                    },
                ),
            );
        }

        let bits = if info.bits > 0 {
            format!("{} {}", info.kind, info.bits)
        } else {
            info.kind.clone()
        };
        let mut used = Vec::new();
        if e.in_agent {
            used.push(t!("keys.in_agent").to_string());
        }
        used.extend(
            e.used_by
                .iter()
                .map(|(_, n)| t!("keys.identity_named", name = n).to_string()),
        );
        div()
            .v_flex()
            .gap_1()
            .px_4()
            .pb_3()
            .pl(px(52.))
            .child(line(t!("keys.type").to_string(), bits))
            .child(line(t!("keys.comment").to_string(), info.comment.clone()))
            .child(line(
                "SHA256".into(),
                info.sha256.trim_start_matches("SHA256:").to_string(),
            ))
            .child(line(
                "MD5".into(),
                info.md5.trim_start_matches("MD5:").to_string(),
            ))
            .children(e.files.iter().map(|f| {
                line(
                    t!("keys.file").to_string(),
                    format!("{} ({})", f.path.display(), format_label(&f.kind)),
                )
            }))
            .child(line(
                t!("keys.used").to_string(),
                if used.is_empty() {
                    t!("keys.unused").to_string()
                } else {
                    used.join(", ")
                },
            ))
            .child(
                div()
                    .h_flex()
                    .gap_4()
                    .items_start()
                    .pt_1()
                    .child(
                        div()
                            .flex_none()
                            .font_family(mono.clone())
                            .text_xs()
                            .line_height(px(14.))
                            .whitespace_nowrap()
                            .v_flex()
                            .children(
                                info.randomart
                                    .lines()
                                    .map(|l| div().child(l.replace(' ', "\u{00a0}"))),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(mono)
                            .text_xs()
                            .text_color(muted)
                            .child(info.openssh.clone()),
                    ),
            )
            .child(actions)
            .into_any_element()
    }
}

impl Render for KeyManagerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // First shown: read the keys (the page is open, so not at startup).
        if self.entries.is_none() && !self.loading {
            self.refresh(cx);
        }
        let surf = super::style::surfaces(cx);
        let muted = cx.theme().muted_foreground;
        let entries = self.entries.clone().unwrap_or_default();
        let mut rows = Vec::new();
        for (ix, e) in entries.iter().enumerate() {
            let fp = fingerprint(e);
            let info = keymgr::info(&e.public);
            let open = self.expanded.as_deref() == Some(fp.as_str());
            let mut tags: Vec<String> =
                e.files.iter().take(2).map(|f| file_name(&f.path)).collect();
            if e.in_agent {
                tags.push(t!("keys.in_agent").to_string());
            }
            if !e.used_by.is_empty() {
                tags.push(match e.used_by.len() {
                    1 => t!("keys.used_by_one").to_string(),
                    n => t!("keys.used_by_count", count = n).to_string(),
                });
            }
            let summary = format!("{} {} · {}", info.kind, info.bits, info.sha256);
            let toggle_fp = fp.clone();
            let line = info.openssh.clone();
            let label = if open {
                t!("keys.hide_details")
            } else {
                t!("keys.show_details")
            }
            .to_string();
            rows.push(
                div()
                    .v_flex()
                    .when(ix > 0, |d| d.border_t_1().border_color(surf.divider))
                    .child(
                        div()
                            .id(("key-row", ix))
                            .h_flex()
                            .min_h(px(56.))
                            .gap_4()
                            .px_4()
                            .py_2()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(20.))
                                    .flex()
                                    .justify_center()
                                    .child(Icon::new(RiftIcon::KeyRound).text_color(muted)),
                            )
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div().text_sm().font_medium().truncate().child(e.title()),
                                    )
                                    .child(
                                        div().text_xs().text_color(muted).truncate().child(summary),
                                    )
                                    .when(!tags.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(muted)
                                                .truncate()
                                                .child(tags.join(" · ")),
                                        )
                                    }),
                            )
                            .child(
                                Button::new(("key-copy", ix))
                                    .small()
                                    .ghost()
                                    .icon(IconName::Copy)
                                    .tooltip(t!("identities.copy_public").to_string())
                                    .accessibility_label(t!("identities.copy_public").to_string())
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.copy_text(line.clone(), window, cx)
                                        },
                                    )),
                            )
                            .child(
                                Button::new(("key-more", ix))
                                    .small()
                                    .ghost()
                                    .icon(if open {
                                        IconName::ChevronUp
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .tooltip(label.clone())
                                    .accessibility_label(label)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.expanded = if this.expanded.as_deref()
                                            == Some(toggle_fp.as_str())
                                        {
                                            None
                                        } else {
                                            Some(toggle_fp.clone())
                                        };
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(open, |d| d.child(self.details(e, cx))),
            );
        }

        let view = cx.entity().downgrade();
        let workspace = self.workspace.clone();
        div()
            .id("key-manager")
            .v_flex()
            .w_full()
            .gap_2()
            .pt_2()
            // Title with the refresh button (a settings section title), the
            // description at full width and the actions on their own row, so
            // none squeezes the other.
            .child(
                div()
                    .v_flex()
                    .child(
                        div()
                            .h_flex()
                            .items_end()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().child(super::style::section_title(
                                    t!("keys.title").to_string(),
                                )),
                            )
                            .child(
                                Button::new("keys-refresh")
                                    .ghost()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .tooltip(t!("keys.refresh").to_string())
                                    .accessibility_label(t!("keys.refresh").to_string())
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx)),
                                    ),
                            ),
                    )
                    .child(super::style::section_desc(t!("keys.intro").to_string(), cx).pb_0()),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("keys-generate")
                            .icon(IconName::Plus)
                            .label(t!("keys.generate").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                generate_dialog(view.clone(), workspace.clone(), window, cx)
                            }),
                    )
                    .child(
                        Button::new("keys-convert")
                            .label(t!("keys.convert").to_string())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                let done = Self::done_callback(cx);
                                let allow = this.allow_network(cx);
                                pick_and_convert(allow, window, cx, done);
                            })),
                    ),
            )
            .child(
                div()
                    .v_flex()
                    .rounded_lg()
                    .border_1()
                    .border_color(surf.card_border)
                    .bg(surf.card)
                    .overflow_hidden()
                    .when(self.entries.is_none(), |d| {
                        d.child(
                            div()
                                .p_4()
                                .text_sm()
                                .text_color(muted)
                                .child(t!("keys.loading").to_string()),
                        )
                    })
                    .when(self.entries.as_ref().is_some_and(Vec::is_empty), |d| {
                        d.child(
                            div()
                                .p_4()
                                .text_sm()
                                .text_color(muted)
                                .child(t!("keys.empty").to_string()),
                        )
                    })
                    .children(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converted_paths() {
        let p = Path::new(r"C:\k\work.ppk");
        assert_eq!(
            converted_path(p, OutFormat::OpenSsh),
            PathBuf::from(r"C:\k\work")
        );
        assert_eq!(
            converted_path(Path::new(r"C:\k\id"), OutFormat::PpkV3),
            PathBuf::from(r"C:\k\id.ppk")
        );
        assert_eq!(
            converted_path(Path::new(r"C:\k\id.pem"), OutFormat::OpenSsh),
            PathBuf::from(r"C:\k\id.pem_openssh")
        );
    }

    #[test]
    fn identity_for_key_file() {
        let k = keymgr::generate(KeyKind::Ed25519, "c").unwrap();
        let i = identity_for("id", Path::new(r"C:\k\id"), k.public_key(), "root");
        assert_eq!(i.login.username, "root");
        assert!(matches!(
            i.login.auth,
            Auth::Key {
                source: KeySource::File { .. },
                save_passphrase: false
            }
        ));
        assert_eq!(i.login.public_key, k.public_key().to_openssh().ok());
    }
}
