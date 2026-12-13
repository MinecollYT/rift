//! Data model: app-wide config and per-profile connection data.
//! Contains no secrets. Every field has a serde default so older files load.

// Not wired into the UI yet (later tasks consume it).
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::widgets::config::{CustomWidget, WidgetSettings};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    En,
    De,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyMode {
    #[default]
    WindowsTerminal,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    #[default]
    Bar,
    Block,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bell {
    None,
    #[default]
    Visual,
    Sound,
}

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
    pub font_family: String,
    pub font_size: f32,
    pub scrollback: usize,
    pub copy_mode: CopyMode,
    pub search_direction: SearchDirection,
    pub check_updates: bool,
    /// `None` = Rift purple.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<Rgba>,
    pub line_height: f32,
    pub cursor: CursorStyle,
    pub cursor_blink: bool,
    pub bell: Bell,
    pub default_port: u16,
    pub default_user: String,
    pub default_keepalive_secs: u32,
    pub connect_timeout_secs: u32,
    /// Keep decrypted private keys in memory until Rift exits so later
    /// connects skip the passphrase and the KDF. Never on disk. Off by default.
    pub remember_unlocked_keys: bool,
    pub confirm_close: bool,
    pub keymap_preset: KeymapPreset,
    /// `None` value = action explicitly unbound.
    #[serde(with = "overrides")]
    pub keymap_overrides: BTreeMap<Action, Option<String>>,
    /// Server widgets (sidebar area, status bar).
    pub widgets: WidgetSettings,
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
            confirm_close: true,
            keymap_preset: KeymapPreset::default(),
            keymap_overrides: BTreeMap::new(),
            widgets: WidgetSettings::default(),
        }
    }
}

/// App-wide config, never shared.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub settings: Settings,
    pub active_profile: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            settings: Settings::default(),
            active_profile: "default".into(),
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
}

impl Default for Macro {
    fn default() -> Self {
        Self {
            name: String::new(),
            text: String::new(),
            enter: true,
            shortcut: None,
            icon: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    pub id: Uuid,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub credentials: Credentials,
    pub folder: Option<Uuid>,
    pub color: Option<TagColor>,
    pub note: String,
    pub startup_command: String,
    /// 0 = off.
    pub keepalive_secs: u32,
    /// Icon id from `ui::conn_icons`; `None` (or unknown) = the server icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The connection's own macros (listed before its folder's).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub macros: Vec<Macro>,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            host: String::new(),
            port: 22,
            credentials: Credentials::default(),
            folder: None,
            color: None,
            note: String::new(),
            startup_command: String::new(),
            keepalive_secs: 30,
            icon: None,
            macros: Vec::new(),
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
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

/// Current profile file format. 1: user and password flag on the
/// connection, identities were keys only.
pub const PROFILE_VERSION: u32 = 2;

/// One file per profile; the unit that gets exported/shared later. No secrets.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Profile {
    pub version: u32,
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
            folders: Vec::new(),
            identities: Vec::new(),
            connections: Vec::new(),
            custom_widgets: Vec::new(),
            macros: Vec::new(),
            migrated_secrets: Vec::new(),
        }
    }
}

/// The stored fields, read after an old file was converted.
#[derive(Deserialize)]
#[serde(default)]
struct ProfileFile {
    version: u32,
    folders: Vec<Folder>,
    identities: Vec<Identity>,
    connections: Vec<Connection>,
    custom_widgets: Vec<CustomWidget>,
    macros: Vec<Macro>,
}

