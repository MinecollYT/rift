//! Keyboard and clipboard mapping for the terminal.

use crate::model::CopyMode;
use gpui::Keystroke;

/// What the view should do in response to a clipboard-related gesture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardAction {
    Copy(String),
    Paste,
    /// Send `^C` (0x03) to the remote shell.
    SendInterrupt,
    /// Nothing clipboard-related (WT mode right-click opens the context menu).
    None,
}

/// xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl.
fn modifier_param(key: &Keystroke) -> u8 {
    let m = &key.modifiers;
    1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control)
}

/// Control code for Ctrl+<key>, following xterm.
fn ctrl_byte(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        '@' | '2' | ' ' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '/' | '7' => Some(0x1f),
        '8' | '?' => Some(0x7f),
        _ => None,
    }
}

/// Bytes the remote side expects for a key press, `None` when the key does
/// not produce terminal input (Win key combos, bare modifiers, ...).
pub fn key_to_bytes(key: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = &key.modifiers;
    if m.platform || m.function {
        return None;
    }
    let param = modifier_param(key);
    let esc = |s: &str| Some(s.as_bytes().to_vec());

    // Cursor keys: SS3 in application mode, CSI otherwise, CSI 1;m with modifiers.
    let cursor = match key.key.as_str() {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "home" => Some('H'),
        "end" => Some('F'),
        _ => None,
    };
    if let Some(c) = cursor {
        return if param > 1 {
            esc(&format!("\x1b[1;{param}{c}"))
        } else if app_cursor {
            esc(&format!("\x1bO{c}"))
        } else {
            esc(&format!("\x1b[{c}"))
        };
    }

    // F1-F4 use SS3 P..S, CSI 1;m P..S when modified.
    let ss3 = match key.key.as_str() {
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    };
    if let Some(c) = ss3 {
        return if param > 1 {
            esc(&format!("\x1b[1;{param}{c}"))
        } else {
            esc(&format!("\x1bO{c}"))
        };
    }

    // Keys of the form CSI n ~.
    let tilde = match key.key.as_str() {
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        "f5" => Some(15),
        "f6" => Some(17),
        "f7" => Some(18),
        "f8" => Some(19),
        "f9" => Some(20),
        "f10" => Some(21),
        "f11" => Some(23),
        "f12" => Some(24),
        _ => None,
    };
    if let Some(n) = tilde {
        return if param > 1 {
            esc(&format!("\x1b[{n};{param}~"))
        } else {
            esc(&format!("\x1b[{n}~"))
        };
    }

    let alt_prefix = |mut bytes: Vec<u8>| {
        if m.alt {
            bytes.insert(0, 0x1b);
        }
        Some(bytes)
    };
    match key.key.as_str() {
        "enter" => return alt_prefix(vec![b'\r']),
        "escape" => return alt_prefix(vec![0x1b]),
        "tab" if m.shift => return esc("\x1b[Z"),
        "tab" => return alt_prefix(vec![b'\t']),
        "backspace" if m.control => return alt_prefix(vec![0x08]),
        "backspace" => return alt_prefix(vec![0x7f]),
        "space" if m.control => return alt_prefix(vec![0]),
        "space" => return alt_prefix(vec![b' ']),
        _ => {}
    }

    // AltGr arrives as Ctrl+Alt with the composed character; send it as typed.
    if m.control
        && m.alt
        && let Some(ch) = &key.key_char
        && *ch != key.key
    {
        return Some(ch.as_bytes().to_vec());
    }

    if m.control {
        let mut chars = key.key.chars();
        let c = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        return alt_prefix(vec![ctrl_byte(c.to_ascii_lowercase())?]);
    }

    // Some platforms report no key_char for Alt combos; fall back to the key.
    let text = match &key.key_char {
        Some(t) => t.clone(),
        None if m.alt && key.key.chars().count() == 1 => {
            if m.shift {
                key.key.to_uppercase()
            } else {
                key.key.clone()
            }
        }
        None => return None,
    };
    if text.is_empty() {
        return None;
    }
    alt_prefix(text.into_bytes())
}

fn non_empty(selection: Option<String>) -> Option<String> {
    selection.filter(|s| !s.is_empty())
}

/// Ctrl+C: Windows Terminal copies a selection, otherwise interrupts.
/// PuTTY always interrupts (the selection was copied on mouse-up).
pub fn ctrl_c(mode: CopyMode, selection: Option<String>) -> ClipboardAction {
    match (mode, non_empty(selection)) {
        (CopyMode::WindowsTerminal, Some(s)) => ClipboardAction::Copy(s),
        _ => ClipboardAction::SendInterrupt,
    }
}

/// Right-click: PuTTY pastes, Windows Terminal mode leaves it to the menu.
pub fn right_click(mode: CopyMode, _selection: Option<String>) -> ClipboardAction {
    match mode {
        CopyMode::Putty => ClipboardAction::Paste,
        CopyMode::WindowsTerminal => ClipboardAction::None,
    }
}

/// Mouse-up after a selection: PuTTY copies immediately.
pub fn on_select_end(mode: CopyMode, selection: Option<String>) -> ClipboardAction {
    match (mode, non_empty(selection)) {
        (CopyMode::Putty, Some(s)) => ClipboardAction::Copy(s),
        _ => ClipboardAction::None,
    }
}

