//! Keyboard shortcut presets, user overrides and GPUI key binding setup.
//!
//! Preset data comes from each origin app's official docs (see
//! `.superpowers/sdd/PLAN/keymap-data.md`); undocumented actions stay unbound.
//! Binding strings use GPUI keystroke syntax, multi-key sequences separated by
//! spaces. `plus` / `minus` name the physical `=`/`+` and `-` keys (Windows
//! Terminal naming) and are translated for GPUI in [`to_gpui`].

use std::collections::BTreeMap;

use gpui::{App, Global, KeyBinding};

use crate::model::{Action, KeymapPreset, Settings};

/// GPUI action types, one per [`Action`].
pub mod cmd {
    gpui::actions!(
        rift,
        [
            NewTab,
            CloseTab,
            ClosePane,
            NextTab,
            PrevTab,
            GotoTab1,
            GotoTab2,
            GotoTab3,
            GotoTab4,
            GotoTab5,
            GotoTab6,
            GotoTab7,
            GotoTab8,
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
            RunMacro,
            CommandPalette,
            QuickConnect,
            NewLocalTab,
            ToggleFiles,
            TogglePaneZoom,
            PrevCommand,
            NextCommand,
            CopyCommandOutput,
            CopyCommand,
            CommandHistory,
            ShellIntegrationHelp,
        ]
    );

    /// A macro shortcut was pressed. Bound once per distinct shortcut; the
    /// window picks the macro of the focused session (see `crate::macros`).
    #[derive(Debug, Clone, PartialEq, gpui::Action)]
    #[action(namespace = rift, no_json)]
    pub struct MacroKey {
        /// The normalized binding.
        pub keys: String,
    }

    /// Opens a local shell tab; `id` is a `local::ShellId` (empty: the
    /// default local shell).
    #[derive(Debug, Clone, PartialEq, gpui::Action)]
    #[action(namespace = rift, no_json)]
    pub struct OpenLocalShell {
        pub id: String,
    }
}

