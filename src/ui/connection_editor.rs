//! Connection editor: one dialog for creating and editing a connection.
//!
//! Entry point: [`ConnectionEditor::open`]. The editor never persists the
//! profile itself; it hands the finished `Connection` to `on_save`. Only after
//! `on_save` succeeds does the optional server password go to `secrets`
//! (Credential Manager), so a failed profile save never orphans a secret.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::form::field;
use gpui_component::input::{Input, InputState};
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{Select, SelectState};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, IndexPath, StyledExt as _, WindowExt as _};
use rust_i18n::t;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::model::{Connection, Profile, Settings, TagColor};
use crate::secrets::{self, SecretKind};

/// The form field an error belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Host,
    Port,
    Keepalive,
}

/// One validation error: the field and the `t!()` key of its message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub field: Field,
    pub message: &'static str,
}

impl FieldError {
    fn new(field: Field, message: &'static str) -> Self {
        Self { field, message }
    }
}

/// Checks a connection before it is saved. Empty result = valid.
pub fn validate(conn: &Connection) -> Vec<FieldError> {
    let mut errors = Vec::new();
    if conn.host.trim().is_empty() {
        errors.push(FieldError::new(Field::Host, "editor.error.host_required"));
    } else if conn.host.chars().any(char::is_whitespace) {
        errors.push(FieldError::new(Field::Host, "editor.error.host_spaces"));
    }
    if conn.port == 0 {
        errors.push(FieldError::new(Field::Port, "editor.error.port_range"));
    }
    errors
}

/// Port from the text field: 1-65535, surrounding spaces ignored.
pub fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|p| *p != 0)
}

/// A labelled option for a `Select`.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice<V> {
    pub label: SharedString,
    pub value: V,
}

impl<V: Clone + PartialEq> SearchableListItem for Choice<V> {
    type Value = V;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &V {
        &self.value
    }
}

pub type ChoiceSelect<V> = Entity<SelectState<Vec<Choice<V>>>>;

/// New `Select` state over `choices` with `current` preselected (first entry if absent).
pub fn choice_select<V: Clone + PartialEq + 'static>(
    choices: Vec<Choice<V>>,
    current: &V,
    window: &mut Window,
    cx: &mut App,
) -> ChoiceSelect<V> {
    let ix = choices
        .iter()
        .position(|c| &c.value == current)
        .unwrap_or(0);
    cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(ix)), window, cx))
}

pub const TAG_COLORS: [TagColor; 9] = [
    TagColor::Red,
    TagColor::Orange,
    TagColor::Yellow,
    TagColor::Green,
    TagColor::Teal,
    TagColor::Blue,
    TagColor::Purple,
    TagColor::Pink,
    TagColor::Gray,
];

pub fn color_key(c: TagColor) -> &'static str {
    match c {
        TagColor::Red => "editor.color.red",
        TagColor::Orange => "editor.color.orange",
        TagColor::Yellow => "editor.color.yellow",
        TagColor::Green => "editor.color.green",
        TagColor::Teal => "editor.color.teal",
        TagColor::Blue => "editor.color.blue",
        TagColor::Purple => "editor.color.purple",
        TagColor::Pink => "editor.color.pink",
        TagColor::Gray => "editor.color.gray",
    }
}

/// Persists the connection. Must upsert by `Connection::id`: after a secret
/// error the dialog stays open and Save may call it again for the same id.
type OnSave = Rc<dyn Fn(Connection, &mut Window, &mut App) -> anyhow::Result<()>>;

pub struct ConnectionEditor {
    original: Connection,
    is_new: bool,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    identity: ChoiceSelect<Option<Uuid>>,
    folder: ChoiceSelect<Option<Uuid>>,
    color: ChoiceSelect<Option<TagColor>>,
    note: Entity<InputState>,
    startup_command: Entity<InputState>,
    keepalive: Entity<InputState>,
    save_password: bool,
    password: Entity<InputState>,
    errors: Vec<FieldError>,
    /// Error from saving the profile or the Credential Manager, shown at the
    /// bottom of the form (outside the password block, which may be hidden).
    secret_error: Option<String>,
}

