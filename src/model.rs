//! The data Rift saves: the app-wide config (`config.toml`) and one file per
//! profile with its connections, folders, identities and macros.
//!
//! Nothing in here is a secret. Passwords, passphrases and imported keys are in
//! the Windows Credential Manager under the id of the connection or identity
//! they belong to; those too large for it are DPAPI-encrypted files in
//! `<config_dir>/keys` (see `crate::secrets`).
//!
//! **Compatibility.** Files of every older version must keep loading, so names
//! of fields and variants are part of the file format: renaming one loses the
//! user's setting. New fields need a default, which is what files from before
//! the field get. Fields of connections and profiles that most users never
//! touch are left out of the file while they have their default. A change that
//! defaults cannot cover needs a new [`PROFILE_VERSION`] and a conversion like
//! [`migrate_v1`].

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::widgets::config::{CustomWidget, WidgetSettings};

/// Language of the UI. Stored as the code in `i18n::LANGUAGES`. A code this
/// version does not know reads as `System`: one unknown word must not make the
/// whole config.toml unreadable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "String")]
pub enum Language {
    #[default]
    System,
    En,
    De,
    Es,
    Fr,
    #[serde(rename = "pt-BR")]
    PtBr,
    Ru,
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "zh-TW")]
    ZhTw,
    Ja,
    Ko,
}

impl From<String> for Language {
    fn from(code: String) -> Self {
        crate::i18n::LANGUAGES
            .iter()
            .find(|l| l.code.eq_ignore_ascii_case(&code))
            .map_or(Language::System, |l| l.language)
    }
}

/// Light or dark; `System` follows Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// Window material behind the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backdrop {
    /// Windows 11 Mica, tinted by the wallpaper.
    #[default]
    Mica,
    /// Windows 11 Acrylic, blurs what is behind the window.
    Acrylic,
    /// Plain theme color, no transparency.
    Solid,
    /// A picture of the user's choice ([`Settings::background_image`]).
    Image,
}

/// How text is copied and pasted with the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyMode {
    /// Copy with a shortcut or the right mouse button.
    #[default]
    WindowsTerminal,
    /// Selecting copies at once, the right mouse button pastes.
    Putty,
}

/// Which terminal search match comes first and where Enter / F3 go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchDirection {
    /// Start at the newest match, Enter goes up to older ones.
    #[default]
    NewestFirst,
    /// Start at the oldest match, Enter goes down to newer ones.
    OldestFirst,
}

/// Which program's keyboard shortcuts Rift uses (see `crate::keymap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeymapPreset {
    #[default]
    WindowsTerminal,
    MobaXterm,
    RoyalTs,
    Putty,
    Tmux,
}

/// Shape of the terminal cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    #[default]
    Bar,
    Block,
    Underline,
}

/// What the terminal does when a program rings the bell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bell {
    None,
    #[default]
    Visual,
    Sound,
}

/// How a pinned FTPS certificate (`Connection::tls_pin`) is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinMode {
    /// The pin only stands in when the normal CA check fails; a later
    /// CA-valid certificate is accepted without asking.
    #[default]
    Lenient,
    /// Once a pin exists the certificate must match it, CA-valid or not.
    Strict,
}

/// When a plain FTP connection asks before it connects. The sidebar marks
/// plain FTP whatever this says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlainFtpWarning {
    /// On every connect.
    Always,
    /// Once per connection until Rift restarts.
    #[default]
    OncePerRun,
    Never,
}

/// How a session log stores the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogFormat {
    /// Text only: escape sequences and control characters removed.
    #[default]
    Plain,
    /// The bytes exactly as the server sent them.
    Raw,
}

/// Shell integration (OSC 133 command blocks) for SSH sessions; see
/// `crate::shell_integration`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellIntegration {
    /// Nothing is sent; blocks still work where the shell sends marks.
    Off,
    /// After login, a small fixed setup line is typed into bash, zsh or fish.
    /// The default, also for settings files from before this option. A file
    /// that says "off" stays off.
    #[default]
    Automatic,
    /// Like Off; the setup lines for the shell's rc file are shown in a dialog.
    Manual,
}

/// A connection's shell integration; `Default` follows the global setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellIntegrationMode {
    #[default]
    Default,
    Off,
    Automatic,
    Manual,
}

impl ShellIntegrationMode {
    pub fn is_default(&self) -> bool {
        *self == Self::Default
    }

    /// The effective choice for a new session.
    pub fn resolve(self, global: ShellIntegration) -> ShellIntegration {
        match self {
            Self::Default => global,
            Self::Off => ShellIntegration::Off,
            Self::Automatic => ShellIntegration::Automatic,
            Self::Manual => ShellIntegration::Manual,
        }
    }
}

/// Whether a connection's tabs write a session log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogMode {
    /// Follow [`Settings::log_sessions`].
    #[default]
    Default,
    On,
    Off,
}

impl LogMode {
    pub fn is_default(&self) -> bool {
        *self == Self::Default
    }

    /// Whether a new tab of the connection starts logging.
    pub fn enabled(self, settings: &Settings) -> bool {
        match self {
            Self::Default => settings.log_sessions,
            Self::On => true,
            Self::Off => false,
        }
    }
}

/// Text color of a highlighting rule; the shade follows the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HlColor {
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
    Gray,
}

/// Colors the matching text in the visible terminal (display only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HighlightRule {
    /// A word or phrase, or a pattern with `regex`.
    pub text: String,
    pub color: HlColor,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub enabled: bool,
}

impl Default for HighlightRule {
    fn default() -> Self {
        Self {
            text: String::new(),
            color: HlColor::Red,
            case_sensitive: false,
            whole_word: true,
            regex: false,
            enabled: true,
        }
    }
}

/// The rules a fresh config starts with.
pub fn default_highlight_rules() -> Vec<HighlightRule> {
    [
        ("error", HlColor::Red),
        ("failed", HlColor::Red),
        ("fatal", HlColor::Red),
        ("warn", HlColor::Yellow),
        ("warning", HlColor::Yellow),
        ("ok", HlColor::Green),
        ("success", HlColor::Green),
    ]
    .into_iter()
    .map(|(text, color)| HighlightRule {
        text: text.into(),
        color,
        ..HighlightRule::default()
    })
    .collect()
}

/// Color a connection or local shell profile is marked with. The names are
/// stored, `ui::tabs::tag_color` has the actual colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagColor {
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
    Gray,
}

/// A color in the config file (the accent color).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// Rift actions that can be bound to keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    NewTab,
    CloseTab,
    ClosePane,
    NextTab,
    PrevTab,
    #[serde(rename = "goto_tab_1")]
    GotoTab1,
    #[serde(rename = "goto_tab_2")]
    GotoTab2,
    #[serde(rename = "goto_tab_3")]
    GotoTab3,
    #[serde(rename = "goto_tab_4")]
    GotoTab4,
    #[serde(rename = "goto_tab_5")]
    GotoTab5,
    #[serde(rename = "goto_tab_6")]
    GotoTab6,
    #[serde(rename = "goto_tab_7")]
    GotoTab7,
    #[serde(rename = "goto_tab_8")]
    GotoTab8,
    #[serde(rename = "goto_tab_9")]
    GotoTab9,
    SplitRight,
    SplitDown,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    ResizePaneLeft,
    ResizePaneRight,
    ResizePaneUp,
    ResizePaneDown,
    Copy,
    Paste,
    Find,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ScrollUpPage,
    ScrollDownPage,
    ToggleFullscreen,
    OpenSettings,
    FocusSearch,
    NewConnection,
    DuplicateTab,
    /// Opens the macro list ("Run macro...").
    RunMacro,
    /// Opens the command palette.
    CommandPalette,
    /// Focuses the quick connect field.
    QuickConnect,
    /// Opens the default local shell in a new tab.
    NewLocalTab,
    /// Opens or closes the file panel of the focused SSH terminal.
    ToggleFiles,
    /// Maximizes the focused pane inside its tab, or restores the layout.
    TogglePaneZoom,
    /// Shell integration: scrolls to the previous command's prompt.
    PrevCommand,
    /// Shell integration: scrolls to the next command's prompt.
    NextCommand,
    /// Copies the output of the selected (or last) command.
    CopyCommandOutput,
    /// Copies the selected (or last) command line.
    CopyCommand,
    /// Picker over the commands run in this connection's tabs.
    CommandHistory,
    /// Shows the lines for setting up shell integration by hand.
    ShellIntegrationHelp,
    /// Moves the selected sidebar entry one place up (sidebar list only).
    SidebarMoveUp,
    /// Moves the selected sidebar entry one place down (sidebar list only).
    SidebarMoveDown,
}

