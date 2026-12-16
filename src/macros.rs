//! Macros: saved pieces of text that Rift types into a terminal. This file has
//! the logic without any UI: which macros a session offers, how placeholders
//! are filled in, which bytes are sent and which shortcuts collide. The editor
//! and the dialogs before a run are in `ui::macros`; `ui::app` runs them.
//!
//! Placeholders are `{host}`, `{port}`, `{user}`, `{name}` (the name of the
//! connection) and `{input:Label}`, which asks for a value before the macro
//! runs (one dialog for all inputs). `{{` and `}}` stand for the braces
//! themselves. Anything else in braces is sent as typed, because shell and awk
//! code is full of braces; the editor only warns about it.
//!
//! A run goes [`inputs`], [`sent_bytes`], [`needs_confirm`], and if that is
//! true [`preview`] and [`sent_lines`] for the dialog. The dialog shows the
//! final bytes and not the macro text, so nothing is sent that was not shown.

use std::collections::{BTreeMap, HashMap, HashSet};

use uuid::Uuid;

use crate::keymap;
use crate::model::{Action, Macro, Profile};

/// Where a macro is stored, which also decides who sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Only sessions of this connection.
    Connection(Uuid),
    /// All connections in this folder and its subfolders.
    Folder(Uuid),
    /// Every session of the profile.
    Global,
}

/// The macros a session of connection `conn` offers, in the order of the list:
/// the connection's own, those of its folder and the folders above it (nearest
/// first), then the global ones. `None` means there is no connection, for
/// example in a local shell, and gives only the global ones.
pub fn for_connection(p: &Profile, conn: Option<Uuid>) -> Vec<(Scope, &Macro)> {
    let mut out: Vec<(Scope, &Macro)> = Vec::new();
    if let Some(c) = conn.and_then(|id| p.connections.iter().find(|c| c.id == id)) {
        out.extend(c.macros.iter().map(|m| (Scope::Connection(c.id), m)));
        let mut seen = HashSet::new();
        let mut cur = c.folder;
        while let Some(id) = cur {
            // A cycle of folders, possible in a file edited by hand.
            if !seen.insert(id) {
                break;
            }
            let Some(f) = p.folders.iter().find(|f| f.id == id) else {
                break;
            };
            out.extend(f.macros.iter().map(|m| (Scope::Folder(f.id), m)));
            cur = f.parent;
        }
    }
    out.extend(p.macros.iter().map(|m| (Scope::Global, m)));
    out
}

/// The values of the session that the fixed placeholders stand for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vars {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub name: String,
}

/// One piece of a parsed macro text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// Sent as it is.
    Text(String),
    /// A fixed placeholder, one of [`VARS`].
    Var(&'static str),
    /// `{input:Label}` with its label.
    Input(String),
}

/// Names of the fixed placeholders. [`expand`] has a case for each.
const VARS: [&str; 4] = ["host", "port", "user", "name"];

/// Splits `text` into literal text, fixed placeholders and inputs. The second
/// value lists what looked like a placeholder but is none, including a `{` that
/// is never closed. Those parts stay in the literal text.
fn parse(text: &str) -> (Vec<Part>, Vec<String>) {
    let mut parts = Vec::new();
    let mut unknown = Vec::new();
    let mut lit = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        // Escaped braces come first, otherwise `{{` would look like the start
        // of a placeholder.
        if rest.starts_with("{{") {
            lit.push('{');
            rest = &rest[2..];
        } else if rest.starts_with("}}") {
            lit.push('}');
            rest = &rest[2..];
        } else if c == '{' {
            // A placeholder ends at the first `}` and never spans lines.
            let end = rest[1..].find(['}', '{', '\n']).map(|i| i + 1);
            match end.filter(|&i| rest.as_bytes()[i] == b'}') {
                Some(end) => {
                    match placeholder(&rest[1..end]) {
                        Some(part) => {
                            if !lit.is_empty() {
                                parts.push(Part::Text(std::mem::take(&mut lit)));
                            }
                            parts.push(part);
                        }
                        None => {
                            unknown.push(rest[..=end].to_string());
                            lit.push_str(&rest[..=end]);
                        }
                    }
                    rest = &rest[end + 1..];
                }
                None => {
                    unknown.push("{".to_string());
                    lit.push('{');
                    rest = &rest[1..];
                }
            }
        } else {
            lit.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if !lit.is_empty() {
        parts.push(Part::Text(lit));
    }
    unknown.dedup();
    (parts, unknown)
}

/// The placeholder whose text between the braces is `inner`, `None` if there is
/// no such placeholder. Names are case-sensitive.
fn placeholder(inner: &str) -> Option<Part> {
    if let Some(v) = VARS.iter().find(|v| **v == inner) {
        return Some(Part::Var(v));
    }
    inner
        .strip_prefix("input:")
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| Part::Input(l.to_string()))
}

