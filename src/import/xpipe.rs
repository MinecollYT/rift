//! XPipe connections from its storage folder.
//!
//! Layout: `stores/<uuid>/entry.json` (name, category, color) and
//! `stores/<uuid>/store.json` (type and settings), `categories/<uuid>/
//! category.json` (name, parent). Nothing else is opened: not `vaultkey`,
//! not `data/`. Secrets in the files (passwords, keys) are vault-encrypted
//! objects and are never looked at; only plain strings are taken.
//!
//! [`xpipe`] reads the files, [`map`] turns the entries into candidates.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::Path;

use serde_json::Value;

use super::{Candidate, Gateway, Preview, Reason, Source, numeric_port, set_gateways};
use crate::model::TagColor;

/// Built-in ids from XPipe's `DataStorage`.
const ALL_CONNECTIONS: &str = "bfb0b51a-e7a3-4ce4-8878-8d4cb5828d6c";
const DEFAULT_CATEGORY: &str = "97458c07-75c0-4f9d-a06e-92d8cdf67c40";
const LOCAL_MACHINE: &str = "f0ec68aa-63f5-405c-b178-9a4454556d6b";

/// One entry of XPipe's connection tree: `entry.json` and `store.json` put
/// together.
struct Entry {
    uuid: String,
    name: String,
    /// Id of the category it is in.
    category: Option<String>,
    color: Option<String>,
    /// `store.json`; its fields depend on the type.
    store: Value,
}

/// A category, which is XPipe's kind of folder.
struct Category {
    name: String,
    /// Id of the category above it; none for the root.
    parent: Option<String>,
}

/// All categories by id.
type Categories = HashMap<String, Category>;

impl Entry {
    /// XPipe's store type, such as `ssh` or `docker`; empty if it is missing.
    fn kind(&self) -> &str {
        self.store["type"].as_str().unwrap_or_default()
    }
}

/// Reads an XPipe storage folder. Errors only if `dir/stores` cannot be
/// listed; a broken entry is reported and skipped.
pub fn xpipe(dir: &Path) -> io::Result<Preview> {
    let mut p = Preview::new(Source::XPipe);
    let mut entries = Vec::new();
    let mut dirs: Vec<_> = std::fs::read_dir(dir.join("stores"))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for d in dirs {
        let read = |f: &str| -> Result<Value, String> {
            let text = std::fs::read_to_string(d.join(f)).map_err(|e| e.to_string())?;
            serde_json::from_str(&text).map_err(|e| e.to_string())
        };
        let (entry, store) = match (read("entry.json"), read("store.json")) {
            (Ok(e), Ok(s)) => (e, s),
            (Err(e), _) | (_, Err(e)) => {
                let id = d.file_name().unwrap_or_default().to_string_lossy();
                p.skip(id, Reason::Unreadable(e));
                continue;
            }
        };
        let s = |k: &str| entry[k].as_str().map(str::to_string);
        entries.push(Entry {
            uuid: s("uuid").unwrap_or_default(),
            name: s("name").unwrap_or_default(),
            category: s("categoryUuid"),
            color: s("color"),
            store,
        });
    }
    let categories = read_categories(&dir.join("categories"));
    map(&mut p, &entries, &categories);
    Ok(p)
}

/// Reads the categories. A missing folder means there are none, and a broken
/// file is left out.
fn read_categories(dir: &Path) -> Categories {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return HashMap::new();
    };
    rd.filter_map(Result::ok)
        .filter_map(|e| std::fs::read_to_string(e.path().join("category.json")).ok())
        .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
        .filter_map(|c| {
            let id = c["uuid"].as_str()?.to_string();
            let name = c["name"].as_str().unwrap_or_default().to_string();
            let parent = c["parentUuid"].as_str().map(str::to_string);
            Some((id, Category { name, parent }))
        })
        .collect()
}

/// How many nested categories are followed. The limit is there because a loop
/// in a hand-edited file must not hang the import.
const MAX_CATEGORY_DEPTH: usize = 32;

/// Folder path of a category, outermost first: its chain without the root and
/// the built-in "All connections" and "Default" categories.
fn folder(cats: &Categories, id: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = id;
    for _ in 0..MAX_CATEGORY_DEPTH {
        let Some(cur) = at else { break };
        let Some(category) = cats.get(cur) else {
            break;
        };
        if category.parent.is_some() && cur != ALL_CONNECTIONS && cur != DEFAULT_CATEGORY {
            out.push(category.name.clone());
        }
        at = category.parent.as_deref();
    }
    out.reverse();
    out
}