/// TOML has no null, so an unbound key (`None`) is stored as an empty string.
mod overrides {
    use super::Action;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub fn serialize<S: Serializer>(
        map: &BTreeMap<Action, Option<String>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        let flat: BTreeMap<Action, &str> = map
            .iter()
            .map(|(k, v)| (*k, v.as_deref().unwrap_or("")))
            .collect();
        flat.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<BTreeMap<Action, Option<String>>, D::Error> {
        let flat = BTreeMap::<Action, String>::deserialize(d)?;
        Ok(flat
            .into_iter()
            .map(|(k, v)| (k, if v.is_empty() { None } else { Some(v) }))
            .collect())
    }
}

/// Everything on the settings page. Applies to all profiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub theme: Theme,
    pub backdrop: Backdrop,
    /// File name of the background picture's copy in the config folder
    /// (relative, so it survives a move of the folder).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_image: Option<String>,
    /// Blur of the background picture, 0 (sharp) to 100.
    pub background_blur: u8,
    /// How much the theme color covers the picture, 0 to 100.
    pub background_dim: u8,
    /// Font of the terminal.
    pub font_family: String,
    pub font_size: f32,
    /// Lines a terminal keeps above the visible screen.
    pub scrollback: usize,
    pub copy_mode: CopyMode,
    pub search_direction: SearchDirection,
    /// Look for a new release on GitHub.
    pub check_updates: bool,
    /// Download a found release in the background and install it on quit.
    /// Only acts while `check_updates` is on.
    pub auto_install_updates: bool,
    /// `None` = Rift purple.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<Rgba>,
    /// Height of a terminal line as a multiple of the font size.
    pub line_height: f32,
    pub cursor: CursorStyle,
    pub cursor_blink: bool,
    pub bell: Bell,
    /// Port, user name and keepalive that a new connection starts with.
    pub default_port: u16,
    pub default_user: String,
    /// 0 = off.
    pub default_keepalive_secs: u32,
    pub connect_timeout_secs: u32,
    /// Keep decrypted private keys in memory until Rift exits so later
    /// connects skip the passphrase and the KDF. Never on disk. Off by default.
    pub remember_unlocked_keys: bool,
    /// Allow key files on UNC paths (`\\server\share\key`). Off by default:
    /// opening such a path makes Windows send the user's NTLM credentials to
    /// that server.
    pub allow_network_key_paths: bool,
    /// Ask before Rift closes or restarts while sessions are open. Closing a
    /// single tab never asks.
    pub confirm_close: bool,
    /// FTPS certificate pinning.
    pub ftps_pin_mode: PinMode,
    /// Cleartext warning before a plain FTP connect.
    pub plain_ftp_warning: PlainFtpWarning,
    /// Agent forwarding preset for new connections. Off by default.
    pub forward_agent_default: bool,
    /// File panel follows the shell's folder (OSC 7). Off by default.
    pub follow_terminal_dir: bool,
    /// Largest file "Open in editor" downloads, in MB (0 = no limit).
    pub edit_max_mb: u32,
    /// Program for "Open in editor"; empty = the Windows default app.
    pub editor_path: String,
    pub keymap_preset: KeymapPreset,
    /// The user's own shortcuts on top of the preset.
    /// `None` value = action explicitly unbound.
    #[serde(with = "overrides")]
    pub keymap_overrides: BTreeMap<Action, Option<String>>,
    /// Server widgets (sidebar area, status bar).
    pub widgets: WidgetSettings,
    /// Windows Hello before saved secrets are used (see `hello`).
    pub hello_required: bool,
    /// Also ask for Windows Hello right after start.
    pub hello_on_start: bool,
    /// Locked again after this many idle minutes (1 to 240).
    pub hello_idle_minutes: u32,
    /// Rift is registered as the `ssh://` link handler (HKCU). Off by default.
    pub ssh_link_handler: bool,
    /// Tools tab and sidebar reachability dots.
    pub tools: crate::tools::ToolSettings,
    /// Log every SSH tab unless its connection says otherwise. Off by default.
    pub log_sessions: bool,
    /// Folder for session logs; empty = `logs` in the config folder.
    pub log_folder: String,
    pub log_format: LogFormat,
    /// Highlighting rules on/off.
    pub highlight_enabled: bool,
    pub highlight_rules: Vec<HighlightRule>,
    /// Local shell tabs: default shell and user profiles. Boxed to keep
    /// `Settings` small (it travels in events by value).
    pub local_shells: Box<crate::local::LocalShellSettings>,
    /// Shell integration for connections that do not choose their own.
    pub shell_integration: ShellIntegration,
    /// Notify when a command that ran at least this many seconds finishes
    /// while its pane is not in focus (0 = never).
    pub command_notify_secs: u32,
    /// Command text also in Windows notifications (Action Center); off:
    /// commands can hold secrets. In-app notifications always show it.
    pub command_in_system_notifications: bool,
    /// Offer a corrected command at the prompt after one failed. Needs shell
    /// integration, which says where commands end and how.
    pub suggest_corrections: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::default(),
            theme: Theme::default(),
            backdrop: Backdrop::default(),
            background_image: None,
            background_blur: 30,
            background_dim: 40,
            font_family: "Cascadia Mono".into(),
            font_size: 13.0,
            scrollback: 10_000,
            copy_mode: CopyMode::default(),
            search_direction: SearchDirection::default(),
            check_updates: true,
            auto_install_updates: true,
            accent: None,
            line_height: 1.2,
            cursor: CursorStyle::default(),
            cursor_blink: true,
            bell: Bell::default(),
            default_port: 22,
            default_user: String::new(),
            default_keepalive_secs: 30,
            connect_timeout_secs: 10,
            remember_unlocked_keys: false,
            allow_network_key_paths: false,
            confirm_close: true,
            ftps_pin_mode: PinMode::default(),
            plain_ftp_warning: PlainFtpWarning::default(),
            forward_agent_default: false,
            follow_terminal_dir: false,
            edit_max_mb: 20,
            editor_path: String::new(),
            keymap_preset: KeymapPreset::default(),
            keymap_overrides: BTreeMap::new(),
            widgets: WidgetSettings::default(),
            hello_required: false,
            hello_on_start: false,
            hello_idle_minutes: 15,
            ssh_link_handler: false,
            tools: crate::tools::ToolSettings::default(),
            log_sessions: false,
            log_folder: String::new(),
            log_format: LogFormat::default(),
            highlight_enabled: true,
            highlight_rules: default_highlight_rules(),
            local_shells: Default::default(),
            shell_integration: ShellIntegration::default(),
            command_notify_secs: 10,
            command_in_system_notifications: false,
            suggest_corrections: true,
        }
    }
}

/// App-wide config, never shared.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub settings: Settings,
    /// Name of the profile that is open.
    pub active_profile: String,
    /// Last quick connect targets (`user@host:port`), newest first. No secrets.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quick_connect_history: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            settings: Settings::default(),
            active_profile: "default".into(),
            quick_connect_history: Vec::new(),
        }
    }
}

/// Where a private key comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum KeySource {
    /// Private key lives in Credential Manager (DPAPI file for large keys),
    /// stored under the owner id (identity or connection).
    Imported,
    /// OpenSSH key file on disk; only the path is stored.
    File { path: PathBuf },
}

/// How to log in. Secrets are never part of it, only where they live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Auth {
    /// `save`: the password is in Credential Manager under the owner id;
    /// otherwise it is asked on every connect.
    Password {
        #[serde(default)]
        save: bool,
    },
    /// Private key; `save_passphrase`: an encrypted key's passphrase is in
    /// Credential Manager under the owner id.
    Key {
        source: KeySource,
        #[serde(default)]
        save_passphrase: bool,
    },
    /// Windows OpenSSH agent or Pageant.
    Agent,
}

impl Default for Auth {
    fn default() -> Self {
        Self::Password { save: false }
    }
}

/// User name plus auth: what an identity holds and what "own credentials"
/// of a connection hold.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Login {
    /// Empty: asked on connect.
    pub username: String,
    pub auth: Auth,
    /// OpenSSH public key line of key and agent logins (display, copy, and
    /// which agent key to offer).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
}

/// Credentials of a connection: a shared identity or its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Credentials {
    Identity {
        id: Uuid,
    },
    /// Secrets are stored under the connection id.
    Own(Login),
}

impl Default for Credentials {
    fn default() -> Self {
        Self::Own(Login::default())
    }
}