/// Columns: WindowsTerminal, MobaXterm, RoyalTs, Putty, Tmux. "" = unbound.
const TABLE: &[(Action, [&str; 5])] = &[
    (
        Action::NewTab,
        ["ctrl-shift-t", "ctrl-alt-t", "", "", "ctrl-b c"],
    ),
    (Action::CloseTab, ["", "ctrl-alt-q", "", "", "ctrl-b &"]),
    (Action::ClosePane, ["ctrl-shift-w", "", "", "", "ctrl-b x"]),
    (
        Action::NextTab,
        [
            "ctrl-tab",
            "ctrl-alt-right",
            "ctrl-shift-pageup",
            "",
            "ctrl-b n",
        ],
    ),
    (
        Action::PrevTab,
        [
            "ctrl-shift-tab",
            "ctrl-alt-left",
            "ctrl-shift-pagedown",
            "",
            "ctrl-b p",
        ],
    ),
    (Action::GotoTab1, ["ctrl-alt-1", "", "", "", "ctrl-b 1"]),
    (Action::GotoTab2, ["ctrl-alt-2", "", "", "", "ctrl-b 2"]),
    (Action::GotoTab3, ["ctrl-alt-3", "", "", "", "ctrl-b 3"]),
    (Action::GotoTab4, ["ctrl-alt-4", "", "", "", "ctrl-b 4"]),
    (Action::GotoTab5, ["ctrl-alt-5", "", "", "", "ctrl-b 5"]),
    (Action::GotoTab6, ["ctrl-alt-6", "", "", "", "ctrl-b 6"]),
    (Action::GotoTab7, ["ctrl-alt-7", "", "", "", "ctrl-b 7"]),
    (Action::GotoTab8, ["ctrl-alt-8", "", "", "", "ctrl-b 8"]),
    (Action::GotoTab9, ["", "", "", "", "ctrl-b 9"]),
    (
        Action::SplitRight,
        ["alt-shift-plus", "", "", "", "ctrl-b %"],
    ),
    (
        Action::SplitDown,
        ["alt-shift-minus", "", "", "", "ctrl-b \""],
    ),
    (Action::FocusLeft, ["alt-left", "", "", "", "ctrl-b left"]),
    (
        Action::FocusRight,
        ["alt-right", "", "", "", "ctrl-b right"],
    ),
    (Action::FocusUp, ["alt-up", "", "", "", "ctrl-b up"]),
    (Action::FocusDown, ["alt-down", "", "", "", "ctrl-b down"]),
    (
        Action::ResizePaneLeft,
        ["alt-shift-left", "", "", "", "ctrl-b ctrl-left"],
    ),
    (
        Action::ResizePaneRight,
        ["alt-shift-right", "", "", "", "ctrl-b ctrl-right"],
    ),
    (
        Action::ResizePaneUp,
        ["alt-shift-up", "", "", "", "ctrl-b ctrl-up"],
    ),
    (
        Action::ResizePaneDown,
        ["alt-shift-down", "", "", "", "ctrl-b ctrl-down"],
    ),
    (
        Action::Copy,
        ["ctrl-shift-c", "", "", "ctrl-insert", "ctrl-b ["],
    ),
    (
        Action::Paste,
        [
            "ctrl-shift-v",
            "shift-insert",
            "",
            "shift-insert",
            "ctrl-b ]",
        ],
    ),
    (
        Action::Find,
        ["ctrl-shift-f", "ctrl-shift-f", "", "", "ctrl-b f"],
    ),
    (Action::ZoomIn, ["ctrl-plus", "", "", "", ""]),
    (Action::ZoomOut, ["ctrl-minus", "", "", "", ""]),
    (Action::ZoomReset, ["ctrl-0", "", "", "", ""]),
    (
        Action::ScrollUpPage,
        ["ctrl-shift-pageup", "shift-pageup", "", "", "ctrl-b pageup"],
    ),
    (
        Action::ScrollDownPage,
        ["ctrl-shift-pagedown", "shift-pagedown", "", "", ""],
    ),
    (Action::ToggleFullscreen, ["f11", "f11", "", "", ""]),
    (Action::OpenSettings, ["ctrl-,", "", "", "", ""]),
    (Action::FocusSearch, ["", "", "ctrl-shift-f", "", ""]),
    (Action::NewConnection, ["", "", "", "", ""]),
    (Action::DuplicateTab, ["ctrl-shift-d", "", "", "", ""]),
    (Action::RunMacro, ["ctrl-shift-m", "", "", "", ""]),
    // Rift's own; bound in every preset so the palette is always reachable.
    (
        Action::CommandPalette,
        [
            "ctrl-shift-p",
            "ctrl-shift-p",
            "ctrl-shift-p",
            "ctrl-shift-p",
            "ctrl-shift-p",
        ],
    ),
    (Action::QuickConnect, ["ctrl-shift-n", "", "", "", ""]),
    (Action::NewLocalTab, ["ctrl-shift-l", "", "", "", ""]),
    (Action::ToggleFiles, ["ctrl-shift-e", "", "", "", ""]),
    // tmux zooms a pane with prefix z; Windows Terminal leaves it unbound.
    (
        Action::TogglePaneZoom,
        ["ctrl-shift-z", "", "", "", "ctrl-b z"],
    ),
    // Rift's own (shell integration), the same in every preset. Without
    // command blocks the terminal passes Ctrl+Up/Down on to the shell.
    (
        Action::PrevCommand,
        ["ctrl-up", "ctrl-up", "ctrl-up", "ctrl-up", "ctrl-up"],
    ),
    (
        Action::NextCommand,
        [
            "ctrl-down",
            "ctrl-down",
            "ctrl-down",
            "ctrl-down",
            "ctrl-down",
        ],
    ),
    (Action::CopyCommandOutput, ["", "", "", "", ""]),
    (Action::CopyCommand, ["", "", "", "", ""]),
    (
        Action::CommandHistory,
        [
            "ctrl-shift-r",
            "ctrl-shift-r",
            "ctrl-shift-r",
            "ctrl-shift-r",
            "ctrl-shift-r",
        ],
    ),
    (Action::ShellIntegrationHelp, ["", "", "", "", ""]),
];

