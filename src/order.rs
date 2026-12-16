//! Arranging the sidebar tree: moving folders and connections between
//! folders and within one, keyboard steps, sort-by-name normalization and
//! the undo snapshot. No UI here (see `ui::sidebar`).
//!
//! Manual order is the order of `Profile::folders` and
//! `Profile::connections`: siblings (same parent folder) are shown in the
//! order they appear in their list. A move removes the item from its list
//! and inserts it next to its new neighbour (or at the end of the target
//! folder), so the files keep an ordered list and need no order field.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::model::{Connection, Folder, Profile, SortMode};

/// Where a dragged or moved item goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Right before this sibling (same kind: folder before folder,
    /// connection before connection); takes the sibling's parent.
    Before(Uuid),
    /// Right after this sibling.
    After(Uuid),
    /// Last in this folder (`None` = top level).
    Into(Option<Uuid>),
}

impl Target {
    /// Reordering among siblings only means something in manual order.
    pub fn reorders(self) -> bool {
        matches!(self, Target::Before(_) | Target::After(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveError {
    /// The item or the target does not exist.
    NotFound,
    /// A folder cannot go into itself or one of its subfolders.
    IntoItself,
    /// Before/after a sibling of the other kind (folders always come first).
    KindMismatch,
}

/// Parent of every folder as the tree shows it: a missing parent or a
/// parent cycle (hand-edited file) puts the folder at the top level.
pub fn effective_parents(p: &Profile) -> HashMap<Uuid, Option<Uuid>> {
    let parent: HashMap<Uuid, Option<Uuid>> = p.folders.iter().map(|f| (f.id, f.parent)).collect();
    p.folders
        .iter()
        .map(|f| {
            let mut seen = HashSet::from([f.id]);
            let mut cur = f.parent;
            let ok = loop {
                match cur {
                    None => break true,
                    Some(id) if !parent.contains_key(&id) || !seen.insert(id) => break false,
                    Some(id) => cur = parent[&id],
                }
            };
            (f.id, if ok { f.parent } else { None })
        })
        .collect()
}

/// Folder of a connection as the tree shows it (top level if the folder
/// does not exist).
pub fn conn_folder(c: &Connection, parents: &HashMap<Uuid, Option<Uuid>>) -> Option<Uuid> {
    c.folder.filter(|f| parents.contains_key(f))
}

/// True if `folder` is `root` or lies anywhere below it.
pub fn is_within(parents: &HashMap<Uuid, Option<Uuid>>, folder: Uuid, root: Uuid) -> bool {
    let mut cur = Some(folder);
    // Effective parents have no cycles; the bound is a second guard.
    for _ in 0..=parents.len() {
        match cur {
            Some(id) if id == root => return true,
            Some(id) => cur = parents.get(&id).copied().flatten(),
            None => return false,
        }
    }
    false
}

/// Label of a connection as the sidebar shows it: its name, or the host.
pub fn conn_label(c: &Connection) -> &str {
    if c.name.trim().is_empty() {
        &c.host
    } else {
        &c.name
    }
}

/// Sort key of a name in "by name" order.
pub fn name_key(s: &str) -> String {
    s.to_lowercase()
}

/// Puts both lists into the order "by name" shows, so switching to manual
/// order starts from what the user saw. Stable: equal names keep their
/// relative order.
pub fn sort_by_name(p: &mut Profile) {
    p.folders.sort_by_cached_key(|f| name_key(&f.name));
    p.connections
        .sort_by_cached_key(|c| name_key(conn_label(c)));
}

/// Switches to manual order, starting from the name order on screen.
/// Does nothing if the profile is in manual order already.
pub fn make_manual(p: &mut Profile) {
    if p.sort == SortMode::Name {
        sort_by_name(p);
        p.sort = SortMode::Manual;
    }
}

/// Moves folder or connection `id` to `to`. A reorder (`Before`/`After`)
/// in a profile sorted by name first switches it to manual order (see
/// [`make_manual`]). Returns whether anything changed.
pub fn move_item(p: &mut Profile, id: Uuid, to: Target) -> Result<bool, MoveError> {
    let parents = effective_parents(p);
    let is_folder = parents.contains_key(&id);
    if !is_folder && !p.connections.iter().any(|c| c.id == id) {
        return Err(MoveError::NotFound);
    }
    match to {
        Target::Into(Some(f)) if !parents.contains_key(&f) => return Err(MoveError::NotFound),
        Target::Before(t) | Target::After(t) if t == id => return Ok(false),
        _ => {}
    }
    let new_parent = if is_folder {
        folder_destination(p, &parents, id, to)?
    } else {
        connection_destination(p, &parents, to)?
    };
    let before = layout(p);
    if to.reorders() {
        make_manual(p);
    }
    // Looked up only now: `make_manual` may have sorted the lists.
    if is_folder {
        let ix = p.folders.iter().position(|f| f.id == id).expect("checked");
        let mut f = p.folders.remove(ix);
        f.parent = new_parent;
        insert(&mut p.folders, f, to, |f: &Folder| f.id);
    } else {
        let ix = p
            .connections
            .iter()
            .position(|c| c.id == id)
            .expect("checked");
        let mut c = p.connections.remove(ix);
        c.folder = new_parent;
        insert(&mut p.connections, c, to, |c: &Connection| c.id);
    }
    Ok(layout(p) != before)
}

/// The parent folder `id` (a folder) gets when it is moved to `to`. Fails if
/// that is the folder itself or lies below it, or if the sibling to go next to
/// is a connection or does not exist.
fn folder_destination(
    p: &Profile,
    parents: &HashMap<Uuid, Option<Uuid>>,
    id: Uuid,
    to: Target,
) -> Result<Option<Uuid>, MoveError> {
    match to {
        Target::Into(parent) => {
            if parent.is_some_and(|f| is_within(parents, f, id)) {
                return Err(MoveError::IntoItself);
            }
            Ok(parent)
        }
        Target::Before(t) | Target::After(t) => {
            let Some(parent) = parents.get(&t) else {
                return Err(if p.connections.iter().any(|c| c.id == t) {
                    MoveError::KindMismatch
                } else {
                    MoveError::NotFound
                });
            };
            if is_within(parents, t, id) {
                return Err(MoveError::IntoItself);
            }
            Ok(*parent)
        }
    }
}

/// The folder a connection gets when it is moved to `to`. Fails if the sibling
/// to go next to is a folder or does not exist.
fn connection_destination(
    p: &Profile,
    parents: &HashMap<Uuid, Option<Uuid>>,
    to: Target,
) -> Result<Option<Uuid>, MoveError> {
    match to {
        Target::Into(folder) => Ok(folder),
        Target::Before(t) | Target::After(t) => match p.connections.iter().find(|c| c.id == t) {
            Some(c) => Ok(conn_folder(c, parents)),
            None if parents.contains_key(&t) => Err(MoveError::KindMismatch),
            None => Err(MoveError::NotFound),
        },
    }
}

/// Inserts `item` before/after its target, or at the end for `Into`.
fn insert<T>(list: &mut Vec<T>, item: T, to: Target, id: impl Fn(&T) -> Uuid) {
    let at = match to {
        Target::Before(t) => list.iter().position(|x| id(x) == t),
        Target::After(t) => list.iter().position(|x| id(x) == t).map(|i| i + 1),
        Target::Into(_) => None,
    };
    match at {
        Some(i) => list.insert(i, item),
        None => list.push(item),
    }
}

/// The sibling the item would swap with on Alt+Up (`up`) or Alt+Down, as
/// the target for [`move_item`], in the order the sidebar shows now.
/// `None` at the first/last place.
pub fn step_target(p: &Profile, id: Uuid, up: bool) -> Option<Target> {
    let parents = effective_parents(p);
    let mut siblings: Vec<(Uuid, String)> = if let Some(parent) = parents.get(&id) {
        p.folders
            .iter()
            .filter(|f| parents[&f.id] == *parent)
            .map(|f| (f.id, name_key(&f.name)))
            .collect()
    } else {
        let c = p.connections.iter().find(|c| c.id == id)?;
        let folder = conn_folder(c, &parents);
        p.connections
            .iter()
            .filter(|c| conn_folder(c, &parents) == folder)
            .map(|c| (c.id, name_key(conn_label(c))))
            .collect()
    };
    if p.sort == SortMode::Name {
        siblings.sort_by(|a, b| a.1.cmp(&b.1));
    }
    let ix = siblings.iter().position(|(s, _)| *s == id)?;
    if up {
        let (prev, _) = siblings.get(ix.checked_sub(1)?)?;
        Some(Target::Before(*prev))
    } else {
        let (next, _) = siblings.get(ix + 1)?;
        Some(Target::After(*next))
    }
}

/// Snapshot of the sidebar arrangement, for undo.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    sort: SortMode,
    folders: Vec<(Uuid, Option<Uuid>)>,
    connections: Vec<(Uuid, Option<Uuid>)>,
}

pub fn layout(p: &Profile) -> Layout {
    Layout {
        sort: p.sort,
        folders: p.folders.iter().map(|f| (f.id, f.parent)).collect(),
        connections: p.connections.iter().map(|c| (c.id, c.folder)).collect(),
    }
}

/// Puts the arrangement of `l` back: sort mode, order, parent folders.
/// Items added since keep their relative order after the known ones;
/// deleted ones are skipped. Nothing but order and parents changes.
pub fn restore(p: &mut Profile, l: &Layout) {
    p.sort = l.sort;
    fn apply<T>(
        list: &mut [T],
        snap: &[(Uuid, Option<Uuid>)],
        id: impl Fn(&T) -> Uuid,
        parent: impl Fn(&mut T) -> &mut Option<Uuid>,
    ) {
        let pos: HashMap<Uuid, usize> = snap
            .iter()
            .enumerate()
            .map(|(i, (id, _))| (*id, i))
            .collect();
        for x in list.iter_mut() {
            if let Some(&i) = pos.get(&id(x)) {
                *parent(x) = snap[i].1;
            }
        }
        list.sort_by_key(|x| pos.get(&id(x)).copied().unwrap_or(usize::MAX));
    }
    apply(&mut p.folders, &l.folders, |f| f.id, |f| &mut f.parent);
    apply(
        &mut p.connections,
        &l.connections,
        |c| c.id,
        |c| &mut c.folder,
    );
}

/// The entry a delete took out, at its place in its list.
#[derive(Debug, Clone)]
enum Taken {
    Folder(usize, Folder),
    Connection(usize, Box<Connection>),
}

/// What a delete changed, to put back on undo: the entry itself (every
/// setting, icon and its place in the list) and, for a folder, the
/// entries that moved up out of it.
#[derive(Debug, Clone)]
pub struct Removed {
    taken: Taken,
    /// Where the folder's content went (its parent).
    moved_to: Option<Uuid>,
    /// Subfolders and connections that were directly in the folder.
    moved: Vec<Uuid>,
}

impl Removed {
    /// Id of the deleted entry.
    pub fn id(&self) -> Uuid {
        match &self.taken {
            Taken::Folder(_, f) => f.id,
            Taken::Connection(_, c) => c.id,
        }
    }

    /// The connection's id, `None` for a folder.
    pub fn connection(&self) -> Option<Uuid> {
        match &self.taken {
            Taken::Connection(_, c) => Some(c.id),
            Taken::Folder(..) => None,
        }
    }

    /// Name as the sidebar shows it.
    pub fn name(&self) -> &str {
        match &self.taken {
            Taken::Folder(_, f) => &f.name,
            Taken::Connection(_, c) => conn_label(c),
        }
    }
}

/// Deletes a folder or connection. A folder's subfolders and connections
/// move up to its parent, so deleting a folder never deletes connections.
/// `None` if there is no such entry.
pub fn remove(p: &mut Profile, id: Uuid) -> Option<Removed> {
    if let Some(ix) = p.connections.iter().position(|c| c.id == id) {
        return Some(Removed {
            taken: Taken::Connection(ix, Box::new(p.connections.remove(ix))),
            moved_to: None,
            moved: Vec::new(),
        });
    }
    let ix = p.folders.iter().position(|f| f.id == id)?;
    let parent = effective_parents(p)[&id];
    let folder = p.folders.remove(ix);
    let mut moved = Vec::new();
    for f in p.folders.iter_mut().filter(|f| f.parent == Some(id)) {
        f.parent = parent;
        moved.push(f.id);
    }
    for c in p.connections.iter_mut().filter(|c| c.folder == Some(id)) {
        c.folder = parent;
        moved.push(c.id);
    }
    Some(Removed {
        taken: Taken::Folder(ix, folder),
        moved_to: parent,
        moved,
    })
}

/// Undoes [`remove`]: the entry goes back to its old place in its list
/// (clamped if the list got shorter) with all its settings, and the
/// content of a folder goes back into it, unless it was moved elsewhere
/// since. `false` (and nothing changes) when an entry with that id exists
/// again.
pub fn put_back(p: &mut Profile, r: &Removed) -> bool {
    let exists =
        |id| p.folders.iter().any(|f| f.id == id) || p.connections.iter().any(|c| c.id == id);
    match &r.taken {
        Taken::Connection(ix, c) => {
            if exists(c.id) {
                return false;
            }
            p.connections
                .insert((*ix).min(p.connections.len()), (**c).clone());
        }
        Taken::Folder(ix, f) => {
            if exists(f.id) {
                return false;
            }
            p.folders.insert((*ix).min(p.folders.len()), f.clone());
            let back = Some(f.id);
            for x in p.folders.iter_mut() {
                if r.moved.contains(&x.id) && x.parent == r.moved_to && x.id != f.id {
                    x.parent = back;
                }
            }
            for c in p.connections.iter_mut() {
                if r.moved.contains(&c.id) && c.folder == r.moved_to {
                    c.folder = back;
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, parent: Option<Uuid>) -> Folder {
        Folder {
            name: name.into(),
            parent,
            ..Default::default()
        }
    }

    fn conn(name: &str, folder: Option<Uuid>) -> Connection {
        Connection {
            name: name.into(),
            host: format!("{name}.example"),
            folder,
            ..Default::default()
        }
    }

    /// prod/ { db/ { pg }, web, api }, lab/, top
    fn tree() -> Profile {
        let prod = folder("prod", None);
        let db = folder("db", Some(prod.id));
        let lab = folder("lab", None);
        let conns = vec![
            conn("web", Some(prod.id)),
            conn("api", Some(prod.id)),
            conn("pg", Some(db.id)),
            conn("top", None),
        ];
        Profile {
            sort: SortMode::Manual,
            folders: vec![prod, db, lab],
            connections: conns,
            ..Default::default()
        }
    }

    fn id(p: &Profile, name: &str) -> Uuid {
        p.folders
            .iter()
            .find(|f| f.name == name)
            .map(|f| f.id)
            .or_else(|| p.connections.iter().find(|c| c.name == name).map(|c| c.id))
            .unwrap()
    }

    fn conn_names(p: &Profile) -> Vec<&str> {
        p.connections.iter().map(|c| c.name.as_str()).collect()
    }

    fn folder_names(p: &Profile) -> Vec<&str> {
        p.folders.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn reorder_connection_within_folder() {
        let mut p = tree();
        let (api, web) = (id(&p, "api"), id(&p, "web"));
        assert_eq!(move_item(&mut p, api, Target::Before(web)), Ok(true));
        assert_eq!(conn_names(&p), ["api", "web", "pg", "top"]);
        assert_eq!(move_item(&mut p, api, Target::After(web)), Ok(true));
        assert_eq!(conn_names(&p), ["web", "api", "pg", "top"]);
        // Same place again: nothing changes.
        assert_eq!(move_item(&mut p, api, Target::After(web)), Ok(false));
        assert_eq!(move_item(&mut p, api, Target::Before(api)), Ok(false));
    }

    #[test]
    fn connection_before_a_sibling_in_another_folder_changes_folder() {
        let mut p = tree();
        let (top, pg, db) = (id(&p, "top"), id(&p, "pg"), id(&p, "db"));
        assert_eq!(move_item(&mut p, top, Target::Before(pg)), Ok(true));
        let c = p.connections.iter().find(|c| c.id == top).unwrap();
        assert_eq!(c.folder, Some(db));
        assert_eq!(conn_names(&p), ["web", "api", "top", "pg"]);
    }

    #[test]
    fn move_into_folder_and_to_root() {
        let mut p = tree();
        let (web, lab) = (id(&p, "web"), id(&p, "lab"));
        assert_eq!(move_item(&mut p, web, Target::Into(Some(lab))), Ok(true));
        assert_eq!(p.connections.last().unwrap().folder, Some(lab));
        assert_eq!(move_item(&mut p, web, Target::Into(None)), Ok(true));
        let c = p.connections.iter().find(|c| c.id == web).unwrap();
        assert_eq!(c.folder, None);
        assert_eq!(
            move_item(&mut p, web, Target::Into(Some(Uuid::new_v4()))),
            Err(MoveError::NotFound)
        );
    }

    #[test]
    fn folders_reorder_nest_and_go_to_root() {
        let mut p = tree();
        let (prod, db, lab) = (id(&p, "prod"), id(&p, "db"), id(&p, "lab"));
        assert_eq!(move_item(&mut p, lab, Target::Before(prod)), Ok(true));
        assert_eq!(folder_names(&p), ["lab", "prod", "db"]);
        // Nest lab into db (prod/db/lab), then back to the top level.
        assert_eq!(move_item(&mut p, lab, Target::Into(Some(db))), Ok(true));
        assert_eq!(
            p.folders.iter().find(|f| f.id == lab).unwrap().parent,
            Some(db)
        );
        assert_eq!(move_item(&mut p, lab, Target::Into(None)), Ok(true));
        assert_eq!(p.folders.iter().find(|f| f.id == lab).unwrap().parent, None);
        // db next to prod at the top level.
        assert_eq!(move_item(&mut p, db, Target::After(prod)), Ok(true));
        assert_eq!(p.folders.iter().find(|f| f.id == db).unwrap().parent, None);
    }

    #[test]
    fn folder_never_goes_into_itself_or_below_it() {
        let mut p = tree();
        let (prod, db) = (id(&p, "prod"), id(&p, "db"));
        let before = p.clone();
        assert_eq!(
            move_item(&mut p, prod, Target::Into(Some(prod))),
            Err(MoveError::IntoItself)
        );
        assert_eq!(
            move_item(&mut p, prod, Target::Into(Some(db))),
            Err(MoveError::IntoItself)
        );
        // Before a folder inside it would make it its own parent too.
        let sub = folder("sub", Some(db));
        let sub_id = sub.id;
        p.folders.push(sub);
        let before_sub = p.clone();
        assert_eq!(
            move_item(&mut p, prod, Target::Before(sub_id)),
            Err(MoveError::IntoItself)
        );
        assert_eq!(p, before_sub);
        p.folders.pop();
        assert_eq!(p, before);
    }

    #[test]
    fn kinds_do_not_mix_and_unknown_ids_fail() {
        let mut p = tree();
        let (prod, web) = (id(&p, "prod"), id(&p, "web"));
        assert_eq!(
            move_item(&mut p, web, Target::Before(prod)),
            Err(MoveError::KindMismatch)
        );
        assert_eq!(
            move_item(&mut p, prod, Target::After(web)),
            Err(MoveError::KindMismatch)
        );
        assert_eq!(
            move_item(&mut p, Uuid::new_v4(), Target::Into(None)),
            Err(MoveError::NotFound)
        );
    }

    #[test]
    fn reorder_in_name_order_switches_to_manual_from_what_was_shown() {
        let mut p = tree();
        p.sort = SortMode::Name;
        // Shown by name: api, web. Move web up.
        let (web, api) = (id(&p, "web"), id(&p, "api"));
        assert_eq!(step_target(&p, web, true), Some(Target::Before(api)));
        assert_eq!(step_target(&p, api, true), None);
        assert_eq!(move_item(&mut p, web, Target::Before(api)), Ok(true));
        assert_eq!(p.sort, SortMode::Manual);
        assert_eq!(conn_names(&p), ["web", "api", "pg", "top"]);
        // Into a folder keeps the name order.
        let mut q = tree();
        q.sort = SortMode::Name;
        let (lab, top) = (id(&q, "lab"), id(&q, "top"));
        assert_eq!(move_item(&mut q, top, Target::Into(Some(lab))), Ok(true));
        assert_eq!(q.sort, SortMode::Name);
    }

    #[test]
    fn steps_follow_manual_order() {
        let mut p = tree();
        let (web, api, prod, lab, db) = (
            id(&p, "web"),
            id(&p, "api"),
            id(&p, "prod"),
            id(&p, "lab"),
            id(&p, "db"),
        );
        assert_eq!(step_target(&p, web, false), Some(Target::After(api)));
        assert_eq!(step_target(&p, web, true), None);
        assert_eq!(step_target(&p, prod, false), Some(Target::After(lab)));
        assert_eq!(step_target(&p, db, true), None);
        let t = step_target(&p, web, false).unwrap();
        move_item(&mut p, web, t).unwrap();
        assert_eq!(conn_names(&p), ["api", "web", "pg", "top"]);
    }

    #[test]
    fn undo_restores_order_parents_and_sort() {
        let mut p = tree();
        p.sort = SortMode::Name;
        let snap = layout(&p);
        let original = p.clone();
        let (web, api, lab, db) = (id(&p, "web"), id(&p, "api"), id(&p, "lab"), id(&p, "db"));
        move_item(&mut p, web, Target::Before(api)).unwrap();
        move_item(&mut p, lab, Target::Into(Some(db))).unwrap();
        // Added after the snapshot: stays, at the end.
        p.connections.insert(0, conn("new", None));
        restore(&mut p, &snap);
        assert_eq!(p.sort, SortMode::Name);
        assert_eq!(conn_names(&p), ["web", "api", "pg", "top", "new"]);
        assert_eq!(p.folders, original.folders);
    }

    #[test]
    fn deleted_connection_comes_back_unchanged_in_place() {
        let mut p = tree();
        let api = id(&p, "api");
        p.connections[1].icon = Some("server".into());
        let with_icon = p.clone();
        let r = remove(&mut p, api).unwrap();
        assert_eq!(r.connection(), Some(api));
        assert_eq!(r.name(), "api");
        assert_eq!(conn_names(&p), ["web", "pg", "top"]);
        assert!(put_back(&mut p, &r));
        assert_eq!(p, with_icon);
        // A second undo (or an entry with that id again) changes nothing.
        assert!(!put_back(&mut p, &r));
        assert_eq!(p, with_icon);
        assert!(remove(&mut p, Uuid::new_v4()).is_none());
    }

    #[test]
    fn deleted_folder_takes_its_content_back() {
        let mut p = tree();
        let original = p.clone();
        let (prod, db) = (id(&p, "prod"), id(&p, "db"));
        let r = remove(&mut p, prod).unwrap();
        assert_eq!(r.connection(), None);
        assert_eq!(r.name(), "prod");
        // Content moved up to the top level, nothing deleted.
        assert_eq!(folder_names(&p), ["db", "lab"]);
        assert_eq!(p.connections.len(), 4);
        assert!(p.connections.iter().take(2).all(|c| c.folder.is_none()));
        assert_eq!(p.folders[0].parent, None);
        assert!(put_back(&mut p, &r));
        assert_eq!(p, original);
        // Nested delete undone in reverse order, with a move in between:
        // what the user moved since stays where they put it.
        let outer = remove(&mut p, prod).unwrap();
        let inner = remove(&mut p, db).unwrap();
        let (web, lab) = (id(&p, "web"), id(&p, "lab"));
        move_item(&mut p, web, Target::Into(Some(lab))).unwrap();
        assert!(put_back(&mut p, &inner));
        assert!(put_back(&mut p, &outer));
        assert_eq!(folder_names(&p), ["prod", "db", "lab"]);
        assert_eq!(p.folders[1].parent, Some(prod));
        let pg = p.connections.iter().find(|c| c.name == "pg").unwrap();
        assert_eq!(pg.folder, Some(db));
        let web = p.connections.iter().find(|c| c.name == "web").unwrap();
        assert_eq!(web.folder, Some(lab));
        let api = p.connections.iter().find(|c| c.name == "api").unwrap();
        assert_eq!(api.folder, Some(prod));
    }

    #[test]
    fn put_back_clamps_to_a_shorter_list() {
        let mut p = tree();
        let top = id(&p, "top");
        let r = remove(&mut p, top).unwrap();
        p.connections.clear();
        assert!(put_back(&mut p, &r));
        assert_eq!(conn_names(&p), ["top"]);
    }

    #[test]
    fn manual_order_survives_a_save_and_load() {
        let mut p = tree();
        p.sort = SortMode::Name;
        let (top, web) = (id(&p, "top"), id(&p, "web"));
        move_item(&mut p, top, Target::Before(web)).unwrap();
        let text = toml::to_string(&p).unwrap();
        assert!(text.contains("sort = \"manual\""), "{text}");
        let back: Profile = toml::from_str(&text).unwrap();
        assert_eq!(back.sort, SortMode::Manual);
        assert_eq!(conn_names(&back), conn_names(&p));
        assert_eq!(back.folders, p.folders);
    }

    #[test]
    fn old_profiles_load_sorted_by_name_with_their_list_order() {
        // A file from before the field: no `sort`, lists in file order.
        let text = r#"
version = 2

[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000002"
name = "zeta"
host = "z"

[[connections]]
id = "aaaaaaaa-0000-0000-0000-000000000001"
name = "alpha"
host = "a"
"#;
        let p: Profile = toml::from_str(text).unwrap();
        assert_eq!(p.sort, SortMode::Name);
        assert_eq!(conn_names(&p), ["zeta", "alpha"]);
        // Name order writes no field, so the file stays as it was.
        assert!(!toml::to_string(&p).unwrap().contains("sort"));
    }
}
