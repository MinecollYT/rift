//! The sidebar: profile switcher, quick connect, search box, the tree of
//! folders and connections, and the server widgets at the bottom.
//!
//! The tree is built in two steps. [`build_rows`] turns the profile into a flat
//! list of visible [`Row`]s (folders that are closed or do not match the search
//! are already left out), and `render_list` draws only those that are on
//! screen. The list has the keyboard focus as a whole, single rows never do;
//! `selected` says which one the keys act on.
//!
//! Opening and editing a connection is the window's job, the sidebar only sends
//! a [`SidebarEvent`]. Changes of the tree itself (folders, order, icons,
//! delete, import) are saved here. Moving and deleting can be undone from the
//! toast that reports them. The rules for moving entries are in `crate::order`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyView, App, AppContext as _, Bounds, ClickEvent, Context, CursorStyle, DragMoveEvent,
    ElementId, Entity, EventEmitter, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Task,
    UniformListScrollHandle, WeakEntity, Window, div, point, prelude::FluentBuilder as _, px,
    uniform_list,
};
use gpui_component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState, MoveDown};
use gpui_component::menu::ShowContextMenu;
use gpui_component::notification::Notification;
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
    Connection, Folder, Identity, JumpError, MAX_JUMPS, Macro, Profile, SortMode, TagColor,
    jump_problems,
};
use crate::order::{self, Target, conn_folder, effective_parents, name_key as sort_key};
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
    /// A folder; `depth` is the number of folders above it.
    Folder {
        id: Uuid,
        depth: usize,
        name: String,
        expanded: bool,
        icon: Option<String>,
    },
    /// A connection; `detail` is the second line, see [`detail`].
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

/// Label of a connection: its name, or the host if it has none. Used wherever a
/// connection is shown.
pub fn display_name(c: &Connection) -> &str {
    crate::order::conn_label(c)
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

/// `user@host[:port]`, the second line of a list entry. The port is only shown
/// if it is not the default one of the protocol.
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

/// The visible lines of the tree from top to bottom. In each folder the
/// subfolders come first, then the connections, both sorted by name or, with
/// manual sorting, in the order of the profile's lists.
///
/// Without a search (`matches` is `None`), folders in `collapsed` hide their
/// content. With one, only the connections in `matches` and the folders above
/// them are listed, and all of these are open.
pub fn build_rows(
    p: &Profile,
    collapsed: &HashSet<Uuid>,
    matches: Option<&HashSet<Uuid>>,
) -> Vec<Row> {
    // Children by parent folder; `None` is the top level.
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
    if p.sort == SortMode::Name {
        for v in sub.values_mut() {
            v.sort_by_cached_key(|f| sort_key(&f.name));
        }
        for v in conns.values_mut() {
            v.sort_by_cached_key(|c| sort_key(display_name(c)));
        }
    }
    // With a search, a folder shows only if a match is somewhere below it.
    let mut has_match: HashSet<Uuid> = HashSet::new();
    if matches.is_some() {
        for c in conns.values().flatten() {
            let mut cur = conn_folder(c, &parents);
            while let Some(id) = cur {
                // The folders above this one were already added by another
                // match.
                if !has_match.insert(id) {
                    break;
                }
                cur = parents[&id];
            }
        }
    }

    let jump_problems = jump_problems(&p.connections);

    // Walks down the tree and adds the rows to `out`. A struct, because a
    // closure cannot call itself.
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

/// Every connection in `folder` and its subfolders, in tree order. Closed
/// folders count as well.
pub fn folder_connections(p: &Profile, folder: Uuid) -> Vec<Uuid> {
    let rows = build_rows(p, &HashSet::new(), None);
    let Some(start) = rows.iter().position(|r| r.id() == folder) else {
        return Vec::new();
    };
    let Row::Folder { depth, .. } = rows[start] else {
        return Vec::new();
    };
    // The content of a folder follows it with a greater depth. The first row
    // that is not deeper is outside again.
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

/// What dropping `dragged` would do: over row `ix` at `frac` of its height
/// (0 = top edge), or with `at = None` below the last row (top level).
/// `None`: not allowed there.
///
/// A connection goes above or below another connection, or into a folder
/// (whole row). A folder goes above a folder (top quarter), below it
/// (bottom quarter, collapsed folders only: below an open folder its
/// content follows) or into it; never into itself or below it, and not
/// onto connection rows (folders always come first).
pub fn drop_target(
    p: &Profile,
    rows: &[Row],
    dragged: Uuid,
    at: Option<(usize, f32)>,
) -> Option<Target> {
    let parents = effective_parents(p);
    let Some((ix, frac)) = at else {
        return Some(Target::Into(None));
    };
    let row = rows.get(ix)?;
    if row.id() == dragged {
        return None;
    }
    // Only folders have an entry there, so this is a connection.
    if !parents.contains_key(&dragged) {
        return Some(match row {
            Row::Conn { id, .. } if frac < 0.5 => Target::Before(*id),
            Row::Conn { id, .. } => Target::After(*id),
            Row::Folder { id, .. } => Target::Into(Some(*id)),
        });
    }
    match row {
        Row::Conn { .. } => None,
        Row::Folder { id, .. } if order::is_within(&parents, *id, dragged) => None,
        Row::Folder { id, .. } if frac < 0.25 => Some(Target::Before(*id)),
        Row::Folder {
            id,
            expanded: false,
            ..
        } if frac > 0.75 => Some(Target::After(*id)),
        Row::Folder { id, .. } => Some(Target::Into(Some(*id))),
    }
}

/// Folders a "Move to folder..." dialog offers for `id`, in tree order as
/// (id, depth, name): every folder but `id` itself and its subfolders.
pub fn move_choices(p: &Profile, id: Uuid) -> Vec<(Uuid, usize, String)> {
    let parents = effective_parents(p);
    build_rows(p, &HashSet::new(), None)
        .into_iter()
        .filter_map(|r| match r {
            Row::Folder {
                id: f, depth, name, ..
            } if !order::is_within(&parents, f, id) => Some((f, depth, name)),
            _ => None,
        })
        .collect()
}

/// Copy of a connection with a new id and `suffix` appended to the name.
pub fn duplicate_of(conn: &Connection, suffix: &str) -> Connection {
    Connection {
        id: Uuid::new_v4(),
        name: format!("{}{suffix}", display_name(conn)),
        ..conn.clone()
    }
}

/// Width of the sidebar.
const WIDTH: f32 = 260.;
/// Height of one list row.
const ROW_H: f32 = 44.;
/// Vertical gap between two entries (half above, half below each block).
const ROW_GAP: f32 = 4.;
/// Indent per folder level.
const INDENT: f32 = 14.;

/// Distance from the list's top/bottom edge in which a drag scrolls it.
const SCROLL_EDGE: f32 = 32.;
/// How far the list scrolls per [`SCROLL_TICK`] in px.
const SCROLL_STEP: f32 = 8.;
/// Time between two scroll steps while a drag rests near an edge.
const SCROLL_TICK: Duration = Duration::from_millis(16);
/// A closed folder opens after a drag has rested on it for this long.
const EXPAND_AFTER: Duration = Duration::from_millis(600);
/// The search for importable programs starts this long after the sidebar was
/// created, so it does not slow down the start.
const DETECT_DELAY: Duration = Duration::from_secs(3);
/// Rows that Page up and Page down move the selection by.
const PAGE_ROWS: isize = 10;

/// Payload of a sidebar row drag.
struct RowDrag {
    id: Uuid,
}

/// What follows the cursor while a row is dragged: its name, just below
/// and right of the cursor (GPUI puts the view where the row was grabbed,
/// `grab` from its top left), so the row under the cursor stays visible.
struct RowGhost {
    label: SharedString,
    grab: Point<Pixels>,
}

impl Render for RowGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .pl(self.grab.x + px(14.))
            .pt(self.grab.y + px(12.))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    // Drawn outside the window's root, which sets the font.
                    .font_family(theme.font_family.clone())
                    .text_sm()
                    .shadow_md()
                    .child(self.label.clone()),
            )
    }
}

