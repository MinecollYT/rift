//! Keyboard shortcuts: the presets, the user's changes to them, and the key
//! bindings GPUI gets from both.
//!
//! A preset takes over the shortcuts of another program as its official docs
//! list them. What the docs do not mention stays unbound; only some of Rift's
//! own actions are bound in every preset.
//!
//! Shortcuts are written in GPUI's keystroke syntax (`ctrl-shift-t`), and
//! several keystrokes one after the other are separated by spaces
//! (`ctrl-b c`). The only addition are the names `plus` and `minus` for the
//! physical `=`/`+` and `-` keys, as in Windows Terminal; [`to_gpui`]
//! translates them. The settings store shortcuts in this form, so the syntax
//! is part of the file format.
//!
//! What the user types or presses in the settings goes through
//! [`normalize_input`] or [`binding_from_keystroke`] first. At startup [`bind`]
//! registers the shortcuts, [`rebind`] does after every change.

use std::collections::BTreeMap;

use gpui::{App, Global, KeyBinding};
use rust_i18n::t;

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
            SidebarMoveUp,
            SidebarMoveDown,
        ]
    );

    // Tab and Shift+Tab inside a terminal (see [`super::terminal_bindings`]).
    gpui::actions!(rift, [TerminalTab, TerminalBackTab]);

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

/// The shortcuts of all presets. Columns: WindowsTerminal, MobaXterm, RoyalTs,
/// Putty, Tmux (see [`preset`]). "" = unbound.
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
    // Rift's own, only while the sidebar list has the focus (see
    // [`context`]); there they win over the pane focus keys.
    (
        Action::SidebarMoveUp,
        ["alt-up", "alt-up", "alt-up", "alt-up", "alt-up"],
    ),
    (
        Action::SidebarMoveDown,
        ["alt-down", "alt-down", "alt-down", "alt-down", "alt-down"],
    ),
];

/// Key context an action is bound in (`None` = everywhere). A binding in a
/// context wins over a global one with the same keys while that context
/// has the focus, so such pairs are no conflict.
pub fn context(action: Action) -> Option<&'static str> {
    match action {
        Action::SidebarMoveUp | Action::SidebarMoveDown => Some("ConnectionList"),
        _ => None,
    }
}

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
    let mut by_keys: BTreeMap<(String, Option<&str>), Vec<Action>> = BTreeMap::new();
    for (action, keys) in map {
        let Some(keys) = keys else { continue };
        let norm = normalized_strokes(keys).join(" ");
        if !norm.is_empty() {
            by_keys
                .entry((norm, context(*action)))
                .or_default()
                .push(*action);
        }
    }
    by_keys
        .into_iter()
        .filter(|(_, actions)| actions.len() > 1)
        .map(|((keys, _), actions)| (keys, actions))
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

/// The keystrokes of a binding in lower case, the form they are compared in.
fn normalized_strokes(keys: &str) -> Vec<String> {
    keys.split_whitespace().map(str::to_lowercase).collect()
}

/// Key names GPUI reports on Windows for keys that type no character (see
/// `parse_immutable` in gpui-windows), plus Rift's physical `plus` / `minus`.
/// Any other key must be a single character.
const NAMED_KEYS: &[&str] = &[
    "space",
    "backspace",
    "enter",
    "tab",
    "up",
    "down",
    "right",
    "left",
    "home",
    "end",
    "pageup",
    "pagedown",
    "back",
    "forward",
    "escape",
    "insert",
    "delete",
    "menu",
    "plus",
    "minus",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
    "f13",
    "f14",
    "f15",
    "f16",
    "f17",
    "f18",
    "f19",
    "f20",
    "f21",
    "f22",
    "f23",
    "f24",
];

/// True if `binding` is a non-empty sequence of keystrokes GPUI can parse
/// and that a key press can produce: the key must be one character or a
/// known key name (a typo like `strg-alt-d` or `ctrl+alt+d` read as one
/// long key name would never fire).
pub fn is_valid_binding(binding: &str) -> bool {
    if binding.trim().is_empty() {
        return false;
    }
    binding.split_whitespace().all(|stroke| {
        let (_, key) = split_stroke(stroke);
        let lower = key.to_ascii_lowercase();
        let key_ok = key.chars().count() == 1 || NAMED_KEYS.contains(&lower.as_str());
        let (gpui_stroke, _) = to_gpui(stroke);
        key_ok
            && matches!(
                gpui::Keystroke::parse_with_os(&gpui_stroke, gpui::OperatingSystem::Windows),
                Ok(k) if !k.key.is_empty()
            )
    })
}