/// Every action with its documented binding in `p`, `None` where the origin
/// app documents none.
pub fn preset(p: KeymapPreset) -> BTreeMap<Action, Option<String>> {
    let col = match p {
        KeymapPreset::WindowsTerminal => 0,
        KeymapPreset::MobaXterm => 1,
        KeymapPreset::RoyalTs => 2,
        KeymapPreset::Putty => 3,
        KeymapPreset::Tmux => 4,
    };
    TABLE
        .iter()
        .map(|(action, keys)| {
            let k = keys[col];
            (*action, (!k.is_empty()).then(|| k.to_string()))
        })
        .collect()
}

/// The preset from `settings`, with the user's overrides on top
/// (an override of `None` unbinds the action).
pub fn effective(settings: &Settings) -> BTreeMap<Action, Option<String>> {
    let mut map = preset(settings.keymap_preset);
    for (action, keys) in &settings.keymap_overrides {
        map.insert(*action, keys.clone());
    }
    map
}

/// Bindings used by more than one action, as (binding, actions) sorted by
/// binding. Compared case-insensitively with whitespace collapsed.
pub fn conflicts(map: &BTreeMap<Action, Option<String>>) -> Vec<(String, Vec<Action>)> {
    let mut by_keys: BTreeMap<String, Vec<Action>> = BTreeMap::new();
    for (action, keys) in map {
        let Some(keys) = keys else { continue };
        let norm = keys
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if !norm.is_empty() {
            by_keys.entry(norm).or_default().push(*action);
        }
    }
    by_keys
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .collect()
}

/// Pairs `(shorter, longer)` where `shorter`'s whole key sequence starts
/// `longer`'s (e.g. `ctrl-b` and `ctrl-b c`). GPUI then waits for more keys
/// after `ctrl-b`, so one of the two never fires as expected. Compared like
/// [`conflicts`]; exact duplicates are left to [`conflicts`].
pub fn prefix_conflicts(map: &BTreeMap<Action, Option<String>>) -> Vec<(Action, Action)> {
    let strokes: Vec<(Action, Vec<String>)> = map
        .iter()
        .filter_map(|(a, k)| Some((*a, normalized_strokes(k.as_deref()?))))
        .filter(|(_, s)| !s.is_empty())
        .collect();
    let mut out = Vec::new();
    for (short, s) in &strokes {
        for (long, l) in &strokes {
            if s.len() < l.len() && l.starts_with(s) {
                out.push((*short, *long));
            }
        }
    }
    out
}

/// Every other action whose binding clashes with `action`'s, exactly or as
/// a prefix in either direction. Shown as a warning in the shortcut editor.
pub fn clashes_with(map: &BTreeMap<Action, Option<String>>, action: Action) -> Vec<Action> {
    let mut out: Vec<Action> = conflicts(map)
        .into_iter()
        .filter(|(_, actions)| actions.contains(&action))
        .flat_map(|(_, actions)| actions)
        .chain(prefix_conflicts(map).into_iter().filter_map(|(s, l)| {
            if s == action {
                Some(l)
            } else if l == action {
                Some(s)
            } else {
                None
            }
        }))
        .filter(|a| *a != action)
        .collect();
    out.sort();
    out.dedup();
    out
}

fn normalized_strokes(keys: &str) -> Vec<String> {
    keys.split_whitespace().map(str::to_lowercase).collect()
}

/// True if `binding` is a non-empty sequence of keystrokes GPUI can parse.
pub fn is_valid_binding(binding: &str) -> bool {
    let (strokes, _) = to_gpui(binding);
    if strokes.trim().is_empty() {
        return false;
    }
    for stroke in strokes.split_whitespace() {
        match gpui::Keystroke::parse_with_os(stroke, gpui::OperatingSystem::Windows) {
            Ok(k) if !k.key.is_empty() => {}
            _ => return false,
        }
    }
    true
}

