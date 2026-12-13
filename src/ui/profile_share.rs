//! Profile export/import dialogs (Settings > Profiles): export options
//! with optional password, save dialog, and on import the file dialog,
//! password prompt and a preview before anything is written. File format
//! and all checks: `crate::share`. Key derivation, encryption and file
//! access run off the UI thread.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, IntoElement, ParentElement,
    PathPromptOptions, Render, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::form::field;
use gpui_component::input::{Input, InputState};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, StyledExt as _, WindowExt as _};
use rust_i18n::t;
use zeroize::Zeroizing;

use super::app::Workspace;
use super::dialogs;
use crate::share::{self, AutoRun, FileKind, Prepared, ShareError};
use crate::{secrets, store};

/// Folder the save and open dialogs start in.
fn start_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn notify(window: &mut Window, cx: &mut App, text: String) {
    window.push_notification(text, cx);
}

// ---------------------------------------------------------------- export

struct ExportForm {
    encrypt: bool,
    include_secrets: bool,
    password: Entity<InputState>,
    repeat: Entity<InputState>,
    error: Option<String>,
}

/// What the user chose: password (encrypted export) and whether saved
/// secrets go along.
struct ExportChoice {
    password: Option<Zeroizing<String>>,
    include_secrets: bool,
}

impl ExportForm {
    fn choice(&mut self, cx: &mut Context<Self>) -> Option<ExportChoice> {
        if !self.encrypt {
            return Some(ExportChoice {
                password: None,
                include_secrets: false,
            });
        }
        let pw = Zeroizing::new(self.password.read(cx).value().to_string());
        let repeat = Zeroizing::new(self.repeat.read(cx).value().to_string());
        let error = if pw.chars().count() < share::MIN_PASSWORD {
            Some(t!("share.error.password_short", count = share::MIN_PASSWORD).to_string())
        } else if *pw != *repeat {
            Some(t!("share.error.password_mismatch").to_string())
        } else {
            None
        };
        self.error = error;
        cx.notify();
        self.error.is_none().then(|| ExportChoice {
            password: Some(pw),
            include_secrets: self.include_secrets,
        })
    }
}

impl Render for ExportForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, warning, danger) = (theme.muted_foreground, theme.warning, theme.danger);
        let l = |key: &str| t!(key).to_string();
        div()
            .v_flex()
            .gap_3()
            .child(
                Switch::new("share-encrypt")
                    .checked(self.encrypt)
                    .label(l("share.encrypt"))
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.encrypt = *on;
                        if !*on {
                            this.include_secrets = false;
                        }
                        this.error = None;
                        cx.notify();
                    })),
            )
            .when(!self.encrypt, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(l("share.plain_hint")),
                )
            })
            .when(self.encrypt, |d| {
                d.child(
                    field()
                        .label(l("share.password"))
                        .child(Input::new(&self.password).aria_label(l("share.password"))),
                )
                .child(
                    field()
                        .label(l("share.password_repeat"))
                        .child(Input::new(&self.repeat).aria_label(l("share.password_repeat"))),
                )
                .child(
                    Switch::new("share-secrets")
                        .checked(self.include_secrets)
                        .label(l("share.include_secrets"))
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.include_secrets = *on;
                            cx.notify();
                        })),
                )
            })
            .child(if self.include_secrets {
                div()
                    .text_xs()
                    .text_color(warning)
                    .child(l("share.secrets_warning"))
            } else {
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(l("share.secrets_left_out"))
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(div().text_sm().text_color(danger).child(e))
            })
    }
}

/// "Export" on a profile row: options dialog, then the save dialog, then
/// the export off the UI thread.
pub fn export(ws: Entity<Workspace>, name: String, window: &mut Window, cx: &mut App) {
    let form = cx.new(|cx| ExportForm {
        encrypt: false,
        include_secrets: false,
        password: cx.new(|cx| InputState::new(window, cx).masked(true)),
        repeat: cx.new(|cx| InputState::new(window, cx).masked(true)),
        error: None,
    });
    let title = t!("share.export_title", name = name).to_string();
    let start = Rc::new(
        move |choice: ExportChoice, window: &mut Window, cx: &mut App| {
            save_export(ws.clone(), name.clone(), choice, window, cx)
        },
    );
    window.open_dialog(cx, move |dialog, _, cx| {
        let (form, start) = (form.clone(), start.clone());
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
                        Button::new("export-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("export-ok")
                            .primary()
                            .label(t!("share.export_ok").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                if let Some(choice) = form.update(cx, |f, cx| f.choice(cx)) {
                                    window.close_dialog(cx);
                                    start(choice, window, cx);
                                }
                            }),
                    ),
            )
    });
}