/// Clipboard text as terminal input: line breaks become CR (what Enter
/// sends). With bracketed paste the text is wrapped in the paste markers and
/// any end marker inside it is dropped, so pasted text cannot escape the
/// bracket and run as typed commands.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let mut body = text.replace("\r\n", "\r").replace('\n', "\r");
    if !bracketed {
        return body.into_bytes();
    }
    while body.contains("\x1b[201~") {
        body = body.replace("\x1b[201~", "");
    }
    let mut out = b"\x1b[200~".to_vec();
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(b"\x1b[201~");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn arrow_keys() {
        assert_eq!(key_to_bytes(&key("up"), false), Some(b"\x1b[A".to_vec()));
        assert_eq!(key_to_bytes(&key("up"), true), Some(b"\x1bOA".to_vec()));
        assert_eq!(key_to_bytes(&key("left"), false), Some(b"\x1b[D".to_vec()));
        assert_eq!(key_to_bytes(&key("right"), true), Some(b"\x1bOC".to_vec()));
        // Modified arrows always use the CSI form.
        assert_eq!(
            key_to_bytes(&key("ctrl-down"), true),
            Some(b"\x1b[1;5B".to_vec())
        );
    }

    #[test]
    fn other_keys() {
        assert_eq!(key_to_bytes(&key("enter"), false), Some(b"\r".to_vec()));
        assert_eq!(key_to_bytes(&key("backspace"), false), Some(vec![0x7f]));
        assert_eq!(
            key_to_bytes(&key("shift-tab"), false),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            key_to_bytes(&key("delete"), false),
            Some(b"\x1b[3~".to_vec())
        );
        assert_eq!(key_to_bytes(&key("f1"), false), Some(b"\x1bOP".to_vec()));
        assert_eq!(key_to_bytes(&key("f5"), false), Some(b"\x1b[15~".to_vec()));
        assert_eq!(key_to_bytes(&key("ctrl-c"), false), Some(vec![0x03]));
        assert_eq!(
            key_to_bytes(&key("alt-x->x"), false),
            Some(b"\x1bx".to_vec())
        );
        assert_eq!(key_to_bytes(&key("alt-x"), false), Some(b"\x1bx".to_vec()));
        assert_eq!(
            key_to_bytes(&key("alt-shift-x"), false),
            Some(b"\x1bX".to_vec())
        );
        assert_eq!(key_to_bytes(&key("a->a"), false), Some(b"a".to_vec()));
        assert_eq!(
            key_to_bytes(&key("ä->ä"), false),
            Some("ä".as_bytes().to_vec())
        );
        // AltGr arrives as ctrl+alt with the composed character.
        assert_eq!(
            key_to_bytes(&key("ctrl-alt-q->@"), false),
            Some(b"@".to_vec())
        );
        assert_eq!(key_to_bytes(&key("cmd-a"), false), None);
    }

    #[test]
    fn ctrl_c_with_selection_copies_in_wt_mode() {
        assert_eq!(
            ctrl_c(CopyMode::WindowsTerminal, Some("abc".into())),
            ClipboardAction::Copy("abc".into())
        );
        // No copy on select or right-click paste in WT mode.
        assert_eq!(
            on_select_end(CopyMode::WindowsTerminal, Some("abc".into())),
            ClipboardAction::None
        );
        assert_eq!(
            right_click(CopyMode::WindowsTerminal, Some("abc".into())),
            ClipboardAction::None
        );
    }

    #[test]
    fn ctrl_c_without_selection_interrupts() {
        assert_eq!(
            ctrl_c(CopyMode::WindowsTerminal, None),
            ClipboardAction::SendInterrupt
        );
        assert_eq!(
            ctrl_c(CopyMode::WindowsTerminal, Some(String::new())),
            ClipboardAction::SendInterrupt
        );
        // PuTTY: Ctrl+C always goes to the shell, selection was copied already.
        assert_eq!(
            ctrl_c(CopyMode::Putty, Some("abc".into())),
            ClipboardAction::SendInterrupt
        );
    }

    #[test]
    fn putty_select_copies_and_right_click_pastes() {
        assert_eq!(
            on_select_end(CopyMode::Putty, Some("abc".into())),
            ClipboardAction::Copy("abc".into())
        );
        assert_eq!(on_select_end(CopyMode::Putty, None), ClipboardAction::None);
        assert_eq!(right_click(CopyMode::Putty, None), ClipboardAction::Paste);
        assert_eq!(
            right_click(CopyMode::Putty, Some("abc".into())),
            ClipboardAction::Paste
        );
    }

    #[test]
    fn paste_bracketed_and_crlf() {
        assert_eq!(paste_bytes("a\r\nb\nc", false), b"a\rb\rc".to_vec());
        assert_eq!(
            paste_bytes("ls\r\n", true),
            b"\x1b[200~ls\r\x1b[201~".to_vec()
        );
        // An embedded end marker must not break out of bracketed paste.
        assert_eq!(
            paste_bytes("x\x1b[201~rm -rf ~\r\n", true),
            b"\x1b[200~xrm -rf ~\r\x1b[201~".to_vec()
        );
    }
}