/// A saved text snippet typed into the terminal (see `crate::macros`).
/// Never meant for secrets; the editor says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Macro {
    pub name: String,
    /// May span several lines; each line break is sent as Enter.
    pub text: String,
    /// Press Enter after the text.
    pub enter: bool,
    /// Key binding in keymap syntax (`ctrl-alt-1`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    /// Icon id from `ui::conn_icons`; `None` = the macro icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Show the final text and ask before typing it (see
    /// `macros::needs_confirm`). Off by default; older files load without it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
}

impl Default for Macro {
    fn default() -> Self {
        Self {
            name: String::new(),
            text: String::new(),
            enter: true,
            shortcut: None,
            icon: None,
            confirm: false,
        }
    }
}

/// What a connection speaks. SSH (terminal, later also SFTP on the same
/// session) unless set; files from before this field load as SSH.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    #[default]
    Ssh,
    /// FTP with explicit TLS (`AUTH TLS` on the normal port).
    Ftps,
    /// FTP inside TLS from the first byte (port 990).
    FtpsImplicit,
    /// Plain FTP: password and files travel unencrypted. Always marked.
    Ftp,
    /// Remote desktop (RDP) in a tab.
    Rdp,
    /// Files only over SFTP: the SSH login (keys, agent, jump hosts), but
    /// no terminal, startup command, forwards or agent forwarding.
    Sftp,
}

impl Protocol {
    /// SSH with a terminal. By reference, because serde calls it for the field.
    pub fn is_ssh(&self) -> bool {
        *self == Self::Ssh
    }

    /// FTP in any form (a file connection, no terminal).
    pub fn is_ftp(self) -> bool {
        matches!(self, Self::Ftps | Self::FtpsImplicit | Self::Ftp)
    }

    /// Remote desktop.
    pub fn is_rdp(self) -> bool {
        self == Self::Rdp
    }

    /// SFTP-only file connection.
    pub fn is_sftp(self) -> bool {
        self == Self::Sftp
    }

    /// Logs in over SSH (keys, agent, host key check): SSH and SFTP.
    pub fn uses_ssh(self) -> bool {
        matches!(self, Self::Ssh | Self::Sftp)
    }

    /// May tunnel through a jump host (SSH, SFTP). Only SSH can *be* one.
    pub fn can_jump(self) -> bool {
        self.uses_ssh()
    }

    /// Logs in with user name and password only (FTP, RDP): no keys, no
    /// agent, no terminal settings.
    pub fn password_only(self) -> bool {
        !self.uses_ssh()
    }

    /// Checks the server's TLS certificate and keeps a pin (`tls_pin`).
    pub fn uses_tls_pin(self) -> bool {
        matches!(self, Self::Ftps | Self::FtpsImplicit | Self::Rdp)
    }

    /// The unencrypted one.
    pub fn is_plain(self) -> bool {
        self == Self::Ftp
    }

    /// The port the protocol normally uses.
    pub fn default_port(self) -> u16 {
        match self {
            Self::Ssh | Self::Sftp => 22,
            Self::Ftps | Self::Ftp => 21,
            Self::FtpsImplicit => 990,
            Self::Rdp => 3389,
        }
    }

    /// Scheme for display (`ssh`, `ftps`, `ftp`).
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Ftps | Self::FtpsImplicit => "ftps",
            Self::Ftp => "ftp",
            Self::Rdp => "rdp",
            Self::Sftp => "sftp",
        }
    }
}

/// A saved connection. When the connection editor saves, it resets these fields
/// if the protocol cannot use them: `tls_pin`, `skip_plain_warning`,
/// `jump_host`, `forwards`, `forward_agent`, `shell_integration` and `rdp`. The
/// others keep their value, also where the protocol ignores it
/// (`startup_command`, `macros`, `session_log`, `keepalive_secs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    pub id: Uuid,
    pub name: String,
    pub host: String,
    pub port: u16,
    /// Not written for SSH, so SSH-only profiles stay byte for byte as before.
    #[serde(skip_serializing_if = "Protocol::is_ssh")]
    pub protocol: Protocol,
    /// FTPS, RDP: SHA-256 fingerprint of a certificate the user trusted
    /// although it failed the normal check (self-signed). Not a secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls_pin: Option<String>,
    /// Plain FTP: the user ticked "don't ask again for this connection" in
    /// the cleartext warning. Reset in the connection editor.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip_plain_warning: bool,
    pub credentials: Credentials,
    /// `None` = top level.
    pub folder: Option<Uuid>,
    pub color: Option<TagColor>,
    pub note: String,
    /// Typed into the shell after login.
    pub startup_command: String,
    /// Seconds between two keepalive messages; 0 = off.
    pub keepalive_secs: u32,
    /// Icon id from `ui::conn_icons`; `None` (or unknown) = the server icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The connection's own macros (listed before its folder's).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub macros: Vec<Macro>,
    /// Saved connection to tunnel through (ProxyJump). It may have a jump
    /// host of its own; see [`jump_chain`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_host: Option<Uuid>,
    /// Port forwards that run while the session is open.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub forwards: Vec<Forward>,
    /// `ssh -A`: the server may use the local SSH agent while connected
    /// (target only, never jump hosts; SSH only). Off unless the user
    /// turned it on; imports reset it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub forward_agent: bool,
    /// Session log of this connection's tabs.
    #[serde(skip_serializing_if = "LogMode::is_default")]
    pub session_log: LogMode,
    /// RDP only: domain, desktop size, colors, clipboard.
    #[serde(skip_serializing_if = "RdpOptions::is_default")]
    pub rdp: RdpOptions,
    /// SSH only: shell integration of this connection's tabs.
    #[serde(skip_serializing_if = "ShellIntegrationMode::is_default")]
    pub shell_integration: ShellIntegrationMode,
}

/// Remote desktop settings of an RDP connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpOptions {
    /// Windows domain; empty: none (or given in the user name).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub domain: String,
    /// Fixed desktop size; 0 x 0 follows the tab's size.
    pub width: u16,
    pub height: u16,
    /// Bits per pixel: 32, 24, 16 or 15.
    pub color_depth: u8,
    /// Text clipboard shared with the server.
    pub clipboard: bool,
}

impl Default for RdpOptions {
    fn default() -> Self {
        Self {
            domain: String::new(),
            width: 0,
            height: 0,
            color_depth: Self::DEFAULT_DEPTH,
            clipboard: true,
        }
    }
}

impl RdpOptions {
    pub const COLOR_DEPTHS: [u8; 4] = [32, 24, 16, 15];
    /// Color depth of new connections, and the fallback for unsupported ones.
    pub const DEFAULT_DEPTH: u8 = 32;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The fixed desktop size, None to follow the tab.
    pub fn fixed_size(&self) -> Option<(u16, u16)> {
        (self.width > 0 && self.height > 0).then_some((self.width, self.height))
    }

    /// A supported color depth, also for a hand-edited value.
    pub fn color_depth(&self) -> u32 {
        if Self::COLOR_DEPTHS.contains(&self.color_depth) {
            self.color_depth.into()
        } else {
            Self::DEFAULT_DEPTH.into()
        }
    }
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            host: String::new(),
            port: Protocol::Ssh.default_port(),
            protocol: Protocol::Ssh,
            tls_pin: None,
            skip_plain_warning: false,
            credentials: Credentials::default(),
            folder: None,
            color: None,
            note: String::new(),
            startup_command: String::new(),
            keepalive_secs: 30,
            icon: None,
            macros: Vec::new(),
            jump_host: None,
            forwards: Vec::new(),
            forward_agent: false,
            session_log: LogMode::Default,
            rdp: RdpOptions::default(),
            shell_integration: ShellIntegrationMode::Default,
        }
    }
}

impl Connection {
    /// The identity this connection uses, if any.
    pub fn identity(&self) -> Option<Uuid> {
        match self.credentials {
            Credentials::Identity { id } => Some(id),
            Credentials::Own(_) => None,
        }
    }
}

/// Direction of a port forward, named after the OpenSSH flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForwardKind {
    /// `-L`: a local port reaches `host:port` through the server.
    #[default]
    Local,
    /// `-R`: a port on the server reaches `host:port` on this PC's side.
    Remote,
    /// `-D`: a local SOCKS5 proxy (CONNECT only, no auth) through the server.
    Dynamic,
}

/// Address a forward listens on when none is given.
pub const LOOPBACK: &str = "127.0.0.1";

/// One port forward of a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Forward {
    pub kind: ForwardKind,
    /// Listen address: on this PC for local and dynamic, on the server for
    /// remote. Empty = [`LOOPBACK`].
    pub bind_address: String,
    pub bind_port: u16,
    /// Destination (unused for dynamic): seen from the server for local,
    /// from this PC for remote.
    pub host: String,
    pub port: u16,
    /// The user explicitly allowed a non-loopback `bind_address` (other
    /// machines can then use the forward).
    pub allow_public: bool,
}