/// Types that are no connection of their own (identities, scripts, groups,
/// the local machine): ignored without a note.
fn ignored(kind: &str) -> bool {
    let k = kind.to_ascii_lowercase();
    k == "local"
        || k.contains("identity")
        || k.starts_with("script")
        || k.ends_with("group")
        || k == "shellenvironment"
}

/// The tag color for XPipe's color name; none for a name Rift does not know.
fn color(c: Option<&str>) -> Option<TagColor> {
    match c? {
        "red" => Some(TagColor::Red),
        "green" => Some(TagColor::Green),
        "yellow" => Some(TagColor::Yellow),
        "blue" => Some(TagColor::Blue),
        _ => None,
    }
}

/// Plain-text user of an `ssh` store: its own `user`, else the `username`
/// of its identity (inline or a referenced identity entry). Encrypted
/// values are objects and never match.
fn user_of(store: &Value, by_id: &HashMap<&str, &Entry>) -> String {
    if let Some(u) = store["user"].as_str() {
        return u.to_string();
    }
    let ident = &store["identity"];
    let target = ident["ref"]["storeId"]
        .as_str()
        .and_then(|id| by_id.get(id))
        .map(|e| &e.store);
    target
        .and_then(|t| find_username(t, 0))
        .or_else(|| find_username(ident, 0))
        .unwrap_or_default()
}

/// How many levels below its start [`find_username`] looks.
const MAX_IDENTITY_DEPTH: usize = 4;

/// The first plain `username` in `v` or the objects inside it. `ref` is left
/// out: it points to another entry.
fn find_username(v: &Value, depth: usize) -> Option<String> {
    if depth > MAX_IDENTITY_DEPTH {
        return None;
    }
    let obj = v.as_object()?;
    if let Some(u) = obj.get("username").and_then(Value::as_str) {
        return Some(u.to_string());
    }
    obj.iter()
        .filter(|(k, _)| k.as_str() != "ref")
        .find_map(|(_, v)| find_username(v, depth + 1))
}

/// Host, port and user of an `ssh` store; `None` without a host.
fn target(store: &Value, by_id: &HashMap<&str, &Entry>) -> Option<(String, Option<i64>, String)> {
    let host = store["host"].as_str()?.trim().to_string();
    (!host.is_empty()).then(|| (host, store["port"].as_i64(), user_of(store, by_id)))
}

/// Turns the `ssh` entries into candidates and counts the entries of other
/// types, which the preview then lists per type.
fn map(p: &mut Preview, entries: &[Entry], cats: &Categories) {
    let by_id: HashMap<&str, &Entry> = entries.iter().map(|e| (e.uuid.as_str(), e)).collect();
    let mut other: BTreeMap<String, usize> = BTreeMap::new();
    // (candidate index, proxy entry) to link after every candidate exists.
    let mut proxies: Vec<(usize, &Entry)> = Vec::new();
    for e in entries {
        let kind = e.kind();
        if kind != "ssh" {
            if !ignored(kind) && !kind.is_empty() {
                *other.entry(kind.to_string()).or_default() += 1;
            }
            continue;
        }
        let name = if e.name.trim().is_empty() {
            e.uuid.clone()
        } else {
            e.name.clone()
        };
        let Some((host, port, user)) = target(&e.store, &by_id) else {
            p.skip(name, Reason::NoHost);
            continue;
        };
        let Some(port) = numeric_port(p, &name, port, 22) else {
            continue;
        };
        p.items.push(Candidate {
            uid: e.uuid.clone(),
            name: name.clone(),
            host,
            port,
            user,
            folder: folder(cats, e.category.as_deref()),
            color: color(e.color.as_deref()),
            ..Default::default()
        });
        // The entry it connects through. The local machine means directly.
        let proxy = e.store["proxy"]["storeId"].as_str();
        match proxy.map(|id| (id, by_id.get(id))) {
            None => {}
            Some((LOCAL_MACHINE, _)) => {}
            Some((_, Some(t))) if t.kind() == "local" => {}
            Some((_, Some(t))) if t.kind() == "ssh" => proxies.push((p.items.len() - 1, *t)),
            Some((_, Some(t))) => p.skip(
                name,
                Reason::Unsupported(format!("XPipe connection via {}", type_label(t.kind()))),
            ),
            Some((_, None)) => p.skip(name, Reason::JumpUnresolved("XPipe".into())),
        }
    }
    for (idx, t) in proxies {
        let Some((host, port, user)) = target(&t.store, &by_id) else {
            let n = p.items[idx].name.clone();
            p.skip(n, Reason::JumpUnresolved(t.name.clone()));
            continue;
        };
        let port = port.and_then(|n| u16::try_from(n).ok()).unwrap_or(22);
        set_gateways(
            p,
            idx,
            vec![Gateway {
                host,
                port,
                user,
                key_file: None,
            }],
        );
    }
    for (kind, n) in other {
        let label = type_label(&kind);
        p.skip(format!("{label} ({n})"), Reason::Kind(label));
    }
}