/// Splits one keystroke into its modifier part (with the trailing `-`) and
/// its key. A trailing `-` is the minus key itself (`ctrl--`).
pub(crate) fn split_stroke(stroke: &str) -> (&str, &str) {
    match stroke.rfind('-') {
        // "ctrl-d"
        Some(i) if i + 1 < stroke.len() => stroke.split_at(i + 1),
        // "ctrl--"
        Some(i) if i > 0 && stroke[..i].ends_with('-') => stroke.split_at(i),
        // "-"
        Some(0) if stroke.len() == 1 => ("", stroke),
        // "ctrl-": no key
        Some(i) => (&stroke[..=i], ""),
        None => ("", stroke),
    }
}

/// Whether the menus call a key `word` (lower case) in the UI language. `label`
/// is the locale key.
fn is_label(word: &str, label: &str) -> bool {
    t!(label).to_lowercase() == word
}

/// Modifier spellings accepted when typing a shortcut, mapped to Rift's names:
/// English, German (the key caps say "Strg" and "Umschalt") and what the menus
/// show. `altgr` is Ctrl+Alt on Windows.
fn modifier_alias(word: &str) -> Option<&'static [&'static str]> {
    Some(match word.to_lowercase().as_str() {
        "ctrl" | "control" | "ctl" | "strg" => &["ctrl"],
        "alt" | "option" | "opt" => &["alt"],
        "altgr" => &["ctrl", "alt"],
        "shift" | "umschalt" | "umsch" => &["shift"],
        "win" | "super" | "cmd" | "meta" | "windows" => &["win"],
        "fn" => &["fn"],
        w if is_label(w, "menu.key_ctrl") => &["ctrl"],
        w if is_label(w, "menu.key_alt") => &["alt"],
        w if is_label(w, "menu.key_shift") => &["shift"],
        _ => return None,
    })
}

/// Locale keys of the key names in the menus, with GPUI's names.
const KEY_LABELS: [(&str, &str); 9] = [
    ("menu.key_space", "space"),
    ("menu.key_enter", "enter"),
    ("menu.key_delete", "delete"),
    ("menu.key_backspace", "backspace"),
    ("menu.key_insert", "insert"),
    ("menu.key_home", "home"),
    ("menu.key_end", "end"),
    ("menu.key_pageup", "pageup"),
    ("menu.key_pagedown", "pagedown"),
];

/// Key spellings accepted when typing a shortcut, mapped to GPUI's names.
fn key_alias(word: &str) -> Option<&'static str> {
    Some(match word.to_lowercase().as_str() {
        "esc" => "escape",
        "del" | "entf" => "delete",
        "ins" | "einfg" => "insert",
        "return" | "eingabe" => "enter",
        "pos1" => "home",
        "ende" => "end",
        "pgup" | "bildauf" => "pageup",
        "pgdn" | "pgdown" | "bildab" => "pagedown",
        "leer" | "leertaste" => "space",
        "bksp" | "rücktaste" => "backspace",
        w => KEY_LABELS.iter().find(|(label, _)| is_label(w, label))?.1,
    })
}

