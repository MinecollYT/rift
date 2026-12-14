//! Connection sidebar: profile switcher, search box and folder tree.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext as _, ClickEvent, Context, ElementId, Entity, EventEmitter,
    FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement, Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, UniformListScrollHandle, WeakEntity, Window, div, prelude::FluentBuilder as _,
    px, uniform_list,
};
use gpui_component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState, MoveDown};
use gpui_component::menu::ShowContextMenu;
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
    WindowExt as _,
};
use rust_i18n::t;
use uuid::Uuid;

use super::app::Workspace;
use super::conn_icons;
use super::icon_picker;
use super::icons::RiftIcon;
use super::macros::MacroList;
use super::menu::{ContextMenuExt as _, DropdownMenuExt as _, Menu, MenuItem};
use super::panes::Axis;
use super::tabs::{Place, tag_color};
use crate::credentials::username;
use crate::import::{self, Preview, Source};
use crate::keymap::cmd;
use crate::model::{
    Connection, Folder, Identity, JumpError, MAX_JUMPS, Macro, Profile, TagColor, jump_problems,
};
use crate::platform;

/// Ids of the connections whose name, host, user or note contains `query`
/// (case-insensitive, Unicode aware), in profile order. An empty query
/// returns all connections.
pub fn filter(profile: &Profile, query: &str) -> Vec<Uuid> {
    let q = query.trim().to_lowercase();
    profile
        .connections
        .iter()
        .filter(|c| {
            q.is_empty()
                || [
                    c.name.as_str(),
                    &c.host,
                    username(c, &profile.identities),
                    &c.note,
                ]
                .iter()
                .any(|f| f.to_lowercase().contains(&q))
        })
        .map(|c| c.id)
        .collect()
}

/// One visible line of the folder tree.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Folder {
        id: Uuid,
        depth: usize,
        name: String,
        expanded: bool,
        icon: Option<String>,
    },
    Conn {
        id: Uuid,
        depth: usize,
        name: String,
        detail: String,
        color: Option<TagColor>,
        icon: Option<String>,
        /// Plain FTP: shown with a permanent warning marker.
        plain: bool,
        /// Why the jump host setting cannot be used; shown as a warning
        /// marker with this text. The reference itself is kept.
        jump_problem: Option<String>,
    },
}

impl Row {
    pub fn id(&self) -> Uuid {
        match self {
            Row::Folder { id, .. } | Row::Conn { id, .. } => *id,
        }
    }
}

/// Label of a connection: its name, or the host if it has none.
pub fn display_name(c: &Connection) -> &str {
    if c.name.trim().is_empty() {
        &c.host
    } else {
        &c.name
    }
}

/// What is wrong with a jump host setting, in one short line.
pub fn jump_problem_text(e: &JumpError) -> String {
    match e {
        JumpError::Missing => t!("jump.problem.missing").to_string(),
        JumpError::Cycle(names) => t!("jump.problem.cycle", chain = names.join(" -> ")).to_string(),
        JumpError::TooLong => t!("jump.problem.too_long", max = MAX_JUMPS).to_string(),
        JumpError::NotSsh(name) => t!("jump.problem.not_ssh", name = name).to_string(),
    }
}

/// `user@host[:port]`, the second line of a list entry.
fn detail(c: &Connection, identities: &[Identity]) -> String {
    let mut s = String::new();
    // File and RDP connections say what they are; SSH stays as it always looked.
    if !c.protocol.is_ssh() {
        s.push_str(c.protocol.scheme());
        s.push_str("://");
    }
    let user = username(c, identities);
    if !user.is_empty() {
        s.push_str(user);
        s.push('@');
    }
    s.push_str(&c.host);
    if c.port != c.protocol.default_port() {
        s.push_str(&format!(":{}", c.port));
    }
    s
}

/// Parent of every folder as the tree shows it: a missing parent or a
/// parent cycle (hand-edited file) puts the folder at the top level.
fn effective_parents(p: &Profile) -> HashMap<Uuid, Option<Uuid>> {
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
fn conn_folder(c: &Connection, folders: &HashMap<Uuid, Option<Uuid>>) -> Option<Uuid> {
    c.folder.filter(|f| folders.contains_key(f))
}

fn sort_key(s: &str) -> String {
    s.to_lowercase()
}

/// Folders and connections in tree order: folders first, then connections,
/// each sorted by name. With `matches`, only matching connections and the
/// folders above them are listed, all expanded; otherwise folders in
/// `collapsed` hide their content.
pub fn build_rows(
    p: &Profile,
    collapsed: &HashSet<Uuid>,
    matches: Option<&HashSet<Uuid>>,
) -> Vec<Row> {
    let parents = effective_parents(p);
    let mut sub: HashMap<Option<Uuid>, Vec<&Folder>> = HashMap::new();
    for f in &p.folders {
        sub.entry(parents[&f.id]).or_default().push(f);
    }
    let mut conns: HashMap<Option<Uuid>, Vec<&Connection>> = HashMap::new();
    for c in &p.connections {
        if matches.is_none_or(|m| m.contains(&c.id)) {
            conns.entry(conn_folder(c, &parents)).or_default().push(c);
        }
    }
    for v in sub.values_mut() {
        v.sort_by_cached_key(|f| sort_key(&f.name));
    }
    for v in conns.values_mut() {
        v.sort_by_cached_key(|c| sort_key(display_name(c)));
    }
    // With a search, a folder shows only if a match is somewhere below it.
    let mut has_match: HashSet<Uuid> = HashSet::new();
    if matches.is_some() {
        for c in conns.values().flatten() {
            let mut cur = conn_folder(c, &parents);
            while let Some(id) = cur {
                if !has_match.insert(id) {
                    break;
                }
                cur = parents[&id];
            }
        }
    }

    let jump_problems = jump_problems(&p.connections);

    struct Walk<'a> {
        identities: &'a [Identity],
        jump_problems: &'a HashMap<Uuid, JumpError>,
        sub: &'a HashMap<Option<Uuid>, Vec<&'a Folder>>,
        conns: &'a HashMap<Option<Uuid>, Vec<&'a Connection>>,
        collapsed: &'a HashSet<Uuid>,
        searching: bool,
        has_match: &'a HashSet<Uuid>,
        out: Vec<Row>,
    }
    impl Walk<'_> {
        fn level(&mut self, parent: Option<Uuid>, depth: usize) {
            for f in self.sub.get(&parent).into_iter().flatten() {
                if self.searching && !self.has_match.contains(&f.id) {
                    continue;
                }
                let expanded = self.searching || !self.collapsed.contains(&f.id);
                self.out.push(Row::Folder {
                    id: f.id,
                    depth,
                    name: f.name.clone(),
                    expanded,
                    icon: f.icon.clone(),
                });
                if expanded {
                    self.level(Some(f.id), depth + 1);
                }
            }
            for c in self.conns.get(&parent).into_iter().flatten() {
                self.out.push(Row::Conn {
                    id: c.id,
                    depth,
                    name: display_name(c).to_string(),
                    detail: detail(c, self.identities),
                    color: c.color,
                    icon: c.icon.clone(),
                    plain: c.protocol.is_plain(),
                    jump_problem: self.jump_problems.get(&c.id).map(jump_problem_text),
                });
            }
        }
    }
    let mut walk = Walk {
        identities: &p.identities,
        jump_problems: &jump_problems,
        sub: &sub,
        conns: &conns,
        collapsed,
        searching: matches.is_some(),
        has_match: &has_match,
        out: Vec::new(),
    };
    walk.level(None, 0);
    walk.out
}