/// Readable name of an XPipe store type (`docker` -> `Docker`); unknown
/// ones capitalized.
fn type_label(kind: &str) -> String {
    let k = kind.to_ascii_lowercase();
    let known = [
        ("docker", "Docker"),
        ("podman", "Podman"),
        ("lxd", "LXD"),
        ("incus", "Incus"),
        ("k8s", "Kubernetes"),
        ("kubernetes", "Kubernetes"),
        ("wsl", "WSL"),
        ("proxmox", "Proxmox"),
        ("hyperv", "Hyper-V"),
        ("vmware", "VMware"),
        ("virtualbox", "VirtualBox"),
        ("tailscale", "Tailscale"),
        ("teleport", "Teleport"),
        ("vnc", "VNC"),
        ("rdp", "RDP"),
        ("serial", "Serial"),
        ("telnet", "Telnet"),
        ("powershell", "PowerShell"),
        ("cmd", "cmd"),
    ];
    if let Some((_, label)) = known.iter().find(|(prefix, _)| k.starts_with(prefix)) {
        return (*label).to_string();
    }
    let mut c = kind.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{JumpRef, apply, prepare};
    use crate::model::Profile;
    use serde_json::json;

    struct Dir(tempfile::TempDir);

    impl Dir {
        fn new() -> Self {
            let d = tempfile::tempdir().unwrap();
            std::fs::create_dir(d.path().join("stores")).unwrap();
            Self(d)
        }

        fn store(&self, uuid: &str, entry: Value, store: Value) {
            let d = self.0.path().join("stores").join(uuid);
            std::fs::create_dir_all(&d).unwrap();
            let mut entry = entry;
            entry["uuid"] = json!(uuid);
            std::fs::write(d.join("entry.json"), entry.to_string()).unwrap();
            std::fs::write(d.join("store.json"), store.to_string()).unwrap();
        }

        fn category(&self, uuid: &str, name: &str, parent: Option<&str>) {
            let d = self.0.path().join("categories").join(uuid);
            std::fs::create_dir_all(&d).unwrap();
            let c = json!({"uuid": uuid, "name": name, "parentUuid": parent, "share": false});
            std::fs::write(d.join("category.json"), c.to_string()).unwrap();
        }
    }

    const IDENT: &str = "00000000-0000-4000-8000-000000000001";
    const WORK: &str = "00000000-0000-4000-8000-000000000002";
    const LAB: &str = "00000000-0000-4000-8000-000000000003";

    fn vault() -> Value {
        json!({"secret": {"type": "vault", "encryptedValue": "AAAA"}, "encryptedToken": {"token": "BBBB"}})
    }

    fn ssh(host: &str, port: i64, proxy: &str) -> Value {
        json!({
            "type": "ssh", "host": host, "port": port,
            "proxy": {"storeId": proxy},
            "identity": {"type": "ref", "ref": {"storeId": IDENT}},
            "dontInteractWithSystem": false, "forwardX11": false, "additionalOptions": null
        })
    }

    fn fixture() -> Dir {
        let d = Dir::new();
        d.category(ALL_CONNECTIONS, "All connections", None);
        d.category(DEFAULT_CATEGORY, "Default", Some(ALL_CONNECTIONS));
        d.category(WORK, "Work", Some(ALL_CONNECTIONS));
        d.category(LAB, "Lab", Some(WORK));
        d.store(
            LOCAL_MACHINE,
            json!({"name": "Local Machine"}),
            json!({"type": "local"}),
        );
        d.store(
            IDENT,
            json!({"name": "me"}),
            json!({"type": "localIdentity", "username": "alice", "password": vault(), "sshIdentity": vault()}),
        );
        d.store(
            "10000000-0000-4000-8000-000000000001",
            json!({"name": "bastion", "categoryUuid": DEFAULT_CATEGORY, "color": "red"}),
            ssh("bastion.example.com", 22, LOCAL_MACHINE),
        );
        d.store(
            "10000000-0000-4000-8000-000000000002",
            json!({"name": "inner", "categoryUuid": LAB}),
            ssh("192.0.2.20", 2222, "10000000-0000-4000-8000-000000000001"),
        );
        // Same name as above in another category.
        d.store(
            "10000000-0000-4000-8000-000000000003",
            json!({"name": "inner", "categoryUuid": WORK, "color": "purple"}),
            json!({"type": "ssh", "host": "2001:db8::3", "user": "root", "identity": {"type": "inPlace", "identity": {"username": "ignored"}}}),
        );
        d.store(
            "10000000-0000-4000-8000-000000000004",
            json!({"name": "in container"}),
            ssh("192.0.2.21", 22, "20000000-0000-4000-8000-000000000001"),
        );
        d.store(
            "20000000-0000-4000-8000-000000000001",
            json!({"name": "c1"}),
            json!({"type": "docker", "containerName": "c1"}),
        );
        d.store(
            "20000000-0000-4000-8000-000000000002",
            json!({"name": "c2"}),
            json!({"type": "docker", "containerName": "c2"}),
        );
        d.store(
            "20000000-0000-4000-8000-000000000003",
            json!({"name": "s"}),
            json!({"type": "script", "commands": "echo hi"}),
        );
        d.store(
            "20000000-0000-4000-8000-000000000004",
            json!({"name": "noh"}),
            json!({"type": "ssh", "port": 22}),
        );
        d.store(
            "20000000-0000-4000-8000-000000000005",
            json!({"name": "badport"}),
            json!({"type": "ssh", "host": "b.example.com", "port": 70000}),
        );
        d.store(
            "20000000-0000-4000-8000-000000000006",
            json!({"name": "inline", "categoryUuid": WORK}),
            json!({"type": "ssh", "host": "i.example.com", "identity": {"type": "inPlace", "identity": {"username": "carol", "password": vault()}}}),
        );
        d
    }

    #[test]
    fn maps_ssh_entries_categories_colors_and_users() {
        let d = fixture();
        let p = xpipe(d.0.path()).unwrap();
        let got: Vec<_> = p
            .items
            .iter()
            .map(|c| {
                (
                    c.name.as_str(),
                    c.host.as_str(),
                    c.port,
                    c.user.as_str(),
                    c.folder.join("/"),
                    c.color,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "bastion",
                    "bastion.example.com",
                    22,
                    "alice",
                    String::new(),
                    Some(TagColor::Red)
                ),
                (
                    "inner",
                    "192.0.2.20",
                    2222,
                    "alice",
                    "Work/Lab".into(),
                    None
                ),
                ("inner", "2001:db8::3", 22, "root", "Work".into(), None),
                (
                    "in container",
                    "192.0.2.21",
                    22,
                    "alice",
                    String::new(),
                    None
                ),
                ("inline", "i.example.com", 22, "carol", "Work".into(), None),
            ]
        );
        let reasons: Vec<_> = p
            .skipped
            .iter()
            .map(|s| (s.name.clone(), s.reason.clone()))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (
                    "in container".into(),
                    Reason::Unsupported("XPipe connection via Docker".into())
                ),
                ("noh".into(), Reason::NoHost),
                ("badport".into(), Reason::BadPort("70000".into())),
                ("Docker (2)".into(), Reason::Kind("Docker".into())),
            ]
        );
        assert_eq!(type_label("k8sPod"), "Kubernetes");
        assert_eq!(type_label("fooBar"), "FooBar");
        // No secret material ends up anywhere.
        let dump = format!("{p:?}");
        assert!(!dump.contains("AAAA") && !dump.contains("BBBB"));
    }

    #[test]
    fn proxy_entry_becomes_jump_host_and_names_may_repeat() {
        let d = fixture();
        let mut p = xpipe(d.0.path()).unwrap();
        let mut profile = Profile::default();
        prepare(&mut p, &profile);
        let inner = &p.items[1];
        assert_eq!(
            inner.jump,
            Some(JumpRef::Import(
                "10000000-0000-4000-8000-000000000001".into()
            ))
        );
        assert_eq!(apply(&mut profile, &p, 0, false), 5);
        assert_eq!(
            profile
                .connections
                .iter()
                .filter(|c| c.name == "inner")
                .count(),
            2
        );
    }

    #[test]
    fn missing_storage_is_error_and_broken_entry_reported() {
        let d = tempfile::tempdir().unwrap();
        assert!(xpipe(d.path()).is_err());
        let d = Dir::new();
        let bad = d.0.path().join("stores").join("broken");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("entry.json"), "{not json").unwrap();
        let p = xpipe(d.0.path()).unwrap();
        assert!(p.items.is_empty());
        assert_eq!(p.skipped.len(), 1);
        assert!(matches!(p.skipped[0].reason, Reason::Unreadable(_)));
    }
}
