//! Connection editor: one dialog for creating and editing a connection.
//!
//! Entry point: [`ConnectionEditor::open`]. What happens on Save: `save` reads
//! the form ([`ConnectionEditor::collect`]), checks it ([`validate`],
//! [`validate_jump`]) and shows problems next to their fields; `on_save` stores
//! the result; `after_profile_saved` takes care of the secrets.
//!
//! Which fields show depends on the protocol ([`sections`]). Values of hidden
//! fields stay in the form, so switching the protocol back and forth loses
//! nothing. `collect` resets the certificate pin, the cleartext opt-out, the
//! jump host, the forwards, agent forwarding, the shell integration and the RDP
//! options if the saved protocol cannot use them. The startup command, macros,
//! session log and keepalive are saved as they are.
//!
//! The editor never persists the profile itself; it hands the finished
//! `Connection` to `on_save`. Only after `on_save` succeeds do the secrets of
//! its own credentials go to `secrets` (Credential Manager, see `auth_editor`),
//! so a failed profile save never orphans a secret.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, ClickEvent, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Pixels, Render, SharedString, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::form::{Field as FormField, field};
use gpui_component::input::{Input, InputState, NumberInput};
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{Select, SelectEvent, SelectState};
use gpui_component::{
    ActiveTheme as _, FocusableExt as _, Icon, IconName, IndexPath, StyledExt as _, WindowExt as _,
};
use rust_i18n::t;
use uuid::Uuid;

