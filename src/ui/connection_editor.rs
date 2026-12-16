//! Connection editor: one dialog for creating and editing a connection.
//!
//! Entry point: [`ConnectionEditor::open`]. The editor never persists the
//! profile itself; it hands the finished `Connection` to `on_save`. Only after
//! `on_save` succeeds do the secrets of its own credentials go to `secrets`
//! (Credential Manager, see `auth_editor`), so a failed profile save never
//! orphans a secret.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Pixels, Render, SharedString, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::form::field;
use gpui_component::input::{Input, InputState};
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{Select, SelectEvent, SelectState};
use gpui_component::{
    ActiveTheme as _, FocusableExt as _, IndexPath, StyledExt as _, WindowExt as _,
};
use rust_i18n::t;
use uuid::Uuid;

use super::auth_editor::AuthEditor;
use super::forward_list::ForwardList;
use super::macros::{Keymap, MacroList};
use super::{conn_icons, icon_picker};
use crate::credentials;
use crate::model::{
    Connection, Credentials, Identity, JumpError, Login, Profile, Protocol, RdpOptions, Settings,
    TagColor, jump_chain,
};

/// The form field an error belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Host,
    Port,
    Keepalive,
    JumpHost,
    Forwards,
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

/// Checks the jump host of `conn` against the profile's connections.
pub fn validate_jump(conn: &Connection, conns: &[Connection]) -> Option<FieldError> {
    let key = match jump_chain(conn, conns) {
        Ok(_) => return None,
        Err(JumpError::Cycle(_)) => "jump.error.cycle",
        Err(JumpError::Missing) => "jump.error.missing",
        Err(JumpError::TooLong) => "jump.error.too_long",
        Err(JumpError::NotSsh(_)) => "jump.error.not_ssh",
    };
    Some(FieldError::new(Field::JumpHost, key))
}

/// Which optional parts of the form a protocol shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sections {
    /// Jump host (SSH, SFTP).
    pub jump: bool,
    /// Keepalive (everything that logs in over SSH).
    pub keepalive: bool,
    /// Terminal-only: forwards, agent forwarding, startup command,
    /// session log, macros.
    pub terminal: bool,
}

pub fn sections(p: Protocol) -> Sections {
    Sections {
        jump: p.can_jump(),
        keepalive: p.uses_ssh(),
        terminal: p.is_ssh(),
    }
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

/// A credentials option: own credentials or an identity. Identities FTP
/// cannot use (key or agent) are shown disabled while FTP is chosen.
#[derive(Debug, Clone, PartialEq)]
pub struct CredChoice {
    pub label: SharedString,
    pub value: Option<Uuid>,
    pub disabled: bool,
}

impl SearchableListItem for CredChoice {
    type Value = Option<Uuid>;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Option<Uuid> {
        &self.value
    }

    fn disabled(&self) -> bool {
        self.disabled
    }
}

/// Credentials options for `protocol`: own credentials first, then the
/// identities; for FTP the ones without a password are disabled and say why.
pub fn credential_choices(identities: &[Identity], protocol: Protocol) -> Vec<CredChoice> {
    let mut choices = vec![CredChoice {
        label: t!("editor.own_credentials").to_string().into(),
        value: None,
        disabled: false,
    }];
    choices.extend(identities.iter().map(|i| {
        let disabled = protocol.password_only() && !credentials::ftp_usable(&i.login);
        let label = if disabled && protocol.is_rdp() {
            t!("rdp.identity_no_password", name = i.name)
        } else if disabled {
            t!("transfer.identity_no_password", name = i.name)
        } else {
            t!("editor.identity_choice", name = i.name)
        };
        CredChoice {
            label: label.to_string().into(),
            value: Some(i.id),
            disabled,
        }
    }));
    choices
}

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

/// Session log choices of a connection and their labels.
/// Shell integration choices of a connection.
pub const SHELL_MODES: [(crate::model::ShellIntegrationMode, &str); 4] = [
    (
        crate::model::ShellIntegrationMode::Default,
        "shell.mode.default",
    ),
    (crate::model::ShellIntegrationMode::Off, "shell.mode.off"),
    (
        crate::model::ShellIntegrationMode::Automatic,
        "shell.mode.automatic",
    ),
    (
        crate::model::ShellIntegrationMode::Manual,
        "shell.mode.manual",
    ),
];

pub const LOG_MODES: [(crate::model::LogMode, &str); 3] = [
    (crate::model::LogMode::Default, "log.mode.default"),
    (crate::model::LogMode::On, "log.mode.on"),
    (crate::model::LogMode::Off, "log.mode.off"),
];

pub const PROTOCOLS: [Protocol; 6] = [
    Protocol::Ssh,
    Protocol::Sftp,
    Protocol::Rdp,
    Protocol::Ftps,
    Protocol::FtpsImplicit,
    Protocol::Ftp,
];

pub fn protocol_key(p: Protocol) -> &'static str {
    match p {
        Protocol::Ssh => "transfer.protocol.ssh",
        Protocol::Sftp => "transfer.protocol.sftp",
        Protocol::Ftps => "transfer.protocol.ftps",
        Protocol::FtpsImplicit => "transfer.protocol.ftps_implicit",
        Protocol::Ftp => "transfer.protocol.ftp",
        Protocol::Rdp => "rdp.protocol",
    }
}