/// Rewrites a typed shortcut into Rift's syntax: `Strg+Alt+D` and
/// `alt-strg-d` both become `ctrl-alt-d` (modifiers lower case in a fixed
/// order, `+` accepted as separator, German and common aliases mapped).
/// Strokes it does not understand are kept as typed, so the validator
/// rejects them with the user's own text. Whitespace is collapsed.
pub fn normalize_input(text: &str) -> String {
    let labels = KEY_LABELS.map(|(label, name)| (t!(label).to_string(), name));
    replace_spaced_labels(text, &labels)
        .split_whitespace()
        .map(normalize_stroke)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Puts GPUI's name in place of key names with a space in them (French "Pg
/// préc."), which would otherwise read as two keystrokes.
fn replace_spaced_labels(text: &str, labels: &[(String, &str)]) -> String {
    let mut text = text.to_string();
    for (label, name) in labels {
        let label = label.to_lowercase();
        let lower = text.to_lowercase();
        if label.contains(' ') && lower.contains(&label) {
            text = lower.replace(&label, name);
        }
    }
    text
}

/// One keystroke for [`normalize_input`]; kept as typed if it makes no sense.
fn normalize_stroke(stroke: &str) -> String {
    rewrite_stroke(stroke).unwrap_or_else(|| stroke.to_string())
}

/// `None` if the stroke has no key or a modifier nobody knows.
fn rewrite_stroke(stroke: &str) -> Option<String> {
    let (mods, key) = split_typed_stroke(stroke);
    if key.is_empty() {
        return None;
    }
    let mut held = [false; MODIFIERS.len()];
    for word in mods.split('-').filter(|w| !w.is_empty()) {
        for name in modifier_alias(word)? {
            if let Some(i) = MODIFIERS.iter().position(|m| m == name) {
                held[i] = true;
            }
        }
    }
    Some(join_stroke(held, &normalize_key(key)))
}

/// [`split_stroke`] for typed text, where `+` can separate as well. It does
/// when the stroke has no `-` separator ("ctrl+alt+d", "ctrl++" for the plus
/// character); "ctrl-+" keeps `+` as the key.
fn split_typed_stroke(stroke: &str) -> (String, String) {
    // Everything but the last character, cut on a char boundary: the key
    // may be multi-byte ("ctrl-ä", "strg+€").
    let body = stroke
        .char_indices()
        .last()
        .map_or("", |(i, _)| &stroke[..i]);
    let plus_separates = !body.is_empty() && stroke.contains('+') && !body.contains('-');
    if !plus_separates {
        let (mods, key) = split_stroke(stroke);
        return (mods.to_string(), key.to_string());
    }
    // Trade the two characters, split at `-` as usual, and trade them back in
    // the key.
    let swap = |s: &str| -> String {
        s.chars()
            .map(|c| match c {
                '+' => '-',
                '-' => '+',
                c => c,
            })
            .collect()
    };
    let swapped = swap(stroke);
    let (mods, key) = split_stroke(&swapped);
    (mods.to_string(), swap(key))
}

/// A typed key under the name GPUI knows it by. Unknown keys stay as typed.
fn normalize_key(key: String) -> String {
    if let Some(name) = key_alias(&key) {
        return name.to_string();
    }
    let lower = key.to_ascii_lowercase();
    // Key caps print letters upper case; GPUI would read "D" as shift-d.
    if key.len() == 1 || NAMED_KEYS.contains(&lower.as_str()) {
        lower
    } else {
        key
    }
}

/// Modifier names in the order Rift writes them.
const MODIFIERS: [&str; 5] = ["ctrl", "alt", "shift", "win", "fn"];

/// Writes a keystroke; `held` says for each of [`MODIFIERS`] if it is held.
fn join_stroke(held: [bool; MODIFIERS.len()], key: &str) -> String {
    let mut out = String::new();
    for (name, held) in MODIFIERS.iter().zip(held) {
        if held {
            out.push_str(name);
            out.push('-');
        }
    }
    out.push_str(key);
    out
}

/// A pressed key in Rift's binding syntax (`ctrl-alt-d`), or `None` for a
/// lone modifier. GPUI already folds Shift into shifted characters for
/// number and punctuation keys (`shift-1` arrives as `!`), so this matches
/// what the same key press is compared against when the binding fires.
pub fn binding_from_keystroke(k: &gpui::Keystroke) -> Option<String> {
    if k.key.is_empty() || k.is_modifier_key() {
        return None;
    }
    let m = &k.modifiers;
    let held = [m.control, m.alt, m.shift, m.platform, m.function];
    Some(join_stroke(held, &k.key))
}

/// Strokes of `binding` that hold Ctrl+Alt and therefore are AltGr on
/// Windows, with the character AltGr types on that key in the current
/// layout (`lookup(key, shift)`). GPUI gives typed text priority over key
/// bindings in the terminal and in text fields, so there such a shortcut
/// types the character instead (`ctrl-alt-q` is `@` on a German keyboard).
pub fn altgr_chars(
    binding: &str,
    lookup: impl Fn(&str, bool) -> Option<char>,
) -> Vec<(String, char)> {
    binding
        .split_whitespace()
        .filter_map(|stroke| {
            let (mods, key) = split_stroke(stroke);
            let mods: Vec<String> = mods
                .split('-')
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase)
                .collect();
            let has = |m: &str| mods.iter().any(|w| w == m);
            if !(has("ctrl") && has("alt")) || has("win") || key.is_empty() {
                return None;
            }
            lookup(key, has("shift")).map(|c| (stroke.to_string(), c))
        })
        .collect()
}