impl Default for Forward {
    fn default() -> Self {
        Self {
            kind: ForwardKind::Local,
            bind_address: LOOPBACK.into(),
            bind_port: 0,
            host: String::new(),
            port: 0,
            allow_public: false,
        }
    }
}

/// Loopback names and addresses (`localhost`, `127.0.0.0/8`, `::1`).
pub fn is_loopback(addr: &str) -> bool {
    let a = addr.trim().trim_start_matches('[').trim_end_matches(']');
    a.is_empty()
        || a.eq_ignore_ascii_case("localhost")
        || a.parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

impl Forward {
    /// The listen address, [`LOOPBACK`] when empty.
    pub fn bind(&self) -> &str {
        match self.bind_address.trim() {
            "" => LOOPBACK,
            a => a,
        }
    }

    /// `t!()` key of the first problem, `None` when the forward can start.
    pub fn problem(&self) -> Option<&'static str> {
        if self.bind_port == 0 {
            return Some("forward.error.bind_port");
        }
        if self.bind().chars().any(char::is_whitespace) {
            return Some("forward.error.bind_address");
        }
        if !is_loopback(self.bind()) && !self.allow_public {
            return Some("forward.error.public");
        }
        if self.kind != ForwardKind::Dynamic {
            let host = self.host.trim();
            if host.is_empty() || host.chars().any(char::is_whitespace) {
                return Some("forward.error.host");
            }
            if self.port == 0 {
                return Some("forward.error.port");
            }
        }
        None
    }

    /// Short form for messages: `L 127.0.0.1:8080 -> db:5432`.
    pub fn summary(&self) -> String {
        let bind = format!("{}:{}", self.bind(), self.bind_port);
        let to = format!("{}:{}", self.host.trim(), self.port);
        match self.kind {
            ForwardKind::Local => format!("L {bind} -> {to}"),
            ForwardKind::Remote => format!("R {bind} -> {to}"),
            ForwardKind::Dynamic => format!("D {bind}"),
        }
    }
}

/// Longest jump host chain [`jump_chain`] accepts.
pub const MAX_JUMPS: usize = 8;

/// Why the jump hosts of a connection cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JumpError {
    /// The chain leads back to a connection already in it: the names in
    /// order, the repeated one last.
    Cycle(Vec<String>),
    /// A referenced jump host does not exist (deleted, hand-edited file).
    Missing,
    /// More than [`MAX_JUMPS`] hops.
    TooLong,
    /// A hop is an FTP connection (its name): only SSH can tunnel.
    NotSsh(String),
}

/// The jump hosts of `conn`, the one Rift connects to directly first.
/// `conns` are the profile's connections; an entry with `conn.id` is
/// ignored in favour of `conn` (the editor checks unsaved changes).
pub fn jump_chain<'a>(
    conn: &'a Connection,
    conns: &'a [Connection],
) -> Result<Vec<&'a Connection>, JumpError> {
    walk_jumps(conn, |id| conns.iter().find(|c| c.id == id))
}

/// Every SSH connection in `conns` whose jump hosts cannot be used, with
/// the reason. Nothing is walked for connections without a jump host, so
/// this stays cheap for the sidebar.
pub fn jump_problems(conns: &[Connection]) -> HashMap<Uuid, JumpError> {
    let mut out = HashMap::new();
    if conns.iter().all(|c| c.jump_host.is_none()) {
        return out;
    }
    let by_id: HashMap<Uuid, &Connection> = conns.iter().map(|c| (c.id, c)).collect();
    // FTP and RDP connections never use their jump host (hand-edited file).
    for c in conns
        .iter()
        .filter(|c| c.jump_host.is_some() && c.protocol.can_jump())
    {
        if let Err(e) = walk_jumps(c, |id| by_id.get(&id).copied()) {
            out.insert(c.id, e);
        }
    }
    out
}

/// Follows the jump hosts of `conn` and returns them in the order Rift connects
/// to them. `lookup` finds a connection by id.
fn walk_jumps<'a>(
    conn: &'a Connection,
    lookup: impl Fn(Uuid) -> Option<&'a Connection>,
) -> Result<Vec<&'a Connection>, JumpError> {
    let name = |c: &Connection| {
        if c.name.trim().is_empty() {
            c.host.clone()
        } else {
            c.name.clone()
        }
    };
    // `conn` itself, then its hops from the nearest to the farthest.
    let mut path = vec![conn];
    let mut next = conn.jump_host;
    while let Some(id) = next {
        if let Some(repeated) = path.iter().find(|c| c.id == id) {
            let names = path.iter().chain([repeated]).map(|c| name(c)).collect();
            return Err(JumpError::Cycle(names));
        }
        if path.len() > MAX_JUMPS {
            return Err(JumpError::TooLong);
        }
        let hop = lookup(id).ok_or(JumpError::Missing)?;
        if !hop.protocol.is_ssh() {
            return Err(JumpError::NotSsh(name(hop)));
        }
        path.push(hop);
        next = hop.jump_host;
    }
    // Rift connects to the farthest hop first and to `conn` through them all.
    path.remove(0);
    path.reverse();
    Ok(path)
}

/// A folder of the sidebar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
    /// The folder this one is in, `None` = top level.
    pub parent: Option<Uuid>,
    /// Icon id from `ui::conn_icons`; `None` (or unknown) = the folder icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Macros for every connection in this folder and its subfolders.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub macros: Vec<Macro>,
}

impl Default for Folder {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            parent: None,
            icon: None,
            macros: Vec::new(),
        }
    }
}

/// Reusable, editable login bundle. Its secrets are stored under its id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Identity {
    pub id: Uuid,
    pub name: String,
    #[serde(flatten)]
    pub login: Login,
}

impl Default for Identity {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            login: Login::default(),
        }
    }
}

/// How the sidebar orders folders and connections within a folder.
/// Folders always come before connections.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortMode {
    /// Alphabetical by name (case-insensitive). The default, and what every
    /// profile without the field shows.
    #[default]
    Name,
    /// The order of `folders` and `connections` in the profile file, as
    /// arranged by drag and drop or Alt+Up/Down.
    Manual,
}

impl SortMode {
    pub fn is_name(&self) -> bool {
        *self == SortMode::Name
    }
}

/// Current profile file format. 1: user and password flag on the
/// connection, identities were keys only.
pub const PROFILE_VERSION: u32 = 2;

/// One file per profile; the unit that gets exported/shared later. No secrets.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Profile {
    pub version: u32,
    /// Sidebar order. Manual order is the order of the two lists below;
    /// they keep it in every mode, so switching back loses nothing.
    #[serde(skip_serializing_if = "SortMode::is_name")]
    pub sort: SortMode,
    pub folders: Vec<Folder>,
    pub identities: Vec<Identity>,
    pub connections: Vec<Connection>,
    /// The user's command widgets.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom_widgets: Vec<CustomWidget>,
    /// Global macros, offered in every session after the connection's and
    /// folder's own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub macros: Vec<Macro>,
    /// (from, to) secret owners whose secrets must be copied after a
    /// version 1 file was converted (see [`migrate_v1`]). Not stored.
    #[serde(skip)]
    pub migrated_secrets: Vec<(Uuid, Uuid)>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            version: PROFILE_VERSION,
            sort: SortMode::Name,
            folders: Vec::new(),
            identities: Vec::new(),
            connections: Vec::new(),
            custom_widgets: Vec::new(),
            macros: Vec::new(),
            migrated_secrets: Vec::new(),
        }
    }
}

/// The stored fields of a [`Profile`], read after an old file was converted.
/// A new field of `Profile` has to be added here too, or it is never loaded.
#[derive(Deserialize)]
#[serde(default)]
struct ProfileFile {
    version: u32,
    sort: SortMode,
    folders: Vec<Folder>,
    identities: Vec<Identity>,
    connections: Vec<Connection>,
    custom_widgets: Vec<CustomWidget>,
    macros: Vec<Macro>,
}

impl Default for ProfileFile {
    fn default() -> Self {
        Self {
            // Not `PROFILE_VERSION`: a file without a version predates the
            // field.
            version: 1,
            sort: SortMode::Name,
            folders: Vec::new(),
            identities: Vec::new(),
            connections: Vec::new(),
            custom_widgets: Vec::new(),
            macros: Vec::new(),
        }
    }
}