/// Keepalive stepper, same range as the settings' default keepalive.
const KEEPALIVE: super::number::Spec = super::number::Spec::new(0., 3600., 5.);

/// Fixed RDP desktop sizes offered; (0, 0) follows the tab.
pub const RDP_SIZES: [(u16, u16); 7] = [
    (0, 0),
    (1280, 720),
    (1366, 768),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

/// Size choices, with `current` added when it is not a preset (hand-edited).
pub fn rdp_size_choices(current: (u16, u16)) -> Vec<Choice<(u16, u16)>> {
    let mut sizes = RDP_SIZES.to_vec();
    if !sizes.contains(&current) && current.0 > 0 && current.1 > 0 {
        sizes.push(current);
    }
    sizes
        .into_iter()
        .map(|(w, h)| Choice {
            label: if w == 0 {
                t!("rdp.size_fit").to_string().into()
            } else {
                format!("{w} × {h}").into()
            },
            value: (w, h),
        })
        .collect()
}

/// Port after switching from `old` to `new`: a port left at the old
/// protocol's default follows to the new default, a custom one stays.
pub fn port_after_switch(port_text: &str, old: Protocol, new: Protocol) -> Option<u16> {
    (parse_port(port_text) == Some(old.default_port()) || port_text.trim().is_empty())
        .then_some(new.default_port())
}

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
    /// Scroll position of the form (for its scrollbar and edge dividers).
    scroll: gpui::ScrollHandle,
    original: Connection,
    is_new: bool,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    protocol: ChoiceSelect<Protocol>,
    /// Protocol before the last change (for the port default).
    last_protocol: Protocol,
    /// Pinned FTPS certificate; cleared by "Forget".
    tls_pin: Option<String>,
    /// Plain FTP "don't ask again"; cleared by "Ask again".
    skip_plain_warning: bool,
    /// `None`: own credentials.
    credentials: Entity<SelectState<Vec<CredChoice>>>,
    /// The profile's identities (credentials choices, FTP check).
    identities: Vec<Identity>,
    auth: Entity<AuthEditor>,
    folder: ChoiceSelect<Option<Uuid>>,
    color: ChoiceSelect<Option<TagColor>>,
    /// Chosen icon id (`conn_icons`), `None` = default.
    icon: Option<String>,
    note: Entity<InputState>,
    startup_command: Entity<InputState>,
    keepalive: Entity<InputState>,
    /// The connection's own macros.
    macros: Entity<MacroList>,
    /// Saved connection to tunnel through; `None`: direct.
    jump_host: ChoiceSelect<Option<Uuid>>,
    forwards: Entity<ForwardList>,
    /// `ssh -A` for this connection (SSH only).
    forward_agent: bool,
    /// Session log: default, on or off.
    session_log: ChoiceSelect<crate::model::LogMode>,
    /// Shell integration: global default, off, automatic or manual.
    shell_integration: ChoiceSelect<crate::model::ShellIntegrationMode>,
    /// The profile's connections, to check the jump host chain.
    connections: Vec<Connection>,
    /// RDP: domain, desktop size ((0, 0) = follow the tab), colors, clipboard.
    rdp_domain: Entity<InputState>,
    rdp_size: ChoiceSelect<(u16, u16)>,
    rdp_depth: ChoiceSelect<u8>,
    rdp_clipboard: bool,
    errors: Vec<FieldError>,
    /// Move the focus to the first invalid field on the next render.
    focus_error: bool,
    /// Error from the login form, saving the profile or the Credential
    /// Manager, shown at the bottom of the form.
    secret_error: Option<String>,
    /// Identity user names, to prefill the own login when switching away.
    identity_users: Vec<(Uuid, String)>,
    last_identity: Option<Uuid>,
    _credentials_changed: Subscription,
    _protocol_changed: Subscription,
}

impl ConnectionEditor {
    /// A new connection with the defaults from `settings`, in `folder`.
    pub fn new_connection(settings: &Settings, folder: Option<Uuid>) -> Connection {
        Connection {
            port: settings.default_port.max(1),
            credentials: Credentials::Own(Login {
                username: settings.default_user.clone(),
                ..Login::default()
            }),
            keepalive_secs: settings.default_keepalive_secs,
            folder,
            forward_agent: settings.forward_agent_default,
            ..Connection::default()
        }
    }