impl ConnectionEditor {
    /// A new connection with the defaults from `settings`, in `folder`.
    pub fn new_connection(settings: &Settings, folder: Option<Uuid>) -> Connection {
        Connection {
            port: settings.default_port.max(1),
            user: settings.default_user.clone(),
            keepalive_secs: settings.default_keepalive_secs,
            folder,
            ..Connection::default()
        }
    }

    /// Opens the editor as a dialog for `conn` ([`Self::new_connection`] or a
    /// copy for a new one, with `is_new`). `profile` supplies the identity
    /// and folder choices. `on_save` gets the validated connection; it must
    /// store the profile. Needs a `gpui_component::Root` window.
    pub fn open(
        window: &mut Window,
        cx: &mut App,
        conn: Connection,
        is_new: bool,
        profile: &Profile,
        on_save: impl Fn(Connection, &mut Window, &mut App) -> anyhow::Result<()> + 'static,
    ) {
        let editor = cx.new(|cx| Self::new(conn, is_new, profile, window, cx));
        let on_save: OnSave = Rc::new(on_save);
        let title = if is_new {
            t!("editor.title_new")
        } else {
            t!("editor.title_edit")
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
            dialog
                .title(title.clone())
                .w(px(560.))
                // The theme background is cleared for Mica.
                .bg(cx.theme().popover)
                .child(editor.clone())
                .footer(
                    div()
                        .h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("editor-cancel")
                                .label(t!("common.cancel").to_string())
                                .on_click(|_: &ClickEvent, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("editor-save")
                                .primary()
                                .label(t!("common.save").to_string())
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    let Some((conn, password)) =
                                        save_editor.update(cx, |e, cx| e.save(cx))
                                    else {
                                        return;
                                    };
                                    let saved = on_save(conn.clone(), window, cx);
                                    let done = save_editor.update(cx, |e, cx| {
                                        e.after_profile_saved(conn, saved, &password, cx)
                                    });
                                    if done {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    pub fn new(
        conn: Connection,
        is_new: bool,
        profile: &Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        fn text(value: String, window: &mut Window, cx: &mut App) -> Entity<InputState> {
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        }
        let name = text(conn.name.clone(), window, cx);
        let host = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(conn.host.clone())
                .placeholder("example.com")
        });
        let port = text(conn.port.to_string(), window, cx);
        let user = text(conn.user.clone(), window, cx);
        let note = text(conn.note.clone(), window, cx);
        let startup_command = text(conn.startup_command.clone(), window, cx);
        let keepalive = text(conn.keepalive_secs.to_string(), window, cx);
        let password_hint = if conn.save_password && !is_new {
            t!("editor.password_unchanged").to_string()
        } else {
            String::new()
        };
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(password_hint)
        });

        let mut identities = vec![Choice {
            label: t!("editor.identity_auto").to_string().into(),
            value: None,
        }];
        identities.extend(profile.identities.iter().map(|i| Choice {
            label: i.name.clone().into(),
            value: Some(i.id),
        }));
        let identity = choice_select(identities, &conn.identity, window, cx);

        let mut folders = vec![Choice {
            label: t!("editor.folder_none").to_string().into(),
            value: None,
        }];
        folders.extend(profile.folders.iter().map(|f| Choice {
            label: f.name.clone().into(),
            value: Some(f.id),
        }));
        let folder = choice_select(folders, &conn.folder, window, cx);

        let mut colors = vec![Choice {
            label: t!("editor.color.none").to_string().into(),
            value: None,
        }];
        colors.extend(TAG_COLORS.iter().map(|c| Choice {
            label: t!(color_key(*c)).to_string().into(),
            value: Some(*c),
        }));
        let color = choice_select(colors, &conn.color, window, cx);

        Self {
            save_password: conn.save_password,
            original: conn,
            is_new,
            name,
            host,
            port,
            user,
            identity,
            folder,
            color,
            note,
            startup_command,
            keepalive,
            password,
            errors: Vec::new(),
            secret_error: None,
        }
    }

    /// The connection as currently entered, or the field errors.
    pub fn collect(&self, cx: &App) -> Result<Connection, Vec<FieldError>> {
        let value = |s: &Entity<InputState>| s.read(cx).value().to_string();
        let mut errors = Vec::new();
        let port = parse_port(&value(&self.port)).unwrap_or_else(|| {
            errors.push(FieldError::new(Field::Port, "editor.error.port_range"));
            self.original.port.max(1)
        });
        let keepalive = value(&self.keepalive);
        let keepalive_secs = keepalive.trim().parse::<u32>().unwrap_or_else(|_| {
            errors.push(FieldError::new(
                Field::Keepalive,
                "editor.error.keepalive_number",
            ));
            self.original.keepalive_secs
        });
        let host = value(&self.host).trim().to_string();
        let name = value(&self.name).trim().to_string();
        let conn = Connection {
            name: if name.is_empty() { host.clone() } else { name },
            host,
            port,
            user: value(&self.user).trim().to_string(),
            identity: self
                .identity
                .read(cx)
                .selected_value()
                .cloned()
                .unwrap_or(None),
            folder: self
                .folder
                .read(cx)
                .selected_value()
                .cloned()
                .unwrap_or(None),
            color: self
                .color
                .read(cx)
                .selected_value()
                .cloned()
                .unwrap_or(None),
            note: value(&self.note),
            startup_command: value(&self.startup_command),
            keepalive_secs,
            save_password: self.save_password,
            ..self.original.clone()
        };
        errors.extend(validate(&conn));
        if errors.is_empty() {
            Ok(conn)
        } else {
            Err(errors)
        }
    }

    /// Validates the form. Returns the connection to hand to `on_save` and
    /// the typed password. `None` keeps the dialog open with errors shown.
    fn save(&mut self, cx: &mut Context<Self>) -> Option<(Connection, Zeroizing<String>)> {
        self.secret_error = None;
        let conn = match self.collect(cx) {
            Ok(c) => c,
            Err(errors) => {
                self.errors = errors;
                cx.notify();
                return None;
            }
        };
        self.errors.clear();
        let password = Zeroizing::new(self.password.read(cx).value().to_string());
        if needs_password(&conn, &self.original, self.is_new, &password) {
            self.secret_error = Some(t!("editor.error.password_required").to_string());
            cx.notify();
            return None;
        }
        Some((conn, password))
    }

    /// Runs after `on_save`: on success stores or removes the saved password.
    /// Returns true when the dialog can close.
    fn after_profile_saved(
        &mut self,
        conn: Connection,
        saved: anyhow::Result<()>,
        password: &Zeroizing<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Err(e) = saved {
            self.secret_error = Some(format!("{e:#}"));
            cx.notify();
            return false;
        }
        let had_secret = self.original.save_password && !self.is_new;
        let result = if conn.save_password {
            if password.is_empty() {
                Ok(())
            } else {
                secrets::put(conn.id, SecretKind::Password, password)
            }
        } else if had_secret {
            secrets::delete(conn.id, SecretKind::Password)
        } else {
            Ok(())
        };
        // The profile now holds `conn`; a retry must treat it as existing.
        self.original = conn;
        self.is_new = false;
        if let Err(e) = result {
            // The error text comes from the credential store, never the secret.
            self.secret_error = Some(format!("{e:#}"));
            cx.notify();
            return false;
        }
        true
    }

    fn error(&self, field: Field) -> Option<String> {
        self.errors
            .iter()
            .find(|e| e.field == field)
            .map(|e| t!(e.message).to_string())
    }
}

/// Saving a password needs one typed in, unless one is already stored.
fn needs_password(conn: &Connection, original: &Connection, is_new: bool, password: &str) -> bool {
    let had_secret = original.save_password && !is_new;
    conn.save_password && password.is_empty() && !had_secret
}

impl Render for ConnectionEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = cx.theme().danger;
        // Keeps title and buttons on screen in small windows.
        let max_h = (window.viewport_size().height - px(180.)).max(px(160.));
        let err = |text: Option<String>| text.map(|t| div().text_xs().text_color(danger).child(t));
        let input = |id: &'static str, state: &Entity<InputState>, label: String| {
            Input::new(state).id(id).aria_label(label)
        };
        let l = |key: &str| t!(key).to_string();

        let form = div()
            .v_flex()
            .gap_3()
            .child(field().label(l("editor.name")).child(input(
                "name",
                &self.name,
                l("editor.name"),
            )))
            .child(
                field()
                    .label(l("editor.host"))
                    .required(true)
                    .child(input("host", &self.host, l("editor.host")))
                    .children(err(self.error(Field::Host))),
            )
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .child(
                        div().w(px(120.)).child(
                            field()
                                .label(l("editor.port"))
                                .child(input("port", &self.port, l("editor.port")))
                                .children(err(self.error(Field::Port))),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(field().label(l("editor.user")).child(input(
                                "user",
                                &self.user,
                                l("editor.user"),
                            ))),
                    ),
            )
            .child(
                field().label(l("editor.identity")).child(
                    Select::new(&self.identity)
                        .id("identity")
                        .accessibility_label(l("editor.identity")),
                ),
            )
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .child(
                        div().flex_1().child(
                            field().label(l("editor.folder")).child(
                                Select::new(&self.folder)
                                    .id("folder")
                                    .accessibility_label(l("editor.folder")),
                            ),
                        ),
                    )
                    .child(
                        div().flex_1().child(
                            field().label(l("editor.color.label")).child(
                                Select::new(&self.color)
                                    .id("color")
                                    .accessibility_label(l("editor.color.label")),
                            ),
                        ),
                    ),
            )
            .child(field().label(l("editor.startup_command")).child(input(
                "startup",
                &self.startup_command,
                l("editor.startup_command"),
            )))
            .child(
                field()
                    .label(l("editor.keepalive"))
                    .description(l("editor.keepalive_hint"))
                    .child(input("keepalive", &self.keepalive, l("editor.keepalive")))
                    .children(err(self.error(Field::Keepalive))),
            )
            .child(field().label(l("editor.note")).child(input(
                "note",
                &self.note,
                l("editor.note"),
            )))
            .child(
                field().child(
                    Switch::new("save-password")
                        .checked(self.save_password)
                        .label(l("editor.save_password"))
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.save_password = *checked;
                            cx.notify();
                        })),
                ),
            )
            .when(self.save_password, |form| {
                form.child(field().label(l("editor.password")).child(input(
                    "password",
                    &self.password,
                    l("editor.password"),
                )))
            })
            .children(err(self.secret_error.clone()));
        div()
            .id("editor-scroll")
            .max_h(max_h)
            .overflow_y_scroll()
            .pr_2()
            .child(form)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(host: &str, port: u16) -> Connection {
        Connection {
            host: host.into(),
            port,
            ..Connection::default()
        }
    }

    #[test]
    fn password_required_only_without_stored_secret() {
        let on = Connection {
            save_password: true,
            ..Connection::default()
        };
        let off = Connection::default();
        // New connection, switch on, nothing typed: blocked.
        assert!(needs_password(&on, &off, true, ""));
        // Edit that turns saving on: blocked until a password is typed.
        assert!(needs_password(&on, &off, false, ""));
        assert!(!needs_password(&on, &off, false, "pw"));
        // Edit with a stored secret: empty keeps it.
        assert!(!needs_password(&on, &on, false, ""));
        // Saving off: never required.
        assert!(!needs_password(&off, &on, false, ""));
    }

    #[test]
    fn port_zero_invalid() {
        let errors = validate(&conn("example.com", 0));
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, Field::Port);
    }

    #[test]
    fn empty_host_invalid() {
        for host in ["", "   "] {
            let errors = validate(&conn(host, 22));
            assert_eq!(errors.len(), 1, "{host:?}");
            assert_eq!(errors[0].field, Field::Host);
            assert_eq!(errors[0].message, "editor.error.host_required");
        }
    }

    #[test]
    fn host_with_spaces_invalid() {
        let errors = validate(&conn("my host", 22));
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, Field::Host);
        assert_eq!(errors[0].message, "editor.error.host_spaces");
    }

    #[test]
    fn valid_minimal() {
        assert!(validate(&conn("h", 1)).is_empty());
        assert!(validate(&conn("10.0.0.1", 65535)).is_empty());
    }

    #[test]
    fn port_text_range() {
        assert_eq!(parse_port("22"), Some(22));
        assert_eq!(parse_port(" 65535 "), Some(65535));
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port("65536"), None);
        assert_eq!(parse_port("-1"), None);
        assert_eq!(parse_port("ssh"), None);
    }

    #[test]
    fn error_messages_exist_in_locales() {
        for key in [
            "editor.error.host_required",
            "editor.error.host_spaces",
            "editor.error.port_range",
            "editor.error.keepalive_number",
        ] {
            for locale in ["en", "de"] {
                let text = t!(key, locale = locale);
                assert_ne!(text, key, "{key} missing in {locale}");
            }
        }
    }
}
