//! What the welcome page decides, without its UI: which settings come with the
//! program the user is used to, which SSH keys are on this PC, and what "Get
//! started" will change. The page itself is `ui::welcome`.
//!
//! The values per program and their sources are listed in `docs/presets.md`. A
//! value without an official source is never set here.

use std::path::{Path, PathBuf};

use russh::keys::ssh_key::PublicKey;
use uuid::Uuid;

use crate::model::{
    Auth, Bell, CopyMode, CursorStyle, Identity, KeySource, KeymapPreset, Language, Login, Rgba,
    Settings, ShellIntegration, Theme,
};

/// "Where are you coming from?" choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Origin {
    #[default]
    WindowsTerminal,
    MobaXterm,
    RoyalTs,
    Putty,
    XPipe,
    Tmux,
    RiftDefault,
}

impl Origin {
    /// In the order of the list on the page.
    pub const ALL: [Origin; 7] = [
        Origin::WindowsTerminal,
        Origin::MobaXterm,
        Origin::RoyalTs,
        Origin::Putty,
        Origin::XPipe,
        Origin::Tmux,
        Origin::RiftDefault,
    ];

    /// Where this app keeps connections Rift can import directly. Royal TS
    /// needs an export file, tmux has none.
    pub fn import_source(self) -> Option<crate::import::Source> {
        use crate::import::Source;
        match self {
            Origin::WindowsTerminal => Some(Source::SshConfig),
            Origin::MobaXterm => Some(Source::MobaXterm),
            Origin::Putty => Some(Source::Putty),
            Origin::XPipe => Some(Source::XPipe),
            Origin::RoyalTs | Origin::Tmux | Origin::RiftDefault => None,
        }
    }

    /// Locale key of the label.
    pub fn label_key(self) -> &'static str {
        match self {
            Origin::WindowsTerminal => "welcome.origin.windows_terminal",
            Origin::MobaXterm => "welcome.origin.mobaxterm",
            Origin::RoyalTs => "welcome.origin.royal_ts",
            Origin::Putty => "welcome.origin.putty",
            Origin::XPipe => "welcome.origin.xpipe",
            Origin::Tmux => "welcome.origin.tmux",
            Origin::RiftDefault => "welcome.origin.rift",
        }
    }
}

/// Applies the documented values of `o` (table per origin in
/// `docs/presets.md`). Fields without a source stay untouched.
pub fn apply_origin(o: Origin, s: &mut Settings) {
    match o {
        Origin::WindowsTerminal => {
            s.copy_mode = CopyMode::WindowsTerminal;
            s.cursor = CursorStyle::Bar;
            s.bell = Bell::Sound;
            s.keymap_preset = KeymapPreset::WindowsTerminal;
        }
        Origin::MobaXterm => s.keymap_preset = KeymapPreset::MobaXterm,
        Origin::RoyalTs => s.keymap_preset = KeymapPreset::RoyalTs,
        Origin::Putty => {
            s.copy_mode = CopyMode::Putty;
            s.bell = Bell::Sound;
            s.keymap_preset = KeymapPreset::Putty;
        }
        Origin::Tmux => s.keymap_preset = KeymapPreset::Tmux,
        // No documented terminal defaults, or "Rift as it is".
        Origin::XPipe | Origin::RiftDefault => {}
    }
}

/// `*.pub` files in `ssh_dir`, sorted. Only names are listed, no file is
/// opened. A missing or unreadable folder gives an empty list.
pub fn discover_keys(ssh_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(ssh_dir) else {
        return Vec::new();
    };
    let mut keys: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pub"))
                && p.file_stem().is_some_and(|s| !s.is_empty())
        })
        .collect();
    keys.sort();
    keys
}

/// A key that "Get started" can add as an identity.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyPick {
    /// Becomes the name of the identity: the file name, or the comment of an
    /// agent key.
    pub name: String,
    /// Key file or agent.
    pub auth: Auth,
    /// OpenSSH one-line public key.
    pub public_key: String,
    /// Ticked on the page.
    pub checked: bool,
}