    /// Opens the editor as a dialog for `conn` ([`Self::new_connection`] or a
    /// copy for a new one, with `is_new`). `profile` supplies the identity
    /// and folder choices. `secrets_of`: the id whose saved secrets belong
    /// to the own credentials of `conn` (its own id when editing, the
    /// original's for a duplicate). `on_save` gets the validated connection;
    /// it must store the profile. `keymap` (the effective one) is what macro
    /// shortcuts are checked against. Needs a `gpui_component::Root` window.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        window: &mut Window,
        cx: &mut App,
        conn: Connection,
        is_new: bool,
        secrets_of: Option<Uuid>,
        profile: &Profile,
        keymap: Keymap,
        on_save: impl Fn(Connection, &mut Window, &mut App) -> anyhow::Result<()> + 'static,
    ) {
        let editor = cx.new(|cx| Self::new(conn, is_new, secrets_of, profile, keymap, window, cx));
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
                .w(dialog_width(window.viewport_size().width))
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
                                    let Some(conn) = save_editor.update(cx, |e, cx| e.save(cx))
                                    else {
                                        return;
                                    };
                                    let saved = on_save(conn.clone(), window, cx);
                                    let done = save_editor.update(cx, |e, cx| {
                                        e.after_profile_saved(conn, saved, window, cx)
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
        secrets_of: Option<Uuid>,
        profile: &Profile,
        keymap: Keymap,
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
        let note = text(conn.note.clone(), window, cx);
        let startup_command = text(conn.startup_command.clone(), window, cx);
        // A stepper like the settings' default keepalive (same range).
        let keepalive = super::number::state(conn.keepalive_secs as f64, KEEPALIVE, window, cx);
        let choices = credential_choices(&profile.identities, conn.protocol);
        let ix = choices
            .iter()
            .position(|c| c.value == conn.identity() && !c.disabled)
            .unwrap_or(0);
        let credentials =
            cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(ix)), window, cx));
        let identity_users: Vec<(Uuid, String)> = profile
            .identities
            .iter()
            .map(|i| (i.id, i.login.username.clone()))
            .collect();
        let _credentials_changed = cx.subscribe_in(
            &credentials,
            window,
            |this, _, _: &SelectEvent<Vec<CredChoice>>, window, cx| {
                let now = this.identity(cx);
                // Identity -> own credentials: start with the identity's user.
                if now.is_none()
                    && let Some(prev) = this.last_identity
                    && let Some((_, user)) = this.identity_users.iter().find(|(id, _)| *id == prev)
                {
                    let user = user.clone();
                    this.auth
                        .update(cx, |a, cx| a.prefill_username(&user, window, cx));
                }
                this.last_identity = now;
                cx.notify();
            },
        );
        let last_identity = conn.identity();
        let (own, stored) = match &conn.credentials {
            Credentials::Own(login) => (login.clone(), secrets_of),
            Credentials::Identity { .. } => (Login::default(), None),
        };
        let owner = conn.id;
        let ftp = conn.protocol.password_only();
        let auth = cx.new(|cx| {
            // The settings are not known here, so network paths stay closed: a
            // key on a share works, only its public half is not shown.
            let mut a = AuthEditor::new(owner, &own, stored, false, window, cx);
            a.set_password_only(ftp, cx);
            a
        });
        let protocol = choice_select(
            PROTOCOLS
                .iter()
                .map(|p| Choice {
                    label: t!(protocol_key(*p)).to_string().into(),
                    value: *p,
                })
                .collect(),
            &conn.protocol,
            window,
            cx,
        );
        let _protocol_changed = cx.subscribe_in(
            &protocol,
            window,
            |this, _, _: &SelectEvent<Vec<Choice<Protocol>>>, window, cx| {
                let now = this.protocol(cx);
                let old = std::mem::replace(&mut this.last_protocol, now);
                let text = this.port.read(cx).value().to_string();
                if let Some(port) = port_after_switch(&text, old, now) {
                    this.port
                        .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                }
                this.auth
                    .update(cx, |a, cx| a.set_password_only(now.password_only(), cx));
                // FTP disables identities without a password; one of those
                // that was picked falls back to own credentials.
                let current = this.identity(cx);
                let choices = credential_choices(&this.identities, now);
                let keep = choices.iter().any(|c| c.value == current && !c.disabled);
                this.credentials.update(cx, |s, cx| {
                    s.set_items(choices, window, cx);
                    s.set_selected_value(&if keep { current } else { None }, window, cx);
                });
                this.last_identity = this.identity(cx);
                cx.notify();
            },
        );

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
        let icon = conn.icon.clone();
        let (last_protocol, tls_pin) = (conn.protocol, conn.tls_pin.clone());
        let skip_plain_warning = conn.skip_plain_warning;
        let no_save: Option<fn(&[crate::model::Macro], &mut Window, &mut App)> = None;
        let macros = cx.new(|_| MacroList::new(conn.macros.clone(), keymap, no_save));
        let mut jumps = vec![Choice {
            label: t!("jump.none").to_string().into(),
            value: None,
        }];
        let jump_label = |c: &Connection| {
            format!(
                "{} ({}:{})",
                super::sidebar::display_name(c),
                c.host.trim(),
                c.port
            )
        };
        jumps.extend(
            profile
                .connections
                .iter()
                // Only SSH connections can carry a hop.
                .filter(|c| c.id != conn.id && c.protocol.is_ssh())
                .map(|c| Choice {
                    label: jump_label(c).into(),
                    value: Some(c.id),
                }),
        );
        // A broken reference (deleted or FTP jump host) stays selected, so
        // its problem shows and saving never drops it silently.
        if let Some(id) = conn.jump_host
            && !jumps.iter().any(|c| c.value == Some(id))
        {
            let label = match profile.connections.iter().find(|c| c.id == id) {
                Some(c) => jump_label(c),
                None => t!("jump.deleted_choice").to_string(),
            };
            jumps.push(Choice {
                label: label.into(),
                value: Some(id),
            });
        }
        let jump_host = choice_select(jumps, &conn.jump_host, window, cx);
        let forwards = cx.new(|cx| ForwardList::new(&conn.forwards, window, cx));
        let forward_agent = conn.forward_agent;
        let session_log = choice_select(
            LOG_MODES
                .iter()
                .map(|(m, key)| Choice {
                    label: t!(*key).to_string().into(),
                    value: *m,
                })
                .collect(),
            &conn.session_log,
            window,
            cx,
        );
        let shell_integration = choice_select(
            SHELL_MODES
                .iter()
                .map(|(m, key)| Choice {
                    label: t!(*key).to_string().into(),
                    value: *m,
                })
                .collect(),
            &conn.shell_integration,
            window,
            cx,
        );

        let rdp_domain = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(conn.rdp.domain.clone())
                .placeholder(t!("rdp.domain_placeholder").to_string())
        });
        let size = (conn.rdp.width, conn.rdp.height);
        let rdp_size = choice_select(rdp_size_choices(size), &size, window, cx);
        let rdp_depth = choice_select(
            RdpOptions::COLOR_DEPTHS
                .iter()
                .map(|d| Choice {
                    label: t!("rdp.depth_bits", bits = d).to_string().into(),
                    value: *d,
                })
                .collect(),
            &(conn.rdp.color_depth() as u8),
            window,
            cx,
        );
        let rdp_clipboard = conn.rdp.clipboard;
        Self {
            scroll: gpui::ScrollHandle::new(),
            original: conn,
            is_new,
            name,
            host,
            port,
            last_protocol,
            tls_pin,
            skip_plain_warning,
            protocol,
            credentials,
            identities: profile.identities.clone(),
            auth,
            folder,
            color,
            icon,
            note,
            startup_command,
            keepalive,
            macros,
            jump_host,
            forwards,
            forward_agent,
            session_log,
            shell_integration,
            connections: profile.connections.clone(),
            rdp_domain,
            rdp_size,
            rdp_depth,
            rdp_clipboard,
            errors: Vec::new(),
            focus_error: false,
            secret_error: None,
            identity_users,
            last_identity,
            _credentials_changed,
            _protocol_changed,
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
        let protocol = self.protocol(cx);
        // Password-only connections (FTP, RDP) have no terminal settings.
        let ftp = protocol.password_only();
        let keepalive = value(&self.keepalive);
        let keepalive_secs = KEEPALIVE
            .parse(&keepalive)
            .map(|v| v as u32)
            .unwrap_or_else(|| {
                // Hidden for FTP: no error the user cannot see.
                if !ftp {
                    errors.push(FieldError::new(
                        Field::Keepalive,
                        "editor.error.keepalive_number",
                    ));
                }
                self.original.keepalive_secs
            });
        let host = value(&self.host).trim().to_string();
        let name = value(&self.name).trim().to_string();
        let conn = Connection {
            name: if name.is_empty() { host.clone() } else { name },
            host,
            port,
            protocol,
            tls_pin: if protocol.uses_tls_pin() {
                self.tls_pin.clone()
            } else {
                None
            },
            skip_plain_warning: protocol.is_plain() && self.skip_plain_warning,
            credentials: match self.identity(cx) {
                // FTP takes identities with a password only.
                Some(id) if !ftp || self.ftp_identity(id) => Credentials::Identity { id },
                // Filled in by `save` from the login form.
                _ => Credentials::Own(Login::default()),
            },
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
            icon: self.icon.clone(),
            note: value(&self.note),
            startup_command: value(&self.startup_command),
            keepalive_secs,
            macros: self.macros.read(cx).macros().to_vec(),
            // SSH and SFTP only; FTP and RDP connections drop it.
            jump_host: if !protocol.can_jump() {
                None
            } else {
                self.jump_host
                    .read(cx)
                    .selected_value()
                    .cloned()
                    .unwrap_or(None)
            },
            // Terminal only: SFTP, FTP and RDP connections drop them.
            forwards: if !protocol.is_ssh() {
                Vec::new()
            } else {
                self.forwards.read(cx).forwards(cx)
            },
            forward_agent: protocol.is_ssh() && self.forward_agent,
            session_log: self
                .session_log
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or_default(),
            shell_integration: if protocol.is_ssh() {
                self.shell_integration
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or_default()
            } else {
                crate::model::ShellIntegrationMode::Default
            },
            rdp: if protocol.is_rdp() {
                let (width, height) = self
                    .rdp_size
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or_default();
                RdpOptions {
                    domain: value(&self.rdp_domain).trim().to_string(),
                    width,
                    height,
                    color_depth: self
                        .rdp_depth
                        .read(cx)
                        .selected_value()
                        .copied()
                        .unwrap_or(32),
                    clipboard: self.rdp_clipboard,
                }
            } else {
                RdpOptions::default()
            },
            ..self.original.clone()
        };
        errors.extend(validate(&conn));
        errors.extend(validate_jump(&conn, &self.connections));
        if conn.forwards.iter().any(|f| f.problem().is_some()) {
            errors.push(FieldError::new(Field::Forwards, "forward.error.invalid"));
        }
        if errors.is_empty() {
            Ok(conn)
        } else {
            Err(errors)
        }
    }

    fn protocol(&self, cx: &App) -> Protocol {
        self.protocol
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default()
    }

    /// Whether identity `id` can log in to FTP.
    fn ftp_identity(&self, id: Uuid) -> bool {
        self.identities
            .iter()
            .any(|i| i.id == id && credentials::ftp_usable(&i.login))
    }

    /// Selected identity; `None` means own credentials.
    fn identity(&self, cx: &App) -> Option<Uuid> {
        self.credentials
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or(None)
    }

    /// Validates the form. Returns the connection to hand to `on_save`.
    /// `None` keeps the dialog open with errors shown.
    fn save(&mut self, cx: &mut Context<Self>) -> Option<Connection> {
        self.secret_error = None;
        self.forwards.update(cx, |f, cx| f.validate(cx));
        let mut conn = match self.collect(cx) {
            Ok(c) => c,
            Err(errors) => {
                self.errors = errors;
                self.focus_error = true;
                cx.notify();
                return None;
            }
        };
        self.errors.clear();
        if let Credentials::Own(_) = conn.credentials {
            match self.auth.read(cx).collect(cx) {
                Ok(login) => conn.credentials = Credentials::Own(login),
                Err(e) => {
                    self.secret_error = Some(e);
                    cx.notify();
                    return None;
                }
            }
        }
        Some(conn)
    }

    /// Runs after `on_save`: on success stores the secrets of own
    /// credentials, or drops them when the connection now uses an identity.
    /// Returns true when the dialog can close.
    fn after_profile_saved(
        &mut self,
        conn: Connection,
        saved: anyhow::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Err(e) = saved {
            self.secret_error = Some(format!("{e:#}"));
            cx.notify();
            return false;
        }
        let result = self.auth.update(cx, |auth, cx| match &conn.credentials {
            Credentials::Own(login) => auth.commit(login, window, cx),
            Credentials::Identity { .. } => auth.forget_stored(),
        });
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

    /// Shows the chosen icon in the tag color; opens the picker.
    fn icon_button(&self, cx: &mut Context<Self>) -> Button {
        let color = self
            .color
            .read(cx)
            .selected_value()
            .cloned()
            .flatten()
            .map_or(cx.theme().muted_foreground, super::tabs::tag_color);
        let label = match self.icon.as_deref().and_then(conn_icons::find) {
            Some(i) => i.label(),
            None => t!("icon_picker.default").to_string(),
        };
        let this = cx.entity().downgrade();
        let current = self.icon.clone();
        Button::new("icon")
            .icon(conn_icons::connection_icon(self.icon.as_deref()).text_color(color))
            .label(label)
            .accessibility_label(t!("icon_picker.choose").to_string())
            .on_click(move |_: &ClickEvent, window, cx| {
                let this = this.clone();
                icon_picker::open(
                    window,
                    cx,
                    icon_picker::Kind::Connection,
                    current.clone(),
                    move |icon, _, cx| {
                        this.update(cx, |e, cx| {
                            e.icon = icon;
                            cx.notify();
                        })
                        .ok();
                    },
                );
            })
    }

    /// What is wrong with the jump host currently picked, live.
    fn jump_problem(&self, cx: &App) -> Option<String> {
        let jump_host = self
            .jump_host
            .read(cx)
            .selected_value()
            .cloned()
            .flatten()?;
        let probe = Connection {
            name: self.name.read(cx).value().to_string(),
            jump_host: Some(jump_host),
            ..self.original.clone()
        };
        jump_chain(&probe, &self.connections)
            .err()
            .map(|e| super::sidebar::jump_problem_text(&e))
    }

    /// The text field of `field`, for focus after a failed save.
    fn field_input(&self, field: Field) -> Option<&Entity<InputState>> {
        match field {
            Field::Host => Some(&self.host),
            Field::Port => Some(&self.port),
            Field::Keepalive => Some(&self.keepalive),
            Field::JumpHost | Field::Forwards => None,
        }
    }

    fn invalid(&self, field: Field) -> bool {
        self.errors.iter().any(|e| e.field == field)
    }

    fn error(&self, field: Field) -> Option<String> {
        self.errors
            .iter()
            .find(|e| e.field == field)
            .map(|e| t!(e.message).to_string())
    }
}