/// Label of the folder or connection `id` (empty if it is gone).
fn entry_name(p: &Profile, id: Uuid) -> String {
    let folder = p.folders.iter().find(|f| f.id == id);
    let conn = p.connections.iter().find(|c| c.id == id);
    folder
        .map(|f| f.name.clone())
        .or_else(|| conn.map(|c| display_name(c).to_string()))
        .unwrap_or_default()
}

/// Toast id of the "moved, undo" notification (a new move replaces it).
struct MoveToast;

/// Toast ids of the "deleted, undo" notifications (one per delete).
struct DeleteToast;

/// Deleted connections whose saved secrets stay in Credential Manager
/// while their Undo toast is up: (toast number, connection id). The
/// secrets go when the toast closes without Undo, when the sidebar goes
/// away (window closed) or when the app quits. Only ids are kept, never a
/// secret value.
// ponytail: a crash (or kill) while a delete toast is up leaves that one
// connection's secrets in Credential Manager without an owner. Nothing
// reads them again (the id is gone from every profile); `--purge-secrets`
// (uninstaller) removes them. Persisting the ids for a startup sweep was
// not worth it for at most one connection per crash.
#[derive(Clone, Default)]
struct PendingSecrets(Rc<RefCell<Vec<(usize, Uuid)>>>);

impl PendingSecrets {
    /// Notes that the toast number `toast` decides about the secrets of `id`.
    fn add(&self, toast: usize, id: Uuid) {
        self.0.borrow_mut().push((toast, id));
    }

    /// Whether the secrets of delete number `toast` are still kept.
    fn contains(&self, toast: usize) -> bool {
        self.0.borrow().iter().any(|(t, _)| *t == toast)
    }

    /// Takes the entry of `toast` (Undo keeps the secrets).
    fn take(&self, toast: usize) -> Option<Uuid> {
        let mut v = self.0.borrow_mut();
        let ix = v.iter().position(|(t, _)| *t == toast)?;
        Some(v.remove(ix).1)
    }

    /// Takes all entries, to delete their secrets now.
    fn take_all(&self) -> Vec<Uuid> {
        self.0.borrow_mut().drain(..).map(|(_, id)| id).collect()
    }
}

/// Deletes every saved secret of these connections. Blocking (Credential
/// Manager): call off the UI thread.
fn delete_secrets(ids: &[Uuid]) {
    for id in ids {
        if let Err(e) = crate::secrets::delete_all(*id) {
            eprintln!("could not delete saved secrets: {e:#}");
        }
    }
}

/// What the sidebar asks the window to do.
pub enum SidebarEvent {
    /// Open these connections at `place` (each in its own tab, or next to
    /// the focused pane).
    Open { ids: Vec<Uuid>, place: Place },
    /// Open the editor for this connection.
    Edit(Uuid),
    /// Open the editor on a copy of this connection.
    Duplicate(Uuid),
    /// New connection, in this folder (`None` = top level).
    NewConnection(Option<Uuid>),
    /// Open the profile page of the settings.
    ManageProfiles,
    /// "Is the port open": port check of this connection in the tools tab.
    CheckPort(Uuid),
}