impl Default for ProfileFile {
    fn default() -> Self {
        Self {
            // A file without a version predates the field: version 1.
            version: 1,
            folders: Vec::new(),
            identities: Vec::new(),
            connections: Vec::new(),
            custom_widgets: Vec::new(),
            macros: Vec::new(),
        }
    }
}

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
            version: f.version.max(PROFILE_VERSION),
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
    use toml::{Table, Value};
    let s = |v: &str| Value::String(v.into());
    let mut identities: Vec<Table> = match t.remove("identities") {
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
    for ident in &mut identities {
        let Some(Value::Table(kind)) = ident.remove("kind") else {
            continue;
        };
        let mut auth = Table::new();
        match kind.get("type").and_then(Value::as_str) {
            Some("imported") => {
                auth.insert("type".into(), s("key"));
                let mut src = Table::new();
                src.insert("kind".into(), s("imported"));
                auth.insert("source".into(), Value::Table(src));
            }
            Some("file") => {
                auth.insert("type".into(), s("key"));
                let mut src = Table::new();
                src.insert("kind".into(), s("file"));
                if let Some(p) = kind.get("path") {
                    src.insert("path".into(), p.clone());
                }
                auth.insert("source".into(), Value::Table(src));
            }
            _ => {
                auth.insert("type".into(), s("agent"));
            }
        }
        ident.insert("auth".into(), Value::Table(auth));
    }
    let id_of = |t: &Table| t.get("id").and_then(Value::as_str).map(str::to_string);
    // (identity id, user) -> identity id to use.
    let mut assigned: Vec<(String, String, String)> = Vec::new();
    let mut copies = Vec::new();
    let mut new_idents = Vec::new();
    if let Some(Value::Array(conns)) = t.get_mut("connections") {
        for conn in conns.iter_mut() {
            let Value::Table(c) = conn else { continue };
            let user = match c.remove("user") {
                Some(Value::String(u)) => u,
                _ => String::new(),
            };
            let save = c
                .remove("save_password")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let ident = c
                .remove("identity")
                .and_then(|v| v.as_str().map(str::to_string))
                .and_then(|id| {
                    identities
                        .iter()
                        .position(|i| id_of(i).as_deref() == Some(id.as_str()))
                });
            let mut creds = Table::new();
            match ident {
                Some(ix) => {
                    let orig = id_of(&identities[ix]).unwrap_or_default();
                    let target = if let Some((_, _, use_id)) =
                        assigned.iter().find(|(o, u, _)| *o == orig && *u == user)
                    {
                        use_id.clone()
                    } else if !assigned.iter().any(|(o, _, _)| *o == orig) {
                        identities[ix].insert("username".into(), s(&user));
                        assigned.push((orig.clone(), user.clone(), orig.clone()));
                        orig.clone()
                    } else {
                        let mut copy = identities[ix].clone();
                        let new_id = Uuid::new_v4();
                        let name = copy
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        copy.insert("id".into(), s(&new_id.to_string()));
                        copy.insert("name".into(), s(&format!("{name} ({user})")));
                        copy.insert("username".into(), s(&user));
                        if let Ok(old) = Uuid::parse_str(&orig) {
                            copies.push((old, new_id));
                        }
                        new_idents.push(copy);
                        assigned.push((orig.clone(), user.clone(), new_id.to_string()));
                        new_id.to_string()
                    };
                    creds.insert("type".into(), s("identity"));
                    creds.insert("id".into(), s(&target));
                }
                None => {
                    creds.insert("type".into(), s("own"));
                    creds.insert("username".into(), s(&user));
                    let mut auth = Table::new();
                    auth.insert("type".into(), s("password"));
                    auth.insert("save".into(), Value::Boolean(save));
                    creds.insert("auth".into(), Value::Table(auth));
                }
            }
            c.insert("credentials".into(), Value::Table(creds));
        }
    }
    identities.extend(new_idents);
    if !identities.is_empty() {
        t.insert(
            "identities".into(),
            Value::Array(identities.into_iter().map(Value::Table).collect()),
        );
    }
    t.insert("version".into(), Value::Integer(PROFILE_VERSION.into()));
    copies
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
        let mut map = std::collections::HashMap::new();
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
    fn macros_round_trip_and_old_files_load() {
        // A file from before macros: none anywhere, Enter defaults to on.
        let old: Profile = toml::from_str(V1).unwrap();
        assert!(old.macros.is_empty());
        assert!(old.connections.iter().all(|c| c.macros.is_empty()));
        let text = toml::to_string_pretty(&old).unwrap();
        assert!(!text.contains("macros"), "{text}");
        let partial: Macro = toml::from_str("name = \"x\"").unwrap();
        assert!(partial.enter);

        let mac = |name: &str| Macro {
            name: name.into(),
            text: "cd /var/log\ntail -f {input:File}".into(),
            enter: false,
            shortcut: Some("ctrl-alt-l".into()),
            icon: Some("linux".into()),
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
}