fn save_export(
    ws: Entity<Workspace>,
    name: String,
    choice: ExportChoice,
    window: &mut Window,
    cx: &mut App,
) {
    let ext = if choice.password.is_some() {
        "rift"
    } else {
        "toml"
    };
    let file_name = format!("{name}.{ext}");
    let source = ws.read(cx).export_source(&name);
    let rx = cx.prompt_for_new_path(&start_dir(), Some(&file_name));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let shown = path.display().to_string();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let profile = source.map_err(|e| e.to_string())?;
                    let secrets = if choice.include_secrets {
                        Some(
                            share::secrets_to_share(&profile, secrets::get)
                                .map_err(|e| format!("{e:#}"))?,
                        )
                    } else {
                        None
                    };
                    let bytes = share::export(
                        &profile,
                        choice.password.as_deref().map(String::as_str),
                        secrets.as_deref(),
                    )
                    .map_err(|e| e.to_string())?;
                    store::save_bytes(&path, &bytes).map_err(|e| e.to_string())
                })
                .await;
            cx.update(|window, cx| {
                let text = match result {
                    Ok(()) => t!("share.exported", name = name, path = shown),
                    Err(e) => t!("share.export_failed", error = e),
                };
                notify(window, cx, text.to_string());
            })
            .ok();
        })
        .detach();
}

// ---------------------------------------------------------------- import

/// "Import...": file dialog, password if the file is encrypted, preview.
pub fn import(ws: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let rx = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(t!("share.import_title").to_string().into()),
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let read = cx
                .background_executor()
                .spawn(async move {
                    let bytes = share::read_file(&path)?;
                    let kind = share::kind(&bytes)?;
                    Ok::<_, ShareError>((Arc::new(bytes), kind))
                })
                .await;
            cx.update(|window, cx| match read {
                Ok((bytes, kind)) => open(ws, stem, bytes, kind, window, cx),
                Err(e) => import_failed(&e, window, cx),
            })
            .ok();
        })
        .detach();
}

fn import_failed(e: &ShareError, window: &mut Window, cx: &mut App) {
    notify(
        window,
        cx,
        t!("share.import_failed", error = e.to_string()).to_string(),
    );
}

/// Asks the password of an encrypted file, then decodes.
pub(crate) fn open(
    ws: Entity<Workspace>,
    stem: String,
    bytes: Arc<Vec<u8>>,
    kind: FileKind,
    window: &mut Window,
    cx: &mut App,
) {
    if kind == FileKind::Plain {
        decode(ws, stem, bytes, kind, None, window, cx);
        return;
    }
    dialogs::text_prompt(
        window,
        cx,
        dialogs::TextPrompt {
            title: t!("share.password_title").to_string(),
            label: t!("share.password_label").to_string(),
            initial: String::new(),
            masked: true,
            ok_label: t!("common.ok").to_string(),
        },
        move |pw, window, cx| {
            if let Some(pw) = pw {
                decode(
                    ws.clone(),
                    stem.clone(),
                    bytes.clone(),
                    kind,
                    Some(pw),
                    window,
                    cx,
                );
            }
        },
    );
}

/// Decrypts and validates off the UI thread, then shows the preview. A
/// wrong password asks again.
fn decode(
    ws: Entity<Workspace>,
    stem: String,
    bytes: Arc<Vec<u8>>,
    kind: FileKind,
    password: Option<Zeroizing<String>>,
    window: &mut Window,
    cx: &mut App,
) {
    let existing = ws.read(cx).profile_names();
    window
        .spawn(cx, async move |cx| {
            let result = cx
                .background_executor()
                .spawn({
                    let (bytes, stem) = (bytes.clone(), stem.clone());
                    async move {
                        let bundle = share::read(&bytes, password.as_deref().map(String::as_str))?;
                        Ok::<_, ShareError>(share::prepare(bundle, &stem, &existing))
                    }
                })
                .await;
            cx.update(|window, cx| match result {
                Ok(prepared) => preview(ws, prepared, window, cx),
                Err(ShareError::WrongPasswordOrDamaged) => {
                    import_failed(&ShareError::WrongPasswordOrDamaged, window, cx);
                    open(ws, stem, bytes, kind, window, cx);
                }
                Err(e) => import_failed(&e, window, cx),
            })
            .ok();
        })
        .detach();
}