/// The sidebar of one window. What is open and selected is not saved and
/// differs between windows.
pub struct SidebarView {
    /// Profile and settings, shared by all windows.
    workspace: Entity<Workspace>,
    /// Profile the tree state (collapsed, selected) belongs to.
    shown_profile: String,
    search: Entity<InputState>,
    /// UI language the search placeholder was last set in.
    search_locale: String,
    /// Folders the user closed (this session only).
    collapsed: HashSet<Uuid>,
    /// The visible lines, rebuilt after every change (see [`Self::rebuild`]).
    rows: Vec<Row>,
    /// The entry the keys and the menu act on.
    selected: Option<Uuid>,
    /// Keyboard focus of the whole list.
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
    /// While a row is dragged over the list: where it would go (`None`
    /// inside: not allowed there).
    drop: Option<Option<Target>>,
    /// List bounds from the last drag move (the drop recomputes from them).
    drag_bounds: Option<Bounds<Pixels>>,
    /// Direction of the automatic scrolling: -1 while a drag is near the top
    /// edge, 1 near the bottom, 0 otherwise.
    scroll_dir: f32,
    /// Runs while a drag is near an edge.
    autoscroll: Option<Task<()>>,
    /// Collapsed folder a drag hovers, opened after [`EXPAND_AFTER`].
    expand: Option<(Uuid, Task<()>)>,
    /// Secrets of deleted connections kept for Undo.
    pending_secrets: PendingSecrets,
    /// Number of the next delete toast.
    next_delete: usize,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SidebarEvent> for SidebarView {}

impl SidebarView {
    /// Reachability dots are in (or off): the screenshot tour waits for it.
    #[cfg(feature = "audit-tour")]
    pub fn tour_reach_ready(&self, cx: &App) -> bool {
        self.reach.as_ref().is_none_or(|r| r.read(cx).tour_ready())
    }