/// Every connection in `folder` and its subfolders, in tree order.
pub fn folder_connections(p: &Profile, folder: Uuid) -> Vec<Uuid> {
    let rows = build_rows(p, &HashSet::new(), None);
    let Some(start) = rows.iter().position(|r| r.id() == folder) else {
        return Vec::new();
    };
    let Row::Folder { depth, .. } = rows[start] else {
        return Vec::new();
    };
    rows[start + 1..]
        .iter()
        .take_while(|r| match r {
            Row::Folder { depth: d, .. } | Row::Conn { depth: d, .. } => *d > depth,
        })
        .filter_map(|r| match r {
            Row::Conn { id, .. } => Some(*id),
            Row::Folder { .. } => None,
        })
        .collect()
}

/// Removes a folder. Its subfolders and connections move up to its parent,
/// so deleting a folder never deletes connections.
pub fn delete_folder(p: &mut Profile, id: Uuid) {
    let Some(ix) = p.folders.iter().position(|f| f.id == id) else {
        return;
    };
    let parent = effective_parents(p)[&id];
    p.folders.remove(ix);
    for f in &mut p.folders {
        if f.parent == Some(id) {
            f.parent = parent;
        }
    }
    for c in &mut p.connections {
        if c.folder == Some(id) {
            c.folder = parent;
        }
    }
}

/// Copy of a connection with a new id and `suffix` appended to the name.
pub fn duplicate_of(conn: &Connection, suffix: &str) -> Connection {
    Connection {
        id: Uuid::new_v4(),
        name: format!("{}{suffix}", display_name(conn)),
        ..conn.clone()
    }
}

// ---------------------------------------------------------------- view

/// Width of the sidebar.
const WIDTH: f32 = 260.;
/// Height of one list row.
const ROW_H: f32 = 44.;
/// Vertical gap between two entries (half above, half below each block).
const ROW_GAP: f32 = 4.;
/// Indent per folder level.
const INDENT: f32 = 14.;

/// What the sidebar asks the window to do.
pub enum SidebarEvent {
    /// Open these connections at `place` (each in its own tab, or next to
    /// the focused pane).
    Open {
        ids: Vec<Uuid>,
        place: Place,
    },
    Edit(Uuid),
    /// Open the editor on a copy of this connection.
    Duplicate(Uuid),
    /// New connection, in this folder (`None` = top level).
    NewConnection(Option<Uuid>),
    ManageProfiles,
    /// "Is the port open": port check of this connection in the tools tab.
    CheckPort(Uuid),
}