/// Whether a discovered key starts ticked: only standard OpenSSH key names
/// (`id_*`, e.g. `id_ed25519`). Other keys (e.g. release-signing keys) are
/// listed unticked, so they do not become SSH identities by accident.
pub fn preselect(key_name: &str) -> bool {
    key_name.starts_with("id_")
}

/// Turns a discovered `.pub` file into a pick, reading only that `.pub`.
/// `None` for an unreadable or invalid public key, or a `.pub` without its
/// private sibling (it could not be used to log in).
pub fn pick_from_pub(pub_path: &Path) -> Option<KeyPick> {
    let private = pub_path.with_extension("");
    if !private.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(pub_path).ok()?;
    let key = PublicKey::from_openssh(text.trim()).ok()?;
    let name = private.file_name()?.to_string_lossy().into_owned();
    Some(KeyPick {
        checked: preselect(&name),
        name,
        auth: Auth::Key {
            source: KeySource::File { path: private },
            save_passphrase: false,
        },
        public_key: key.to_openssh().ok()?,
    })
}

/// Everything the welcome page collects until "Get started".
#[derive(Debug, Clone, PartialEq)]
pub struct WelcomeState {
    /// The settings before the page opened. The picks are only applied to a
    /// copy (see [`Self::settings`]), so another origin does not leave values
    /// of the one picked before.
    base: Settings,
    pub origin: Origin,
    pub language: Language,
    pub theme: Theme,
    pub accent: Option<Rgba>,
    pub font_family: String,
    pub font_size: f32,
    pub file_keys: Vec<KeyPick>,
    pub agent_keys: Vec<KeyPick>,
    /// `None` = keep the current config folder.
    pub config_dir: Option<PathBuf>,
    /// Shell integration of connections that do not choose their own.
    /// Preselected is what the settings say.
    pub shell_integration: ShellIntegration,
}

/// What Get started changes, for the summary under the button.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Keymap(KeymapPreset),
    CopyMode(CopyMode),
    Cursor(CursorStyle),
    Bell(Bell),
    Language(Language),
    Theme(Theme),
    Accent,
    Font(String, f32),
    Identities(usize),
    ConfigDir(PathBuf),
    ShellIntegration(ShellIntegration),
}

impl WelcomeState {
    /// Windows Terminal preselected, everything else as in `base`.
    pub fn new(base: Settings) -> Self {
        Self {
            origin: Origin::default(),
            language: base.language,
            theme: base.theme,
            accent: base.accent,
            font_family: base.font_family.clone(),
            font_size: base.font_size,
            file_keys: Vec::new(),
            agent_keys: Vec::new(),
            config_dir: None,
            shell_integration: base.shell_integration,
            base,
        }
    }

    /// The settings the page started with.
    pub fn base(&self) -> &Settings {
        &self.base
    }

    /// Settings with the origin preset and the look picks applied.
    pub fn settings(&self) -> Settings {
        let mut s = self.base.clone();
        apply_origin(self.origin, &mut s);
        s.language = self.language;
        s.theme = self.theme;
        s.accent = self.accent;
        s.font_family = self.font_family.clone();
        s.font_size = self.font_size;
        s.shell_integration = self.shell_integration;
        s
    }

    /// The ticked keys, files first.
    fn ticked(&self) -> impl Iterator<Item = &KeyPick> {
        self.file_keys
            .iter()
            .chain(&self.agent_keys)
            .filter(|k| k.checked)
    }

    /// Identities for the ticked keys, with the default user name.
    pub fn identities(&self) -> Vec<Identity> {
        let username = &self.base.default_user;
        self.ticked()
            .map(|k| Identity {
                id: Uuid::new_v4(),
                name: k.name.clone(),
                login: Login {
                    // Empty on a fresh install: asked on connect.
                    username: username.clone(),
                    auth: k.auth.clone(),
                    public_key: Some(k.public_key.clone()),
                },
            })
            .collect()
    }