    /// Creates the sidebar and starts the search for importable programs.
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("sidebar.search").to_string()));
        let pending_secrets = PendingSecrets::default();
        // Deferred secret deletes still happen when the window closes or
        // the app quits while a delete toast is up.
        cx.on_release({
            let pending = pending_secrets.clone();
            move |_, cx| {
                let ids = pending.take_all();
                if !ids.is_empty() {
                    cx.background_spawn(async move { delete_secrets(&ids) })
                        .detach();
                }
            }
        })
        .detach();
        let subs = vec![
            cx.on_app_quit({
                let pending = pending_secrets.clone();
                move |_, _| {
                    let ids = pending.take_all();
                    async move { delete_secrets(&ids) }
                }
            }),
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
            drop: None,
            drag_bounds: None,
            scroll_dir: 0.,
            autoscroll: None,
            expand: None,
            pending_secrets,
            next_delete: 0,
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
            cx.background_executor().timer(DETECT_DELAY).await;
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

    /// The focus handle of the list, where a new window puts the focus.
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

    /// Puts the keyboard focus into the search box.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Computes the visible rows again and corrects the selection. To be called
    /// after every change of the profile, the search or the open folders.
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

    /// Selects an entry and scrolls to it if it is visible.
    pub fn select(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.selected = Some(id);
        if let Some(ix) = self.rows.iter().position(|r| r.id() == id) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Opens or closes a folder.
    fn toggle_folder(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
        self.rebuild(cx);
    }

    /// Opens a connection at `place`; a folder opens or closes instead.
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

    /// [`Self::open_row`] for the selected entry.
    fn open_selected(&mut self, place: Place, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected {
            self.open_row(id, place, cx);
        }
    }

    /// Moves the selection by `delta` rows and stops at the ends. Without a
    /// selection it starts at the end it comes from.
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

    /// The selected entry, if it is visible.
    fn selected_row(&self) -> Option<Row> {
        let id = self.selected?;
        self.rows.iter().find(|r| r.id() == id).cloned()
    }

    /// Keys of the list: move, open, edit, delete. Keys that mean nothing here
    /// go on to the next handler.
    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        // Shortcuts with modifiers are handled by the key bindings. Shift is
        // allowed, Shift+Enter opens in a split.
        if m.control || m.alt || m.platform {
            return;
        }
        let selected_row = self.selected_row();
        match ev.keystroke.key.as_str() {
            "down" => self.move_selection(1, cx),
            "up" => self.move_selection(-1, cx),
            // Half of the range, so that adding the current index cannot
            // overflow.
            "home" => self.move_selection(isize::MIN / 2, cx),
            "end" => self.move_selection(isize::MAX / 2, cx),
            "pagedown" => self.move_selection(PAGE_ROWS, cx),
            "pageup" => self.move_selection(-PAGE_ROWS, cx),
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

    /// A search is typed: the list shows matches only, so nothing moves.
    fn searching(&self, cx: &App) -> bool {
        !self.search.read(cx).value().trim().is_empty()
    }

    /// Entries can be dragged and moved: writable profile, no search.
    fn can_move(&self, cx: &App) -> bool {
        self.workspace.read(cx).profile_writable() && !self.searching(cx)
    }

    /// What a row menu needs to know for its move entries. The shortcut labels
    /// come from the keymap, as the user may have changed them.
    fn move_menu(&self, cx: &App) -> MoveMenu {
        let keymap = crate::keymap::effective(&self.workspace.read(cx).config.settings);
        let label = |a| {
            keymap
                .get(&a)
                .cloned()
                .flatten()
                .map(|k| super::menu::binding_label(&k))
        };
        MoveMenu {
            enabled: self.can_move(cx),
            up: label(crate::model::Action::SidebarMoveUp),
            down: label(crate::model::Action::SidebarMoveDown),
        }
    }

    /// Drop target for the cursor at `pos` in the list `bounds`.
    fn target_at(
        &self,
        dragged: Uuid,
        pos: Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &App,
    ) -> Option<Target> {
        // The offset is negative once the list is scrolled down. Rows all have
        // the same height, so the position gives the index.
        let offset = self.scroll.0.borrow().base_handle.offset().y;
        let y = f32::from(pos.y - bounds.top() - offset).max(0.);
        let ix = (y / ROW_H).floor();
        let frac = (y - ix * ROW_H) / ROW_H;
        let ix = ix as usize;
        let at = (ix < self.rows.len()).then_some((ix, frac));
        drop_target(&self.workspace.read(cx).profile, &self.rows, dragged, at)
    }

    /// A row is dragged and the mouse moved; also called outside of the list.
    /// Updates the drop target and the scrolling near an edge. `bounds` are
    /// those of the list.
    fn drag_move(
        &mut self,
        dragged: Uuid,
        pos: Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !bounds.contains(&pos) {
            self.scroll_dir = 0.;
            if self.drop.take().is_some() {
                self.expand = None;
                cx.notify();
            }
            return;
        }
        self.drag_bounds = Some(bounds);
        let edge = px(SCROLL_EDGE);
        self.scroll_dir = if pos.y < bounds.top() + edge {
            -1.
        } else if pos.y > bounds.bottom() - edge {
            1.
        } else {
            0.
        };
        if self.scroll_dir != 0. {
            self.start_autoscroll(cx);
        }
        let target = Some(self.target_at(dragged, pos, bounds, cx));
        if target != self.drop {
            self.drop = target;
            self.schedule_expand(cx);
            cx.notify();
        }
    }

    /// Scrolls while a drag stays near an edge. This needs a timer: a mouse
    /// that rests there sends no more events.
    fn start_autoscroll(&mut self, cx: &mut Context<Self>) {
        if self.autoscroll.is_some() {
            return;
        }
        self.autoscroll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SCROLL_TICK).await;
                let go = this
                    .update(cx, |this, cx| {
                        if this.scroll_dir == 0. || !cx.has_active_drag() {
                            this.autoscroll = None;
                            return false;
                        }
                        let state = this.scroll.0.borrow();
                        let h = &state.base_handle;
                        let (off, max) = (h.offset(), h.max_offset());
                        let y = (off.y - px(this.scroll_dir * SCROLL_STEP))
                            .max(-max.y)
                            .min(px(0.));
                        h.set_offset(point(off.x, y));
                        drop(state);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !go {
                    break;
                }
            }
        }));
    }

    /// Starts the timer that opens a closed folder the drag rests on, or stops
    /// it if the drag moved on. Replacing `expand` drops the old timer.
    fn schedule_expand(&mut self, cx: &mut Context<Self>) {
        let folder = match self.drop {
            Some(Some(Target::Into(Some(f)))) if self.collapsed.contains(&f) => f,
            _ => {
                self.expand = None;
                return;
            }
        };
        // Still the same folder: its timer goes on.
        if self.expand.as_ref().is_some_and(|(f, _)| *f == folder) {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(EXPAND_AFTER).await;
            this.update(cx, |this, cx| {
                if this.drop == Some(Some(Target::Into(Some(folder)))) && cx.has_active_drag() {
                    this.collapsed.remove(&folder);
                    this.rebuild(cx);
                }
                this.expand = None;
            })
            .ok();
        });
        self.expand = Some((folder, task));
    }

    /// Forgets everything about the drag, after a drop or when it ended
    /// elsewhere.
    fn end_drag(&mut self) {
        self.drop = None;
        self.drag_bounds = None;
        self.scroll_dir = 0.;
        self.autoscroll = None;
        self.expand = None;
    }

    /// A row was dropped on the list: moves it, if that is allowed there.
    fn finish_drop(&mut self, drag: &RowDrag, window: &mut Window, cx: &mut Context<Self>) {
        // Recomputed at the release point: the list may have scrolled
        // since the last mouse move.
        let pos = window.mouse_position();
        let target = self
            .drag_bounds
            .filter(|b| b.contains(&pos))
            .and_then(|b| self.target_at(drag.id, pos, b, cx));
        self.end_drag();
        if let Some(target) = target {
            self.apply_move(drag.id, target, window, cx);
        }
        cx.notify();
    }

    /// Moves an entry, saves, selects it and offers Undo in a toast. In a list
    /// sorted by name, placing an entry between others switches to manual
    /// order; the toast then says so.
    fn apply_move(
        &mut self,
        id: Uuid,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_move(cx) {
            return;
        }
        let ws = self.workspace.read(cx);
        let snapshot = order::layout(&ws.profile);
        // Undo only applies to the profile the move happened in.
        let profile_name = ws.profile_name.clone();
        let was_name = ws.profile.sort == SortMode::Name;
        let name = entry_name(&ws.profile, id);
        // Tried on a copy first: an invalid or empty move writes nothing.
        let mut probe = ws.profile.clone();
        if order::move_item(&mut probe, id, target) != Ok(true) {
            return;
        }
        let manual_now = was_name && probe.sort == SortMode::Manual;
        if !self.edit(window, cx, |p| {
            let _ = order::move_item(p, id, target);
        }) {
            return;
        }
        if let Target::Into(Some(f)) = target {
            self.collapsed.remove(&f);
        }
        self.rebuild(cx);
        self.select(id, cx);
        let message = if manual_now {
            t!("sidebar.moved_manual", name = name)
        } else {
            t!("sidebar.moved", name = name)
        };
        self.offer_undo_move(message.to_string(), profile_name, snapshot, window, cx);
    }

    /// Toast with an Undo button that restores the order in `snapshot`.
    fn offer_undo_move(
        &self,
        message: String,
        profile_name: String,
        snapshot: order::Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let note = Notification::new()
            .id::<MoveToast>()
            .message(message)
            .action(move |_, _, cx| {
                let (this, snapshot) = (this.clone(), snapshot.clone());
                let profile_name = profile_name.clone();
                let note = cx.entity().downgrade();
                Button::new("sidebar-undo-move")
                    .outline()
                    .small()
                    .label(t!("sidebar.undo").to_string())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        this.update(cx, |this, cx| {
                            let ws = this.workspace.read(cx);
                            if ws.profile_name == profile_name && ws.profile_writable() {
                                this.edit(window, cx, |p| order::restore(p, &snapshot));
                                this.rebuild(cx);
                            }
                        })
                        .ok();
                        note.update(cx, |n, cx| n.dismiss(window, cx)).ok();
                    })
            })
            // An action turns autohide off; a move toast still goes away.
            .autohide(true);
        window.push_notification(note, cx);
    }

    /// Alt+Up / Alt+Down: the selected entry one place up or down among
    /// its siblings.
    fn step(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        if !self.can_move(cx) {
            return;
        }
        if let Some(target) = order::step_target(&self.workspace.read(cx).profile, id, up) {
            self.apply_move(id, target, window, cx);
        }
    }

    /// Sort by name or keep the manual order. Neither changes the stored
    /// manual order.
    fn set_sort(&mut self, sort: SortMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.read(cx).profile.sort != sort {
            self.edit(window, cx, |p| p.sort = sort);
            self.rebuild(cx);
        }
    }

    /// "Move to folder...": the folders (and the top level) to pick from.
    fn move_to_folder(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_move(cx) {
            return;
        }
        let p = &self.workspace.read(cx).profile;
        let parents = effective_parents(p);
        let (name, current) = if let Some(f) = p.folders.iter().find(|f| f.id == id) {
            (f.name.clone(), parents[&id])
        } else if let Some(c) = p.connections.iter().find(|c| c.id == id) {
            (display_name(c).to_string(), conn_folder(c, &parents))
        } else {
            return;
        };
        let mut choices = vec![(None, 0, t!("sidebar.top_level").to_string())];
        choices.extend(
            move_choices(p, id)
                .into_iter()
                .map(|(f, depth, name)| (Some(f), depth + 1, name)),
        );
        let this = cx.entity().downgrade();
        let scroll = gpui::ScrollHandle::new();
        let title = t!("sidebar.move_to_folder_title", name = name).to_string();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let list = div()
                .v_flex()
                .gap_0p5()
                .children(
                    choices
                        .iter()
                        .enumerate()
                        .map(|(i, (folder, depth, label))| {
                            let (this, folder) = (this.clone(), *folder);
                            let here = folder == current;
                            let icon = match folder {
                                None => Icon::new(IconName::Inbox),
                                Some(_) => conn_icons::folder_icon(None, false),
                            };
                            Button::new(("move-to", i))
                                .ghost()
                                .w_full()
                                .disabled(here)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_flex()
                                        .gap_2()
                                        .pl(px(*depth as f32 * INDENT))
                                        .child(
                                            icon.small().flex_none().text_color(folder_color(cx)),
                                        )
                                        .child(div().min_w_0().truncate().child(label.clone())),
                                )
                                .when(here, |b| b.child(Icon::new(IconName::Check).small()))
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    window.close_dialog(cx);
                                    this.update(cx, |this, cx| {
                                        this.apply_move(id, Target::Into(folder), window, cx)
                                    })
                                    .ok();
                                })
                        }),
                );
            alert
                .close_button(true)
                .bg(dialog_bg(cx))
                .title(title.clone())
                .w(px(400.))
                .child(super::dialogs::scroll_body(
                    "move-to-folder",
                    &scroll,
                    px(360.),
                    list,
                    cx,
                ))
                .ok_text(t!("sidebar.cancel").to_string())
        });
    }

    /// The editable macro list inside the folder dialog. It does not save by
    /// itself, the dialog does that with its OK button.
    fn folder_macros(&self, macros: Vec<Macro>, cx: &mut Context<Self>) -> Entity<MacroList> {
        let keymap = crate::keymap::effective(&self.workspace.read(cx).config.settings);
        let no_save: Option<fn(&[Macro], &mut Window, &mut App)> = None;
        cx.new(|_| MacroList::new(macros, keymap, no_save))
    }

    /// Asks for a name, icon and macros and creates a folder in `parent`.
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
                    // If saving failed, the folder is gone again and the old
                    // selection stays.
                    if this.edit(window, cx, |p| p.folders.push(folder)) {
                        this.select(id, cx);
                    }
                })
                .ok();
            },
        );
    }

    /// The same dialog for an existing folder.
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
                    // The row is either a folder or a connection; only one of
                    // these matches.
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

    /// Asks before an entry is deleted.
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

    /// Deletes the entry, saves and offers Undo in a toast. Secrets of own
    /// credentials belong to the connection: they are only deleted once the
    /// deletion is on disk and the toast closed without Undo (see
    /// [`PendingSecrets`]); Credential Manager calls are slow, so off the UI
    /// thread.
    fn delete(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        let id = match *row {
            Row::Folder { id, .. } | Row::Conn { id, .. } => id,
        };
        let profile_name = self.workspace.read(cx).profile_name.clone();
        let mut removed = None;
        if !self.edit(window, cx, |p| removed = order::remove(p, id)) {
            return;
        }
        let Some(removed) = removed else {
            return;
        };
        let toast = self.next_delete;
        self.next_delete += 1;
        if let Some(conn) = removed.connection() {
            // Decrypted keys never outlive the connection in memory; Undo
            // reads them from Credential Manager again.
            crate::ssh::key_cache::forget(conn);
            self.pending_secrets.add(toast, conn);
        }
        if self.selected == Some(id) {
            self.selected = None;
        }
        self.rebuild(cx);
        let message = t!("sidebar.deleted", name = removed.name()).to_string();
        let this = cx.entity().downgrade();
        let pending = self.pending_secrets.clone();
        let note = Notification::new()
            .id1::<DeleteToast>(toast)
            .message(message)
            .action(move |_, _, cx| {
                let (this, removed) = (this.clone(), removed.clone());
                let profile_name = profile_name.clone();
                let note = cx.entity().downgrade();
                Button::new(("sidebar-undo-delete", toast))
                    .outline()
                    .small()
                    .label(t!("sidebar.undo").to_string())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        this.update(cx, |this, cx| {
                            this.undo_delete(toast, &profile_name, &removed, window, cx)
                        })
                        .ok();
                        note.update(cx, |n, cx| n.dismiss(window, cx)).ok();
                    })
            })
            // Closed without Undo (timeout, close button, replaced): the
            // connection's secrets go now.
            .on_close(move |_, cx| {
                if let Some(id) = pending.take(toast) {
                    cx.background_spawn(async move { delete_secrets(&[id]) })
                        .detach();
                }
            })
            // An action turns autohide off; a delete toast still goes away.
            .autohide(true);
        window.push_notification(note, cx);
    }

    /// Undo of delete number `toast`: puts the entry back, only in the
    /// profile it was deleted from and only while its secrets are still
    /// kept. If that fails, the secrets go when the toast closes.
    fn undo_delete(
        &mut self,
        toast: usize,
        profile_name: &str,
        removed: &order::Removed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace.read(cx);
        if ws.profile_name != profile_name || !ws.profile_writable() {
            return;
        }
        let conn = removed.connection();
        if conn.is_some() && !self.pending_secrets.contains(toast) {
            return;
        }
        // `put_back` can refuse, so a successful save alone does not mean that
        // the entry is back. Only then does it own its secrets again.
        let mut back = false;
        if self.edit(window, cx, |p| back = order::put_back(p, removed)) && back {
            if conn.is_some() {
                self.pending_secrets.take(toast);
            }
            self.rebuild(cx);
            self.select(removed.id(), cx);
        }
    }

    /// Shows another profile. Errors go to a toast.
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
        self.reset_tree(cx);
    }

    /// Forgets the open folders and the selection (another profile is shown).
    fn reset_tree(&mut self, cx: &mut Context<Self>) {
        self.collapsed.clear();
        self.selected = None;
        self.rebuild(cx);
    }

    /// Asks for a name, creates an empty profile and switches to it.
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
                        Ok(()) => this.reset_tree(cx),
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

    /// The button with the profile name. Its menu lists the profiles and offers
    /// imports, a new profile and the profile settings.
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

    /// The scrollable rows; only the visible ones are built.
    fn render_list(
        &self,
        writable: bool,
        moves: MoveMenu,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        uniform_list(
            "connections",
            self.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let focused = this.list_focus.is_focused(window);
                range
                    .map(|ix| this.render_list_entry(ix, writable, focused, &moves, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .px_1()
        .into_any_element()
    }

    /// Row `ix` with the gap around it and, during a drag, the insertion line.
    fn render_list_entry(
        &self,
        ix: usize,
        writable: bool,
        focused_list: bool,
        moves: &MoveMenu,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let row = &self.rows[ix];
        // Insertion line above or below the row.
        let line = match self.drop {
            Some(Some(Target::Before(t))) if t == row.id() => Some(true),
            Some(Some(Target::After(t))) if t == row.id() => Some(false),
            _ => None,
        };
        let depth = match row {
            Row::Folder { depth, .. } | Row::Conn { depth, .. } => *depth,
        };
        let color = drop_color(cx);
        // Entries are blocks with a gap between them.
        div()
            .relative()
            .h(px(ROW_H))
            .py(px(ROW_GAP / 2.))
            .child(self.render_row(row, writable, focused_list, moves, cx))
            .when_some(line, |d, top| {
                d.child(
                    div()
                        .absolute()
                        .left(px(4. + depth as f32 * INDENT))
                        .right(px(4.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(color)
                        .map(|l| if top { l.top_0() } else { l.bottom_0() }),
                )
            })
            .into_any_element()
    }

    /// One entry: icon, name and address, and its markers (reachability,
    /// warning). A click selects it, a double-click opens it.
    fn render_row(
        &self,
        row: &Row,
        writable: bool,
        focused_list: bool,
        moves: &MoveMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let drop_into = self.drop == Some(Some(Target::Into(Some(row.id()))));
        let drop_color = drop_color(cx);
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
            }))
            .when(drop_into, |d| {
                d.border_1()
                    .border_color(drop_color)
                    .bg(drop_color.opacity(0.14))
            })
            .when(moves.enabled, |d| {
                let label: SharedString = match row {
                    Row::Folder { name, .. } | Row::Conn { name, .. } => name.clone().into(),
                };
                d.on_drag(RowDrag { id }, move |_, grab, _, cx| {
                    let label = label.clone();
                    cx.new(|_| RowGhost { label, grab })
                })
            });
        match row {
            Row::Folder {
                depth,
                name,
                expanded,
                icon,
                ..
            } => {
                let (row, moves) = (row.clone(), moves.clone());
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
                    .context_menu(move |menu, _, _| {
                        folder_menu(menu, &this, &row, writable, &moves)
                    })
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
                let (row, moves) = (row.clone(), moves.clone());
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
                        row.child(warning_marker(id, label, cx))
                    })
                    .context_menu(move |menu, _, _| conn_menu(menu, &this, &row, writable, &moves))
                    .into_any_element()
            }
        }
    }
}