pub struct SidebarView {
    workspace: Entity<Workspace>,
    /// Profile the tree state (collapsed, selected) belongs to.
    shown_profile: String,
    search: Entity<InputState>,
    /// UI language the search placeholder was last set in.
    search_locale: String,
    /// Folders the user closed (this session only).
    collapsed: HashSet<Uuid>,
    rows: Vec<Row>,
    selected: Option<Uuid>,
    list_focus: FocusHandle,
    /// Set by Shift+F10 on the list: the list's menu then shows the
    /// selected row's entries (rows are never focused, so their own menus
    /// cannot open from the keyboard).
    keyboard_menu: Rc<Cell<bool>>,
    scroll: UniformListScrollHandle,
    /// Server widget area, drawn above the bottom bar.
    widgets: Option<AnyView>,
    /// Quick connect field, drawn above the search box.
    quick: Option<AnyView>,
    /// Reachability dots (tools setting, off by default).
    reach: Option<Entity<super::reach::Reachability>>,
    /// Import sources with data on this PC, found in the background after
    /// start; app imports are only offered when listed here.
    found_sources: Vec<Source>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SidebarEvent> for SidebarView {}

impl SidebarView {
    /// Reachability dots are in (or off): the screenshot tour waits for it.
    #[cfg(feature = "audit-tour")]
    pub fn tour_reach_ready(&self, cx: &App) -> bool {
        self.reach.as_ref().is_none_or(|r| r.read(cx).tour_ready())
    }

    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("sidebar.search").to_string()));
        let subs = vec![
            cx.subscribe_in(&search, window, |this, _, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::Change => this.rebuild(cx),
                    // Enter in the search box opens the selected (first) match.
                    InputEvent::PressEnter { .. } => this.open_selected(Place::Tab, window, cx),
                    _ => {}
                }
            }),
            cx.observe(&workspace, |this, ws, cx| {
                // Switched elsewhere (settings page): forget the old tree state.
                let name = &ws.read(cx).profile_name;
                if *name != this.shown_profile {
                    this.shown_profile = name.clone();
                    this.collapsed.clear();
                    this.selected = None;
                }
                this.rebuild(cx)
            }),
        ];
        let shown_profile = workspace.read(cx).profile_name.clone();
        let mut this = Self {
            workspace,
            shown_profile,
            search,
            search_locale: rust_i18n::locale().to_string(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            selected: None,
            // A tab stop, so the list is reachable from the search box with Tab.
            list_focus: cx.focus_handle().tab_stop(true),
            keyboard_menu: Rc::default(),
            scroll: UniformListScrollHandle::new(),
            widgets: None,
            quick: None,
            reach: None,
            found_sources: Vec::new(),
            _subs: subs,
        };
        this.rebuild(cx);
        this.detect_sources(cx);
        this
    }

    /// Looks for importable apps a few seconds after start, off the UI
    /// thread and off the startup path.
    fn detect_sources(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3))
                .await;
            let found = cx
                .background_executor()
                .spawn(async { platform::import_sources_found() })
                .await;
            this.update(cx, |this, cx| {
                this.found_sources = found;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Import sources found on this PC (empty until detection ran).
    pub fn found_sources(&self) -> &[Source] {
        &self.found_sources
    }

    /// Puts the server widget area at the bottom of the sidebar.
    pub fn set_widgets(&mut self, view: AnyView, cx: &mut Context<Self>) {
        self.widgets = Some(view);
        cx.notify();
    }

    /// Puts the quick connect field above the search box.
    pub fn set_quick(&mut self, view: AnyView, cx: &mut Context<Self>) {
        self.quick = Some(view);
        cx.notify();
    }

    /// Source of the reachability dots on connection rows.
    pub fn set_reachability(
        &mut self,
        reach: Entity<super::reach::Reachability>,
        cx: &mut Context<Self>,
    ) {
        self._subs.push(cx.observe(&reach, |_, _, cx| cx.notify()));
        self.reach = Some(reach);
    }

    pub fn list_focus(&self) -> &FocusHandle {
        &self.list_focus
    }

    /// The selected entry, if it is a connection.
    pub fn selected_connection(&self) -> Option<Uuid> {
        let id = self.selected?;
        self.rows
            .iter()
            .any(|r| matches!(r, Row::Conn { id: c, .. } if *c == id))
            .then_some(id)
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Recomputes the visible rows after a profile, search or collapse change.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value();
        let ws = self.workspace.read(cx);
        let matches: Option<HashSet<Uuid>> =
            (!query.trim().is_empty()).then(|| filter(&ws.profile, &query).into_iter().collect());
        self.rows = build_rows(&ws.profile, &self.collapsed, matches.as_ref());
        // Searching selects the first match, so Enter opens it.
        let still_there = self
            .selected
            .is_some_and(|id| self.rows.iter().any(|r| r.id() == id));
        if matches.is_some() && !still_there {
            self.selected = self
                .rows
                .iter()
                .find(|r| matches!(r, Row::Conn { .. }))
                .map(Row::id);
        } else if !still_there {
            self.selected = None;
        }
        cx.notify();
    }

    pub fn select(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.selected = Some(id);
        if let Some(ix) = self.rows.iter().position(|r| r.id() == id) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn toggle_folder(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
        self.rebuild(cx);
    }

    fn open_row(&mut self, id: Uuid, place: Place, cx: &mut Context<Self>) {
        match self.rows.iter().find(|r| r.id() == id) {
            Some(Row::Folder { .. }) => self.toggle_folder(id, cx),
            Some(Row::Conn { .. }) => cx.emit(SidebarEvent::Open {
                ids: vec![id],
                place,
            }),
            None => {}
        }
    }

    fn open_selected(&mut self, place: Place, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected {
            self.open_row(id, place, cx);
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() as isize - 1;
        let ix = match self
            .selected
            .and_then(|id| self.rows.iter().position(|r| r.id() == id))
        {
            Some(ix) => (ix as isize + delta).clamp(0, last),
            None if delta < 0 => last,
            None => 0,
        };
        self.select(self.rows[ix as usize].id(), cx);
    }

    fn selected_row(&self) -> Option<Row> {
        let id = self.selected?;
        self.rows.iter().find(|r| r.id() == id).cloned()
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let selected_row = self.selected_row();
        match ev.keystroke.key.as_str() {
            "down" => self.move_selection(1, cx),
            "up" => self.move_selection(-1, cx),
            "home" => self.move_selection(isize::MIN / 2, cx),
            "end" => self.move_selection(isize::MAX / 2, cx),
            "pagedown" => self.move_selection(10, cx),
            "pageup" => self.move_selection(-10, cx),
            "enter" => {
                let place = if m.shift {
                    Place::Split(Axis::Horizontal)
                } else {
                    Place::Tab
                };
                self.open_selected(place, window, cx)
            }
            "right" => match selected_row {
                Some(Row::Folder {
                    id,
                    expanded: false,
                    ..
                }) => self.toggle_folder(id, cx),
                _ => return,
            },
            "left" => match selected_row {
                Some(Row::Folder {
                    id, expanded: true, ..
                }) => self.toggle_folder(id, cx),
                _ => return,
            },
            // Same gating as the context menu: no edits on a read-only profile.
            "delete" | "f2" if !self.workspace.read(cx).profile_writable() => return,
            "delete" => match selected_row {
                Some(row) => self.confirm_delete(&row, window, cx),
                None => return,
            },
            "f2" => match selected_row {
                Some(Row::Folder { id, .. }) => self.rename_folder(id, window, cx),
                Some(Row::Conn { id, .. }) => cx.emit(SidebarEvent::Edit(id)),
                None => return,
            },
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Applies `f` to the profile and saves; errors go to a notification.
    /// Returns whether the change was saved.
    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Profile),
    ) -> bool {
        let r = self.workspace.update(cx, |ws, cx| {
            let r = ws.edit_profile(f);
            cx.notify();
            r
        });
        match r {
            Ok(()) => true,
            Err(e) => {
                window.push_notification(t!("sidebar.save_failed", error = e).to_string(), cx);
                false
            }
        }
    }

    /// Macro list for the folder dialog.
    fn folder_macros(&self, macros: Vec<Macro>, cx: &mut Context<Self>) -> Entity<MacroList> {
        let keymap = crate::keymap::effective(&self.workspace.read(cx).config.settings);
        let no_save: Option<fn(&[Macro], &mut Window, &mut App)> = None;
        cx.new(|_| MacroList::new(macros, keymap, no_save))
    }

    fn new_folder(&mut self, parent: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let macros = self.folder_macros(Vec::new(), cx);
        ask_name(
            t!("sidebar.new_folder").to_string(),
            "",
            Some(None),
            Some(macros.clone()),
            window,
            cx,
            move |name, icon, window, cx| {
                let macros = macros.read(cx).macros().to_vec();
                this.update(cx, |this, cx| {
                    let folder = Folder {
                        name,
                        parent,
                        icon,
                        macros,
                        ..Default::default()
                    };
                    let id = folder.id;
                    if let Some(p) = parent {
                        this.collapsed.remove(&p);
                    }
                    this.edit(window, cx, |p| p.folders.push(folder));
                    this.select(id, cx);
                })
                .ok();
            },
        );
    }

    fn rename_folder(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some(old) = ws.profile.folders.iter().find(|f| f.id == id) else {
            return;
        };
        let (old, old_icon, old_macros) = (old.name.clone(), old.icon.clone(), old.macros.clone());
        let this = cx.entity().downgrade();
        let macros = self.folder_macros(old_macros, cx);
        ask_name(
            t!("sidebar.edit_folder").to_string(),
            &old,
            Some(old_icon),
            Some(macros.clone()),
            window,
            cx,
            move |name, icon, window, cx| {
                let macros = macros.read(cx).macros().to_vec();
                this.update(cx, |this, cx| {
                    this.edit(window, cx, |p| {
                        if let Some(f) = p.folders.iter_mut().find(|f| f.id == id) {
                            f.name = name;
                            f.icon = icon;
                            f.macros = macros;
                        }
                    });
                })
                .ok();
            },
        );
    }

    /// Opens the icon picker for a folder or connection and saves the choice.
    fn change_icon(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let (id, kind, current) = match row {
            Row::Folder { id, icon, .. } => (*id, icon_picker::Kind::Folder, icon.clone()),
            Row::Conn { id, icon, .. } => (*id, icon_picker::Kind::Connection, icon.clone()),
        };
        let this = cx.entity().downgrade();
        icon_picker::open(window, cx, kind, current, move |icon, window, cx| {
            this.update(cx, |this, cx| {
                this.edit(window, cx, |p| {
                    if let Some(f) = p.folders.iter_mut().find(|f| f.id == id) {
                        f.icon = icon.clone();
                    }
                    if let Some(c) = p.connections.iter_mut().find(|c| c.id == id) {
                        c.icon = icon;
                    }
                });
            })
            .ok();
        });
    }

    fn confirm_delete(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let (title, body) = match row {
            Row::Folder { name, .. } => (
                t!("sidebar.delete_folder_title", name = name).to_string(),
                t!("sidebar.delete_folder_body").to_string(),
            ),
            Row::Conn { name, .. } => (
                t!("sidebar.delete_connection_title", name = name).to_string(),
                t!("sidebar.delete_connection_body").to_string(),
            ),
        };
        let row = row.clone();
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let row = row.clone();
            let this = this.clone();
            alert
                .close_button(true)
                .confirm()
                .bg(dialog_bg(cx))
                .title(title.clone())
                .description(body.clone())
                .ok_text(t!("sidebar.delete").to_string())
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(t!("sidebar.cancel").to_string())
                .on_ok(move |_, window, cx| {
                    this.update(cx, |this, cx| this.delete(&row, window, cx))
                        .ok();
                    true
                })
        });
    }

    fn delete(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        match *row {
            Row::Folder { id, .. } => {
                self.edit(window, cx, |p| delete_folder(p, id));
            }
            Row::Conn { id, .. } => {
                // Secrets of own credentials belong to the connection. Only
                // drop them once the deletion is on disk; Credential Manager
                // calls are slow, so off the UI thread.
                if self.edit(window, cx, |p| p.connections.retain(|c| c.id != id)) {
                    crate::ssh::key_cache::forget(id);
                    cx.background_spawn(async move {
                        if let Err(e) = crate::secrets::delete_all(id) {
                            eprintln!("could not delete saved secrets: {e:#}");
                        }
                    })
                    .detach();
                }
            }
        }
    }

    pub(crate) fn switch_profile(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = self.workspace.update(cx, |ws, cx| {
            let r = ws.switch_profile(&name);
            cx.notify();
            r
        });
        if let Err(e) = r {
            window.push_notification(t!("sidebar.switch_failed", error = e).to_string(), cx);
        }
        self.collapsed.clear();
        self.selected = None;
        self.rebuild(cx);
    }

    fn new_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        ask_name(
            t!("sidebar.new_profile").to_string(),
            "",
            None,
            None,
            window,
            cx,
            move |name, _, window, cx| {
                this.update(cx, |this, cx| {
                    let r = this.workspace.update(cx, |ws, cx| {
                        let r = ws.create_profile(&name);
                        cx.notify();
                        r
                    });
                    match r {
                        Ok(()) => {
                            this.collapsed.clear();
                            this.selected = None;
                            this.rebuild(cx);
                        }
                        Err(e) => window.push_notification(
                            t!("sidebar.switch_failed", error = e).to_string(),
                            cx,
                        ),
                    }
                })
                .ok();
            },
        );
    }

    /// Reads the import source off the UI thread, then shows the preview.
    pub(crate) fn start_import(
        &mut self,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = cx.background_spawn(async move {
            let missing = || std::io::Error::from(std::io::ErrorKind::NotFound);
            match source {
                Source::SshConfig => {
                    import::ssh_config(&platform::ssh_config_path(), &platform::home_dir())
                }
                Source::Putty => platform::putty_sessions().map(import::putty),
                Source::MobaXterm => platform::mobaxterm_ini()
                    .ok_or_else(missing)
                    .and_then(|p| import::mobaxterm_file(&p, &platform::home_dir())),
                Source::WinScp => platform::winscp_sessions().map(import::winscp),
                Source::XPipe => platform::xpipe_storage()
                    .ok_or_else(missing)
                    .and_then(|d| import::xpipe(&d)),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = read.await;
            this.update_in(cx, |this, window, cx| match r {
                Ok(mut preview) => {
                    import::prepare(&mut preview, &this.workspace.read(cx).profile);
                    this.show_import(preview, window, cx);
                }
                Err(e) => {
                    let what = match source {
                        Source::SshConfig => platform::ssh_config_path().display().to_string(),
                        s => s.app_name().to_string(),
                    };
                    window.push_notification(
                        t!("import.read_failed", source = what, error = e).to_string(),
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// Preview of an import; nothing changes until "Import".
    pub(crate) fn show_import(
        &mut self,
        preview: Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let preview = Rc::new(preview);
        let title = t!(preview.source.title_key()).to_string();
        let allow_network = self
            .workspace
            .read(cx)
            .config
            .settings
            .allow_network_key_paths;
        let scroll = gpui::ScrollHandle::new();
        // Port forwards start with every connect: off unless the user opts in.
        let with_forwards = Rc::new(Cell::new(false));
        let forward_count: usize = preview.items.iter().map(|c| c.forwards.len()).sum();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let has_items = !preview.items.is_empty();
            let body = super::dialogs::scroll_body(
                "import-preview",
                &scroll,
                px(380.),
                import_preview_body(&preview, allow_network, cx),
                cx,
            );
            let opt_in = (forward_count > 0).then(|| {
                let state = with_forwards.clone();
                div().pt_3().child(
                    gpui_component::checkbox::Checkbox::new("import-forwards")
                        .checked(with_forwards.get())
                        .label(if forward_count == 1 {
                            t!("import.forwards_opt_in_one").to_string()
                        } else {
                            t!("import.forwards_opt_in", count = forward_count).to_string()
                        })
                        .on_click(move |on: &bool, window, _| {
                            state.set(*on);
                            window.refresh();
                        }),
                )
            });
            let (this, preview, with_forwards) =
                (this.clone(), preview.clone(), with_forwards.clone());
            alert
                .close_button(true)
                .bg(dialog_bg(cx))
                .title(title.clone())
                .w(px(560.))
                .child(body)
                .children(opt_in)
                .when(has_items, |a| {
                    a.confirm()
                        .ok_text(t!("import.ok").to_string())
                        .cancel_text(t!("sidebar.cancel").to_string())
                })
                .when(!has_items, |a| a.ok_text(t!("common.close").to_string()))
                .on_ok(move |_, window, cx| {
                    if preview.items.is_empty() {
                        return true;
                    }
                    let preview = preview.clone();
                    this.update(cx, |this, cx| {
                        let keepalive = this
                            .workspace
                            .read(cx)
                            .config
                            .settings
                            .default_keepalive_secs;
                        let added = Rc::new(Cell::new(0));
                        let n = added.clone();
                        let forwards = with_forwards.get();
                        let saved = this.edit(window, cx, move |p| {
                            n.set(import::apply(p, &preview, keepalive, forwards));
                        });
                        if saved {
                            window.push_notification(
                                t!("import.done", count = added.get()).to_string(),
                                cx,
                            );
                        }
                    })
                    .ok();
                    true
                })
        });
    }

    fn render_profile_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = self.workspace.read(cx);
        let current = ws.profile_name.clone();
        let writable = ws.profile_writable();
        let this = cx.entity().downgrade();
        let workspace = self.workspace.downgrade();
        Button::new("profile-switcher")
            .outline()
            .small()
            .w_full()
            .h(px(super::style::BAR_CONTROL_H))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .gap_2()
                    .child(Icon::new(RiftIcon::Users).small())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(crate::store::profile_label(&current)),
                    ),
            )
            .dropdown_caret(true)
            .tooltip(t!("sidebar.profile").to_string())
            .accessibility_label(format!(
                "{}: {}",
                t!("sidebar.profile"),
                crate::store::profile_label(&current)
            ))
            .dropdown_menu(move |menu, _, cx| {
                // The folder is read when the menu opens, never at startup.
                let names = workspace
                    .upgrade()
                    .map(|w| w.read(cx).profile_names())
                    .unwrap_or_default();
                let mut menu = menu
                    .min_w(px(200.))
                    .label(t!("sidebar.profiles").to_string());
                for name in names {
                    let this = this.clone();
                    let checked = name == current;
                    let label = crate::store::profile_label(&name);
                    menu = menu.item(MenuItem::new(label).checked(checked).on_click(
                        move |window, cx| {
                            let name = name.clone();
                            this.update(cx, |this, cx| this.switch_profile(name, window, cx))
                                .ok();
                        },
                    ));
                }
                let (a, b) = (this.clone(), this.clone());
                let menu = import_items(menu.separator(), &this, writable, cx);
                menu.separator()
                    .item(
                        MenuItem::new(t!("sidebar.new_profile_item").to_string())
                            .icon(IconName::Plus)
                            .on_click(move |window, cx| {
                                a.update(cx, |this, cx| this.new_profile(window, cx)).ok();
                            }),
                    )
                    .item(
                        MenuItem::new(t!("sidebar.manage_profiles").to_string())
                            .icon(IconName::Settings)
                            .on_click(move |_, cx| {
                                b.update(cx, |_, cx| cx.emit(SidebarEvent::ManageProfiles))
                                    .ok();
                            }),
                    )
            })
            .w_full()
    }

    fn render_row(
        &self,
        row: &Row,
        writable: bool,
        focused_list: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let surf = super::style::surfaces(cx);
        let selected = self.selected == Some(row.id());
        let (sel_bg, hover_bg, muted, fg) = (
            surf.selected,
            surf.hover,
            theme.muted_foreground,
            theme.foreground,
        );
        let id = row.id();
        let this = cx.entity().downgrade();
        let base = div()
            .id(ElementId::Uuid(id))
            .h(px(ROW_H - ROW_GAP))
            .w_full()
            .h_flex()
            .gap_1p5()
            .pr_2()
            .rounded_md()
            .text_color(fg)
            .map(|d| {
                if selected {
                    d.bg(if focused_list {
                        sel_bg
                    } else {
                        sel_bg.opacity(0.7)
                    })
                } else {
                    d.hover(|s| s.bg(hover_bg))
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.list_focus.focus(window, cx);
                    this.select(id, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| this.select(id, cx)),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if ev.click_count() == 2 {
                    this.open_row(id, Place::Tab, cx);
                }
            }));
        match row {
            Row::Folder {
                depth,
                name,
                expanded,
                icon,
                ..
            } => {
                let row = row.clone();
                base.pl(px(4. + *depth as f32 * INDENT))
                    .child(
                        div()
                            .id(("chevron", id.as_u64_pair().0))
                            .flex_none()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.toggle_folder(id, cx);
                            }))
                            .child(
                                Icon::new(if *expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .small()
                                .text_color(muted),
                            ),
                    )
                    .child(
                        conn_icons::folder_icon(icon.as_deref(), *expanded)
                            .small()
                            .flex_none()
                            .text_color(folder_color(cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(name.clone()),
                    )
                    .context_menu(move |menu, _, _| folder_menu(menu, &this, &row, writable))
                    .into_any_element()
            }
            Row::Conn {
                depth,
                name,
                detail,
                color,
                icon,
                plain,
                jump_problem,
                ..
            } => {
                let row = row.clone();
                let reach = self.reach.as_ref().and_then(|r| r.read(cx).status(id));
                // One marker per row: plain FTP has no jump host to break.
                let warning = if *plain {
                    Some(t!("transfer.plain_marker").to_string())
                } else {
                    jump_problem.clone()
                };
                base.pl(px(4. + *depth as f32 * INDENT + 16.))
                    .gap_2()
                    .child(
                        conn_icons::connection_icon(icon.as_deref())
                            .size(px(18.))
                            .flex_none()
                            .text_color(color.map_or(muted, tag_color)),
                    )
                    .child(
                        // Name and address as one tight block.
                        div()
                            .flex_1()
                            .min_w_0()
                            .v_flex()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .line_height(px(18.))
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .line_height(px(15.))
                                    .text_color(muted)
                                    .child(detail.clone()),
                            ),
                    )
                    .when_some(reach, |row, up| reach_dot(row, id, up, cx))
                    .when_some(warning, |row, label| {
                        row.child(
                            div()
                                .id(("conn-warning", id.as_u64_pair().0))
                                .flex_none()
                                .aria_label(label.clone())
                                .tooltip(move |window, cx| {
                                    crate::ui::menu::tip(label.clone())(window, cx)
                                })
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .small()
                                        .text_color(cx.theme().warning),
                                ),
                        )
                    })
                    .context_menu(move |menu, _, _| conn_menu(menu, &this, &row, writable))
                    .into_any_element()
            }
        }
    }
}

/// Dot after a connection's name: green reachable, red not, a hollow grey
/// ring while the first answer is out.
fn reach_dot(
    row: gpui::Stateful<gpui::Div>,
    id: Uuid,
    reach: super::reach::Reach,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    use super::reach::Reach;
    let theme = cx.theme();
    let (color, label) = match reach {
        Reach::Up => (theme.success, t!("tools.reach.up")),
        Reach::Down => (theme.danger, t!("tools.reach.down")),
        Reach::Checking => (theme.muted_foreground, t!("tools.reach.checking")),
    };
    let label = label.to_string();
    let dot = div()
        .id(("conn-reach", id.as_u64_pair().0))
        .flex_none()
        .size(px(8.))
        .rounded_full();
    let dot = if reach == Reach::Checking {
        dot.border_1().border_color(color)
    } else {
        dot.bg(color)
    };
    row.child(
        dot.aria_label(label.clone())
            .tooltip(move |window, cx| crate::ui::menu::tip(label.clone())(window, cx)),
    )
}

/// Menu entry that runs `f` on the sidebar. `shortcut` is a locale key.
fn entry(
    label: String,
    icon: impl Into<Icon>,
    shortcut: Option<&'static str>,
    this: &WeakEntity<SidebarView>,
    enabled: bool,
    f: impl Fn(&mut SidebarView, &mut Window, &mut Context<SidebarView>) + 'static,
) -> MenuItem {
    let this = this.clone();
    let f = Rc::new(f);
    let item = MenuItem::new(label)
        .icon(icon)
        .disabled(!enabled)
        .on_click(move |window, cx| {
            let f = f.clone();
            this.update(cx, |this, cx| f(this, window, cx)).ok();
        });
    match shortcut {
        Some(key) => item.shortcut(t!(key).to_string()),
        None => item,
    }
}

fn folder_menu(menu: Menu, this: &WeakEntity<SidebarView>, row: &Row, writable: bool) -> Menu {
    let id = row.id();
    let row = row.clone();
    menu.item(entry(
        t!("sidebar.open_all").to_string(),
        RiftIcon::Folders,
        None,
        this,
        true,
        move |s, _, cx| {
            let ids = folder_connections(&s.workspace.read(cx).profile, id);
            if !ids.is_empty() {
                cx.emit(SidebarEvent::Open {
                    ids,
                    place: Place::Tab,
                });
            }
        },
    ))
    .separator()
    .item(entry(
        t!("sidebar.new_connection").to_string(),
        IconName::Plus,
        None,
        this,
        writable,
        move |_, _, cx| cx.emit(SidebarEvent::NewConnection(Some(id))),
    ))
    .item(entry(
        t!("sidebar.new_folder").to_string(),
        RiftIcon::FolderPlus,
        None,
        this,
        writable,
        move |s, w, cx| s.new_folder(Some(id), w, cx),
    ))
    .item(entry(
        t!("sidebar.edit").to_string(),
        RiftIcon::Pencil,
        Some("sidebar.key_f2"),
        this,
        writable,
        move |s, w, cx| s.rename_folder(id, w, cx),
    ))
    .item({
        let row = row.clone();
        entry(
            t!("sidebar.change_icon").to_string(),
            RiftIcon::Shapes,
            None,
            this,
            writable,
            move |s, w, cx| s.change_icon(&row, w, cx),
        )
    })
    .separator()
    .item(entry(
        t!("sidebar.delete").to_string(),
        RiftIcon::Trash,
        Some("sidebar.key_delete"),
        this,
        writable,
        move |s, w, cx| s.confirm_delete(&row, w, cx),
    ))
}

fn conn_menu(menu: Menu, this: &WeakEntity<SidebarView>, row: &Row, writable: bool) -> Menu {
    let id = row.id();
    let row = row.clone();
    menu.item(entry(
        t!("sidebar.open").to_string(),
        IconName::SquareTerminal,
        Some("sidebar.key_enter"),
        this,
        true,
        move |s, _, cx| s.open_row(id, Place::Tab, cx),
    ))
    .item(entry(
        t!("sidebar.open_split").to_string(),
        RiftIcon::Columns2,
        Some("sidebar.key_shift_enter"),
        this,
        true,
        move |s, _, cx| s.open_row(id, Place::Split(Axis::Horizontal), cx),
    ))
    .item(entry(
        t!("sidebar.open_split_down").to_string(),
        RiftIcon::Rows2,
        None,
        this,
        true,
        move |s, _, cx| s.open_row(id, Place::Split(Axis::Vertical), cx),
    ))
    .separator()
    .item(entry(
        t!("sidebar.edit").to_string(),
        RiftIcon::SquarePen,
        Some("sidebar.key_f2"),
        this,
        writable,
        move |_, _, cx| cx.emit(SidebarEvent::Edit(id)),
    ))
    .item({
        let row = row.clone();
        entry(
            t!("sidebar.change_icon").to_string(),
            RiftIcon::Shapes,
            None,
            this,
            writable,
            move |s, w, cx| s.change_icon(&row, w, cx),
        )
    })
    .item(entry(
        t!("sidebar.duplicate").to_string(),
        RiftIcon::CopyPlus,
        None,
        this,
        writable,
        move |_, _, cx| cx.emit(SidebarEvent::Duplicate(id)),
    ))
    .item(entry(
        t!("tools.check_port").to_string(),
        conn_icons::connection_icon(Some("ethernet-port")),
        None,
        this,
        true,
        move |_, _, cx| cx.emit(SidebarEvent::CheckPort(id)),
    ))
    .separator()
    .item(entry(
        t!("sidebar.delete").to_string(),
        RiftIcon::Trash,
        Some("sidebar.key_delete"),
        this,
        writable,
        move |s, w, cx| s.confirm_delete(&row, w, cx),
    ))
}

/// Menu of the empty list area: create at the top level.
fn root_menu(menu: Menu, this: &WeakEntity<SidebarView>, writable: bool, cx: &App) -> Menu {
    let menu = menu
        .item(entry(
            t!("sidebar.new_connection").to_string(),
            IconName::Plus,
            None,
            this,
            writable,
            |_, _, cx| cx.emit(SidebarEvent::NewConnection(None)),
        ))
        .item(entry(
            t!("sidebar.new_folder").to_string(),
            RiftIcon::FolderPlus,
            None,
            this,
            writable,
            |s, w, cx| s.new_folder(None, w, cx),
        ))
        .separator();
    import_items(menu, this, writable, cx)
}

/// "Import from ..." entries: ssh config and PuTTY always, the apps only
/// when their data was found.
fn import_items(menu: Menu, this: &WeakEntity<SidebarView>, writable: bool, cx: &App) -> Menu {
    let found = this
        .upgrade()
        .map(|s| s.read(cx).found_sources.clone())
        .unwrap_or_default();
    [Source::SshConfig, Source::Putty]
        .into_iter()
        .chain(Source::APPS.into_iter().filter(|s| found.contains(s)))
        .fold(menu, |menu, source| {
            menu.item(entry(
                t!(source.menu_key()).to_string(),
                RiftIcon::Download,
                None,
                this,
                writable,
                move |s, w, cx| s.start_import(source, w, cx),
            ))
        })
}

/// Lists what an import adds and what it skips.
fn import_preview_body(p: &Preview, allow_network: bool, cx: &App) -> gpui::AnyElement {
    let muted = cx.theme().muted_foreground;
    let heading = |text: String| div().pt_2().text_sm().font_semibold().child(text);
    let mut list = div().v_flex().gap_1();
    if p.items.is_empty() {
        list = list.child(div().text_sm().child(t!("import.nothing").to_string()));
    } else {
        list = list.child(heading(
            t!(
                "import.will_import",
                folder = p.source.folder_name(),
                count = p.items.len()
            )
            .to_string(),
        ));
        for c in &p.items {
            let host = if c.host.contains(':') {
                format!("[{}]", c.host)
            } else {
                c.host.clone()
            };
            let mut target = if c.user.is_empty() {
                format!("{host}:{}", c.port)
            } else {
                format!("{}@{host}:{}", c.user, c.port)
            };
            if !c.protocol.is_ssh() {
                target = format!("{}://{target}", c.protocol.scheme());
            }
            if !c.folder.is_empty() {
                target = format!("{target}  ({})", c.folder.join(" / "));
            }
            // Long names and targets are cut; the tooltip has both in full.
            let tip: SharedString = format!("{}  {target}", c.name).into();
            list =
                list.child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .text_sm()
                        .child(
                            div()
                                .id(SharedString::from(format!("import-row-{}", c.name)))
                                .h_flex()
                                .min_w_0()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(200.))
                                        .truncate()
                                        .child(c.name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(muted)
                                        .child(target),
                                )
                                .tooltip(move |window, cx| {
                                    crate::ui::menu::tip(tip.clone())(window, cx)
                                }),
                        )
                        .when_some(c.key_file.as_ref(), |d, k| {
                            d.child(div().text_xs().text_color(muted).child(
                                t!("import.key", path = k.display().to_string()).to_string(),
                            ))
                        })
                        .children(c.forwards.iter().map(|f| {
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(t!("import.forward", forward = f.summary()).to_string())
                        })),
                );
        }
    }
    if !p.skipped.is_empty() {
        list = list.child(heading(
            t!("import.skipped", count = p.skipped.len()).to_string(),
        ));
        for s in &p.skipped {
            list = list.child(
                div()
                    .text_sm()
                    .child(format!("{}: {}", s.name, s.reason.text())),
            );
        }
        let ppk: Vec<std::path::PathBuf> = p
            .skipped
            .iter()
            .filter_map(|s| match &s.reason {
                crate::import::Reason::PpkKey(path) => Some(path.clone()),
                _ => None,
            })
            .collect();
        if !ppk.is_empty() {
            list = list.child(
                div().pt_1().child(
                    Button::new("import-convert-ppk")
                        .small()
                        .label(t!("import.convert_ppk", count = ppk.len()).to_string())
                        .on_click(move |_: &ClickEvent, window, cx| {
                            // The preview closes; the import is run again
                            // after converting and then uses the new files.
                            window.close_dialog(cx);
                            super::key_manager::convert_ppk_for_import(
                                ppk.clone(),
                                allow_network,
                                window,
                                cx,
                            );
                        }),
                ),
            );
        }
    }
    let notes: &[&str] = match p.source {
        Source::SshConfig => &[],
        Source::Putty => &["import.putty_host_keys"],
        Source::MobaXterm | Source::WinScp => &["import.no_passwords"],
        Source::XPipe => &["import.no_passwords", "import.xpipe_vault"],
    };
    for key in notes {
        list = list.child(
            div()
                .pt_2()
                .text_xs()
                .text_color(muted)
                .child(t!(*key).to_string()),
        );
    }
    list.into_any_element()
}