/// Translates a Rift binding to GPUI syntax. Returns the keystrokes and
/// whether GPUI should match by physical key (US layout position) instead of
/// the typed character: `plus` / `minus` mean the physical keys, like in
/// Windows Terminal; everything else matches the character on the user's layout.
pub fn to_gpui(binding: &str) -> (String, bool) {
    let mut physical = false;
    let strokes: Vec<String> = binding
        .split_whitespace()
        .map(|stroke| {
            let (mods, key) = match stroke.rfind('-') {
                // A trailing '-' is the minus key itself ("ctrl--").
                Some(i) if i + 1 < stroke.len() => stroke.split_at(i + 1),
                _ => ("", stroke),
            };
            let key = match key.to_ascii_lowercase().as_str() {
                "plus" => {
                    physical = true;
                    "=".to_string()
                }
                "minus" => {
                    physical = true;
                    "-".to_string()
                }
                _ => key.to_string(),
            };
            format!("{mods}{key}")
        })
        .collect();
    (strokes.join(" "), physical)
}

/// The GPUI action type for `action`.
pub fn gpui_action(action: Action) -> Box<dyn gpui::Action> {
    use cmd::*;
    match action {
        Action::NewTab => Box::new(NewTab),
        Action::CloseTab => Box::new(CloseTab),
        Action::ClosePane => Box::new(ClosePane),
        Action::NextTab => Box::new(NextTab),
        Action::PrevTab => Box::new(PrevTab),
        Action::GotoTab1 => Box::new(GotoTab1),
        Action::GotoTab2 => Box::new(GotoTab2),
        Action::GotoTab3 => Box::new(GotoTab3),
        Action::GotoTab4 => Box::new(GotoTab4),
        Action::GotoTab5 => Box::new(GotoTab5),
        Action::GotoTab6 => Box::new(GotoTab6),
        Action::GotoTab7 => Box::new(GotoTab7),
        Action::GotoTab8 => Box::new(GotoTab8),
        Action::GotoTab9 => Box::new(GotoTab9),
        Action::SplitRight => Box::new(SplitRight),
        Action::SplitDown => Box::new(SplitDown),
        Action::FocusLeft => Box::new(FocusLeft),
        Action::FocusRight => Box::new(FocusRight),
        Action::FocusUp => Box::new(FocusUp),
        Action::FocusDown => Box::new(FocusDown),
        Action::ResizePaneLeft => Box::new(ResizePaneLeft),
        Action::ResizePaneRight => Box::new(ResizePaneRight),
        Action::ResizePaneUp => Box::new(ResizePaneUp),
        Action::ResizePaneDown => Box::new(ResizePaneDown),
        Action::Copy => Box::new(Copy),
        Action::Paste => Box::new(Paste),
        Action::Find => Box::new(Find),
        Action::ZoomIn => Box::new(ZoomIn),
        Action::ZoomOut => Box::new(ZoomOut),
        Action::ZoomReset => Box::new(ZoomReset),
        Action::ScrollUpPage => Box::new(ScrollUpPage),
        Action::ScrollDownPage => Box::new(ScrollDownPage),
        Action::ToggleFullscreen => Box::new(ToggleFullscreen),
        Action::OpenSettings => Box::new(OpenSettings),
        Action::FocusSearch => Box::new(FocusSearch),
        Action::NewConnection => Box::new(NewConnection),
        Action::DuplicateTab => Box::new(DuplicateTab),
        Action::RunMacro => Box::new(RunMacro),
        Action::CommandPalette => Box::new(CommandPalette),
        Action::QuickConnect => Box::new(QuickConnect),
        Action::NewLocalTab => Box::new(NewLocalTab),
        Action::ToggleFiles => Box::new(ToggleFiles),
        Action::TogglePaneZoom => Box::new(TogglePaneZoom),
        Action::PrevCommand => Box::new(PrevCommand),
        Action::NextCommand => Box::new(NextCommand),
        Action::CopyCommandOutput => Box::new(CopyCommandOutput),
        Action::CopyCommand => Box::new(CopyCommand),
        Action::CommandHistory => Box::new(CommandHistory),
        Action::ShellIntegrationHelp => Box::new(ShellIntegrationHelp),
    }
}

/// Key bindings that were registered before Rift's own (gpui-component's),
/// kept so [`rebind`] can restore them after clearing the keymap. Snapshot
/// taken by the first [`bind`] call, so that call must come after every
/// other key binding registration (see `main`).
struct BaseBindings(Vec<KeyBinding>);

impl Global for BaseBindings {}

/// The effective keymap and macro shortcuts Rift's bindings were last
/// built from.
struct BoundKeymap(BTreeMap<Action, Option<String>>, Vec<String>);