    /// Differences to the starting settings, in display order.
    pub fn changes(&self) -> Vec<Change> {
        let (b, n) = (&self.base, self.settings());
        let mut out = Vec::new();
        if n.keymap_preset != b.keymap_preset {
            out.push(Change::Keymap(n.keymap_preset));
        }
        if n.copy_mode != b.copy_mode {
            out.push(Change::CopyMode(n.copy_mode));
        }
        if n.cursor != b.cursor {
            out.push(Change::Cursor(n.cursor));
        }
        if n.bell != b.bell {
            out.push(Change::Bell(n.bell));
        }
        if n.language != b.language {
            out.push(Change::Language(n.language));
        }
        if n.theme != b.theme {
            out.push(Change::Theme(n.theme));
        }
        if n.accent != b.accent {
            out.push(Change::Accent);
        }
        if n.font_family != b.font_family || n.font_size != b.font_size {
            out.push(Change::Font(n.font_family.clone(), n.font_size));
        }
        if n.shell_integration != b.shell_integration {
            out.push(Change::ShellIntegration(n.shell_integration));
        }
        let ids = self.ticked().count();
        if ids > 0 {
            out.push(Change::Identities(ids));
        }
        if let Some(dir) = &self.config_dir {
            out.push(Change::ConfigDir(dir.clone()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::generate_ed25519;

    #[test]
    fn windows_terminal_is_default_origin() {
        assert_eq!(Origin::default(), Origin::WindowsTerminal);
        assert_eq!(
            WelcomeState::new(Settings::default()).origin,
            Origin::WindowsTerminal
        );
    }

    #[test]
    fn origin_sets_keymap_preset() {
        let mut s = Settings::default();
        apply_origin(Origin::Putty, &mut s);
        assert_eq!(s.keymap_preset, KeymapPreset::Putty);
        assert_eq!(s.copy_mode, CopyMode::Putty);
        let mut s = Settings::default();
        apply_origin(Origin::Tmux, &mut s);
        assert_eq!(s.keymap_preset, KeymapPreset::Tmux);
        assert_eq!(s.copy_mode, CopyMode::default());
    }

    #[test]
    fn shell_integration_pick_is_applied() {
        let mut w = WelcomeState::new(Settings::default());
        // Automatic is preselected, and skipping the page keeps the defaults,
        // which is the same.
        assert_eq!(w.shell_integration, ShellIntegration::Automatic);
        assert_eq!(
            Settings::default().shell_integration,
            ShellIntegration::Automatic
        );
        w.shell_integration = ShellIntegration::Off;
        assert_eq!(w.settings().shell_integration, ShellIntegration::Off);
        assert!(
            w.changes()
                .contains(&Change::ShellIntegration(ShellIntegration::Off))
        );
        // Opened again later, the page starts from the stored choice.
        let stored = w.settings();
        assert_eq!(
            WelcomeState::new(stored).shell_integration,
            ShellIntegration::Off
        );
    }

    #[test]
    fn rift_default_changes_nothing() {
        let mut s = Settings::default();
        apply_origin(Origin::RiftDefault, &mut s);
        assert_eq!(s, Settings::default());
        // XPipe has no documented terminal defaults either.
        apply_origin(Origin::XPipe, &mut s);
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn unbacked_fields_never_change() {
        // cursor_blink and the unbacked cursor/bell values stay at the base
        // for every origin; the origin may only touch the documented fields.
        for o in Origin::ALL {
            let base = Settings {
                cursor_blink: false,
                cursor: CursorStyle::Block,
                bell: Bell::None,
                ..Settings::default()
            };
            let mut s = base.clone();
            apply_origin(o, &mut s);
            assert!(!s.cursor_blink, "{o:?}");
            if !matches!(o, Origin::WindowsTerminal) {
                assert_eq!(s.cursor, CursorStyle::Block, "{o:?}");
            }
            if !matches!(o, Origin::WindowsTerminal | Origin::Putty) {
                assert_eq!(s.bell, Bell::None, "{o:?}");
            }
        }
    }

    #[test]
    fn discover_keys_finds_pub_only() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["id_ed25519", "id_ed25519.pub", "config", "known_hosts"] {
            std::fs::write(dir.path().join(f), "x").unwrap();
        }
        let found = discover_keys(dir.path());
        assert_eq!(found, vec![dir.path().join("id_ed25519.pub")]);
    }

    #[test]
    fn discover_keys_missing_dir_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(discover_keys(&dir.path().join("nope")).is_empty());
    }

    #[test]
    fn pick_reads_only_the_pub_file() {
        let dir = tempfile::tempdir().unwrap();
        let (_, public) = generate_ed25519("me");
        // Private file content is garbage: it must never be parsed.
        std::fs::write(dir.path().join("id_test"), "not a key").unwrap();
        std::fs::write(dir.path().join("id_test.pub"), &public).unwrap();
        let pick = pick_from_pub(&dir.path().join("id_test.pub")).unwrap();
        assert_eq!(pick.name, "id_test");
        assert_eq!(pick.public_key, public);
        assert!(pick.checked);
        assert_eq!(
            pick.auth,
            Auth::Key {
                source: KeySource::File {
                    path: dir.path().join("id_test")
                },
                save_passphrase: false,
            }
        );
    }

    #[test]
    fn only_standard_key_names_are_preselected() {
        assert!(preselect("id_ed25519"));
        assert!(preselect("id_rsa"));
        assert!(!preselect("rift-sign"));
        assert!(!preselect("trivy-sign"));
        assert!(!preselect("id"));
        let dir = tempfile::tempdir().unwrap();
        let (_, public) = generate_ed25519("me");
        std::fs::write(dir.path().join("rift-sign"), "x").unwrap();
        std::fs::write(dir.path().join("rift-sign.pub"), &public).unwrap();
        let pick = pick_from_pub(&dir.path().join("rift-sign.pub")).unwrap();
        assert!(!pick.checked, "listed, but not ticked");
    }

    #[test]
    fn pick_skips_orphan_and_invalid_pub() {
        let dir = tempfile::tempdir().unwrap();
        let (_, public) = generate_ed25519("me");
        std::fs::write(dir.path().join("orphan.pub"), &public).unwrap();
        std::fs::write(dir.path().join("bad"), "x").unwrap();
        std::fs::write(dir.path().join("bad.pub"), "garbage").unwrap();
        assert!(pick_from_pub(&dir.path().join("orphan.pub")).is_none());
        assert!(pick_from_pub(&dir.path().join("bad.pub")).is_none());
    }

    #[test]
    fn identities_only_from_ticked_keys() {
        let mut st = WelcomeState::new(Settings {
            default_user: "jonas".into(),
            ..Settings::default()
        });
        let k = |name: &str, checked| KeyPick {
            name: name.into(),
            auth: Auth::Agent,
            public_key: "ssh-ed25519 AAAA".into(),
            checked,
        };
        st.file_keys = vec![k("a", true), k("b", false)];
        st.agent_keys = vec![k("c", true)];
        let ids = st.identities();
        assert_eq!(
            ids.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert!(ids.iter().all(|i| i.login.public_key.is_some()));
        // Discovered keys log in as the default user.
        assert!(ids.iter().all(|i| i.login.username == "jonas"));
    }

    #[test]
    fn switching_origin_does_not_keep_old_preset_values() {
        let mut st = WelcomeState::new(Settings::default());
        st.origin = Origin::Putty;
        assert_eq!(st.settings().copy_mode, CopyMode::Putty);
        st.origin = Origin::Tmux;
        assert_eq!(st.settings().copy_mode, CopyMode::WindowsTerminal);
        assert_eq!(st.settings().keymap_preset, KeymapPreset::Tmux);
    }

    #[test]
    fn changes_lists_only_differences() {
        let mut st = WelcomeState::new(Settings::default());
        // Windows Terminal preselected: only the bell differs from Rift's default.
        assert_eq!(st.changes(), vec![Change::Bell(Bell::Sound)]);
        st.origin = Origin::RiftDefault;
        assert!(st.changes().is_empty());
        st.theme = Theme::Dark;
        st.font_size = 15.0;
        assert_eq!(
            st.changes(),
            vec![
                Change::Theme(Theme::Dark),
                Change::Font("Cascadia Mono".into(), 15.0)
            ]
        );
    }
}