use super::auth_editor::AuthEditor;
use super::forward_list::ForwardList;
use super::macros::{Keymap, MacroList};
use super::{conn_icons, icon_picker};
use crate::credentials;
use crate::model::{
    Connection, Credentials, Identity, JumpError, LogMode, Login, Macro, Profile, Protocol,
    RdpOptions, Settings, ShellIntegrationMode, TagColor, jump_chain,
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

/// The optional parts protocol `p` has a use for.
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

/// State of a dropdown over [`Choice`]s.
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

/// Options from (value, `t!()` key of the label) pairs.
fn keyed_choices<V>(options: impl IntoIterator<Item = (V, &'static str)>) -> Vec<Choice<V>> {
    options
        .into_iter()
        .map(|(value, key)| Choice {
            label: t!(key).to_string().into(),
            value,
        })
        .collect()
}

/// The chosen value of a select.
fn picked<V: Clone + PartialEq + 'static>(select: &ChoiceSelect<V>, cx: &App) -> Option<V> {
    select.read(cx).selected_value().cloned()
}

/// Tag colors in the order the color menus list them.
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

/// Shell integration choices of a connection and their labels.
pub const SHELL_MODES: [(ShellIntegrationMode, &str); 4] = [
    (ShellIntegrationMode::Default, "shell.mode.default"),
    (ShellIntegrationMode::Off, "shell.mode.off"),
    (ShellIntegrationMode::Automatic, "shell.mode.automatic"),
    (ShellIntegrationMode::Manual, "shell.mode.manual"),
];

/// Session log choices of a connection and their labels.
pub const LOG_MODES: [(LogMode, &str); 3] = [
    (LogMode::Default, "log.mode.default"),
    (LogMode::On, "log.mode.on"),
    (LogMode::Off, "log.mode.off"),
];

/// Protocols in the order of the dropdown: plain FTP, the least secure, last.
pub const PROTOCOLS: [Protocol; 6] = [
    Protocol::Ssh,
    Protocol::Sftp,
    Protocol::Rdp,
    Protocol::Ftps,
    Protocol::FtpsImplicit,
    Protocol::Ftp,
];

/// `t!()` key of a protocol's name.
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

/// Jump host options for `conn`: none, then the profile's other SSH
/// connections (only these can carry a hop).
fn jump_choices(conn: &Connection, connections: &[Connection]) -> Vec<Choice<Option<Uuid>>> {
    let label = |c: &Connection| {
        let name = super::sidebar::display_name(c);
        format!("{name} ({}:{})", c.host.trim(), c.port)
    };
    let mut choices = keyed_choices([(None, "jump.none")]);
    choices.extend(
        connections
            .iter()
            .filter(|c| c.id != conn.id && c.protocol.is_ssh())
            .map(|c| Choice {
                label: label(c).into(),
                value: Some(c.id),
            }),
    );
    // A broken reference (deleted or FTP jump host) stays selected, so
    // its problem shows and saving never drops it silently.
    if conn.jump_host.is_some() && !choices.iter().any(|c| c.value == conn.jump_host) {
        let label = match connections.iter().find(|c| Some(c.id) == conn.jump_host) {
            Some(c) => label(c),
            None => t!("jump.deleted_choice").to_string(),
        };
        choices.push(Choice {
            label: label.into(),
            value: conn.jump_host,
        });
    }
    choices
}

/// Port after switching from `old` to `new`: a port left at the old
/// protocol's default follows to the new default, a custom one stays.
pub fn port_after_switch(port_text: &str, old: Protocol, new: Protocol) -> Option<u16> {
    (parse_port(port_text) == Some(old.default_port()) || port_text.trim().is_empty())
        .then_some(new.default_port())
}

/// `t!()` key of a tag color's name.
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

/// The form of the dialog. Text fields and dropdowns keep their own state; the
/// rest of the fields hold what buttons and checkboxes change.
pub struct ConnectionEditor {
    /// Scroll position of the form (for its scrollbar and edge dividers).
    scroll: gpui::ScrollHandle,
    /// The connection as last saved. Keeps the id and everything the form has
    /// no field for.
    original: Connection,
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
    /// The profile's identities (credentials choices, FTP check, user names).
    identities: Vec<Identity>,
    /// Login form of the own credentials, hidden while an identity is used.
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
    session_log: ChoiceSelect<LogMode>,
    /// Shell integration: global default, off, automatic or manual.
    shell_integration: ChoiceSelect<ShellIntegrationMode>,
    /// The profile's connections, to check the jump host chain.
    connections: Vec<Connection>,
    /// RDP: domain, desktop size ((0, 0) = follow the tab), colors, clipboard.
    rdp_domain: Entity<InputState>,
    rdp_size: ChoiceSelect<(u16, u16)>,
    rdp_depth: ChoiceSelect<u8>,
    rdp_clipboard: bool,
    /// What the last Save found wrong.
    errors: Vec<FieldError>,
    /// Move the focus to the first invalid field on the next render.
    focus_error: bool,
    /// Error from the login form, saving the profile or the Credential
    /// Manager, shown at the bottom of the form.
    secret_error: Option<String>,
    /// Identity before the last change, whose user name an own login starts
    /// with.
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
        let editor = cx.new(|cx| Self::new(conn, secrets_of, profile, keymap, window, cx));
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
            // This closure runs again on every render of the dialog.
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
                                    Self::submit(&save_editor, &on_save, window, cx)
                                }),
                        ),
                )
        });
    }

    /// The Save button: checks the form, saves the connection, then its
    /// secrets, and closes the dialog if all of that worked.
    fn submit(editor: &Entity<Self>, on_save: &OnSave, window: &mut Window, cx: &mut App) {
        let Some(conn) = editor.update(cx, |e, cx| e.save(cx)) else {
            return;
        };
        let saved = on_save(conn.clone(), window, cx);
        let done = editor.update(cx, |e, cx| e.after_profile_saved(conn, saved, window, cx));
        if done {
            window.close_dialog(cx);
        }
    }

    /// The form filled with `conn`; the parameters are those of [`Self::open`].
    pub fn new(
        conn: Connection,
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

        let credentials = {
            let choices = credential_choices(&profile.identities, conn.protocol);
            let ix = choices
                .iter()
                .position(|c| c.value == conn.identity() && !c.disabled)
                .unwrap_or(0);
            cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(ix)), window, cx))
        };
        let _credentials_changed = cx.subscribe_in(
            &credentials,
            window,
            |this, _, _: &SelectEvent<Vec<CredChoice>>, window, cx| {
                this.credentials_changed(window, cx)
            },
        );
        let auth = {
            let (own, stored) = match &conn.credentials {
                Credentials::Own(login) => (login.clone(), secrets_of),
                Credentials::Identity { .. } => (Login::default(), None),
            };
            let (owner, password_only) = (conn.id, conn.protocol.password_only());
            cx.new(|cx| {
                // The settings are not known here, so network paths stay closed: a
                // key on a share works, only its public half is not shown.
                let mut a = AuthEditor::new(owner, &own, stored, false, window, cx);
                a.set_password_only(password_only, cx);
                a
            })
        };
        let protocol = choice_select(
            keyed_choices(PROTOCOLS.map(|p| (p, protocol_key(p)))),
            &conn.protocol,
            window,
            cx,
        );
        let _protocol_changed = cx.subscribe_in(
            &protocol,
            window,
            |this, _, _: &SelectEvent<Vec<Choice<Protocol>>>, window, cx| {
                this.protocol_changed(window, cx)
            },
        );

        let mut folders = keyed_choices([(None, "editor.folder_none")]);
        folders.extend(profile.folders.iter().map(|f| Choice {
            label: f.name.clone().into(),
            value: Some(f.id),
        }));
        let folder = choice_select(folders, &conn.folder, window, cx);
        let mut colors = keyed_choices([(None, "editor.color.none")]);
        colors.extend(keyed_choices(TAG_COLORS.map(|c| (Some(c), color_key(c)))));
        let color = choice_select(colors, &conn.color, window, cx);

        // The macros are saved with the connection, not on their own.
        let no_save: Option<fn(&[Macro], &mut Window, &mut App)> = None;
        let macros = cx.new(|_| MacroList::new(conn.macros.clone(), keymap, no_save));
        let jumps = jump_choices(&conn, &profile.connections);
        let jump_host = choice_select(jumps, &conn.jump_host, window, cx);
        let forwards = cx.new(|cx| ForwardList::new(&conn.forwards, window, cx));
        let session_log = choice_select(keyed_choices(LOG_MODES), &conn.session_log, window, cx);
        let shell_integration = choice_select(
            keyed_choices(SHELL_MODES),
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
        Self {
            scroll: gpui::ScrollHandle::new(),
            name,
            host,
            port,
            last_protocol: conn.protocol,
            tls_pin: conn.tls_pin.clone(),
            skip_plain_warning: conn.skip_plain_warning,
            protocol,
            credentials,
            identities: profile.identities.clone(),
            auth,
            folder,
            color,
            icon: conn.icon.clone(),
            note,
            startup_command,
            keepalive,
            macros,
            jump_host,
            forwards,
            forward_agent: conn.forward_agent,
            session_log,
            shell_integration,
            connections: profile.connections.clone(),
            rdp_domain,
            rdp_size,
            rdp_depth,
            rdp_clipboard: conn.rdp.clipboard,
            errors: Vec::new(),
            focus_error: false,
            secret_error: None,
            last_identity: conn.identity(),
            original: conn,
            _credentials_changed,
            _protocol_changed,
        }
    }

    /// Another entry was picked under "Credentials".
    fn credentials_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.identity(cx);
        // Identity -> own credentials: start with the identity's user.
        if now.is_none()
            && let Some(prev) = self.last_identity
            && let Some(identity) = self.identities.iter().find(|i| i.id == prev)
        {
            let user = &identity.login.username;
            self.auth
                .update(cx, |a, cx| a.prefill_username(user, window, cx));
        }
        self.last_identity = now;
        cx.notify();
    }

    /// Another protocol was picked: default port, login form and the usable
    /// identities follow.
    fn protocol_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.protocol(cx);
        let old = std::mem::replace(&mut self.last_protocol, now);
        if let Some(port) = port_after_switch(&text_of(&self.port, cx), old, now) {
            self.port
                .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
        }
        self.auth
            .update(cx, |a, cx| a.set_password_only(now.password_only(), cx));
        // FTP disables identities without a password; one of those
        // that was picked falls back to own credentials.
        let current = self.identity(cx);
        let choices = credential_choices(&self.identities, now);
        let keep = choices.iter().any(|c| c.value == current && !c.disabled);
        self.credentials.update(cx, |s, cx| {
            s.set_items(choices, window, cx);
            s.set_selected_value(&if keep { current } else { None }, window, cx);
        });
        self.last_identity = self.identity(cx);
        cx.notify();
    }

    /// The connection as currently entered, or the field errors.
    pub fn collect(&self, cx: &App) -> Result<Connection, Vec<FieldError>> {
        let mut errors = Vec::new();
        let port = parse_port(&text_of(&self.port, cx)).unwrap_or_else(|| {
            errors.push(FieldError::new(Field::Port, "editor.error.port_range"));
            self.original.port.max(1)
        });
        let protocol = self.protocol(cx);
        let terminal = sections(protocol).terminal;
        // FTP and RDP log in with a password only.
        let password_only = protocol.password_only();
        let keepalive_secs = KEEPALIVE
            .parse(&text_of(&self.keepalive, cx))
            .map(|v| v as u32)
            .unwrap_or_else(|| {
                // Hidden for these: no error the user cannot see.
                if !password_only {
                    errors.push(FieldError::new(
                        Field::Keepalive,
                        "editor.error.keepalive_number",
                    ));
                }
                self.original.keepalive_secs
            });
        let host = text_of(&self.host, cx).trim().to_string();
        let name = text_of(&self.name, cx).trim().to_string();
        let conn = Connection {
            name: if name.is_empty() { host.clone() } else { name },
            host,
            port,
            protocol,
            tls_pin: self.tls_pin.clone().filter(|_| protocol.uses_tls_pin()),
            skip_plain_warning: protocol.is_plain() && self.skip_plain_warning,
            credentials: match self.identity(cx) {
                Some(id) if !password_only || self.ftp_identity(id) => Credentials::Identity { id },
                // Filled in by `save` from the login form.
                _ => Credentials::Own(Login::default()),
            },
            folder: picked(&self.folder, cx).flatten(),
            color: picked(&self.color, cx).flatten(),
            icon: self.icon.clone(),
            note: text_of(&self.note, cx),
            startup_command: text_of(&self.startup_command, cx),
            keepalive_secs,
            macros: self.macros.read(cx).macros().to_vec(),
            // SSH and SFTP only; FTP and RDP connections drop it.
            jump_host: picked(&self.jump_host, cx)
                .flatten()
                .filter(|_| protocol.can_jump()),
            // Terminal only: SFTP, FTP and RDP connections drop them.
            forwards: if terminal {
                self.forwards.read(cx).forwards(cx)
            } else {
                Vec::new()
            },
            forward_agent: terminal && self.forward_agent,
            session_log: picked(&self.session_log, cx).unwrap_or_default(),
            shell_integration: if terminal {
                picked(&self.shell_integration, cx).unwrap_or_default()
            } else {
                ShellIntegrationMode::Default
            },
            rdp: if protocol.is_rdp() {
                self.rdp_options(cx)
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

    /// The RDP fields as they are saved.
    fn rdp_options(&self, cx: &App) -> RdpOptions {
        let (width, height) = picked(&self.rdp_size, cx).unwrap_or_default();
        RdpOptions {
            domain: text_of(&self.rdp_domain, cx).trim().to_string(),
            width,
            height,
            color_depth: picked(&self.rdp_depth, cx).unwrap_or(RdpOptions::DEFAULT_DEPTH),
            clipboard: self.rdp_clipboard,
        }
    }

    /// The protocol picked at the moment.
    fn protocol(&self, cx: &App) -> Protocol {
        picked(&self.protocol, cx).unwrap_or_default()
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
            .flatten()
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
        let color = picked(&self.color, cx)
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
        let jump_host = picked(&self.jump_host, cx).flatten()?;
        let probe = Connection {
            name: text_of(&self.name, cx),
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

    /// Whether the last Save complained about `field`.
    fn invalid(&self, field: Field) -> bool {
        self.errors.iter().any(|e| e.field == field)
    }

    /// The message shown below `field`.
    fn error(&self, field: Field) -> Option<String> {
        self.errors
            .iter()
            .find(|e| e.field == field)
            .map(|e| t!(e.message).to_string())
    }
}

/// The sections of the form. Those that consist of several fields take the form
/// and return it with the fields added.
impl ConnectionEditor {
    /// Puts the cursor into the first invalid text field.
    fn focus_first_error(&self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.errors.iter().find_map(|e| self.field_input(e.field));
        if let Some(input) = input {
            input.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// The text field of `field` with a red border while it is invalid, kept
    /// while focused (no focus ring over it).
    fn checked_input(
        &self,
        field: Field,
        id: &'static str,
        state: &Entity<InputState>,
        label: &str,
        cx: &App,
    ) -> Input {
        text_input(id, state, label).when(self.invalid(field), |i| {
            i.border_color(cx.theme().danger).focus_ring(false)
        })
    }

    /// Protocol dropdown with a line about the picked one.
    fn protocol_field(&self, protocol: Protocol) -> FormField {
        let hint = match protocol {
            Protocol::Ssh => "transfer.protocol.hint_ssh",
            Protocol::Sftp => "transfer.protocol.hint_sftp",
            Protocol::Ftp | Protocol::Ftps | Protocol::FtpsImplicit => "transfer.protocol.hint_ftp",
            Protocol::Rdp => "transfer.protocol.hint_rdp",
        };
        select_field("protocol", &self.protocol, "transfer.protocol.label").description(tr(hint))
    }

    /// Host takes the room, the port only what it needs.
    fn host_and_port(&self, cx: &App) -> Div {
        let host = self.checked_input(Field::Host, "host", &self.host, "editor.host", cx);
        let port = self.checked_input(Field::Port, "port", &self.port, "editor.port", cx);
        div()
            .h_flex()
            .items_start()
            .gap_3()
            .child(
                div().flex_1().min_w_0().child(
                    field()
                        .label(tr("editor.host"))
                        .required(true)
                        .child(host)
                        .children(error_line(self.error(Field::Host), cx)),
                ),
            )
            .child(
                div().flex_none().w(px(PORT_W)).child(
                    field()
                        .label(tr("editor.port"))
                        .child(port)
                        .children(error_line(self.error(Field::Port), cx)),
                ),
            )
    }

    /// Dropdown "own credentials or an identity".
    fn credentials_field(&self, protocol: Protocol) -> FormField {
        // One hint for password-only protocols: which identities
        // work and where the password goes.
        let hint = if protocol.is_rdp() {
            "rdp.credentials_hint"
        } else if protocol.password_only() {
            "transfer.credentials_hint"
        } else {
            "editor.credentials_hint"
        };
        select_field("credentials", &self.credentials, "editor.credentials").description(tr(hint))
    }

    /// Takes back "don't ask again" of the cleartext warning.
    fn plain_skip_field(&self, cx: &mut Context<Self>) -> FormField {
        field()
            .label(tr("transfer.plain_skip_label"))
            .description(tr("transfer.plain_skip_hint"))
            .child(
                Button::new("ask-plain-again")
                    .label(tr("transfer.plain_skip_reset"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.skip_plain_warning = false;
                        cx.notify();
                    })),
            )
    }

    /// The trusted certificate and "Forget".
    fn tls_pin_field(&self, pin: String, cx: &mut Context<Self>) -> FormField {
        field()
            .label(tr("transfer.tls_pin_label"))
            .description(tr("transfer.tls_pin_hint"))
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
                            .label(tr("transfer.tls_pin_forget"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.tls_pin = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    /// Domain, desktop size, color depth and shared clipboard.
    fn rdp_fields(&self, form: Div, cx: &mut Context<Self>) -> Div {
        form.child(
            field()
                .label(tr("rdp.domain"))
                .description(tr("rdp.domain_hint"))
                .child(text_input("rdp-domain", &self.rdp_domain, "rdp.domain")),
        )
        // Two of three columns, to line up with folder / color / icon below.
        .child(
            three_columns()
                .child(column(select_field("rdp-size", &self.rdp_size, "rdp.size")))
                .child(column(select_field(
                    "rdp-depth",
                    &self.rdp_depth,
                    "rdp.depth",
                ))),
        )
        .child(
            field().label(tr("rdp.clipboard")).child(
                Checkbox::new("rdp-clipboard")
                    .label(tr("rdp.clipboard_switch"))
                    .checked(self.rdp_clipboard)
                    .on_click(cx.listener(|this, on: &bool, _, cx| {
                        this.rdp_clipboard = *on;
                        cx.notify();
                    })),
            ),
        )
    }

    /// How the sidebar shows the connection: folder, color and icon.
    fn sidebar_row(&self, cx: &mut Context<Self>) -> Div {
        three_columns()
            .child(column(select_field(
                "folder",
                &self.folder,
                "editor.folder",
            )))
            .child(column(select_field(
                "color",
                &self.color,
                "editor.color.label",
            )))
            .child(column(
                field()
                    .label(tr("editor.icon"))
                    .child(self.icon_button(cx).w_full().justify_start()),
            ))
    }

    /// Jump host dropdown. A broken chain is reported as soon as it is picked, not
    /// only on Save.
    fn jump_field(&self, cx: &App) -> FormField {
        let problem = self
            .jump_problem(cx)
            .or_else(|| self.error(Field::JumpHost));
        select_field("jump-host", &self.jump_host, "jump.label")
            .description(tr("jump.hint"))
            .children(error_line(problem, cx))
    }

    /// Port forwards, agent forwarding and the startup command.
    fn terminal_fields(&self, form: Div, cx: &mut Context<Self>) -> Div {
        form.child(
            field()
                .label(tr("forward.section"))
                .description(tr("forward.section_hint"))
                .child(self.forwards.clone())
                .children(error_line(self.error(Field::Forwards), cx)),
        )
        .child(
            field()
                .label(tr("agent_forward.label"))
                .description(tr("agent_forward.hint"))
                .child(
                    Checkbox::new("forward-agent")
                        .label(tr("agent_forward.switch"))
                        .checked(self.forward_agent)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            this.forward_agent = *on;
                            cx.notify();
                        })),
                ),
        )
        .when(self.forward_agent, |form| {
            form.child(warning_box(
                "forward-agent-warning",
                "agent_forward.warning",
                cx,
            ))
        })
        .child(
            field()
                .label(tr("editor.startup_command"))
                .child(text_input(
                    "startup",
                    &self.startup_command,
                    "editor.startup_command",
                )),
        )
    }

    /// Seconds between keepalives, with a stepper.
    fn keepalive_field(&self, cx: &App) -> FormField {
        field()
            .label(tr("editor.keepalive"))
            .description(tr("editor.keepalive_hint"))
            .child(
                NumberInput::new(&self.keepalive)
                    .w(px(140.))
                    .when(self.invalid(Field::Keepalive), |i| {
                        i.border_color(cx.theme().danger)
                    })
                    .accessibility_label(tr("editor.keepalive")),
            )
            .children(error_line(self.error(Field::Keepalive), cx))
    }

    /// Session log and shell integration.
    fn session_row(&self, dialog: Pixels) -> Div {
        pair(
            dialog,
            select_field("session-log", &self.session_log, "log.editor_label")
                .description(tr("log.editor_hint")),
            select_field(
                "shell-integration",
                &self.shell_integration,
                "shell.editor_label",
            )
            .description(tr("shell.editor_hint")),
        )
    }
}

/// Width of the port field.
const PORT_W: f32 = 100.;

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
        .child(column(left))
        .child(column(right))
}

/// A row of three equal columns, filled with [`column`]s.
fn three_columns() -> Div {
    div().grid().grid_cols(3).gap_3()
}

/// A cell of a grid. May get narrower than its content, so a long value is cut
/// and does not push the other columns away.
fn column(content: impl IntoElement) -> Div {
    div().min_w_0().child(content)
}

/// The text of `key` in the UI language.
fn tr(key: &str) -> String {
    t!(key).to_string()
}

/// What a text field contains.
fn text_of(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}

/// A text field; `label` is the key of its name for screen readers.
fn text_input(id: &'static str, state: &Entity<InputState>, label: &str) -> Input {
    Input::new(state).id(id).aria_label(tr(label))
}

/// A labelled select. The label is also its name for screen readers.
fn select_field<T>(id: &'static str, state: &Entity<SelectState<Vec<T>>>, label: &str) -> FormField
where
    T: SearchableListItem + 'static,
    T::Value: Clone + PartialEq,
{
    field()
        .label(tr(label))
        .child(Select::new(state).id(id).accessibility_label(tr(label)))
}

/// What is wrong, in red below a field.
fn error_line(text: Option<String>, cx: &App) -> Option<Div> {
    let danger = cx.theme().danger;
    text.map(|t| div().text_xs().text_color(danger).child(t))
}

/// A bordered box with a warning sign for settings that are a risk.
fn warning_box(id: &'static str, text: &str, cx: &App) -> impl IntoElement + use<> {
    let warning = cx.theme().warning;
    div()
        .id(id)
        .h_flex()
        .gap_2()
        .items_center()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(warning)
        .child(
            Icon::new(IconName::TriangleAlert)
                .flex_none()
                .text_color(warning),
        )
        .child(div().flex_1().min_w_0().text_xs().child(tr(text)))
}

impl Render for ConnectionEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_error) {
            self.focus_first_error(window, cx);
        }
        let viewport = window.viewport_size();
        // Keeps title and buttons on screen in small windows.
        let max_h = (viewport.height - px(180.)).max(px(160.));
        let width = dialog_width(viewport.width);
        let protocol = self.protocol(cx);
        let sec = sections(protocol);
        let own = match self.identity(cx) {
            None => true,
            Some(id) => protocol.password_only() && !self.ftp_identity(id),
        };
        let pin = self.tls_pin.clone().filter(|_| protocol.uses_tls_pin());

        let form = div()
            .v_flex()
            .gap_3()
            .child(pair(
                width,
                field().label(tr("editor.name")).child(text_input(
                    "name",
                    &self.name,
                    "editor.name",
                )),
                self.protocol_field(protocol),
            ))
            .when(protocol.is_plain(), |form| {
                form.child(warning_box(
                    "plain-ftp-warning",
                    "transfer.plain_warning",
                    cx,
                ))
            })
            .child(pair(
                width,
                self.host_and_port(cx),
                self.credentials_field(protocol),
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
                form.child(self.plain_skip_field(cx))
            })
            .when_some(pin, |form, pin| form.child(self.tls_pin_field(pin, cx)))
            .when(protocol.is_rdp(), |form| self.rdp_fields(form, cx))
            .child(self.sidebar_row(cx))
            .when(sec.jump, |form| form.child(self.jump_field(cx)))
            .when(sec.terminal, |form| self.terminal_fields(form, cx))
            .when(sec.keepalive, |form| form.child(self.keepalive_field(cx)))
            .when(sec.terminal, |form| form.child(self.session_row(width)))
            .child(field().label(tr("editor.note")).child(text_input(
                "note",
                &self.note,
                "editor.note",
            )))
            .when(sec.terminal, |form| {
                form.child(
                    field()
                        .label(tr("macros.section"))
                        .description(tr("macros.connection_hint"))
                        .child(self.macros.clone()),
                )
            })
            .children(error_line(self.secret_error.clone(), cx));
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
            for locale in crate::i18n::codes() {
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
            for locale in crate::i18n::codes() {
                let text = t!(key, locale = locale);
                assert_ne!(text, key, "{key} missing in {locale}");
            }
        }
    }
}