/// Reads the file as a plain table first, so that an old version can be
/// converted before its fields are looked at.
impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut table = toml::Table::deserialize(d)?;
        let version = table
            .get("version")
            .and_then(toml::Value::as_integer)
            .unwrap_or(1);
        let migrated_secrets = if version < i64::from(PROFILE_VERSION) {
            migrate_v1(&mut table)
        } else {
            Vec::new()
        };
        let f: ProfileFile = toml::Value::Table(table)
            .try_into()
            .map_err(serde::de::Error::custom)?;
        Ok(Self {
            // A file from a newer Rift keeps its version.
            version: f.version.max(PROFILE_VERSION),
            sort: f.sort,
            folders: f.folders,
            identities: f.identities,
            connections: f.connections,
            custom_widgets: f.custom_widgets,
            macros: f.macros,
            migrated_secrets,
        })
    }
}

/// Converts a version 1 profile in place: identity `kind` becomes `auth`,
/// the connection's `user`, `identity` and `save_password` become
/// `credentials`. An identity takes the user of the first connection that
/// uses it; a connection with a different user gets a copy of the identity
/// for that user (one per user). Returns (original, copy) pairs whose
/// secrets the caller copies. Unknown shapes are left for serde to judge.
pub fn migrate_v1(t: &mut toml::Table) -> Vec<(Uuid, Uuid)> {
    use toml::Value;
    let mut identities = V1Identities::take_from(t);
    if let Some(Value::Array(conns)) = t.get_mut("connections") {
        for conn in conns {
            if let Value::Table(c) = conn {
                migrate_v1_connection(c, &mut identities);
            }
        }
    }
    let V1Identities {
        mut list,
        copies,
        copied_ids,
        ..
    } = identities;
    list.extend(copies);
    if !list.is_empty() {
        t.insert(
            "identities".into(),
            Value::Array(list.into_iter().map(Value::Table).collect()),
        );
    }
    t.insert("version".into(), Value::Integer(PROFILE_VERSION.into()));
    copied_ids
}

/// The identities of a version 1 profile while its connections are converted.
#[derive(Default)]
struct V1Identities {
    /// The identities of the file, already in the new format.
    list: Vec<toml::Table>,
    /// Copies made for further users, added to the profile at the end.
    copies: Vec<toml::Table>,
    /// (original, copy) ids, to copy the secrets as well.
    copied_ids: Vec<(Uuid, Uuid)>,
    /// (original id, user) -> id of the identity that logs in as this user.
    assigned: HashMap<(String, String), String>,
}

impl V1Identities {
    /// Takes the identities out of the profile `t` and converts them.
    /// Anything that is no list stays where it is, so serde reports it.
    fn take_from(t: &mut toml::Table) -> Self {
        use toml::Value;
        let mut list = match t.remove("identities") {
            Some(Value::Array(a)) => a
                .into_iter()
                .filter_map(|v| match v {
                    Value::Table(t) => Some(t),
                    _ => None,
                })
                .collect(),
            Some(other) => {
                t.insert("identities".into(), other);
                Vec::new()
            }
            None => Vec::new(),
        };
        list.iter_mut().for_each(migrate_v1_identity);
        Self {
            list,
            ..Self::default()
        }
    }

    /// Id of the identity that a connection with identity `id` and user name
    /// `user` uses from now on. `None` if there is no identity `id`.
    fn for_user(&mut self, id: &str, user: &str) -> Option<String> {
        let ix = self
            .list
            .iter()
            .position(|i| i.get("id").and_then(toml::Value::as_str) == Some(id))?;
        let key = (id.to_string(), user.to_string());
        if let Some(known) = self.assigned.get(&key) {
            return Some(known.clone());
        }
        let taken = self.assigned.keys().any(|(original, _)| original == id);
        let target = if taken {
            self.copy_for(ix, id, user)
        } else {
            self.list[ix].insert("username".into(), user.into());
            id.to_string()
        };
        self.assigned.insert(key, target.clone());
        Some(target)
    }

    /// Copies identity number `ix` (its id is `id`) for another user and
    /// returns the id of the copy. Its name says which user it is for.
    fn copy_for(&mut self, ix: usize, id: &str, user: &str) -> String {
        let mut copy = self.list[ix].clone();
        let new_id = Uuid::new_v4();
        let name = copy
            .get("name")
            .and_then(toml::Value::as_str)
            .unwrap_or_default();
        let name = format!("{name} ({user})");
        copy.insert("id".into(), new_id.to_string().into());
        copy.insert("name".into(), name.into());
        copy.insert("username".into(), user.into());
        if let Ok(old) = Uuid::parse_str(id) {
            self.copied_ids.push((old, new_id));
        }
        self.copies.push(copy);
        new_id.to_string()
    }
}

/// Turns `kind` of a version 1 identity (imported key, key file or agent)
/// into `auth`. Without a `kind` the identity stays as it is.
fn migrate_v1_identity(ident: &mut toml::Table) {
    use toml::{Table, Value};
    let Some(Value::Table(kind)) = ident.remove("kind") else {
        return;
    };
    let mut auth = Table::new();
    match kind.get("type").and_then(Value::as_str) {
        Some(source @ ("imported" | "file")) => {
            let mut src = Table::new();
            src.insert("kind".into(), source.into());
            if source == "file"
                && let Some(path) = kind.get("path")
            {
                src.insert("path".into(), path.clone());
            }
            auth.insert("type".into(), "key".into());
            auth.insert("source".into(), Value::Table(src));
        }
        _ => {
            auth.insert("type".into(), "agent".into());
        }
    }
    ident.insert("auth".into(), Value::Table(auth));
}

/// Replaces `user`, `identity` and `save_password` of a version 1 connection
/// with `credentials`. An identity that does not exist counts as none.
fn migrate_v1_connection(c: &mut toml::Table, identities: &mut V1Identities) {
    use toml::{Table, Value};
    let user = match c.remove("user") {
        Some(Value::String(u)) => u,
        _ => String::new(),
    };
    let save = c
        .remove("save_password")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let identity = c
        .remove("identity")
        .and_then(|id| identities.for_user(id.as_str()?, &user));
    let mut creds = Table::new();
    match identity {
        Some(id) => {
            creds.insert("type".into(), "identity".into());
            creds.insert("id".into(), id.into());
        }
        None => {
            let mut auth = Table::new();
            auth.insert("type".into(), "password".into());
            auth.insert("save".into(), save.into());
            creds.insert("type".into(), "own".into());
            creds.insert("username".into(), user.into());
            creds.insert("auth".into(), Value::Table(auth));
        }
    }
    c.insert("credentials".into(), Value::Table(creds));
}

