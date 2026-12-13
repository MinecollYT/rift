//! Macros: saved text snippets typed into a terminal. Pure logic here
//! (which macros a session sees, placeholder expansion, the bytes sent,
//! shortcut clashes); the dialogs live in `ui::macros`.
//!
//! Placeholders: `{host}`, `{port}`, `{user}`, `{name}` (connection name),
//! `{input:Label}` (asked once before sending, one dialog for all inputs).
//! `{{` and `}}` are literal braces. Anything else in braces stays as typed
//! (the editor warns about it).

use std::collections::{BTreeMap, HashMap, HashSet};

use uuid::Uuid;

use crate::keymap;
use crate::model::{Action, Macro, Profile};

/// Where a macro is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Connection(Uuid),
    Folder(Uuid),
    Global,
}

/// The macros a session of connection `conn` offers, in list order: the
/// connection's own, then its folder's (nearest folder first, up the tree),
/// then the global ones. `None` (no connection, e.g. no terminal focused)
/// gives the global ones only. A folder cycle (hand-edited file) stops the
/// walk.
pub fn for_connection(p: &Profile, conn: Option<Uuid>) -> Vec<(Scope, &Macro)> {
    let mut out: Vec<(Scope, &Macro)> = Vec::new();
    if let Some(c) = conn.and_then(|id| p.connections.iter().find(|c| c.id == id)) {
        out.extend(c.macros.iter().map(|m| (Scope::Connection(c.id), m)));
        let mut seen = HashSet::new();
        let mut cur = c.folder;
        while let Some(id) = cur {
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

/// Values for the fixed placeholders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vars {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub name: String,
}

/// One part of a macro text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Var(&'static str),
    Input(String),
}

const VARS: [&str; 4] = ["host", "port", "user", "name"];

/// Splits `text` into literal text, placeholders and inputs. Unknown
/// placeholders (and a `{` without a closing `}`) stay literal text and
/// are listed in the second value.
fn parse(text: &str) -> (Vec<Part>, Vec<String>) {
    let mut parts = Vec::new();
    let mut unknown = Vec::new();
    let mut lit = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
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
                    let inner = &rest[1..end];
                    let part = if let Some(v) = VARS.iter().find(|v| **v == inner) {
                        Some(Part::Var(v))
                    } else {
                        inner
                            .strip_prefix("input:")
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(|l| Part::Input(l.to_string()))
                    };
                    match part {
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

/// Placeholders in `text` that are not known (shown as a warning in the
/// editor; they are sent as typed).
pub fn unknown_placeholders(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    parse(text)
        .1
        .into_iter()
        .filter(|u| seen.insert(u.clone()))
        .collect()
}

/// Labels of the `{input:...}` fields, each once, in order of appearance.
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

/// `text` with the placeholders filled in. An input without a value
/// becomes empty.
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

/// True if running `mac` first shows the final text and waits for "Run".
/// Asked after the `{input:...}` values, so the text shown is the one sent.
pub fn needs_confirm(mac: &Macro) -> bool {
    mac.confirm
}

/// What the run confirmation shows: `text` expanded for every target
/// (name, its placeholder values), targets that get the same text grouped,
/// in order of first appearance.
pub fn preview(
    text: &str,
    targets: &[(String, Vars)],
    inputs: &HashMap<String, String>,
) -> Vec<(Vec<String>, String)> {
    let mut out: Vec<(Vec<String>, String)> = Vec::new();
    for (name, vars) in targets {
        let t = expand(text, vars, inputs);
        match out.iter_mut().find(|(_, x)| *x == t) {
            Some((names, _)) => names.push(name.clone()),
            None => out.push((vec![name.clone()], t)),
        }
    }
    out
}

/// The bytes sent for an expanded macro text: typed line by line, each
/// line break as Enter (CR), like typing it, not as a bracketed paste.
/// `enter` adds a final Enter.
pub fn to_bytes(text: &str, enter: bool) -> Vec<u8> {
    let mut out = text.replace("\r\n", "\n").replace('\n', "\r");
    if enter {
        out.push('\r');
    }
    out.into_bytes()
}

/// Lower-cased strokes of a binding, whitespace collapsed.
fn strokes(keys: &str) -> Vec<String> {
    keys.split_whitespace().map(str::to_lowercase).collect()
}

/// True if two bindings are the same or one starts the other (GPUI then
/// waits for more keys and one of them never fires as expected).
pub fn bindings_clash(a: &str, b: &str) -> bool {
    let (a, b) = (strokes(a), strokes(b));
    !a.is_empty() && !b.is_empty() && (a.starts_with(&b) || b.starts_with(&a))
}

/// What a macro shortcut collides with: Rift actions of the effective
/// keymap, and names of `others` (macros shown in the same list) that use
/// the same or a prefix-clashing shortcut.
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

/// Every distinct macro shortcut in the profile, normalized, sorted. These
/// are bound as keys; which macro runs is decided when the key is pressed.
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

/// The first macro of `list` bound to `keys` (normalized compare).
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
        assert!(!needs_confirm(&mac));
        mac.confirm = true;
        assert!(needs_confirm(&mac));
    }

    #[test]
    fn preview_expands_per_target_and_groups_equal_texts() {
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
        let text = "systemctl restart {input:Unit}\necho {host}";
        assert_eq!(
            preview(text, &[a, c, b], &values),
            vec![
                (
                    vec!["a".to_string(), "b".to_string()],
                    "systemctl restart nginx\necho db1.example".to_string()
                ),
                (
                    vec!["c".to_string()],
                    "systemctl restart nginx\necho web".to_string()
                ),
            ]
        );
        assert!(preview(text, &[], &values).is_empty());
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
}