impl Global for BoundKeymap {}

/// Replaces Rift's key bindings with the effective keymap of `settings`
/// plus the macro shortcuts `macro_keys` (see `macros::shortcuts`).
/// GPUI cannot remove single bindings, so the keymap is cleared and the
/// other bindings are registered again. Does nothing if neither changed
/// (most settings and profile edits do not touch them).
pub fn rebind(settings: &Settings, macro_keys: &[String], cx: &mut App) {
    if cx
        .try_global::<BoundKeymap>()
        .is_some_and(|b| b.0 == effective(settings) && b.1 == macro_keys)
    {
        return;
    }
    let base = cx
        .try_global::<BaseBindings>()
        .map(|b| b.0.clone())
        .unwrap_or_default();
    cx.clear_key_bindings();
    cx.bind_keys(base);
    bind_all(settings, macro_keys, cx);
}

/// Registers the effective keymap as global GPUI key bindings. Invalid
/// bindings (e.g. a hand-edited override) are skipped and logged.
///
/// The first call records every binding registered so far as the base that
/// [`rebind`] restores; bindings registered after it are lost on a rebind.
pub fn bind(settings: &Settings, cx: &mut App) {
    bind_all(settings, &[], cx);
}

fn bind_all(settings: &Settings, macro_keys: &[String], cx: &mut App) {
    if !cx.has_global::<BaseBindings>() {
        let base = cx.key_bindings().borrow().bindings().cloned().collect();
        cx.set_global(BaseBindings(base));
    }
    cx.set_global(BoundKeymap(effective(settings), macro_keys.to_vec()));
    let mut bindings = Vec::new();
    // Macro shortcuts first: on an exact clash with an action (the macro
    // editor warns about it) the action, bound later, wins.
    for keys in macro_keys {
        let (strokes, physical) = to_gpui(keys);
        let action = Box::new(cmd::MacroKey { keys: keys.clone() });
        match KeyBinding::load(&strokes, action, None, physical, None, cx) {
            Ok(b) => bindings.push(b),
            Err(e) => eprintln!("skipping macro shortcut {keys:?}: {e}"),
        }
    }
    for (action, keys) in effective(settings) {
        let Some(keys) = keys else { continue };
        let (strokes, physical) = to_gpui(&keys);
        match KeyBinding::load(&strokes, gpui_action(action), None, physical, None, cx) {
            Ok(b) => bindings.push(b),
            Err(e) => eprintln!("skipping key binding {keys:?} for {action:?}: {e}"),
        }
    }
    cx.bind_keys(bindings);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Keystroke, OperatingSystem};

    const ALL: [KeymapPreset; 5] = [
        KeymapPreset::WindowsTerminal,
        KeymapPreset::MobaXterm,
        KeymapPreset::RoyalTs,
        KeymapPreset::Putty,
        KeymapPreset::Tmux,
    ];

    fn parse_all(binding: &str) -> Vec<Keystroke> {
        let (strokes, _) = to_gpui(binding);
        strokes
            .split_whitespace()
            .map(|s| {
                Keystroke::parse_with_os(s, OperatingSystem::Windows)
                    .unwrap_or_else(|e| panic!("{binding:?} -> {s:?}: {e}"))
            })
            .collect()
    }

    #[test]
    fn windows_terminal_never_binds_plain_ctrl_letter() {
        let map = preset(KeymapPreset::WindowsTerminal);
        for (action, keys) in &map {
            let Some(keys) = keys else { continue };
            for ks in parse_all(keys) {
                let m = ks.modifiers;
                let plain_ctrl = m.control && !m.shift && !m.alt && !m.platform && !m.function;
                let letter = ks.key.len() == 1 && ks.key.as_bytes()[0].is_ascii_alphabetic();
                assert!(!(plain_ctrl && letter), "{action:?} binds plain {keys:?}");
            }
        }
        // Spot checks from the docs.
        assert_eq!(map[&Action::ClosePane].as_deref(), Some("ctrl-shift-w"));
        assert_eq!(map[&Action::Copy].as_deref(), Some("ctrl-shift-c"));
        assert_eq!(map[&Action::CloseTab], None);
    }

    #[test]
    fn every_preset_covers_all_actions_and_parses() {
        for p in ALL {
            let map = preset(p);
            assert_eq!(map.len(), TABLE.len(), "{p:?}");
            for keys in map.values().flatten() {
                parse_all(keys);
            }
            assert!(conflicts(&map).is_empty(), "{p:?}: {:?}", conflicts(&map));
        }
    }

    #[test]
    fn overrides_win() {
        let mut s = Settings {
            keymap_preset: KeymapPreset::Putty,
            ..Default::default()
        };
        s.keymap_overrides
            .insert(Action::NewTab, Some("ctrl-alt-n".into()));
        let map = effective(&s);
        assert_eq!(map[&Action::NewTab].as_deref(), Some("ctrl-alt-n"));
        assert_eq!(map[&Action::Paste].as_deref(), Some("shift-insert"));
    }

    #[test]
    fn unbind_override_is_none() {
        let mut s = Settings::default();
        s.keymap_overrides.insert(Action::ClosePane, None);
        let map = effective(&s);
        assert_eq!(map[&Action::ClosePane], None);
        assert_eq!(map[&Action::NewTab].as_deref(), Some("ctrl-shift-t"));
    }

    #[test]
    fn conflicts_detected() {
        let mut s = Settings::default();
        s.keymap_overrides
            .insert(Action::Find, Some("Ctrl-Shift-T".into()));
        s.keymap_overrides
            .insert(Action::FocusSearch, Some("ctrl-shift-t".into()));
        let c = conflicts(&effective(&s));
        assert_eq!(
            c,
            vec![(
                "ctrl-shift-t".to_string(),
                vec![Action::NewTab, Action::Find, Action::FocusSearch]
            )]
        );
    }

    #[test]
    fn plus_minus_map_to_physical_keys() {
        assert_eq!(to_gpui("alt-shift-plus"), ("alt-shift-=".into(), true));
        assert_eq!(to_gpui("ctrl-minus"), ("ctrl--".into(), true));
        assert_eq!(to_gpui("ctrl-b %"), ("ctrl-b %".into(), false));
        assert_eq!(to_gpui("ctrl--"), ("ctrl--".into(), false));
    }

    #[test]
    fn prefix_clash_detected() {
        let mut s = Settings {
            keymap_preset: KeymapPreset::Tmux,
            ..Default::default()
        };
        // A lone prefix key shadows every "ctrl-b ..." sequence.
        s.keymap_overrides
            .insert(Action::Find, Some("Ctrl-B".into()));
        let map = effective(&s);
        let p = prefix_conflicts(&map);
        assert!(!p.is_empty());
        assert!(p.iter().all(|(short, _)| *short == Action::Find));
        assert!(p.contains(&(Action::Find, Action::NewTab)), "{p:?}");
        assert!(clashes_with(&map, Action::NewTab).contains(&Action::Find));
        assert!(clashes_with(&map, Action::Find).contains(&Action::NewTab));
    }

    #[test]
    fn no_prefix_clash_for_shared_modifier_or_distinct_keys() {
        let mut map = BTreeMap::new();
        map.insert(Action::NewTab, Some("ctrl-b c".to_string()));
        map.insert(Action::CloseTab, Some("ctrl-b x".to_string()));
        map.insert(Action::Find, Some("ctrl-bb".to_string()));
        map.insert(Action::Copy, None);
        assert!(prefix_conflicts(&map).is_empty());
        assert!(clashes_with(&map, Action::NewTab).is_empty());
        assert!(clashes_with(&map, Action::Copy).is_empty());
    }

    #[test]
    fn presets_have_no_prefix_clashes() {
        for p in ALL {
            let map = preset(p);
            assert!(prefix_conflicts(&map).is_empty(), "{p:?}");
        }
    }

    #[test]
    fn binding_validation() {
        assert!(is_valid_binding("ctrl-shift-t"));
        assert!(is_valid_binding("ctrl-b %"));
        assert!(is_valid_binding("alt-shift-plus"));
        assert!(!is_valid_binding(""));
        assert!(!is_valid_binding("ctrl-"));
        assert!(!is_valid_binding("ctrl-shift-"));
    }
}