impl Profile {
    /// Ids that secrets are stored under (connections and identities).
    pub fn secret_owners(&self) -> impl Iterator<Item = Uuid> + '_ {
        let conns = self.connections.iter().map(|c| c.id);
        conns.chain(self.identities.iter().map(|i| i.id))
    }

    /// Connections that use identity `id`.
    pub fn users_of(&self, id: Uuid) -> impl Iterator<Item = &Connection> + '_ {
        self.connections
            .iter()
            .filter(move |c| c.identity() == Some(id))
    }

    /// Removes identity `id`. Its connections switch to own credentials
    /// with the identity's user name and a password that is asked on
    /// connect. Returns the removed identity (its secrets are the caller's
    /// to delete).
    pub fn remove_identity(&mut self, id: Uuid) -> Option<Identity> {
        let ix = self.identities.iter().position(|i| i.id == id)?;
        let ident = self.identities.remove(ix);
        for c in &mut self.connections {
            if c.identity() == Some(id) {
                c.credentials = Credentials::Own(Login {
                    username: ident.login.username.clone(),
                    ..Login::default()
                });
            }
        }
        Some(ident)
    }

    /// Gives every folder, identity and connection a new id and remaps the
    /// references between them. Returns the (old, new) pairs of the secret
    /// owners, so their secrets can be copied. A copied profile must not
    /// share ids with its original: secrets are keyed by id, so deleting
    /// a connection in one would delete the other's saved password.
    pub fn renew_ids(&mut self) -> Vec<(Uuid, Uuid)> {
        // Old id -> new id, for the references below.
        let mut map = HashMap::new();
        let mut renew = |id: &mut Uuid| {
            let new = Uuid::new_v4();
            map.insert(*id, new);
            let pair = (*id, new);
            *id = new;
            pair
        };
        for f in &mut self.folders {
            renew(&mut f.id);
        }
        let mut owners: Vec<(Uuid, Uuid)> = self
            .identities
            .iter_mut()
            .map(|i| renew(&mut i.id))
            .collect();
        owners.extend(self.connections.iter_mut().map(|c| renew(&mut c.id)));
        // A dangling reference keeps its old value; it matched nothing before
        // and matches nothing now.
        let remap = |r: &mut Option<Uuid>| {
            if let Some(new) = r.and_then(|id| map.get(&id)) {
                *r = Some(*new);
            }
        };
        for f in &mut self.folders {
            remap(&mut f.parent);
        }
        for c in &mut self.connections {
            if let Credentials::Identity { id } = &mut c.credentials
                && let Some(new) = map.get(id)
            {
                *id = *new;
            }
            remap(&mut c.folder);
            remap(&mut c.jump_host);
        }
        owners
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: &str = r#"
version = 1

[[identities]]
id = "11111111-1111-1111-1111-111111111111"
name = "laptop"
public_key = "ssh-ed25519 AAAA"
[identities.kind]
type = "file"
path = 'C:\Users\x\.ssh\id_ed25519'

[[identities]]
id = "22222222-2222-2222-2222-222222222222"
name = "stored"
[identities.kind]
type = "imported"

[[identities]]
id = "33333333-3333-3333-3333-333333333333"
name = "agent"
[identities.kind]
type = "agent"

[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000001"
host = "a"
user = "root"
identity = "11111111-1111-1111-1111-111111111111"

[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000002"
host = "b"
user = "deploy"
identity = "22222222-2222-2222-2222-222222222222"

[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000003"
host = "c"
user = "admin"
identity = "22222222-2222-2222-2222-222222222222"

[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000004"
host = "d"
user = "pi"
save_password = true

[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000005"
host = "e"
user = "x"
identity = "99999999-9999-9999-9999-999999999999"
"#;

    fn uuid(s: &str) -> Uuid {
        Uuid::parse_str(s).unwrap()
    }

    #[test]
    fn v1_profile_converts_to_v2() {
        let p: Profile = toml::from_str(V1).unwrap();
        assert_eq!(p.version, PROFILE_VERSION);
        let laptop = &p.identities[0];
        assert_eq!(laptop.login.username, "root");
        assert_eq!(
            laptop.login.auth,
            Auth::Key {
                source: KeySource::File {
                    path: r"C:\Users\x\.ssh\id_ed25519".into()
                },
                save_passphrase: false
            }
        );
        assert_eq!(laptop.login.public_key.as_deref(), Some("ssh-ed25519 AAAA"));
        let stored = &p.identities[1];
        assert_eq!(stored.login.username, "deploy");
        assert!(matches!(
            stored.login.auth,
            Auth::Key {
                source: KeySource::Imported,
                ..
            }
        ));
        // Unused identity: no user name.
        assert_eq!(p.identities[2].login.auth, Auth::Agent);
        assert_eq!(p.identities[2].login.username, "");
        // "admin" used the imported key too: a copy for that user, whose
        // secrets the caller copies.
        assert_eq!(p.identities.len(), 4);
        let copy = &p.identities[3];
        assert_eq!(copy.name, "stored (admin)");
        assert_eq!(copy.login.username, "admin");
        assert_eq!(p.migrated_secrets, vec![(stored.id, copy.id)]);

        let c = &p.connections;
        assert_eq!(c[0].credentials, Credentials::Identity { id: laptop.id });
        assert_eq!(c[1].credentials, Credentials::Identity { id: stored.id });
        assert_eq!(c[2].credentials, Credentials::Identity { id: copy.id });
        assert_eq!(
            c[3].credentials,
            Credentials::Own(Login {
                username: "pi".into(),
                auth: Auth::Password { save: true },
                public_key: None,
            })
        );
        // Dangling identity reference: own credentials, password asked.
        assert_eq!(
            c[4].credentials,
            Credentials::Own(Login {
                username: "x".into(),
                ..Login::default()
            })
        );
    }

    #[test]
    fn v2_round_trip_is_stable() {
        let p: Profile = toml::from_str(V1).unwrap();
        let text = toml::to_string_pretty(&p).unwrap();
        assert!(!text.contains("save_password"), "{text}");
        let again: Profile = toml::from_str(&text).unwrap();
        assert!(again.migrated_secrets.is_empty());
        assert_eq!(again.identities, p.identities);
        assert_eq!(again.connections, p.connections);
        assert_eq!(
            uuid("11111111-1111-1111-1111-111111111111"),
            p.identities[0].id
        );
    }

    #[test]
    fn shell_integration_defaults_for_old_files() {
        let old: Profile = toml::from_str(V1).unwrap();
        assert!(
            old.connections
                .iter()
                .all(|c| c.shell_integration == ShellIntegrationMode::Default)
        );
        let text = toml::to_string_pretty(&old).unwrap();
        assert!(!text.contains("shell_integration"), "{text}");
        let s: Settings = toml::from_str("").unwrap();
        assert_eq!(s.shell_integration, ShellIntegration::Automatic);
        // A stored choice wins over the default, in the settings and per
        // connection.
        for (text, mode) in [
            ("off", ShellIntegration::Off),
            ("manual", ShellIntegration::Manual),
        ] {
            let s: Settings = toml::from_str(&format!("shell_integration = \"{text}\"")).unwrap();
            assert_eq!(s.shell_integration, mode);
            let again: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
            assert_eq!(again.shell_integration, mode);
        }
        assert_eq!(
            ShellIntegrationMode::Off.resolve(ShellIntegration::Automatic),
            ShellIntegration::Off
        );
        assert_eq!(s.command_notify_secs, 10);
        assert!(!s.command_in_system_notifications);
    }

    #[test]
    fn corrections_default_for_old_files() {
        // On in files from before the setting, and off stays off.
        let old: Settings = toml::from_str("shell_integration = \"off\"").unwrap();
        assert!(old.suggest_corrections);
        let off: Settings = toml::from_str("suggest_corrections = false").unwrap();
        assert!(!off.suggest_corrections);
        let again: Settings = toml::from_str(&toml::to_string(&off).unwrap()).unwrap();
        assert!(!again.suggest_corrections);
    }

    #[test]
    fn macros_round_trip_and_old_files_load() {
        // A file from before macros: none anywhere, Enter defaults to on.
        let old: Profile = toml::from_str(V1).unwrap();
        assert!(old.macros.is_empty());
        assert!(old.connections.iter().all(|c| c.macros.is_empty()));
        let text = toml::to_string_pretty(&old).unwrap();
        assert!(!text.contains("macros"), "{text}");
        let partial: Macro = toml::from_str("name = \"x\"").unwrap();
        assert!(partial.enter);
        assert!(!partial.confirm);
        // Off is not written, so unchanged macros keep their old form.
        assert!(!toml::to_string(&partial).unwrap().contains("confirm"));

        let mac = |name: &str| Macro {
            name: name.into(),
            text: "cd /var/log\ntail -f {input:File}".into(),
            enter: false,
            shortcut: Some("ctrl-alt-l".into()),
            icon: Some("linux".into()),
            confirm: true,
        };
        let folder = Folder {
            name: "f".into(),
            macros: vec![mac("folder")],
            ..Folder::default()
        };
        let p = Profile {
            folders: vec![folder.clone()],
            connections: vec![Connection {
                host: "h".into(),
                folder: Some(folder.id),
                macros: vec![mac("own"), Macro::default()],
                ..Connection::default()
            }],
            macros: vec![mac("global")],
            ..Profile::default()
        };
        let text = toml::to_string_pretty(&p).unwrap();
        let again: Profile = toml::from_str(&text).unwrap();
        assert_eq!(again, p, "{text}");
    }

    #[test]
    fn jump_hosts_and_forwards_are_optional_and_round_trip() {
        // A file from before jump hosts and forwards loads without them and
        // is written back without the new keys.
        let old: Profile = toml::from_str(V1).unwrap();
        assert!(
            old.connections
                .iter()
                .all(|c| c.jump_host.is_none() && c.forwards.is_empty())
        );
        let text = toml::to_string_pretty(&old).unwrap();
        assert!(
            !text.contains("jump_host") && !text.contains("forwards"),
            "{text}"
        );
        assert_eq!(old.version, PROFILE_VERSION);

        let jump = Connection {
            host: "bastion".into(),
            ..Connection::default()
        };
        let target = Connection {
            host: "db".into(),
            jump_host: Some(jump.id),
            forwards: vec![
                Forward {
                    bind_port: 5432,
                    host: "localhost".into(),
                    port: 5432,
                    ..Forward::default()
                },
                Forward {
                    kind: ForwardKind::Dynamic,
                    bind_address: "0.0.0.0".into(),
                    bind_port: 1080,
                    allow_public: true,
                    ..Forward::default()
                },
                Forward {
                    kind: ForwardKind::Remote,
                    bind_port: 9000,
                    host: "127.0.0.1".into(),
                    port: 3000,
                    ..Forward::default()
                },
            ],
            ..Connection::default()
        };
        let p = Profile {
            connections: vec![jump, target],
            ..Profile::default()
        };
        let text = toml::to_string_pretty(&p).unwrap();
        let again: Profile = toml::from_str(&text).unwrap();
        assert_eq!(again, p, "{text}");
        // A partial forward table takes the defaults (loopback).
        let f: Forward = toml::from_str("bind_port = 8080").unwrap();
        assert_eq!(f.bind(), LOOPBACK);
        assert_eq!(f.kind, ForwardKind::Local);
    }

    fn named(name: &str) -> Connection {
        Connection {
            name: name.into(),
            host: format!("{name}.example"),
            ..Connection::default()
        }
    }

    #[test]
    fn jump_chain_orders_hops_outermost_first() {
        let a = named("a");
        let mut b = named("b");
        b.jump_host = Some(a.id);
        let mut c = named("c");
        c.jump_host = Some(b.id);
        let conns = vec![a.clone(), b.clone(), c.clone()];
        let ids = |v: Vec<&Connection>| v.iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids(jump_chain(&c, &conns).unwrap()), vec![a.id, b.id]);
        assert_eq!(ids(jump_chain(&b, &conns).unwrap()), vec![a.id]);
        assert!(jump_chain(&a, &conns).unwrap().is_empty());
    }

    #[test]
    fn jump_chain_rejects_cycles_and_missing_hosts() {
        let mut a = named("a");
        let mut b = named("b");
        b.jump_host = Some(a.id);
        a.jump_host = Some(b.id);
        let conns = vec![a.clone(), b.clone()];
        assert_eq!(
            jump_chain(&a, &conns),
            Err(JumpError::Cycle(vec!["a".into(), "b".into(), "a".into()]))
        );
        // Self reference.
        let mut s = named("s");
        s.jump_host = Some(s.id);
        assert_eq!(
            jump_chain(&s, std::slice::from_ref(&s)),
            Err(JumpError::Cycle(vec!["s".into(), "s".into()]))
        );
        // A cycle further up the chain that does not include `c`.
        let mut c = named("c");
        c.jump_host = Some(a.id);
        assert_eq!(
            jump_chain(&c, &conns),
            Err(JumpError::Cycle(vec![
                "c".into(),
                "a".into(),
                "b".into(),
                "a".into()
            ]))
        );
        // Unsaved edit: `b` no longer jumps through `a`, the stored copy does.
        let mut edited = b.clone();
        edited.jump_host = None;
        let mut a2 = a.clone();
        a2.jump_host = Some(b.id);
        assert!(
            jump_chain(&edited, &[a2.clone(), b.clone()])
                .unwrap()
                .is_empty()
        );
        let mut d = named("d");
        d.jump_host = Some(Uuid::new_v4());
        assert_eq!(jump_chain(&d, &conns), Err(JumpError::Missing));
    }

    #[test]
    fn jump_chain_has_a_length_limit() {
        let mut conns: Vec<Connection> = Vec::new();
        for i in 0..=MAX_JUMPS + 1 {
            let mut c = named(&i.to_string());
            c.jump_host = conns.last().map(|p: &Connection| p.id);
            conns.push(c);
        }
        let last = conns.last().unwrap();
        assert_eq!(jump_chain(last, &conns), Err(JumpError::TooLong));
        assert_eq!(
            jump_chain(&conns[MAX_JUMPS], &conns).unwrap().len(),
            MAX_JUMPS
        );
    }

    #[test]
    fn jump_chain_rejects_ftp_hops() {
        let mut files = named("files");
        files.protocol = Protocol::Ftp;
        let mut c = named("c");
        c.jump_host = Some(files.id);
        assert_eq!(
            jump_chain(&c, &[files.clone(), c.clone()]),
            Err(JumpError::NotSsh("files".into()))
        );
    }

    #[test]
    fn jump_problems_lists_only_broken_ssh_connections() {
        let a = named("a");
        let mut ok = named("ok");
        ok.jump_host = Some(a.id);
        let mut gone = named("gone");
        gone.jump_host = Some(Uuid::new_v4());
        let mut x = named("x");
        let mut y = named("y");
        x.jump_host = Some(y.id);
        y.jump_host = Some(x.id);
        let mut via_x = named("via_x");
        via_x.jump_host = Some(x.id);
        let mut ftp = named("ftp");
        ftp.protocol = Protocol::Ftps;
        let mut via_ftp = named("via_ftp");
        via_ftp.jump_host = Some(ftp.id);
        // An FTP connection with a stale jump host (hand-edited) is ignored.
        let mut ftp_stale = named("ftp_stale");
        ftp_stale.protocol = Protocol::Ftp;
        ftp_stale.jump_host = Some(Uuid::new_v4());
        let conns = vec![
            a,
            ok.clone(),
            gone.clone(),
            x.clone(),
            y.clone(),
            via_x.clone(),
            ftp,
            via_ftp.clone(),
            ftp_stale,
        ];
        let p = jump_problems(&conns);
        assert_eq!(p.len(), 5, "{p:?}");
        assert!(!p.contains_key(&ok.id));
        assert_eq!(p[&gone.id], JumpError::Missing);
        assert_eq!(
            p[&x.id],
            JumpError::Cycle(vec!["x".into(), "y".into(), "x".into()])
        );
        assert_eq!(
            p[&via_x.id],
            JumpError::Cycle(vec!["via_x".into(), "x".into(), "y".into(), "x".into()])
        );
        assert_eq!(p[&via_ftp.id], JumpError::NotSsh("ftp".into()));
        assert!(jump_problems(&[named("plain")]).is_empty());
    }

    #[test]
    fn renew_ids_remaps_jump_hosts() {
        let a = named("a");
        let mut b = named("b");
        b.jump_host = Some(a.id);
        let mut p = Profile {
            connections: vec![a, b],
            ..Profile::default()
        };
        p.renew_ids();
        assert_eq!(p.connections[1].jump_host, Some(p.connections[0].id));
    }

    #[test]
    fn forward_problems() {
        let ok = Forward {
            bind_port: 8080,
            host: "db".into(),
            port: 5432,
            ..Forward::default()
        };
        assert_eq!(ok.problem(), None);
        let with = |f: fn(&mut Forward)| {
            let mut x = ok.clone();
            f(&mut x);
            x.problem()
        };
        assert_eq!(with(|f| f.bind_port = 0), Some("forward.error.bind_port"));
        assert_eq!(with(|f| f.port = 0), Some("forward.error.port"));
        assert_eq!(with(|f| f.host = " ".into()), Some("forward.error.host"));
        assert_eq!(
            with(|f| f.bind_address = "0.0.0.0".into()),
            Some("forward.error.public")
        );
        assert_eq!(
            with(|f| {
                f.bind_address = "0.0.0.0".into();
                f.allow_public = true;
            }),
            None
        );
        assert_eq!(
            with(|f| {
                f.kind = ForwardKind::Dynamic;
                f.host.clear();
                f.port = 0;
            }),
            None
        );
        for a in ["", "localhost", "127.0.0.1", "127.1.2.3", "::1", "[::1]"] {
            assert!(is_loopback(a), "{a}");
        }
        for a in ["0.0.0.0", "::", "192.168.1.5", "example.com"] {
            assert!(!is_loopback(a), "{a}");
        }
    }

    #[test]
    fn connections_without_protocol_load_as_ssh_and_stay_unchanged() {
        // A version 2 file from before file transfer.
        let old = r#"
version = 2

[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000001"
name = "web"
host = "web.example"
port = 22

[connections.credentials]
type = "own"
username = "root"

[connections.credentials.auth]
type = "password"
save = true
"#;
        let p: Profile = toml::from_str(old).unwrap();
        assert!(p.migrated_secrets.is_empty());
        assert_eq!(p.connections[0].protocol, Protocol::Ssh);
        assert_eq!(p.connections[0].tls_pin, None);
        assert!(!p.connections[0].skip_plain_warning);
        let text = toml::to_string_pretty(&p).unwrap();
        assert!(!text.contains("protocol"), "{text}");
        assert!(!text.contains("tls_pin"), "{text}");
        assert!(!text.contains("skip_plain_warning"), "{text}");
        assert!(!text.contains("rdp"), "{text}");
        // And a version 1 file converts as before, all SSH.
        let v1: Profile = toml::from_str(V1).unwrap();
        assert!(v1.connections.iter().all(|c| c.protocol == Protocol::Ssh));
    }

    #[test]
    fn ftp_connections_round_trip() {
        let mk = |protocol: Protocol, pin: Option<&str>| Connection {
            host: "files.example".into(),
            port: protocol.default_port(),
            protocol,
            tls_pin: pin.map(str::to_string),
            credentials: Credentials::Own(Login {
                username: "up".into(),
                auth: Auth::Password { save: true },
                public_key: None,
            }),
            ..Connection::default()
        };
        let mut plain = mk(Protocol::Ftp, None);
        plain.skip_plain_warning = true;
        let p = Profile {
            connections: vec![
                mk(Protocol::Ftps, Some("AB:CD")),
                mk(Protocol::FtpsImplicit, None),
                plain,
            ],
            ..Profile::default()
        };
        let text = toml::to_string_pretty(&p).unwrap();
        assert_eq!(
            text.matches("skip_plain_warning = true").count(),
            1,
            "{text}"
        );
        assert!(text.contains("protocol = \"ftps_implicit\""), "{text}");
        assert!(text.contains("tls_pin = \"AB:CD\""), "{text}");
        assert!(!text.contains("password ="), "{text}");
        let again: Profile = toml::from_str(&text).unwrap();
        assert_eq!(again, p);
        assert_eq!(again.connections[1].port, 990);
        assert!(again.connections[2].protocol.is_plain());
    }

    #[test]
    fn rdp_connections_round_trip() {
        let mut c = Connection {
            host: "desk.example".into(),
            port: Protocol::Rdp.default_port(),
            protocol: Protocol::Rdp,
            tls_pin: Some("AB:CD".into()),
            credentials: Credentials::Own(Login {
                username: "bob".into(),
                auth: Auth::Password { save: true },
                public_key: None,
            }),
            ..Connection::default()
        };
        // Defaults are not written.
        let p = Profile {
            connections: vec![c.clone()],
            ..Profile::default()
        };
        let text = toml::to_string_pretty(&p).unwrap();
        assert!(text.contains("protocol = \"rdp\""), "{text}");
        assert!(text.contains("port = 3389"), "{text}");
        assert!(!text.contains("[connections.rdp]"), "{text}");
        assert_eq!(toml::from_str::<Profile>(&text).unwrap(), p);
        c.rdp = RdpOptions {
            domain: "CORP".into(),
            width: 1920,
            height: 1080,
            color_depth: 16,
            clipboard: false,
        };
        let p = Profile {
            connections: vec![c],
            ..Profile::default()
        };
        let text = toml::to_string_pretty(&p).unwrap();
        assert!(text.contains("domain = \"CORP\""), "{text}");
        let again: Profile = toml::from_str(&text).unwrap();
        assert_eq!(again, p);
        assert_eq!(again.connections[0].rdp.fixed_size(), Some((1920, 1080)));
        assert_eq!(again.connections[0].rdp.color_depth(), 16);
    }

    #[test]
    fn rdp_options_fill_in_missing_fields() {
        let old = r#"
[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000002"
host = "desk"
port = 3389
protocol = "rdp"

[connections.rdp]
domain = "CORP"
color_depth = 7

[connections.credentials]
type = "own"
username = "bob"

[connections.credentials.auth]
type = "password"
save = false
"#;
        let p: Profile = toml::from_str(old).unwrap();
        let r = &p.connections[0].rdp;
        assert_eq!(r.domain, "CORP");
        assert!(r.clipboard);
        assert_eq!(r.fixed_size(), None);
        // Unknown depth: 32.
        assert_eq!(r.color_depth(), 32);
    }

    #[test]
    fn protocol_kinds() {
        assert!(Protocol::Rdp.password_only() && !Protocol::Rdp.is_ftp());
        assert!(Protocol::Rdp.uses_tls_pin() && Protocol::Ftps.uses_tls_pin());
        assert!(!Protocol::Ftp.uses_tls_pin() && !Protocol::Ssh.uses_tls_pin());
        assert!(Protocol::Ftp.is_ftp() && !Protocol::Ssh.is_ftp());
        assert_eq!(Protocol::Rdp.scheme(), "rdp");
    }

    #[test]
    fn empty_file_is_current_version() {
        let p: Profile = toml::from_str("").unwrap();
        assert_eq!(p, Profile::default());
    }

    #[test]
    fn deleting_an_identity_moves_its_connections_to_own_credentials() {
        let ident = Identity {
            name: "work".into(),
            login: Login {
                username: "deploy".into(),
                auth: Auth::Agent,
                public_key: None,
            },
            ..Identity::default()
        };
        let other = Identity::default();
        let using = Connection {
            credentials: Credentials::Identity { id: ident.id },
            ..Connection::default()
        };
        let unrelated = Connection {
            credentials: Credentials::Identity { id: other.id },
            ..Connection::default()
        };
        let mut p = Profile {
            identities: vec![ident.clone(), other.clone()],
            connections: vec![using, unrelated],
            ..Profile::default()
        };
        assert_eq!(p.users_of(ident.id).count(), 1);
        let removed = p.remove_identity(ident.id).unwrap();
        assert_eq!(removed.id, ident.id);
        assert_eq!(p.identities, vec![other.clone()]);
        assert_eq!(
            p.connections[0].credentials,
            Credentials::Own(Login {
                username: "deploy".into(),
                auth: Auth::Password { save: false },
                public_key: None,
            })
        );
        assert_eq!(
            p.connections[1].credentials,
            Credentials::Identity { id: other.id }
        );
        assert!(p.remove_identity(ident.id).is_none());
    }

    #[test]
    fn ftp_settings_default_for_old_config() {
        let old =
            "version = 1\nactive_profile = \"default\"\n\n[settings]\nconfirm_close = false\n";
        let c: Config = toml::from_str(old).unwrap();
        assert_eq!(c.settings.ftps_pin_mode, PinMode::Lenient);
        assert_eq!(c.settings.plain_ftp_warning, PlainFtpWarning::OncePerRun);
        assert!(!c.settings.confirm_close);
        let mut c = Config::default();
        c.settings.ftps_pin_mode = PinMode::Strict;
        c.settings.plain_ftp_warning = PlainFtpWarning::Never;
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("ftps_pin_mode = \"strict\""), "{text}");
        assert!(text.contains("plain_ftp_warning = \"never\""), "{text}");
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), c);
    }

    #[test]
    fn sftp_round_trips_and_old_profiles_stay_ssh() {
        let mut c = named("files");
        c.protocol = Protocol::Sftp;
        c.port = Protocol::Sftp.default_port();
        let p = Profile {
            connections: vec![c.clone()],
            ..Profile::default()
        };
        let text = toml::to_string(&p).unwrap();
        assert!(text.contains("protocol = \"sftp\""), "{text}");
        let back: Profile = toml::from_str(&text).unwrap();
        assert_eq!(back.connections[0], c);
        // No protocol key: SSH, as before.
        let old = "[[connections]]\nid = \"aaaaaaaa-0000-0000-0000-000000000009\"\nhost = \"h\"\nport = 22\n";
        let old: Profile = toml::from_str(old).unwrap();
        assert_eq!(old.connections[0].protocol, Protocol::Ssh);
    }

    #[test]
    fn sftp_protocol_helpers() {
        let s = Protocol::Sftp;
        assert!(s.uses_ssh() && s.is_sftp() && s.can_jump() && !s.is_ssh());
        assert!(!s.password_only() && !s.is_ftp() && !s.uses_tls_pin() && !s.is_plain());
        assert_eq!((s.default_port(), s.scheme()), (22, "sftp"));
        assert!(Protocol::Ftp.is_ftp() && !Protocol::Ssh.is_ftp());
        assert!(!Protocol::Ftp.can_jump() && !Protocol::Rdp.can_jump());
    }

    #[test]
    fn sftp_uses_jump_hosts_but_is_never_one() {
        let ssh = named("ssh");
        let mut files = named("files");
        files.protocol = Protocol::Sftp;
        files.jump_host = Some(ssh.id);
        let conns = vec![ssh.clone(), files.clone()];
        assert_eq!(jump_chain(&files, &conns).unwrap().len(), 1);
        // SFTP as a hop is refused, for SSH and SFTP targets alike.
        let mut via = named("via");
        via.jump_host = Some(files.id);
        let mut via_sftp = via.clone();
        via_sftp.protocol = Protocol::Sftp;
        let conns = vec![ssh, files.clone(), via.clone(), via_sftp.clone()];
        assert_eq!(
            jump_chain(&via, &conns),
            Err(JumpError::NotSsh("files".into()))
        );
        let problems = jump_problems(&conns);
        assert!(problems.contains_key(&via.id) && problems.contains_key(&via_sftp.id));
        assert!(!problems.contains_key(&files.id));
    }
}