/// Folder icons in a warm yellow, like Explorer.
fn folder_color(cx: &App) -> gpui::Hsla {
    if cx.theme().is_dark() {
        gpui::rgb(0xe8b84a).into()
    } else {
        gpui::rgb(0xd29a1d).into()
    }
}

/// The theme background is cleared for Mica, so dialogs need their own.
fn dialog_bg(cx: &App) -> gpui::Hsla {
    cx.theme().popover
}

/// Small dialog with one text field. `on_ok` gets the trimmed, non-empty
/// text; Enter in the field confirms too. With `icon` (folders) an icon
/// button in front of the field opens the picker; `on_ok` gets the chosen
/// icon (always `None` without `icon`). With `macros` (folders) the
/// folder's macro list is shown below; the caller reads it in `on_ok`.
fn ask_name(
    title: String,
    initial: &str,
    icon: Option<Option<String>>,
    macros: Option<Entity<MacroList>>,
    window: &mut Window,
    cx: &mut App,
    on_ok: impl Fn(String, Option<String>, &mut Window, &mut App) + 'static,
) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial.to_string()));
    let with_icon = icon.is_some();
    let icon = Rc::new(RefCell::new(icon.flatten()));
    let on_ok = Rc::new(on_ok);
    // Enter reaches both the input subscription and the dialog's OK action,
    // so `done` makes sure on_ok runs once (else "profile exists" on create).
    let done = Rc::new(Cell::new(false));
    // Returns whether the dialog should close.
    let submit = {
        let input = input.clone();
        let on_ok = on_ok.clone();
        let icon = icon.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            if done.get() {
                return true;
            }
            let name = input.read(cx).value().trim().to_string();
            if name.is_empty() {
                return false;
            }
            done.set(true);
            on_ok(name, icon.borrow().clone(), window, cx);
            true
        })
    };
    {
        let submit = submit.clone();
        window
            .subscribe(&input, cx, move |_, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) && submit(window, cx) {
                    window.close_dialog(cx);
                }
            })
            .detach();
    }
    let first = Cell::new(true);
    let title: SharedString = title.into();
    window.open_alert_dialog(cx, move |alert, window, cx| {
        if first.replace(false) {
            // Focused with the text selected, so typing replaces it.
            input.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            });
        }
        let submit = submit.clone();
        let field = div()
            .h_flex()
            .gap_2()
            .when(with_icon, |d| d.child(icon_button(&icon, cx)))
            .child(div().flex_1().child(Input::new(&input)));
        let field = match &macros {
            Some(list) => div()
                .v_flex()
                .gap_3()
                .child(field)
                .child(
                    gpui_component::form::field()
                        .label(t!("macros.section").to_string())
                        .description(t!("macros.folder_hint").to_string())
                        .child(list.clone()),
                )
                .into_any_element(),
            None => field.into_any_element(),
        };
        alert
            .close_button(true)
            .confirm()
            .bg(dialog_bg(cx))
            .title(title.clone())
            .when(macros.is_some(), |a| a.w(px(520.)))
            .child(field)
            .ok_text(t!("sidebar.ok").to_string())
            .cancel_text(t!("sidebar.cancel").to_string())
            .on_ok(move |_, window, cx| submit(window, cx))
    });
}