struct PreviewForm {
    ws: Entity<Workspace>,
    /// Taken on a successful import.
    prepared: Option<Prepared>,
    name: Entity<InputState>,
    /// Keep startup commands, enabled widgets and macro shortcuts. Off by
    /// default: an imported profile runs nothing until the user opts in.
    allow_auto_run: bool,
    /// Scroll position of the details list.
    scroll: gpui::ScrollHandle,
    error: Option<String>,
}

impl PreviewForm {
    /// Writes the import. `true` when done (the dialog closes).
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(prepared) = &self.prepared else {
            return true;
        };
        let name = self.name.read(cx).value().trim().to_string();
        let taken = self
            .ws
            .read(cx)
            .profile_names()
            .iter()
            .any(|n| store::same_name(n, &name));
        let error = if !store::validate_profile_name(&name) {
            Some(t!("app.invalid_profile_name").to_string())
        } else if taken {
            Some(t!("share.error.name_taken").to_string())
        } else {
            match self.ws.update(cx, |ws, cx| {
                let mut profile = prepared.profile.clone();
                if !self.allow_auto_run {
                    share::disable_auto_run(&mut profile);
                }
                let r = ws.import_profile(&name, &profile, &prepared.secrets);
                cx.notify();
                r
            }) {
                Ok(None) => None,
                // The profile exists by now; only secrets failed. Not retried.
                Ok(Some(e)) => {
                    self.prepared = None;
                    notify(window, cx, t!("share.import_failed", error = e).to_string());
                    return true;
                }
                Err(e) => Some(t!("share.import_failed", error = e.to_string()).to_string()),
            }
        };
        if let Some(e) = error {
            self.error = Some(e);
            cx.notify();
            return false;
        }
        self.prepared = None;
        notify(window, cx, t!("share.imported", name = name).to_string());
        true
    }
}