/// The character Ctrl+Alt (AltGr) plus `key` types on the keyboard layout
/// of the calling (UI) thread, if any.
#[cfg(windows)]
pub fn layout_altgr_char(key: &str, shift: bool) -> Option<char> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, MAPVK_VK_TO_VSC, MapVirtualKeyExW, ToUnicodeEx, VK_CONTROL, VK_LCONTROL,
        VK_MENU, VK_RMENU, VK_SHIFT,
    };
    /// Set in a key state byte while the key is down.
    const DOWN: u8 = 0x80;
    /// `ToUnicodeEx` flag: do not change the keyboard state (no dead key left
    /// behind that would change what the user types next).
    const KEEP_STATE: u32 = 1 << 2;

    // SAFETY: no pointers; 0 means the calling thread.
    let layout = unsafe { GetKeyboardLayout(0) };
    let vk = virtual_key(key, layout)?;
    let mut state = [0u8; 256];
    // Windows reports AltGr as Ctrl and the right Alt key together.
    for k in [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
        state[usize::from(k)] = DOWN;
    }
    if shift {
        state[usize::from(VK_SHIFT)] = DOWN;
    }
    let mut buf = [0u16; 8];
    // SAFETY: `state` has the 256 bytes the call reads, `buf` is as long as
    // the length passed with it, and both live longer than the call.
    let n = unsafe {
        let scan = MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, layout);
        ToUnicodeEx(
            vk,
            scan,
            state.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as i32,
            KEEP_STATE,
            layout,
        )
    };
    // Negative for a dead key (an accent waiting for its letter), whose
    // character is in the buffer all the same.
    let n = n.unsigned_abs() as usize;
    char::decode_utf16(buf[..n].iter().copied())
        .next()?
        .ok()
        .filter(|c| !c.is_control())
}

/// The virtual key code of `key` on the keyboard `layout`. `None` for named
/// keys, which type no AltGr characters, and keys the layout does not have.
#[cfg(windows)]
fn virtual_key(
    key: &str,
    layout: windows_sys::Win32::UI::Input::KeyboardAndMouse::HKL,
) -> Option<u32> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_OEM_MINUS, VK_OEM_PLUS, VkKeyScanExW,
    };
    match key.to_ascii_lowercase().as_str() {
        "plus" => return Some(VK_OEM_PLUS.into()),
        "minus" => return Some(VK_OEM_MINUS.into()),
        _ => {}
    }
    let mut chars = key.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let mut units = [0u16; 2];
    if c.encode_utf16(&mut units).len() != 1 {
        return None;
    }
    // SAFETY: no pointers.
    let scan = unsafe { VkKeyScanExW(units[0], layout) };
    // The low byte is the key, the high byte the modifiers the character
    // needs; -1 means that no key types it.
    (scan != -1).then_some((scan as u16 & 0xff) as u32)
}