/// Button showing the chosen folder icon; opens the picker on click.
fn icon_button(icon: &Rc<RefCell<Option<String>>>, cx: &App) -> Button {
    let current = icon.borrow().clone();
    let icon = icon.clone();
    let label = t!("icon_picker.choose").to_string();
    Button::new("folder-icon")
        .icon(conn_icons::folder_icon(current.as_deref(), false).text_color(folder_color(cx)))
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(move |_: &ClickEvent, window, cx| {
            let icon = icon.clone();
            icon_picker::open(
                window,
                cx,
                icon_picker::Kind::Folder,
                current.clone(),
                move |chosen, window, _| {
                    *icon.borrow_mut() = chosen;
                    window.refresh();
                },
            );
        })
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The language can change at runtime (welcome page, settings).
        let placeholder = t!("sidebar.search");
        if *rust_i18n::locale() != *self.search_locale {
            self.search_locale = rust_i18n::locale().to_string();
            self.search.update(cx, |s, cx| {
                s.set_placeholder(placeholder.to_string(), window, cx)
            });
        }
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let ws = self.workspace.read(cx);
        let writable = ws.profile_writable();
        let empty_profile = ws.profile.connections.is_empty() && ws.profile.folders.is_empty();
        let count = self.rows.len();
        let this = cx.entity().downgrade();
        let list = if count == 0 && empty_profile && writable {
            div()
                .flex_1()
                .v_flex()
                .items_center()
                .gap_2()
                .px_4()
                .pt_10()
                .text_center()
                .child(
                    div()
                        .size(px(44.))
                        .rounded_lg()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(super::style::surfaces(cx).card)
                        .child(Icon::new(RiftIcon::Server).size(px(22.)).text_color(muted)),
                )
                .child(
                    div()
                        .pt_1()
                        .text_sm()
                        .font_semibold()
                        .child(t!("sidebar.empty_title").to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(t!("sidebar.empty_body").to_string()),
                )
                .child(
                    Button::new("sidebar-empty-new")
                        .primary()
                        .small()
                        .mt_2()
                        .icon(IconName::Plus)
                        .label(t!("sidebar.new_connection").to_string())
                        .on_click(|_: &ClickEvent, window, cx| {
                            window.dispatch_action(Box::new(cmd::NewConnection), cx)
                        }),
                )
                .into_any_element()
        } else if count == 0 {
            div()
                .flex_1()
                .p_3()
                .text_sm()
                .text_color(muted)
                .child(if !empty_profile {
                    t!("sidebar.no_matches").to_string()
                } else {
                    // Read-only: the banner explains why there is nothing.
                    String::new()
                })
                .into_any_element()
        } else {
            uniform_list(
                "connections",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                    let focused = this.list_focus.is_focused(window);
                    range
                        .map(|ix| {
                            let row = this.rows[ix].clone();
                            // Entries are blocks with a gap between them.
                            div()
                                .h(px(ROW_H))
                                .py(px(ROW_GAP / 2.))
                                .child(this.render_row(&row, writable, focused, cx))
                                .into_any_element()
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .px_1()
            .into_any_element()
        };
        div()
            .id("sidebar")
            .flex_none()
            .w(px(WIDTH))
            .h_full()
            .v_flex()
            .gap_1()
            .child(
                // Same height as the tab bar (incl. its 1 px line) so the rows stay aligned.
                div()
                    .flex_none()
                    .h(px(super::style::BAR_H + 1.))
                    .px_2()
                    .flex()
                    .items_center()
                    .child(self.render_profile_switcher(cx)),
            )
            .child(div().h_1())
            .children(self.quick.clone())
            .child(
                div()
                    .px_2()
                    // Down in the search box moves on to the list (to the first
                    // match if nothing is selected), like a combo box.
                    // Captured: the input binds Down itself (to move the caret).
                    .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                        if this.selected.is_none() {
                            this.move_selection(1, cx);
                        }
                        this.list_focus.focus(window, cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        Input::new(&self.search)
                            .small()
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Search).small().text_color(muted)),
                    ),
            )
            .child(
                div()
                    .id("connection-list")
                    .key_context("ConnectionList")
                    .track_focus(&self.list_focus)
                    .flex_1()
                    .min_h_0()
                    .v_flex()
                    .on_key_down(cx.listener(Self::key_down))
                    // Registered before `context_menu`'s own handler, so it
                    // runs first and then lets the menu open.
                    .on_action(cx.listener(|this, _: &ShowContextMenu, _, cx| {
                        this.keyboard_menu.set(this.selected.is_some());
                        cx.propagate();
                    }))
                    .child(list)
                    .context_menu({
                        let keyboard = self.keyboard_menu.clone();
                        move |menu, _, cx| {
                            let row = keyboard
                                .replace(false)
                                .then(|| this.upgrade())
                                .flatten()
                                .and_then(|s| s.read(cx).selected_row());
                            match row {
                                Some(row @ Row::Folder { .. }) => {
                                    folder_menu(menu, &this, &row, writable)
                                }
                                Some(row @ Row::Conn { .. }) => {
                                    conn_menu(menu, &this, &row, writable)
                                }
                                None => root_menu(menu, &this, writable, cx),
                            }
                        }
                    }),
            )
            .children(self.widgets.clone())
            .child(
                div()
                    .flex_none()
                    .h(px(super::style::BAR_H))
                    .px_2()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("sidebar-new-connection")
                            .ghost()
                            .small()
                            .h(px(super::style::BAR_CONTROL_H))
                            .icon(IconName::Plus)
                            .label(t!("sidebar.new_connection").to_string())
                            .disabled(!writable)
                            .on_click(|_: &ClickEvent, window, cx| {
                                window.dispatch_action(Box::new(cmd::NewConnection), cx)
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("sidebar-tools")
                            .ghost()
                            .small()
                            .size(px(super::style::BAR_CONTROL_H))
                            .icon(conn_icons::connection_icon(Some("wrench")))
                            .tooltip(t!("tools.title").to_string())
                            .accessibility_label(t!("tools.title").to_string())
                            .on_click(|_: &ClickEvent, window, cx| {
                                window.dispatch_action(Box::new(super::tools::OpenTools), cx)
                            }),
                    )
                    .child(
                        Button::new("sidebar-settings")
                            .ghost()
                            .small()
                            .size(px(super::style::BAR_CONTROL_H))
                            .icon(IconName::Settings)
                            .tooltip(t!("app.settings").to_string())
                            .accessibility_label(t!("app.settings").to_string())
                            .on_click(|_: &ClickEvent, window, cx| {
                                window.dispatch_action(Box::new(cmd::OpenSettings), cx)
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Connection, Credentials, Login};

    fn conn(name: &str, host: &str, user: &str, note: &str) -> Connection {
        Connection {
            name: name.into(),
            host: host.into(),
            credentials: Credentials::Own(Login {
                username: user.into(),
                ..Login::default()
            }),
            note: note.into(),
            ..Default::default()
        }
    }

    fn profile(conns: Vec<Connection>) -> Profile {
        Profile {
            connections: conns,
            ..Default::default()
        }
    }

    #[test]
    fn matches_host_and_note() {
        let p = profile(vec![
            conn("web", "web01.example.com", "root", ""),
            conn("db", "10.0.0.5", "postgres", "primary database"),
            conn("mail", "mx.example.org", "admin", ""),
        ]);
        let ids = |v: &[usize]| v.iter().map(|&i| p.connections[i].id).collect::<Vec<_>>();
        assert_eq!(filter(&p, "example.com"), ids(&[0]));
        assert_eq!(filter(&p, "database"), ids(&[1]));
        assert_eq!(filter(&p, "example"), ids(&[0, 2]));
        assert_eq!(filter(&p, "postgres"), ids(&[1]));
        assert!(filter(&p, "nothing").is_empty());
    }

    #[test]
    fn case_insensitive_umlauts() {
        let p = profile(vec![
            conn("Müllabfuhr", "a", "", ""),
            conn("other", "b", "", "ÄRGER"),
        ]);
        assert_eq!(filter(&p, "müll"), vec![p.connections[0].id]);
        assert_eq!(filter(&p, "Müll"), vec![p.connections[0].id]);
        assert_eq!(filter(&p, "ärger"), vec![p.connections[1].id]);
    }

    #[test]
    fn empty_query_returns_all() {
        let p = profile(vec![conn("a", "h1", "", ""), conn("b", "h2", "", "")]);
        let all: Vec<_> = p.connections.iter().map(|c| c.id).collect();
        assert_eq!(filter(&p, ""), all);
        assert_eq!(filter(&p, "   "), all);
    }

    fn folder(name: &str, parent: Option<Uuid>) -> Folder {
        Folder {
            name: name.into(),
            parent,
            ..Default::default()
        }
    }

    /// prod/            (folder)
    ///   db/            (folder)
    ///     pg           (conn)
    ///   web            (conn)
    /// lab              (conn, top level)
    fn tree() -> Profile {
        let prod = folder("prod", None);
        let db = folder("db", Some(prod.id));
        let mut web = conn("web", "w", "", "");
        web.folder = Some(prod.id);
        let mut pg = conn("pg", "p", "postgres", "");
        pg.folder = Some(db.id);
        Profile {
            folders: vec![db, prod],
            connections: vec![conn("lab", "l", "", ""), web, pg],
            ..Default::default()
        }
    }

    fn names(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Folder { name, depth, .. } => format!("{}{name}/", " ".repeat(*depth)),
                Row::Conn { name, depth, .. } => format!("{}{name}", " ".repeat(*depth)),
            })
            .collect()
    }

    #[test]
    fn rows_folders_first_nested() {
        let p = tree();
        let rows = build_rows(&p, &HashSet::new(), None);
        assert_eq!(names(&rows), ["prod/", " db/", "  pg", " web", "lab"]);
        let Row::Conn { detail, .. } = &rows[2] else {
            panic!("pg is a connection")
        };
        assert_eq!(detail, "postgres@p");
    }

    #[test]
    fn ftp_rows_show_scheme_and_plain_marker() {
        use crate::model::Protocol;
        let mut plain = conn("old", "files", "up", "");
        plain.protocol = Protocol::Ftp;
        plain.port = 21;
        let mut tls = conn("new", "secure", "", "");
        tls.protocol = Protocol::FtpsImplicit;
        tls.port = 2990;
        let p = Profile {
            connections: vec![plain, tls, conn("ssh", "s", "", "")],
            ..Default::default()
        };
        let rows = build_rows(&p, &HashSet::new(), None);
        let info: Vec<(String, bool)> = rows
            .iter()
            .map(|r| match r {
                Row::Conn { detail, plain, .. } => (detail.clone(), *plain),
                Row::Folder { .. } => unreachable!(),
            })
            .collect();
        assert!(info.contains(&("ftp://up@files".into(), true)), "{info:?}");
        assert!(
            info.contains(&("ftps://secure:2990".into(), false)),
            "{info:?}"
        );
        assert!(info.contains(&("s".into(), false)), "{info:?}");
    }

    #[test]
    fn broken_jump_hosts_mark_rows_and_keep_the_reference() {
        let a = conn("a", "a", "", "");
        let mut gone = conn("gone", "g", "", "");
        let deleted = Uuid::new_v4();
        gone.jump_host = Some(deleted);
        let mut x = conn("x", "x", "", "");
        let mut y = conn("y", "y", "", "");
        x.jump_host = Some(y.id);
        y.jump_host = Some(x.id);
        let mut ok = conn("ok", "o", "", "");
        ok.jump_host = Some(a.id);
        let p = profile(vec![a, gone, x, y, ok]);
        let rows = build_rows(&p, &HashSet::new(), None);
        let problem = |n: &str| {
            rows.iter()
                .find_map(|r| match r {
                    Row::Conn {
                        name, jump_problem, ..
                    } if name == n => Some(jump_problem.clone()),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(problem("a"), None);
        assert_eq!(problem("ok"), None);
        assert_eq!(
            problem("gone").as_deref(),
            Some(t!("jump.problem.missing").as_ref())
        );
        assert!(problem("x").unwrap().contains("x -> y -> x"));
        assert!(problem("y").unwrap().contains("y -> x -> y"));
        // Nothing is cleaned up behind the user's back.
        assert_eq!(p.connections[1].jump_host, Some(deleted));
    }

    #[test]
    fn jump_problem_texts_exist_in_locales() {
        for key in [
            "jump.problem.missing",
            "jump.problem.cycle",
            "jump.problem.too_long",
            "jump.problem.not_ssh",
        ] {
            for locale in ["en", "de"] {
                assert_ne!(t!(key, locale = locale), key, "{key} missing in {locale}");
            }
        }
    }

    #[test]
    fn collapsed_folder_hides_content() {
        let p = tree();
        let db = p.folders[0].id;
        let rows = build_rows(&p, &HashSet::from([db]), None);
        assert_eq!(names(&rows), ["prod/", " db/", " web", "lab"]);
        assert!(matches!(
            rows[1],
            Row::Folder {
                expanded: false,
                ..
            }
        ));
    }

    #[test]
    fn search_shows_matches_with_their_folders_expanded() {
        let p = tree();
        let prod = p.folders[1].id;
        let hits: HashSet<Uuid> = filter(&p, "postgres").into_iter().collect();
        // Collapse state is ignored while searching.
        let rows = build_rows(&p, &HashSet::from([prod]), Some(&hits));
        assert_eq!(names(&rows), ["prod/", " db/", "  pg"]);
        let none = HashSet::new();
        assert!(build_rows(&p, &HashSet::new(), Some(&none)).is_empty());
    }

    #[test]
    fn broken_folder_links_go_to_top_level() {
        let mut p = tree();
        // Cycle: prod -> db -> prod, and a connection in a missing folder.
        let db = p.folders[0].id;
        p.folders[1].parent = Some(db);
        p.connections[0].folder = Some(Uuid::new_v4());
        let rows = build_rows(&p, &HashSet::new(), None);
        assert_eq!(names(&rows), ["db/", " pg", "prod/", " web", "lab"]);
    }

    #[test]
    fn folder_connections_include_subfolders() {
        let p = tree();
        let (db, prod) = (p.folders[0].id, p.folders[1].id);
        let pg = p.connections[2].id;
        let web = p.connections[1].id;
        assert_eq!(folder_connections(&p, prod), vec![pg, web]);
        assert_eq!(folder_connections(&p, db), vec![pg]);
        assert!(folder_connections(&p, Uuid::new_v4()).is_empty());
    }

    #[test]
    fn delete_folder_moves_content_to_parent() {
        let mut p = tree();
        let (db, prod) = (p.folders[0].id, p.folders[1].id);
        delete_folder(&mut p, db);
        assert_eq!(p.folders.len(), 1);
        assert_eq!(p.connections.len(), 3);
        assert_eq!(p.connections[2].folder, Some(prod));
        delete_folder(&mut p, prod);
        assert!(p.folders.is_empty());
        assert!(p.connections.iter().all(|c| c.folder.is_none()));
    }

    #[test]
    fn duplicate_gets_new_id_and_suffix() {
        let p = tree();
        let web = &p.connections[1];
        let copy = duplicate_of(web, " (copy)");
        assert_ne!(copy.id, web.id);
        assert_eq!(copy.name, "web (copy)");
        assert_eq!(copy.folder, web.folder);
        assert_eq!(copy.host, web.host);
    }
}