impl Render for PreviewForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, warning, danger) = (theme.muted_foreground, theme.warning, theme.danger);
        let label = t!("share.preview_name").to_string();
        let outer = div().v_flex().gap_3().child(
            field()
                .label(label.clone())
                .child(Input::new(&self.name).aria_label(label)),
        );
        let Some(prepared) = &self.prepared else {
            return outer;
        };
        let v = &prepared.preview;
        // Everything the profile holds scrolls as one list; name field and
        // the opt-in box stay in view.
        let mut body = div().v_flex().gap_3();
        body = body.child(
            div().text_sm().child(
                t!(
                    "share.preview_counts",
                    connections = v.connections,
                    folders = v.folders,
                    identities = v.identities,
                    macros = v.macros
                )
                .to_string(),
            ),
        );
        if !v.first.is_empty() {
            let more = v.connections.saturating_sub(v.first.len());
            body = body.child(
                div()
                    .v_flex()
                    .gap_0p5()
                    .pl_2()
                    .text_xs()
                    .text_color(muted)
                    .children(v.first.iter().map(|c| div().truncate().child(c.clone())))
                    .when(more > 0, |d| {
                        d.child(t!("share.preview_more", count = more).to_string())
                    }),
            );
        }
        let warnings = [
            (v.keys_missing, "share.warn_keys_missing"),
            (v.key_paths_cleared, "share.warn_key_paths_cleared"),
            (v.shortcuts_dropped, "share.warn_shortcuts_dropped"),
            (v.secrets, "share.warn_secrets"),
        ];
        let line = |text: String| div().text_xs().text_color(warning).child(text);
        let item = |text: String| {
            div()
                .pl_2()
                .text_xs()
                .text_color(muted)
                .font_family("monospace")
                .child(text)
        };
        body = body.children(
            warnings
                .into_iter()
                .filter(|(n, _)| *n > 0)
                .map(|(n, key)| line(t!(key, count = n).to_string())),
        );
        if !v.key_files.is_empty() {
            body = body
                .child(line(t!("share.warn_key_files").to_string()))
                .children(v.key_files.iter().map(|p| item(p.clone())));
        }
        if !v.auto_run.is_empty() {
            let rows = v.auto_run.iter().map(|a| {
                let text = match a {
                    AutoRun::Startup {
                        connection,
                        command,
                    } => t!("share.auto_startup", name = connection, command = command),
                    AutoRun::Widget { title, command } => {
                        t!("share.auto_widget", name = title, command = command)
                    }
                    AutoRun::Shortcut { name, keys, text } => {
                        t!(
                            "share.auto_shortcut",
                            name = name,
                            keys = keys,
                            command = text
                        )
                    }
                    AutoRun::Forward { connection, spec } => {
                        t!("share.auto_forward", name = connection, command = spec)
                    }
                    AutoRun::Jump { connection, via } => {
                        let via = via
                            .clone()
                            .unwrap_or_else(|| t!("share.missing_jump").to_string());
                        t!("share.auto_jump", name = connection, via = via)
                    }
                    AutoRun::AgentForward { connection } => {
                        t!("share.auto_agent_forward", name = connection)
                    }
                };
                item(text.to_string())
            });
            body = body
                .child(line(t!("share.warn_auto_run").to_string()))
                .child(div().v_flex().gap_0p5().children(rows));
        }
        // Title, name field, opt-in and buttons stay on screen.
        let max_h = (window.viewport_size().height - px(360.)).clamp(px(120.), px(420.));
        let has_auto_run = !v.auto_run.is_empty();
        outer
            .child(super::dialogs::scroll_body(
                "import-details",
                &self.scroll,
                max_h,
                body,
                cx,
            ))
            .when(has_auto_run, |d| {
                d.child(
                    Checkbox::new("allow-auto-run")
                        .label(t!("share.allow_auto_run").to_string())
                        .checked(self.allow_auto_run)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.allow_auto_run = *on;
                            cx.notify();
                        })),
                )
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(div().text_sm().text_color(danger).child(e))
            })
    }
}

fn preview(ws: Entity<Workspace>, prepared: Prepared, window: &mut Window, cx: &mut App) {
    let initial = prepared.name.clone();
    let form = cx.new(|cx| PreviewForm {
        ws,
        prepared: Some(prepared),
        name: cx.new(|cx| InputState::new(window, cx).default_value(initial)),
        allow_auto_run: false,
        scroll: gpui::ScrollHandle::new(),
        error: None,
    });
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            let name = form.read(cx).name.clone();
            name.update(cx, |s, cx| s.focus(window, cx));
        }
        let ok = form.clone();
        dialog
            .title(t!("share.import_title").to_string())
            .w(px(460.))
            .bg(cx.theme().popover)
            .child(form.clone())
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("import-cancel")
                            .label(t!("common.cancel").to_string())
                            .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("import-ok")
                            .primary()
                            .label(t!("share.import_ok").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                if ok.update(cx, |f, cx| f.import(window, cx)) {
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn share_texts_exist_in_locales() {
        for key in [
            "share.export",
            "share.export_title",
            "share.export_ok",
            "share.encrypt",
            "share.plain_hint",
            "share.password",
            "share.password_repeat",
            "share.include_secrets",
            "share.secrets_warning",
            "share.secrets_left_out",
            "share.exported",
            "share.export_failed",
            "share.import",
            "share.import_desc",
            "share.import_button",
            "share.import_title",
            "share.password_title",
            "share.password_label",
            "share.preview_name",
            "share.preview_counts",
            "share.preview_more",
            "share.warn_keys_missing",
            "share.warn_key_files",
            "share.warn_key_paths_cleared",
            "share.warn_shortcuts_dropped",
            "share.warn_auto_run",
            "share.auto_startup",
            "share.auto_widget",
            "share.auto_shortcut",
            "share.allow_auto_run",
            "share.warn_secrets",
            "share.import_ok",
            "share.imported",
            "share.import_failed",
            "share.error.password_short",
            "share.error.password_mismatch",
            "share.error.name_taken",
        ] {
            for locale in ["en", "de"] {
                let text = rust_i18n::t!(key, locale = locale);
                assert_ne!(text, key, "{key} missing in {locale}");
            }
        }
    }
}