/// Other systems have no AltGr that counts as Ctrl+Alt.
#[cfg(not(windows))]
pub fn layout_altgr_char(_key: &str, _shift: bool) -> Option<char> {
    None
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
            let (mods, key) = split_stroke(stroke);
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
        Action::SidebarMoveUp => Box::new(SidebarMoveUp),
        Action::SidebarMoveDown => Box::new(SidebarMoveDown),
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
struct BoundKeymap {
    actions: BTreeMap<Action, Option<String>>,
    macro_keys: Vec<String>,
}

impl Global for BoundKeymap {}

/// Replaces Rift's key bindings with the effective keymap of `settings`
/// plus the macro shortcuts `macro_keys` (see `macros::shortcuts`).
/// GPUI cannot remove single bindings, so the keymap is cleared and the
/// other bindings are registered again. Does nothing if neither changed
/// (most settings and profile edits do not touch them).
pub fn rebind(settings: &Settings, macro_keys: &[String], cx: &mut App) {
    if cx
        .try_global::<BoundKeymap>()
        .is_some_and(|b| b.macro_keys == macro_keys && b.actions == effective(settings))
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

/// Tab and Shift+Tab in a focused terminal go to the shell. gpui-component
/// binds them to focus traversal in its `Root` context, and GPUI runs key
/// bindings before an element's `on_key_down`, so the terminal never saw
/// Tab. A binding in the deeper `Terminal` context wins over `Root`; the
/// terminal propagates the action (back to traversal) when it is not the
/// focused element itself, e.g. while its search bar has the focus.
pub(crate) fn terminal_bindings() -> [KeyBinding; 2] {
    [
        KeyBinding::new("tab", cmd::TerminalTab, Some("Terminal")),
        KeyBinding::new("shift-tab", cmd::TerminalBackTab, Some("Terminal")),
    ]
}

/// Registers the shortcuts of `settings` and the macros on top of whatever is
/// bound already.
fn bind_all(settings: &Settings, macro_keys: &[String], cx: &mut App) {
    if !cx.has_global::<BaseBindings>() {
        let base = cx.key_bindings().borrow().bindings().cloned().collect();
        cx.set_global(BaseBindings(base));
    }
    let actions = effective(settings);
    // The order decides who wins when the same keys are bound twice: the
    // binding registered last. So a user shortcut on plain Tab wins over the
    // terminal's, and an action over a macro with the same shortcut (the macro
    // editor warns about it).
    let mut bindings = Vec::from(terminal_bindings());
    for keys in macro_keys {
        let action = Box::new(cmd::MacroKey { keys: keys.clone() });
        match load_binding(keys, action, None, cx) {
            Ok(b) => bindings.push(b),
            Err(e) => eprintln!("skipping macro shortcut {keys:?}: {e}"),
        }
    }
    for (action, keys) in &actions {
        let Some(keys) = keys else { continue };
        match load_binding(keys, gpui_action(*action), context(*action), cx) {
            Ok(b) => bindings.push(b),
            Err(e) => eprintln!("skipping key binding {keys:?} for {action:?}: {e}"),
        }
    }
    cx.bind_keys(bindings);
    cx.set_global(BoundKeymap {
        actions,
        macro_keys: macro_keys.to_vec(),
    });
}

/// Builds the GPUI binding of `keys` (Rift's syntax), active in the key
/// context `context` or everywhere.
fn load_binding(
    keys: &str,
    action: Box<dyn gpui::Action>,
    context: Option<&str>,
    cx: &App,
) -> Result<KeyBinding, gpui::InvalidKeystrokeError> {
    let (strokes, physical) = to_gpui(keys);
    let context = context.map(|c| {
        std::rc::Rc::new(gpui::KeyBindingContextPredicate::parse(c).expect("valid context"))
    });
    KeyBinding::load(&strokes, action, context, physical, None, cx)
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

    gpui::actions!(test_root, [RootTab, RootTabPrev]);

    /// Every key name the menus show can be typed, in every language.
    #[test]
    fn spaced_key_labels_are_one_key() {
        for lang in crate::i18n::LANGUAGES {
            let labels =
                KEY_LABELS.map(|(label, name)| (t!(label, locale = lang.code).to_string(), name));
            for (label, name) in labels.iter().filter(|(l, _)| l.contains(' ')) {
                let typed = replace_spaced_labels(&format!("Ctrl+{label}"), &labels);
                assert_eq!(typed, format!("ctrl+{name}"), "{}", lang.code);
            }
        }
        assert_eq!(
            replace_spaced_labels("Ctrl-B C", &[("Enter".into(), "enter")]),
            "Ctrl-B C"
        );
    }

    /// The terminal's Tab bindings out-rank gpui-component's `Root` focus
    /// traversal (same keys, `Root` context) whenever a terminal is in the
    /// context stack, also below it (search bar input): there the terminal
    /// propagates and `Root` comes next. Elsewhere only `Root` matches.
    #[test]
    fn terminal_tab_beats_root_focus_traversal() {
        let mut bindings = vec![
            KeyBinding::new("tab", RootTab, Some("Root")),
            KeyBinding::new("shift-tab", RootTabPrev, Some("Root")),
        ];
        bindings.extend(terminal_bindings());
        let keymap = gpui::Keymap::new(bindings);
        let stack = |names: &[&str]| -> Vec<gpui::KeyContext> {
            names
                .iter()
                .map(|n| gpui::KeyContext::parse(n).unwrap())
                .collect()
        };
        let names = |key: &str, ctx: &[gpui::KeyContext]| -> Vec<&'static str> {
            let stroke = Keystroke::parse_with_os(key, OperatingSystem::Windows).unwrap();
            keymap
                .bindings_for_input(&[stroke], ctx)
                .0
                .iter()
                .map(|b| b.action().name())
                .collect()
        };

        let term = stack(&["Root", "Rift", "Tabs", "Terminal"]);
        assert_eq!(
            names("tab", &term),
            ["rift::TerminalTab", "test_root::RootTab"]
        );
        assert_eq!(
            names("shift-tab", &term),
            ["rift::TerminalBackTab", "test_root::RootTabPrev"]
        );
        let search = stack(&["Root", "Rift", "Terminal", "TerminalSearch", "Input"]);
        assert_eq!(names("tab", &search)[0], "rift::TerminalTab");
        let form = stack(&["Root", "Rift", "Dialog"]);
        assert_eq!(names("tab", &form), ["test_root::RootTab"]);
        assert_eq!(names("shift-tab", &form), ["test_root::RootTabPrev"]);
        // Ctrl+Tab is no focus traversal; it stays free for the tab switch.
        assert!(names("ctrl-tab", &term).is_empty());
    }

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
        assert!(is_valid_binding("ctrl-alt-d"));
        assert!(is_valid_binding("ctrl--"));
        assert!(is_valid_binding("ctrl-alt-ö"));
        assert!(is_valid_binding("ctrl-shift-pageup"));
        // German spelling or `+` taken literally used to pass as one long
        // key name that no key press ever produces.
        assert!(!is_valid_binding("strg-alt-d"));
        assert!(!is_valid_binding("strg+alt+d"));
        assert!(!is_valid_binding("ctrl-foo"));
        assert!(!is_valid_binding("ctrl"));
    }

    #[test]
    fn typed_spellings_are_normalized() {
        for (typed, want) in [
            ("ctrl-alt-d", "ctrl-alt-d"),
            ("strg-alt-d", "ctrl-alt-d"),
            ("Strg+Alt+D", "ctrl-alt-d"),
            ("alt+strg+d", "ctrl-alt-d"),
            ("AltGr+Q", "ctrl-alt-q"),
            ("Strg+Umschalt+T", "ctrl-shift-t"),
            ("ctrl+shift+pageup", "ctrl-shift-pageup"),
            ("Ctrl+Entf", "ctrl-delete"),
            ("ctrl++", "ctrl-+"),
            ("ctrl+-", "ctrl--"),
            ("ctrl-+", "ctrl-+"),
            ("ctrl--", "ctrl--"),
            ("alt-shift-plus", "alt-shift-plus"),
            ("  Strg+B   c ", "ctrl-b c"),
            ("ctrl-b %", "ctrl-b %"),
            ("F11", "f11"),
        ] {
            assert_eq!(normalize_input(typed), want, "{typed:?}");
            assert!(is_valid_binding(want), "{want:?}");
        }
        // Not understood: kept as typed, so the error shows the user's text.
        assert_eq!(normalize_input("hyper-d"), "hyper-d");
        assert_eq!(normalize_input("ctrl-"), "ctrl-");
        assert!(!is_valid_binding(&normalize_input("hyper-d")));
    }

    #[test]
    fn non_ascii_shortcuts_never_panic() {
        for (typed, want) in [
            ("ctrl-ä", Some("ctrl-ä")),
            ("strg+ö", Some("ctrl-ö")),
            ("Strg+Alt+ü", Some("ctrl-alt-ü")),
            ("ctrl-ß", Some("ctrl-ß")),
            ("ctrl-alt-€", Some("ctrl-alt-€")),
            ("strg+€", Some("ctrl-€")),
            ("ctrl-😀", Some("ctrl-😀")),
            ("ä", Some("ä")),
            ("€", Some("€")),
            ("😀", Some("😀")),
            ("ctrl-b ä", Some("ctrl-b ä")),
        ] {
            let norm = normalize_input(typed);
            assert_eq!(Some(norm.as_str()), want, "{typed:?}");
            assert!(is_valid_binding(&norm), "{norm:?}");
        }
        // Odd input: any result is fine, a panic is not.
        let odd = [
            "-ä",
            "ä-",
            "ä+",
            "+ä",
            "€-",
            "-€",
            "ctrl-ä-",
            "ä--",
            "+😀",
            "😀+",
            "ÄÖÜ",
            "strg+ß+",
            "ctrl-Ü",
            "ä ö ü ß € 😀",
            "-",
            "+",
            "--",
            "++",
        ];
        for s in odd {
            let norm = normalize_input(s);
            let _ = is_valid_binding(s);
            let _ = is_valid_binding(&norm);
            let _ = to_gpui(s);
            let _ = altgr_chars(s, layout_altgr_char);
            let _ = altgr_chars(&norm, layout_altgr_char);
        }
        // A loaded config with such overrides must still build its keymap.
        let mut s = Settings::default();
        for (i, keys) in odd.iter().chain(&["ctrl-ä", "ctrl-😀"]).enumerate() {
            let action = *preset(KeymapPreset::WindowsTerminal).keys().nth(i).unwrap();
            s.keymap_overrides.insert(action, Some(keys.to_string()));
        }
        let map = effective(&s);
        let _ = conflicts(&map);
        let _ = prefix_conflicts(&map);
        for keys in map.values().flatten() {
            let _ = to_gpui(keys);
            let _ = is_valid_binding(keys);
        }
    }

    #[test]
    fn keystroke_to_binding() {
        let ks = |s| Keystroke::parse_with_os(s, OperatingSystem::Windows).unwrap();
        assert_eq!(
            binding_from_keystroke(&ks("alt-ctrl-d")).as_deref(),
            Some("ctrl-alt-d")
        );
        assert_eq!(
            binding_from_keystroke(&ks("shift-win-left")).as_deref(),
            Some("shift-win-left")
        );
        assert_eq!(
            binding_from_keystroke(&ks("ctrl--")).as_deref(),
            Some("ctrl--")
        );
        assert_eq!(binding_from_keystroke(&ks("f5")).as_deref(), Some("f5"));
        assert_eq!(binding_from_keystroke(&ks("shift")), None);
        assert_eq!(binding_from_keystroke(&ks("control")), None);
    }

    #[test]
    fn altgr_strokes_found_with_the_layout_lookup() {
        // A German layout: AltGr+Q is @, AltGr+2 is ², nothing on D.
        let german = |key: &str, _shift: bool| match key {
            "q" => Some('@'),
            "2" => Some('²'),
            _ => None,
        };
        assert!(altgr_chars("ctrl-alt-d", german).is_empty());
        assert_eq!(
            altgr_chars("ctrl-alt-q", german),
            vec![("ctrl-alt-q".to_string(), '@')]
        );
        assert_eq!(
            altgr_chars("ctrl-b ctrl-alt-2", german),
            vec![("ctrl-alt-2".to_string(), '²')]
        );
        // Ctrl or Alt alone, or with Win, is no AltGr.
        assert!(altgr_chars("alt-q", german).is_empty());
        assert!(altgr_chars("ctrl-q", german).is_empty());
        assert!(altgr_chars("ctrl-alt-win-q", german).is_empty());
        // Shift is passed on.
        let shifted = |_: &str, shift: bool| shift.then_some('x');
        assert!(altgr_chars("ctrl-alt-q", shifted).is_empty());
        assert_eq!(altgr_chars("ctrl-alt-shift-q", shifted).len(), 1);
    }

    #[test]
    fn sidebar_moves_share_alt_arrows_with_pane_focus_without_conflict() {
        for p in ALL {
            let map = preset(p);
            assert_eq!(map[&Action::SidebarMoveUp].as_deref(), Some("alt-up"));
            assert!(!clashes_with(&map, Action::SidebarMoveUp).contains(&Action::FocusUp));
        }
        assert_eq!(context(Action::SidebarMoveDown), Some("ConnectionList"));
        assert_eq!(context(Action::FocusUp), None);
        // Two list actions on the same keys still clash.
        let mut map = preset(KeymapPreset::WindowsTerminal);
        map.insert(Action::SidebarMoveDown, Some("alt-up".into()));
        assert!(clashes_with(&map, Action::SidebarMoveUp).contains(&Action::SidebarMoveDown));
    }
}