/// Width of the editor dialog: roomy, but inside small windows.
fn dialog_width(viewport: Pixels) -> Pixels {
    (viewport - px(64.)).clamp(px(480.), px(880.))
}

/// Fields side by side while the dialog is wide enough, else below each other.
fn pair(dialog: Pixels, left: impl IntoElement, right: impl IntoElement) -> Div {
    div()
        .grid()
        .grid_cols(if dialog >= px(720.) { 2 } else { 1 })
        .gap_x_4()
        .gap_y_3()
        .child(div().min_w_0().child(left))
        .child(div().min_w_0().child(right))
}

impl Render for ConnectionEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = cx.theme().danger;
        if std::mem::take(&mut self.focus_error)
            && let Some(state) = self
                .errors
                .iter()
                .find_map(|e| self.field_input(e.field))
                .cloned()
        {
            state.update(cx, |s, cx| s.focus(window, cx));
        }
        // Keeps title and buttons on screen in small windows.
        let max_h = (window.viewport_size().height - px(180.)).max(px(160.));
        let width = dialog_width(window.viewport_size().width);
        let err = |text: Option<String>| text.map(|t| div().text_xs().text_color(danger).child(t));
        let input = |id: &'static str, state: &Entity<InputState>, label: String| {
            Input::new(state).id(id).aria_label(label)
        };
        // Red border, kept while focused (no focus ring over it).
        let mark = |field: Field, i: Input| {
            i.when(self.invalid(field), |i| {
                i.border_color(danger).focus_ring(false)
            })
        };
        let l = |key: &str| t!(key).to_string();
        let protocol = self.protocol(cx);
        let ftp = protocol.password_only();
        let sec = sections(protocol);
        let own = match self.identity(cx) {
            None => true,
            Some(id) => ftp && !self.ftp_identity(id),
        };
        let warning = cx.theme().warning;
        let pin = protocol
            .uses_tls_pin()
            .then(|| self.tls_pin.clone())
            .flatten();

        let form = div()
            .v_flex()
            .gap_3()
            .child(pair(
                width,
                field()
                    .label(l("editor.name"))
                    .child(input("name", &self.name, l("editor.name"))),
                field()
                    .label(l("transfer.protocol.label"))
                    .description(l(match protocol {
                        Protocol::Ssh => "transfer.protocol.hint_ssh",
                        Protocol::Sftp => "transfer.protocol.hint_sftp",
                        Protocol::Ftp | Protocol::Ftps | Protocol::FtpsImplicit => {
                            "transfer.protocol.hint_ftp"
                        }
                        Protocol::Rdp => "transfer.protocol.hint_rdp",
                    }))
                    .child(
                        Select::new(&self.protocol)
                            .id("protocol")
                            .accessibility_label(l("transfer.protocol.label")),
                    ),
            ))
            .when(protocol.is_plain(), |form| {
                form.child(
                    div()
                        .id("plain-ftp-warning")
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(warning)
                        .child(
                            gpui_component::Icon::new(gpui_component::IconName::TriangleAlert)
                                .flex_none()
                                .text_color(warning),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .child(l("transfer.plain_warning")),
                        ),
                )
            })
            .child(pair(
                width,
                // Host takes the room, the port only what it needs.
                div()
                    .h_flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(
                            field()
                                .label(l("editor.host"))
                                .required(true)
                                .child(mark(
                                    Field::Host,
                                    input("host", &self.host, l("editor.host")),
                                ))
                                .children(err(self.error(Field::Host))),
                        ),
                    )
                    .child(
                        div().flex_none().w(px(100.)).child(
                            field()
                                .label(l("editor.port"))
                                .child(mark(
                                    Field::Port,
                                    input("port", &self.port, l("editor.port")),
                                ))
                                .children(err(self.error(Field::Port))),
                        ),
                    ),
                field()
                    .label(l("editor.credentials"))
                    // One hint for password-only protocols: which identities
                    // work and where the password goes.
                    .description(if protocol.is_rdp() {
                        l("rdp.credentials_hint")
                    } else if ftp {
                        l("transfer.credentials_hint")
                    } else {
                        l("editor.credentials_hint")
                    })
                    .child(
                        Select::new(&self.credentials)
                            .id("credentials")
                            .accessibility_label(l("editor.credentials")),
                    ),
            ))
            .when(own, |form| {
                form.child(
                    div()
                        .pl_3()
                        .border_l_2()
                        .border_color(cx.theme().border)
                        .child(self.auth.clone()),
                )
            })
            .when(protocol.is_plain() && self.skip_plain_warning, |form| {
                form.child(
                    field()
                        .label(l("transfer.plain_skip_label"))
                        .description(l("transfer.plain_skip_hint"))
                        .child(
                            Button::new("ask-plain-again")
                                .label(l("transfer.plain_skip_reset"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.skip_plain_warning = false;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(pin, |form, pin| {
                form.child(
                    field()
                        .label(l("transfer.tls_pin_label"))
                        .description(l("transfer.tls_pin_hint"))
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .font_family("Cascadia Mono")
                                        .child(pin),
                                )
                                .child(
                                    Button::new("forget-pin")
                                        .label(l("transfer.tls_pin_forget"))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.tls_pin = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            .when(protocol.is_rdp(), |form| {
                form.child(
                    field()
                        .label(l("rdp.domain"))
                        .description(l("rdp.domain_hint"))
                        .child(input("rdp-domain", &self.rdp_domain, l("rdp.domain"))),
                )
                // Same 3-column grid as folder / color / icon below.
                .child(
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap_3()
                        .child(
                            div().min_w_0().child(
                                field().label(l("rdp.size")).child(
                                    Select::new(&self.rdp_size)
                                        .id("rdp-size")
                                        .accessibility_label(l("rdp.size")),
                                ),
                            ),
                        )
                        .child(
                            div().min_w_0().child(
                                field().label(l("rdp.depth")).child(
                                    Select::new(&self.rdp_depth)
                                        .id("rdp-depth")
                                        .accessibility_label(l("rdp.depth")),
                                ),
                            ),
                        ),
                )
                .child(
                    field().label(l("rdp.clipboard")).child(
                        Checkbox::new("rdp-clipboard")
                            .label(l("rdp.clipboard_switch"))
                            .checked(self.rdp_clipboard)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.rdp_clipboard = *on;
                                cx.notify();
                            })),
                    ),
                )
            })
            .child(
                div()
                    .grid()
                    .grid_cols(3)
                    .gap_3()
                    .child(
                        div().min_w_0().child(
                            field().label(l("editor.folder")).child(
                                Select::new(&self.folder)
                                    .id("folder")
                                    .accessibility_label(l("editor.folder")),
                            ),
                        ),
                    )
                    .child(
                        div().min_w_0().child(
                            field().label(l("editor.color.label")).child(
                                Select::new(&self.color)
                                    .id("color")
                                    .accessibility_label(l("editor.color.label")),
                            ),
                        ),
                    )
                    .child(
                        div().min_w_0().child(
                            field()
                                .label(l("editor.icon"))
                                .child(self.icon_button(cx).w_full().justify_start()),
                        ),
                    ),
            )
            // SSH login settings: jump host (SSH, SFTP).
            .when(sec.jump, |form| {
                form.child(
                    field()
                        .label(l("jump.label"))
                        .description(l("jump.hint"))
                        .child(
                            Select::new(&self.jump_host)
                                .id("jump-host")
                                .accessibility_label(l("jump.label")),
                        )
                        .children(err(self
                            .jump_problem(cx)
                            .or_else(|| self.error(Field::JumpHost)))),
                )
            })
            // Terminal-only settings: forwards, agent, startup command.
            .when(sec.terminal, |form| {
                form.child(
                    field()
                        .label(l("forward.section"))
                        .description(l("forward.section_hint"))
                        .child(self.forwards.clone())
                        .children(err(self.error(Field::Forwards))),
                )
                .child(
                    field()
                        .label(l("agent_forward.label"))
                        .description(l("agent_forward.hint"))
                        .child(
                            Checkbox::new("forward-agent")
                                .label(l("agent_forward.switch"))
                                .checked(self.forward_agent)
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.forward_agent = *on;
                                    cx.notify();
                                })),
                        ),
                )
                .when(self.forward_agent, |form| {
                    form.child(
                        div()
                            .id("forward-agent-warning")
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(warning)
                            .child(
                                gpui_component::Icon::new(gpui_component::IconName::TriangleAlert)
                                    .flex_none()
                                    .text_color(warning),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .child(l("agent_forward.warning")),
                            ),
                    )
                })
                .child(field().label(l("editor.startup_command")).child(input(
                    "startup",
                    &self.startup_command,
                    l("editor.startup_command"),
                )))
            })
            .when(sec.keepalive, |form| {
                form.child(
                    field()
                        .label(l("editor.keepalive"))
                        .description(l("editor.keepalive_hint"))
                        .child(
                            gpui_component::input::NumberInput::new(&self.keepalive)
                                .w(px(140.))
                                .when(self.invalid(Field::Keepalive), |i| i.border_color(danger))
                                .accessibility_label(l("editor.keepalive")),
                        )
                        .children(err(self.error(Field::Keepalive))),
                )
            })
            .when(sec.terminal, |form| {
                form.child(pair(
                    width,
                    field()
                        .label(l("log.editor_label"))
                        .description(l("log.editor_hint"))
                        .child(
                            Select::new(&self.session_log)
                                .id("session-log")
                                .accessibility_label(l("log.editor_label")),
                        ),
                    field()
                        .label(l("shell.editor_label"))
                        .description(l("shell.editor_hint"))
                        .child(
                            Select::new(&self.shell_integration)
                                .id("shell-integration")
                                .accessibility_label(l("shell.editor_label")),
                        ),
                ))
            })
            .child(field().label(l("editor.note")).child(input(
                "note",
                &self.note,
                l("editor.note"),
            )))
            .when(sec.terminal, |form| {
                form.child(
                    field()
                        .label(l("macros.section"))
                        .description(l("macros.connection_hint"))
                        .child(self.macros.clone()),
                )
            })
            .children(err(self.secret_error.clone()));
        super::dialogs::scroll_body("editor-scroll", &self.scroll, max_h, form, cx)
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
    fn dialog_fits_the_window() {
        assert_eq!(dialog_width(px(1440.)), px(880.));
        // Smallest Rift window: inside it, with a margin.
        assert_eq!(dialog_width(px(640.)), px(576.));
    }

    #[test]
    fn sections_per_protocol() {
        let ssh = sections(Protocol::Ssh);
        assert!(ssh.jump && ssh.keepalive && ssh.terminal);
        let sftp = sections(Protocol::Sftp);
        assert!(sftp.jump && sftp.keepalive && !sftp.terminal);
        for p in [
            Protocol::Ftp,
            Protocol::Ftps,
            Protocol::FtpsImplicit,
            Protocol::Rdp,
        ] {
            let s = sections(p);
            assert!(!s.jump && !s.keepalive && !s.terminal, "{p:?}");
        }
        // SFTP takes keys and agent identities like SSH.
        let ids = vec![Identity {
            name: "key".into(),
            login: Login {
                auth: crate::model::Auth::Agent,
                ..Login::default()
            },
            ..Identity::default()
        }];
        assert!(!credential_choices(&ids, Protocol::Sftp)[1].disabled);
        assert!(credential_choices(&ids, Protocol::Ftp)[1].disabled);
        assert_eq!(
            port_after_switch("22", Protocol::Ssh, Protocol::Sftp),
            Some(22)
        );
        assert_eq!(
            port_after_switch("22", Protocol::Sftp, Protocol::Ftp),
            Some(21)
        );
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
    fn jump_host_cycle_is_a_field_error() {
        let mut a = conn("a", 22);
        let mut b = conn("b", 22);
        b.jump_host = Some(a.id);
        let conns = vec![a.clone(), b.clone()];
        // Editing `a` to jump through `b`, which jumps through `a`.
        a.jump_host = Some(b.id);
        let e = validate_jump(&a, &conns).unwrap();
        assert_eq!(e.field, Field::JumpHost);
        assert_eq!(e.message, "jump.error.cycle");
        a.jump_host = None;
        assert!(validate_jump(&a, &conns).is_none());
        a.jump_host = Some(Uuid::new_v4());
        assert_eq!(
            validate_jump(&a, &conns).unwrap().message,
            "jump.error.missing"
        );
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
    fn port_follows_protocol_default_only() {
        use Protocol::*;
        assert_eq!(port_after_switch("22", Ssh, Ftp), Some(21));
        assert_eq!(port_after_switch("21", Ftps, FtpsImplicit), Some(990));
        assert_eq!(port_after_switch("990", FtpsImplicit, Ssh), Some(22));
        assert_eq!(port_after_switch("", Ssh, Ftps), Some(21));
        // A custom port stays.
        assert_eq!(port_after_switch("2222", Ssh, Ftp), None);
        assert_eq!(port_after_switch("2121", Ftp, Ftps), None);
    }

    #[test]
    fn ftp_disables_identities_without_password() {
        use crate::model::{Auth, KeySource};
        let ident = |name: &str, auth: Auth| Identity {
            name: name.into(),
            login: Login {
                username: "u".into(),
                auth,
                public_key: None,
            },
            ..Identity::default()
        };
        let ids = [
            ident("pw", Auth::Password { save: false }),
            ident(
                "key",
                Auth::Key {
                    source: KeySource::Imported,
                    save_passphrase: false,
                },
            ),
            ident("agent", Auth::Agent),
        ];
        let ssh = credential_choices(&ids, Protocol::Ssh);
        assert_eq!(ssh.len(), 4);
        assert!(ssh.iter().all(|c| !c.disabled));
        for p in [Protocol::Ftps, Protocol::FtpsImplicit, Protocol::Ftp] {
            let ftp = credential_choices(&ids, p);
            let disabled: Vec<bool> = ftp.iter().map(|c| c.disabled).collect();
            assert_eq!(disabled, [false, false, true, true], "{p:?}");
            // The reason is in the label, translated.
            assert!(!ftp[2].label.contains("transfer."), "{}", ftp[2].label);
            assert_ne!(ftp[2].label, ssh[2].label);
        }
    }

    #[test]
    fn rdp_sizes_keep_a_hand_edited_value() {
        let presets = rdp_size_choices((0, 0));
        assert_eq!(presets.len(), RDP_SIZES.len());
        assert_eq!(presets[0].value, (0, 0));
        assert!(!presets[0].label.contains("rdp."), "{}", presets[0].label);
        let odd = rdp_size_choices((1000, 700));
        assert_eq!(odd.last().unwrap().value, (1000, 700));
        assert_eq!(rdp_size_choices((1920, 1080)).len(), RDP_SIZES.len());
    }

    #[test]
    fn rdp_disables_identities_without_password_with_its_own_reason() {
        use crate::model::Auth;
        let ids = [Identity {
            name: "agent".into(),
            login: Login {
                username: "u".into(),
                auth: Auth::Agent,
                public_key: None,
            },
            ..Identity::default()
        }];
        let rdp = credential_choices(&ids, Protocol::Rdp);
        assert!(rdp[1].disabled);
        assert_ne!(
            rdp[1].label,
            credential_choices(&ids, Protocol::Ftp)[1].label
        );
    }

    #[test]
    fn protocol_labels_exist_in_locales() {
        for p in PROTOCOLS {
            for locale in ["en", "de"] {
                let key = protocol_key(p);
                assert_ne!(t!(key, locale = locale), key, "{key} missing in {locale}");
            }
        }
    }

    #[test]
    fn error_messages_exist_in_locales() {
        for key in [
            "editor.error.host_required",
            "editor.error.host_spaces",
            "editor.error.port_range",
            "editor.error.keepalive_number",
            "jump.error.cycle",
            "jump.error.missing",
            "jump.error.too_long",
            "jump.error.not_ssh",
            "forward.error.invalid",
            "forward.error.bind_port",
            "forward.error.bind_address",
            "forward.error.public",
            "forward.error.host",
            "forward.error.port",
        ] {
            for locale in ["en", "de"] {
                let text = t!(key, locale = locale);
                assert_ne!(text, key, "{key} missing in {locale}");
            }
        }
    }
}