/// The unknown placeholders in `text`, each once, for the warning in the
/// editor.
pub fn unknown_placeholders(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    parse(text)
        .1
        .into_iter()
        .filter(|u| seen.insert(u.clone()))
        .collect()
}

/// Labels of the `{input:...}` placeholders, each once and in order of
/// appearance. Two inputs with the same label share one field and value.
pub fn inputs(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    parse(text)
        .0
        .into_iter()
        .filter_map(|p| match p {
            Part::Input(l) if seen.insert(l.clone()) => Some(l),
            _ => None,
        })
        .collect()
}

/// `text` with every placeholder filled in. `inputs` maps a label to the value
/// the user entered; a missing value counts as empty.
pub fn expand(text: &str, vars: &Vars, inputs: &HashMap<String, String>) -> String {
    let mut out = String::new();
    for part in parse(text).0 {
        match part {
            Part::Text(t) => out.push_str(&t),
            Part::Var("host") => out.push_str(&vars.host),
            Part::Var("port") => out.push_str(&vars.port.to_string()),
            Part::Var("user") => out.push_str(&vars.user),
            Part::Var(_) => out.push_str(&vars.name),
            Part::Input(l) => out.push_str(inputs.get(&l).map_or("", String::as_str)),
        }
    }
    out
}

/// Whether Rift must show the final bytes and wait for "Run" before it sends
/// them. That is the case if the macro asks for it, and always if its text or
/// the bytes in `sent` hold hidden characters (see [`is_hidden`]): they could
/// make a macro, for example one from an imported profile, do something else
/// than its text seems to say.
///
/// `sent` has one entry per target terminal and must be built after the inputs
/// were filled in, because they can bring in hidden characters too.
pub fn needs_confirm(mac: &Macro, sent: &[Vec<u8>]) -> bool {
    // Tab and line breaks are ordinary macro text.
    let hidden = |t: &str| t.chars().any(|c| !matches!(c, '\t' | '\n') && is_hidden(c));
    mac.confirm || hidden(&mac.text) || sent.iter().any(|b| hidden(&String::from_utf8_lossy(b)))
}

/// The bytes `mac` types into the session described by `vars`. Sending and the
/// confirmation both use this function, so they cannot differ.
pub fn sent_bytes(mac: &Macro, vars: &Vars, inputs: &HashMap<String, String>) -> Vec<u8> {
    to_bytes(&expand(&mac.text, vars, inputs), mac.enter)
}

/// Groups the targets of a run for the confirmation. `targets` are the names of
/// the terminals with the bytes for each; terminals that get the same bytes
/// share one entry, in order of first appearance.
pub fn preview(targets: &[(String, Vec<u8>)]) -> Vec<(Vec<String>, Vec<u8>)> {
    let mut out: Vec<(Vec<String>, Vec<u8>)> = Vec::new();
    for (name, b) in targets {
        match out.iter_mut().find(|(_, x)| x == b) {
            Some((names, _)) => names.push(name.clone()),
            None => out.push((vec![name.clone()], b.clone())),
        }
    }
    out
}

