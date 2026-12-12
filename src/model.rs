//! Data model: app-wide config and per-profile connection data.
//! Contains no secrets. Every field has a serde default so older files load.

// Not wired into the UI yet (later tasks consume it).
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    pub id: Uuid,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub identity: Option<Uuid>,
    pub folder: Option<Uuid>,
    pub color: Option<TagColor>,
    pub note: String,
    pub startup_command: String,
    /// 0 = off.
    pub keepalive_secs: u32,
    pub save_password: bool,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            host: String::new(),
            port: 22,
            user: String::new(),
            identity: None,
            folder: None,
            color: None,
            note: String::new(),
            startup_command: String::new(),
            keepalive_secs: 30,
            save_password: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
    pub parent: Option<Uuid>,
}

impl Default for Folder {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            parent: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum IdentityKind {
    /// Private key lives in Credential Manager, referenced by identity id.
    Imported,
    File {
        path: PathBuf,
    },
    #[default]
    Agent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Identity {
    pub id: Uuid,
    pub name: String,
    pub kind: IdentityKind,
    pub public_key: Option<String>,
}

impl Default for Identity {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            kind: IdentityKind::default(),
            public_key: None,
        }
    }
}

/// One file per profile; the unit that gets exported/shared later. No secrets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub version: u32,
    pub folders: Vec<Folder>,
    pub identities: Vec<Identity>,
    pub connections: Vec<Connection>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            version: 1,
            folders: Vec::new(),
            identities: Vec::new(),
            connections: Vec::new(),
        }
    }
}

impl Profile {
    /// Ids that secrets are stored under (connections and identities).
    pub fn secret_owners(&self) -> impl Iterator<Item = Uuid> + '_ {
        let conns = self.connections.iter().map(|c| c.id);
        conns.chain(self.identities.iter().map(|i| i.id))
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
            remap(&mut c.identity);
            remap(&mut c.folder);
        }
        owners
    }
}