/// Warning triangle at the end of a connection row, with `label` as tooltip.
fn warning_marker(id: Uuid, label: String, cx: &App) -> impl IntoElement + use<> {
    div()
        .id(("conn-warning", id.as_u64_pair().0))
        .flex_none()
        .aria_label(label.clone())
        .tooltip(move |window, cx| crate::ui::menu::tip(label.clone())(window, cx))
        .child(
            Icon::new(IconName::TriangleAlert)
                .small()
                .text_color(cx.theme().warning),
        )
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

/// Menu entry that runs `f` on the sidebar. `shortcut` is the locale key of the
/// text shown for its key; the key itself is handled in
/// [`SidebarView::key_down`].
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

/// Move entries of a row menu: enabled (writable, no search) and the
/// shortcut labels of Move up / Move down.
#[derive(Clone, Default)]
struct MoveMenu {
    enabled: bool,
    up: Option<String>,
    down: Option<String>,
}

/// Move up, Move down, Move to folder...
fn move_items(menu: Menu, this: &WeakEntity<SidebarView>, id: Uuid, m: &MoveMenu) -> Menu {
    let with_key = |item: MenuItem, key: &Option<String>| match key {
        Some(k) => item.shortcut(k.clone()),
        None => item,
    };
    menu.item(with_key(
        entry(
            t!("sidebar.move_up").to_string(),
            IconName::ArrowUp,
            None,
            this,
            m.enabled,
            |s, w, cx| s.step(true, w, cx),
        ),
        &m.up,
    ))
    .item(with_key(
        entry(
            t!("sidebar.move_down").to_string(),
            IconName::ArrowDown,
            None,
            this,
            m.enabled,
            |s, w, cx| s.step(false, w, cx),
        ),
        &m.down,
    ))
    .item(entry(
        t!("sidebar.move_to_folder").to_string(),
        RiftIcon::Folders,
        None,
        this,
        m.enabled,
        move |s, w, cx| s.move_to_folder(id, w, cx),
    ))
}

/// Context menu of a folder. `writable`: the profile can be changed.
fn folder_menu(
    menu: Menu,
    this: &WeakEntity<SidebarView>,
    row: &Row,
    writable: bool,
    moves: &MoveMenu,
) -> Menu {
    let id = row.id();
    let row = row.clone();
    let menu = menu
        .item(entry(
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
        .separator();
    move_items(menu, this, id, moves).separator().item(entry(
        t!("sidebar.delete").to_string(),
        RiftIcon::Trash,
        Some("sidebar.key_delete"),
        this,
        writable,
        move |s, w, cx| s.confirm_delete(&row, w, cx),
    ))
}

/// Context menu of a connection. `writable`: the profile can be changed.
fn conn_menu(
    menu: Menu,
    this: &WeakEntity<SidebarView>,
    row: &Row,
    writable: bool,
    moves: &MoveMenu,
) -> Menu {
    let id = row.id();
    let row = row.clone();
    let menu = menu
        .item(entry(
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
        .separator();
    move_items(menu, this, id, moves).separator().item(entry(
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
    let sort = this
        .upgrade()
        .map(|s| s.read(cx).workspace.read(cx).profile.sort)
        .unwrap_or_default();
    let menu = [
        (SortMode::Name, t!("sidebar.sort_by_name")),
        (SortMode::Manual, t!("sidebar.sort_manual")),
    ]
    .into_iter()
    .fold(
        menu.label(t!("sidebar.order").to_string()),
        |menu, (mode, label)| {
            let this = this.clone();
            menu.item(
                MenuItem::new(label.to_string())
                    .checked(sort == mode)
                    .disabled(!writable)
                    .on_click(move |window, cx| {
                        this.update(cx, |s, cx| s.set_sort(mode, window, cx)).ok();
                    }),
            )
        },
    )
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

/// Address of an imported connection as the preview shows it:
/// `scheme://user@host:port  (folder / subfolder)`. SSH has no scheme, and
/// an IPv6 address gets brackets.
fn import_target(c: &import::Candidate) -> String {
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
    target
}

/// Lists what an import adds and what it skips, with the reasons, so the user
/// can judge it before anything is saved.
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
            let target = import_target(c);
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

/// Drop indicator (line, folder highlight): the accent with at least 3:1
/// against the window, like other non-text UI.
fn drop_color(cx: &App) -> gpui::Hsla {
    let dark = cx.theme().is_dark();
    super::style::with_contrast(cx.theme().primary, super::style::window_bg(dark), 3.)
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

/// Shown instead of the list while the profile has no entries at all.
fn empty_hint(cx: &App) -> gpui::AnyElement {
    let muted = cx.theme().muted_foreground;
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
}

/// Buttons under the list: new connection, tools, settings. They dispatch
/// the window's commands, so they do the same as the shortcuts.
fn bottom_bar(writable: bool) -> impl IntoElement {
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
        )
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
        // A drag that ended anywhere else leaves no indicator behind.
        if self.drop.is_some() && !cx.has_active_drag() {
            self.end_drag();
        }
        let moves = self.move_menu(cx);
        let not_allowed = self.drop == Some(None);
        let drop_root = self.drop == Some(Some(Target::Into(None)));
        let drop_color = drop_color(cx);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let ws = self.workspace.read(cx);
        let writable = ws.profile_writable();
        let empty_profile = ws.profile.connections.is_empty() && ws.profile.folders.is_empty();
        let count = self.rows.len();
        let this = cx.entity().downgrade();
        let list = if count == 0 && empty_profile && writable {
            empty_hint(cx)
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
            self.render_list(writable, moves.clone(), cx)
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
                    .on_action(cx.listener(|this, _: &cmd::SidebarMoveUp, window, cx| {
                        this.step(true, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &cmd::SidebarMoveDown, window, cx| {
                        this.step(false, window, cx)
                    }))
                    .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<RowDrag>, _, cx| {
                        let id = ev.drag(cx).id;
                        this.drag_move(id, ev.event.position, ev.bounds, cx);
                    }))
                    .on_drop(
                        cx.listener(|this, d: &RowDrag, window, cx| {
                            this.finish_drop(d, window, cx)
                        }),
                    )
                    .relative()
                    .when(not_allowed, |d| d.cursor(CursorStyle::OperationNotAllowed))
                    .child(list)
                    .when(drop_root, |d| {
                        // Dropped here: top level, at the end.
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded_md()
                                .border_2()
                                .border_color(drop_color),
                        )
                    })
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
                                    folder_menu(menu, &this, &row, writable, &moves)
                                }
                                Some(row @ Row::Conn { .. }) => {
                                    conn_menu(menu, &this, &row, writable, &moves)
                                }
                                None => root_menu(menu, &this, writable, cx),
                            }
                        }
                    }),
            )
            .children(self.widgets.clone())
            .child(bottom_bar(writable))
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
            for locale in crate::i18n::codes() {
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
        order::remove(&mut p, db).unwrap();
        assert_eq!(p.folders.len(), 1);
        assert_eq!(p.connections.len(), 3);
        assert_eq!(p.connections[2].folder, Some(prod));
        order::remove(&mut p, prod).unwrap();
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

    #[test]
    fn drop_targets_for_connections() {
        let p = tree();
        let rows = build_rows(&p, &HashSet::new(), None);
        // prod/, db/, pg, web, lab
        let (prod, pg, web) = (rows[0].id(), rows[2].id(), rows[3].id());
        let lab = rows[4].id();
        assert_eq!(
            drop_target(&p, &rows, lab, Some((3, 0.2))),
            Some(Target::Before(web))
        );
        assert_eq!(
            drop_target(&p, &rows, lab, Some((3, 0.8))),
            Some(Target::After(web))
        );
        assert_eq!(
            drop_target(&p, &rows, lab, Some((0, 0.9))),
            Some(Target::Into(Some(prod)))
        );
        assert_eq!(drop_target(&p, &rows, lab, None), Some(Target::Into(None)));
        assert_eq!(
            drop_target(&p, &rows, pg, Some((2, 0.5))),
            None,
            "onto itself"
        );
        assert_eq!(drop_target(&p, &rows, pg, Some((99, 0.5))), None);
    }

    #[test]
    fn drop_targets_for_folders_never_inside_themselves() {
        let mut p = tree();
        let other = folder("other", None);
        p.folders.push(other);
        let rows = build_rows(&p, &HashSet::new(), None);
        // other/, prod/, db/, pg, web, lab
        let names_ = names(&rows);
        assert_eq!(names_[0], "other/");
        let (other, prod, db) = (rows[0].id(), rows[1].id(), rows[2].id());
        // prod onto its own subfolder or itself: not allowed.
        assert_eq!(drop_target(&p, &rows, prod, Some((2, 0.5))), None);
        assert_eq!(drop_target(&p, &rows, prod, Some((2, 0.1))), None);
        assert_eq!(drop_target(&p, &rows, prod, Some((1, 0.5))), None);
        // Onto connection rows: not allowed (folders come first).
        assert_eq!(drop_target(&p, &rows, db, Some((5, 0.5))), None);
        // Edges of a collapsed folder: before / after; middle: into.
        assert_eq!(
            drop_target(&p, &rows, db, Some((0, 0.1))),
            Some(Target::Before(other))
        );
        assert_eq!(
            drop_target(&p, &rows, db, Some((0, 0.5))),
            Some(Target::Into(Some(other)))
        );
        // other has no children, so it shows expanded (nothing below it):
        // the bottom edge is "into" for an expanded folder.
        assert_eq!(
            drop_target(&p, &rows, db, Some((0, 0.9))),
            Some(Target::Into(Some(other)))
        );
        let collapsed = HashSet::from([other]);
        let rows = build_rows(&p, &collapsed, None);
        assert_eq!(
            drop_target(&p, &rows, db, Some((0, 0.9))),
            Some(Target::After(other))
        );
        assert_eq!(drop_target(&p, &rows, db, None), Some(Target::Into(None)));
    }

    #[test]
    fn manual_order_shows_list_order() {
        let mut p = tree();
        let rows = build_rows(&p, &HashSet::new(), None);
        assert_eq!(names(&rows), ["prod/", " db/", "  pg", " web", "lab"]);
        p.sort = SortMode::Manual;
        let a = conn("alpha", "a", "", "");
        p.connections.insert(0, conn("zulu", "z", "", ""));
        p.connections.push(a);
        let rows = build_rows(&p, &HashSet::new(), None);
        assert_eq!(
            names(&rows),
            ["prod/", " db/", "  pg", " web", "zulu", "lab", "alpha"]
        );
    }

    #[test]
    fn move_choices_leave_out_the_folder_and_its_subfolders() {
        let p = tree();
        let (db, prod) = (p.folders[0].id, p.folders[1].id);
        let all: Vec<Uuid> = move_choices(&p, p.connections[0].id)
            .iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(all, vec![prod, db]);
        assert!(move_choices(&p, prod).is_empty());
        let for_db: Vec<Uuid> = move_choices(&p, db).iter().map(|c| c.0).collect();
        assert_eq!(for_db, vec![prod]);
    }

    #[test]
    fn order_texts_exist_in_locales() {
        for key in [
            "sidebar.moved",
            "sidebar.moved_manual",
            "sidebar.undo",
            "sidebar.deleted",
            "sidebar.move_to_folder",
            "action.sidebar_move_up",
        ] {
            for locale in crate::i18n::codes() {
                assert_ne!(t!(key, locale = locale), key, "{key} missing in {locale}");
            }
        }
    }
}