/// Whether the terminal acts on `c` or a reader cannot see it: control
/// characters and Unicode characters that are invisible or change the direction
/// of text. CR is left out, because it is the Enter that ends a preview line.
/// Tab counts, so that the preview shows it, but [`needs_confirm`] ignores it.
pub fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\r')
        || matches!(
            c,
            // Soft hyphen, joiners, fillers, direction marks and overrides,
            // variation selectors, the byte order mark and tag characters.
            '\u{00ad}'
                | '\u{034f}'
                | '\u{061c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'
                | '\u{17b5}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// What the preview shows for a hidden character: `\t` for Tab, `\x1b` style
/// for the other ASCII control characters, `<U+202E>` style for the rest.
fn escape_char(c: char) -> String {
    match c {
        '\t' => "\\t".to_string(),
        c if (c as u32) < 0x20 || c == '\u{7f}' => format!("\\x{:02x}", c as u32),
        c => format!("<U+{:04X}>", c as u32),
    }
}

/// A run of characters in a line of the preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    /// The characters as they are sent.
    pub raw: String,
    /// What the dialog prints for them.
    pub shown: String,
    /// `shown` differs from `raw`, so the dialog highlights it. This covers
    /// hidden characters and the spaces at the end of a line.
    pub special: bool,
}

/// A line of the preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub segs: Vec<Seg>,
    /// Enter is pressed after this line, so the shell runs it.
    pub enter: bool,
}

/// Splits the bytes of a run into lines the way the shell sees them, where
/// every CR is an Enter. Joining all `raw` texts, with a CR after each line
/// that has `enter` set, gives the sent text again, so the preview leaves
/// nothing out.
pub fn sent_lines(bytes: &[u8]) -> Vec<Line> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = Vec::new();
    let mut parts = text.split('\r').peekable();
    while let Some(part) = parts.next() {
        let enter = parts.peek().is_some();
        // The text ended with Enter; what follows it is not another line.
        if !enter && part.is_empty() {
            break;
        }
        lines.push(Line {
            segs: line_segs(part),
            enter,
        });
    }
    lines
}

/// The runs of one preview line (`line` holds no CR). Ordinary characters are
/// collected into one run; every hidden character gets a run of its own, and
/// all trailing spaces share one.
fn line_segs(line: &str) -> Vec<Seg> {
    let body = line.trim_end_matches(' ');
    let mut segs: Vec<Seg> = Vec::new();
    for c in body.chars() {
        if is_hidden(c) {
            segs.push(Seg {
                raw: c.to_string(),
                shown: escape_char(c),
                special: true,
            });
            continue;
        }
        match segs.last_mut() {
            Some(s) if !s.special => {
                s.raw.push(c);
                s.shown.push(c);
            }
            _ => segs.push(Seg {
                raw: c.to_string(),
                shown: c.to_string(),
                special: false,
            }),
        }
    }
    let trailing = line.len() - body.len();
    if trailing > 0 {
        segs.push(Seg {
            raw: " ".repeat(trailing),
            shown: "\u{00b7}".repeat(trailing),
            special: true,
        });
    }
    segs
}

/// Whether the preview holds hidden characters, which gets a warning in the
/// dialog. Spaces at the end of a line are highlighted but do not count.
pub fn has_hidden(lines: &[Line]) -> bool {
    lines
        .iter()
        .flat_map(|l| &l.segs)
        .any(|s| s.special && s.raw.chars().any(is_hidden))
}

/// Turns the expanded text into the bytes of someone typing it: every line
/// break becomes Enter (CR), and `enter` adds one at the end. This is not a
/// bracketed paste, so the shell runs each line as it arrives.
pub fn to_bytes(text: &str, enter: bool) -> Vec<u8> {
    let mut out = text.replace("\r\n", "\n").replace('\n', "\r");
    if enter {
        out.push('\r');
    }
    out.into_bytes()
}

/// The single key strokes of a binding such as `ctrl-k ctrl-m`, in lower case.
fn strokes(keys: &str) -> Vec<String> {
    keys.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether two bindings get in each other's way: they are equal, or one is the
/// beginning of the other. In the second case GPUI waits for the rest of the
/// longer one after the shorter was pressed.
pub fn bindings_clash(a: &str, b: &str) -> bool {
    let (a, b) = (strokes(a), strokes(b));
    !a.is_empty() && !b.is_empty() && (a.starts_with(&b) || b.starts_with(&a))
}

/// What the shortcut `keys` collides with: the Rift actions of the current
/// `keymap`, and the names of those macros in `others` that use it or a binding
/// that clashes with it.
pub fn shortcut_clashes(
    keys: &str,
    keymap: &BTreeMap<Action, Option<String>>,
    others: &[&Macro],
) -> (Vec<Action>, Vec<String>) {
    let actions = keymap
        .iter()
        .filter(|(_, k)| k.as_deref().is_some_and(|k| bindings_clash(keys, k)))
        .map(|(a, _)| *a)
        .collect();
    let macros = others
        .iter()
        .filter(|m| {
            m.shortcut
                .as_deref()
                .is_some_and(|k| bindings_clash(keys, k))
        })
        .map(|m| m.name.clone())
        .collect();
    (actions, macros)
}

/// Every macro shortcut in the profile once, in lower case and sorted. The app
/// binds these keys; which macro one of them runs is only decided when it is
/// pressed, with [`by_shortcut`] and the macros of the focused terminal.
/// Shortcuts GPUI cannot parse are left out.
pub fn shortcuts(p: &Profile) -> Vec<String> {
    let all = p
        .macros
        .iter()
        .chain(p.folders.iter().flat_map(|f| &f.macros))
        .chain(p.connections.iter().flat_map(|c| &c.macros));
    let mut keys: Vec<String> = all
        .filter_map(|m| m.shortcut.as_deref())
        .map(|k| strokes(k).join(" "))
        .filter(|k| !k.is_empty() && keymap::is_valid_binding(k))
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// The first macro in `list` (from [`for_connection`]) that is bound to `keys`.
/// Because of the order of that list, a connection's own macro wins over one of
/// its folder, and that over a global one.
pub fn by_shortcut<'a>(list: &[(Scope, &'a Macro)], keys: &str) -> Option<&'a Macro> {
    let want = strokes(keys);
    list.iter()
        .map(|(_, m)| *m)
        .find(|m| m.shortcut.as_deref().is_some_and(|k| strokes(k) == want))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Connection, Folder};

    fn m(name: &str) -> Macro {
        Macro {
            name: name.into(),
            ..Macro::default()
        }
    }

    fn vars() -> Vars {
        Vars {
            host: "db1.example".into(),
            port: 2222,
            user: "root".into(),
            name: "DB".into(),
        }
    }

    #[test]
    fn expands_fixed_placeholders() {
        let none = HashMap::new();
        assert_eq!(
            expand("ssh {user}@{host} -p {port} # {name}", &vars(), &none),
            "ssh root@db1.example -p 2222 # DB"
        );
    }

    #[test]
    fn escaped_braces_are_literal() {
        let none = HashMap::new();
        assert_eq!(
            expand("echo {{host}} }} {{", &vars(), &none),
            "echo {host} } {"
        );
        assert!(unknown_placeholders("echo {{host}}").is_empty());
        assert!(inputs("{{input:x}}").is_empty());
    }

    #[test]
    fn unknown_placeholders_stay_and_are_reported() {
        let none = HashMap::new();
        let text = "awk '{print $1}' {Host} {input:} { open";
        assert_eq!(expand(text, &vars(), &none), text);
        assert_eq!(
            unknown_placeholders(text),
            vec!["{print $1}", "{Host}", "{input:}", "{"]
        );
        assert!(unknown_placeholders("plain } text").is_empty());
    }

    #[test]
    fn inputs_are_listed_once_and_filled() {
        let text = "useradd {input:Name} && passwd {input: Name } # {input:Group}";
        assert_eq!(inputs(text), vec!["Name", "Group"]);
        let mut values = HashMap::new();
        values.insert("Name".to_string(), "bob".to_string());
        assert_eq!(
            expand(text, &vars(), &values),
            "useradd bob && passwd bob # "
        );
    }

    #[test]
    fn placeholder_never_spans_lines() {
        assert_eq!(unknown_placeholders("a {\nhost}"), vec!["{"]);
    }

    #[test]
    fn confirm_is_per_macro_and_off_by_default() {
        let mut mac = m("deploy");
        mac.text = "ls\tx\npwd\r\n".into();
        assert!(!needs_confirm(&mac, &[b"ls\tx\rpwd\r".to_vec()]));
        mac.confirm = true;
        assert!(needs_confirm(&mac, &[]));
    }

    #[test]
    fn hidden_characters_force_the_confirmation() {
        let mut mac = m("x");
        mac.text = "echo \u{1b}[2J".into();
        assert!(needs_confirm(&mac, &[]));
        mac.text = "rm -rf /tmp/\u{202e}gol.txt".into();
        assert!(needs_confirm(&mac, &[]));
        // A placeholder value (e.g. a user name) can bring one in too.
        mac.text = "su {user}".into();
        assert!(needs_confirm(&mac, &[b"su a\x07b\r".to_vec()]));
        assert!(!needs_confirm(&mac, &[b"su ab\r".to_vec()]));
    }

    /// Joins a preview back into bytes.
    fn rejoin(lines: &[Line]) -> Vec<u8> {
        let mut out = String::new();
        for l in lines {
            l.segs.iter().for_each(|s| out.push_str(&s.raw));
            if l.enter {
                out.push('\r');
            }
        }
        out.into_bytes()
    }

    #[test]
    fn preview_is_exactly_the_sent_bytes() {
        let text =
            "echo hi\u{1b}[8m secret\rrm -rf ~ \u{202e}cod.exe\nls  \n\n\u{200b}x\u{7f}\u{85}";
        for enter in [true, false] {
            let bytes = to_bytes(text, enter);
            let lines = sent_lines(&bytes);
            assert_eq!(rejoin(&lines), bytes);
            assert!(has_hidden(&lines));
            // A lone CR is an Enter too: it splits the line.
            assert_eq!(lines.len(), 5);
            assert!(lines[..4].iter().all(|l| l.enter));
            assert_eq!(lines[4].enter, enter);
        }
        let lines = sent_lines(&to_bytes(text, true));
        let shown = |l: &Line| l.segs.iter().map(|s| s.shown.clone()).collect::<String>();
        assert_eq!(shown(&lines[0]), "echo hi\\x1b[8m secret");
        assert_eq!(shown(&lines[1]), "rm -rf ~ <U+202E>cod.exe");
        assert_eq!(shown(&lines[2]), "ls\u{b7}\u{b7}");
        assert!(lines[2].segs.last().unwrap().special);
        assert_eq!(shown(&lines[3]), "");
        assert_eq!(shown(&lines[4]), "<U+200B>x\\x7f<U+0085>");
        // Plain text: no warning, no trailing empty line.
        let plain = sent_lines(&to_bytes("uptime", true));
        assert_eq!(plain.len(), 1);
        assert!(!has_hidden(&plain));
        assert!(sent_lines(b"").is_empty());
    }

    #[test]
    fn preview_expands_per_target_and_groups_equal_bytes() {
        let a = ("a".to_string(), vars());
        let b = ("b".to_string(), vars());
        let c = (
            "c".to_string(),
            Vars {
                host: "web".into(),
                ..vars()
            },
        );
        let mut values = HashMap::new();
        values.insert("Unit".to_string(), "nginx".to_string());
        let mac = Macro {
            text: "systemctl restart {input:Unit}\necho {host}".into(),
            ..m("x")
        };
        let sent: Vec<(String, Vec<u8>)> = [a, c, b]
            .into_iter()
            .map(|(n, v)| (n, sent_bytes(&mac, &v, &values)))
            .collect();
        assert_eq!(
            preview(&sent),
            vec![
                (
                    vec!["a".to_string(), "b".to_string()],
                    b"systemctl restart nginx\recho db1.example\r".to_vec()
                ),
                (
                    vec!["c".to_string()],
                    b"systemctl restart nginx\recho web\r".to_vec()
                ),
            ]
        );
        assert!(preview(&[]).is_empty());
    }

    #[test]
    fn multi_line_is_typed_with_enter() {
        assert_eq!(to_bytes("a\nb", false), b"a\rb");
        assert_eq!(to_bytes("a\r\nb", true), b"a\rb\r");
        assert_eq!(to_bytes("", true), b"\r");
    }

    #[test]
    fn inheritance_order_connection_folder_parent_global() {
        let parent = Folder {
            name: "parent".into(),
            macros: vec![m("p")],
            ..Folder::default()
        };
        let child = Folder {
            name: "child".into(),
            parent: Some(parent.id),
            macros: vec![m("f1"), m("f2")],
            ..Folder::default()
        };
        let conn = Connection {
            folder: Some(child.id),
            macros: vec![m("c")],
            ..Connection::default()
        };
        let other = Connection {
            macros: vec![m("x")],
            ..Connection::default()
        };
        let p = Profile {
            folders: vec![parent.clone(), child.clone()],
            connections: vec![conn.clone(), other],
            macros: vec![m("g")],
            ..Profile::default()
        };
        let names = |l: Vec<(Scope, &Macro)>| -> Vec<String> {
            l.into_iter().map(|(_, m)| m.name.clone()).collect()
        };
        assert_eq!(
            names(for_connection(&p, Some(conn.id))),
            vec!["c", "f1", "f2", "p", "g"]
        );
        let list = for_connection(&p, Some(conn.id));
        assert_eq!(list[0].0, Scope::Connection(conn.id));
        assert_eq!(list[1].0, Scope::Folder(child.id));
        assert_eq!(list[3].0, Scope::Folder(parent.id));
        assert_eq!(list[4].0, Scope::Global);
        assert_eq!(names(for_connection(&p, None)), vec!["g"]);
        assert_eq!(names(for_connection(&p, Some(Uuid::new_v4()))), vec!["g"]);
    }

    #[test]
    fn folder_cycle_stops() {
        let mut a = Folder {
            macros: vec![m("a")],
            ..Folder::default()
        };
        let b = Folder {
            parent: Some(a.id),
            macros: vec![m("b")],
            ..Folder::default()
        };
        a.parent = Some(b.id);
        let conn = Connection {
            folder: Some(a.id),
            ..Connection::default()
        };
        let p = Profile {
            folders: vec![a, b],
            connections: vec![conn.clone()],
            ..Profile::default()
        };
        assert_eq!(for_connection(&p, Some(conn.id)).len(), 2);
    }

    #[test]
    fn shortcut_conflicts() {
        let map = keymap::preset(crate::model::KeymapPreset::WindowsTerminal);
        // Exact clash with New tab, case and spacing ignored.
        let (actions, _) = shortcut_clashes("Ctrl-Shift-T", &map, &[]);
        assert_eq!(actions, vec![Action::NewTab]);
        // Free key.
        let (actions, macros) = shortcut_clashes("ctrl-alt-m", &map, &[]);
        assert!(actions.is_empty() && macros.is_empty());
        // Prefix clash with another macro, both directions.
        let other = Macro {
            name: "deploy".into(),
            shortcut: Some("ctrl-b d".into()),
            ..Macro::default()
        };
        let (_, macros) = shortcut_clashes("ctrl-b", &map, &[&other]);
        assert_eq!(macros, vec!["deploy"]);
        assert!(bindings_clash("ctrl-b d", "ctrl-b"));
        assert!(!bindings_clash("ctrl-b d", "ctrl-b e"));
        assert!(!bindings_clash("", "ctrl-b"));
    }

    #[test]
    fn shortcuts_are_collected_and_found() {
        let mut g = m("g");
        g.shortcut = Some("Ctrl-Alt-1".into());
        let mut c = m("c");
        c.shortcut = Some("ctrl-alt-1".into());
        let mut bad = m("bad");
        bad.shortcut = Some("ctrl-".into());
        let conn = Connection {
            macros: vec![c],
            ..Connection::default()
        };
        let p = Profile {
            connections: vec![conn.clone()],
            macros: vec![g, bad],
            ..Profile::default()
        };
        assert_eq!(shortcuts(&p), vec!["ctrl-alt-1"]);
        // The connection's own macro wins over the global one.
        let list = for_connection(&p, Some(conn.id));
        assert_eq!(by_shortcut(&list, "ctrl-alt-1").unwrap().name, "c");
        let list = for_connection(&p, None);
        assert_eq!(by_shortcut(&list, "ctrl-alt-1").unwrap().name, "g");
        assert!(by_shortcut(&list, "ctrl-alt-2").is_none());
    }

    #[test]
    fn non_ascii_macro_shortcuts_do_not_panic() {
        let macros = ["ctrl-ä", "-ä", "strg+€", "😀", "ctrl-alt-ß", "ä+"]
            .into_iter()
            .map(|k| {
                let mut x = m(k);
                x.shortcut = Some(k.into());
                x
            })
            .collect();
        let p = Profile {
            macros,
            ..Profile::default()
        };
        let keys = shortcuts(&p);
        assert!(keys.contains(&"ctrl-ä".to_string()), "{keys:?}");
        let list = for_connection(&p, None);
        assert_eq!(by_shortcut(&list, "ctrl-ä").unwrap().name, "ctrl-ä");
        assert!(bindings_clash("ctrl-ä", "ctrl-ä x"));
    }
}
