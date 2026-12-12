//! Main window root: title bar, load-error banners, connection sidebar on
//! the left, tabs on the right. Window-wide shortcuts are handled here so
//! they work wherever focus is (sidebar, search box, terminal).

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyView, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Render, Styled, Subscription, Window, canvas, div, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{
    ActiveTheme as _, IconName, Sizable as _, StyledExt as _, TitleBar, WindowExt,
};
use rust_i18n::t;
use uuid::Uuid;

use super::panes::{Axis, Direction};
use super::sidebar::{SidebarEvent, SidebarView, display_name};
use super::tabs::TabsView;
use crate::keymap::cmd;
use crate::model::{Config, Profile};
use crate::ssh::ConnectOptions;
use crate::store::{self, LoadResult};
use crate::term::view::{Target, TerminalView};

/// Why a file is shown in a banner.
#[derive(Debug, Clone, PartialEq)]
pub enum Issue {
    /// The file was invalid and moved to `backup`; defaults are in use and
    /// saving is allowed again (it writes a fresh file).
    Moved {
        file: PathBuf,
        backup: PathBuf,
        error: String,
    },
    /// The file could not be read or not be moved away. Defaults are shown
    /// and nothing is saved over the file until it is fixed.
    ReadOnly { file: PathBuf, error: String },
}

impl Issue {
    fn of<T>(r: &LoadResult<T>, file: &Path) -> Option<Issue> {
        match r {
            LoadResult::Ok(_) | LoadResult::Missing(_) => None,
            LoadResult::Corrupt { backup, error, .. } => Some(Issue::Moved {
                file: file.to_path_buf(),
                backup: backup.clone(),
                error: error.clone(),
            }),
            LoadResult::QuarantineFailed { error, .. } | LoadResult::Unreadable { error, .. } => {
                Some(Issue::ReadOnly {
                    file: file.to_path_buf(),
                    error: error.clone(),
                })
            }
        }
    }

    fn blocks_saving(&self) -> bool {
        matches!(self, Issue::ReadOnly { .. })
    }

    /// Banner text.
    pub fn message(&self) -> String {
        match self {
            Issue::Moved {
                file,
                backup,
                error,
            } => t!(
                "app.banner.moved",
                file = file.display(),
                // Same folder as the file, the name is enough.
                backup = backup.file_name().unwrap_or_default().display(),
                error = first_line(error)
            )
            .to_string(),
            Issue::ReadOnly { file, error } => t!(
                "app.banner.read_only",
                file = file.display(),
                error = first_line(error)
            )
            .to_string(),
        }
    }
}

/// TOML errors span several lines (source excerpt); a banner shows the first.
fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

fn read_only_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        t!("app.read_only_error").to_string(),
    )
}

/// Config and the active profile as loaded from disk, plus why a file is
/// not usable. All saving goes through here so a file that could not be
/// read is never overwritten with defaults.
pub struct Workspace {
    pub dir: PathBuf,
    pub config: Config,
    config_issue: Option<Issue>,
    pub profile_name: String,
    pub profile: Profile,
    profile_issue: Option<Issue>,
}

impl Workspace {
    /// Takes the already loaded config (main reads it before the window to
    /// pick the language) and loads its active profile.
    pub fn new(dir: PathBuf, config: LoadResult<Config>) -> Self {
        let config_issue = Issue::of(&config, &dir.join("config.toml"));
        let config = config.into_value();
        let mut ws = Self {
            dir,
            profile_name: String::new(),
            config,
            config_issue,
            profile: Profile::default(),
            profile_issue: None,
        };
        let name = ws.config.active_profile.clone();
        ws.load_profile(&name);
        ws
    }

    /// Loads profile `name` (an invalid name, e.g. hand-edited "..\x",
    /// falls back to `default`).
    fn load_profile(&mut self, name: &str) {
        let name = if store::validate_profile_name(name) {
            name
        } else {
            eprintln!("invalid active profile name {name:?}, using \"default\"");
            "default"
        };
        let path = store::profile_path(&self.dir, name);
        let loaded = store::load::<Profile>(&path);
        self.profile_issue = Issue::of(&loaded, &path);
        self.profile = loaded.into_value();
        self.profile_name = name.to_string();
    }

    /// Problems to show as banners, config first.
    pub fn issues(&self) -> impl Iterator<Item = &Issue> {
        self.config_issue.iter().chain(&self.profile_issue)
    }

    /// Hides the banners of files that were moved away (read-only ones stay).
    pub fn dismiss_moved(&mut self) {
        for issue in [&mut self.config_issue, &mut self.profile_issue] {
            if matches!(issue, Some(Issue::Moved { .. })) {
                *issue = None;
            }
        }
    }

    pub fn profile_writable(&self) -> bool {
        !self
            .profile_issue
            .as_ref()
            .is_some_and(Issue::blocks_saving)
    }

    fn config_writable(&self) -> bool {
        !self.config_issue.as_ref().is_some_and(Issue::blocks_saving)
    }

    fn save_profile(&self) -> io::Result<()> {
        if !self.profile_writable() {
            return Err(read_only_error());
        }
        store::save(
            &store::profile_path(&self.dir, &self.profile_name),
            &self.profile,
        )
    }

    /// Applies `f` to the profile and saves it. Refused (nothing changes)
    /// while the profile file is read-only. If the save fails, the change is
    /// rolled back so memory and disk stay in step.
    pub fn edit_profile<R>(&mut self, f: impl FnOnce(&mut Profile) -> R) -> io::Result<R> {
        if !self.profile_writable() {
            return Err(read_only_error());
        }
        let before = self.profile.clone();
        let r = f(&mut self.profile);
        if let Err(e) = self.save_profile() {
            self.profile = before;
            return Err(e);
        }
        Ok(r)
    }

    /// Profiles to offer in the switcher: the files on disk plus the active
    /// one (which has no file until its first save).
    pub fn profile_names(&self) -> Vec<String> {
        let mut names = store::list_profiles(&self.dir);
        if !names.iter().any(|n| n == &self.profile_name) {
            names.push(self.profile_name.clone());
            names.sort();
        }
        names
    }

    /// Saves the current profile, loads `name` and makes it the active one.
    /// If the current profile cannot be saved, nothing switches.
    pub fn switch_profile(&mut self, name: &str) -> io::Result<()> {
        if !store::validate_profile_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                t!("app.invalid_profile_name").to_string(),
            ));
        }
        if name == self.profile_name {
            return Ok(());
        }
        if self.profile_writable() {
            self.save_profile()?;
        }
        self.load_profile(name);
        self.config.active_profile = self.profile_name.clone();
        if self.config_writable() {
            store::save(&self.dir.join("config.toml"), &self.config)?;
        }
        Ok(())
    }

    /// Creates an empty profile and switches to it.
    pub fn create_profile(&mut self, name: &str) -> io::Result<()> {
        if !store::validate_profile_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                t!("app.invalid_profile_name").to_string(),
            ));
        }
        // Save the current profile first: if that fails, no orphan file is
        // left behind and nothing switches.
        if self.profile_writable() {
            self.save_profile()?;
        }
        store::create_profile(&self.dir, name)?;
        self.switch_profile(name)
    }

    /// Reads config and profile again (the "Retry" button of a read-only
    /// banner). Settings that are already applied (language, keys) stay.
    pub fn reload(&mut self) {
        let loaded = store::load::<Config>(&self.dir.join("config.toml"));
        self.config_issue = Issue::of(&loaded, &self.dir.join("config.toml"));
        self.config = loaded.into_value();
        let name = self.config.active_profile.clone();
        self.load_profile(&name);
    }

    /// Everything needed to open connection `id`.
    pub fn target(&self, id: Uuid) -> Option<Target> {
        let conn = self
            .profile
            .connections
            .iter()
            .find(|c| c.id == id)?
            .clone();
        let identity = conn
            .identity
            .and_then(|i| self.profile.identities.iter().find(|x| x.id == i))
            .cloned();
        Some(Target {
            conn,
            identity,
            opts: ConnectOptions::from_settings(&self.config.settings),
        })
    }
}

/// Root view of the main window.
pub struct RiftApp {
    workspace: Entity<Workspace>,
    sidebar: Entity<SidebarView>,
    tabs: Entity<TabsView>,
    /// Set once the first frame was painted (startup log).
    painted: Rc<Cell<bool>>,
    _subs: Vec<Subscription>,
}

impl RiftApp {
    pub fn new(
        dir: PathBuf,
        config: LoadResult<Config>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let workspace = cx.new(|_| Workspace::new(dir, config));
        let sidebar = cx.new(|cx| SidebarView::new(workspace.clone(), window, cx));
        let tabs = cx.new(TabsView::new);
        let subs = vec![
            cx.subscribe_in(&sidebar, window, Self::on_sidebar),
            cx.observe(&workspace, |_, _, cx| cx.notify()),
        ];
        Self {
            workspace,
            sidebar,
            tabs,
            painted: Rc::new(Cell::new(false)),
            _subs: subs,
        }
    }

    /// Element that keyboard focus starts in.
    pub fn initial_focus(&self, cx: &gpui::App) -> gpui::FocusHandle {
        self.sidebar.read(cx).list_focus().clone()
    }

    fn on_sidebar(
        &mut self,
        _: &Entity<SidebarView>,
        ev: &SidebarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            SidebarEvent::Open { ids, split } => {
                let targets: Vec<Target> = {
                    let ws = self.workspace.read(cx);
                    ids.iter().filter_map(|id| ws.target(*id)).collect()
                };
                for target in targets {
                    self.open(target, *split, window, cx);
                }
            }
            SidebarEvent::Edit(_) | SidebarEvent::NewConnection(_) => {
                // TODO(Task 11): open the connection editor.
                self.not_available(window, cx);
            }
            SidebarEvent::ManageProfiles => {
                // TODO(Task 11): open Settings > Profiles.
                self.not_available(window, cx);
            }
        }
    }

    fn not_available(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(t!("app.not_available").to_string(), cx);
    }

    /// Opens a session to `target` in a new tab, or next to the focused
    /// pane with `split` (a new tab if none is open).
    fn open(&mut self, target: Target, split: bool, window: &mut Window, cx: &mut Context<Self>) {
        let title = display_name(&target.conn).to_string();
        let color = target.conn.color;
        let settings = self.workspace.read(cx).config.settings.clone();
        let view = cx.new(|cx| TerminalView::connect(target, &settings, window, cx));
        let focus = view.read(cx).focus_handle().clone();
        let view: AnyView = view.into();
        self.tabs.update(cx, |tabs, cx| {
            let pane = if split && !tabs.is_empty() {
                tabs.split_focused(Axis::Horizontal, Some(view), cx)
            } else {
                Some(tabs.open_tab(title, color, Some(view), cx))
            };
            if let Some(pane) = pane {
                tabs.set_pane_focus(pane, focus);
            }
        });
    }

    /// Target of the terminal in the focused pane, if any.
    fn focused_target(&self, cx: &gpui::App) -> Option<Target> {
        let view = self.tabs.read(cx).focused_view()?.clone();
        let term = view.downcast::<TerminalView>().ok()?;
        term.read(cx).target().cloned()
    }

    /// New tab: the connection selected in the sidebar, otherwise the
    /// search box takes focus to pick one.
    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.sidebar.read(cx).selected_connection();
        match selected.and_then(|id| self.workspace.read(cx).target(id)) {
            Some(target) => self.open(target, false, window, cx),
            None => self.focus_search(window, cx),
        }
    }

    fn duplicate_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.focused_target(cx) {
            self.open(target, false, window, cx);
        }
    }

    /// Splits the focused pane; a terminal pane gets a new session to the
    /// same host, like Windows Terminal duplicating the profile.
    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.focused_target(cx) else {
            self.tabs.update(cx, |tabs, cx| {
                tabs.split_focused(axis, None, cx);
            });
            return;
        };
        let settings = self.workspace.read(cx).config.settings.clone();
        let view = cx.new(|cx| TerminalView::connect(target, &settings, window, cx));
        let focus = view.read(cx).focus_handle().clone();
        self.tabs.update(cx, |tabs, cx| {
            if let Some(pane) = tabs.split_focused(axis, Some(view.into()), cx) {
                tabs.set_pane_focus(pane, focus);
            }
        });
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.focus_search(window, cx));
    }

    fn render_banners(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let ws = self.workspace.read(cx);
        let issues: Vec<(String, bool)> = ws
            .issues()
            .map(|i| (i.message(), i.blocks_saving()))
            .collect();
        if issues.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (bg, fg) = (theme.warning.opacity(0.15), theme.foreground);
        let any_read_only = issues.iter().any(|(_, ro)| *ro);
        Some(
            div()
                .id("banners")
                .flex_none()
                .h_flex()
                .items_start()
                .gap_2()
                .mx_2()
                .mb_1()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(bg)
                .text_color(fg)
                .text_sm()
                .child(
                    gpui_component::Icon::new(IconName::TriangleAlert)
                        .flex_none()
                        .mt(px(2.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap_1()
                        .children(issues.into_iter().map(|(m, _)| div().child(m))),
                )
                .child(if any_read_only {
                    Button::new("banner-retry")
                        .small()
                        .label(t!("app.banner.retry").to_string())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.workspace.update(cx, |ws, cx| {
                                ws.reload();
                                cx.notify();
                            });
                        }))
                } else {
                    Button::new("banner-dismiss")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip(t!("app.banner.dismiss").to_string())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.workspace.update(cx, |ws, cx| {
                                ws.dismiss_moved();
                                cx.notify();
                            });
                        }))
                }),
        )
    }
}

/// Logs the time from process start to the first painted frame.
fn log_first_frame() {
    let age = crate::platform::process_age().unwrap_or(Duration::ZERO);
    eprintln!("first frame after {} ms", age.as_millis());
}

impl Render for RiftApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let painted = self.painted.clone();
        let tabs = self.tabs.clone();
        // No background on the root so the Mica material shows through.
        div()
            .v_flex()
            .size_full()
            .key_context("Rift")
            .on_action(cx.listener(|this, _: &cmd::NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(
                cx.listener(|this, _: &cmd::DuplicateTab, window, cx| {
                    this.duplicate_tab(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &cmd::FocusSearch, window, cx| this.focus_search(window, cx)),
            )
            .on_action(cx.listener(|this, _: &cmd::NewConnection, window, cx| {
                // TODO(Task 11): open the connection editor.
                this.not_available(window, cx)
            }))
            .on_action(cx.listener(|this, _: &cmd::OpenSettings, window, cx| {
                // TODO(Task 11): open the settings page.
                this.not_available(window, cx)
            }))
            .on_action(cx.listener(|this, _: &cmd::SplitRight, window, cx| {
                this.split(Axis::Horizontal, window, cx)
            }))
            .on_action(cx.listener(|this, _: &cmd::SplitDown, window, cx| {
                this.split(Axis::Vertical, window, cx)
            }))
            .on_action(
                cx.listener(|_, _: &cmd::ToggleFullscreen, window, _| window.toggle_fullscreen()),
            )
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::CloseTab| {
                t.close_active_tab(cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::ClosePane| {
                t.close_focused_pane(cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::NextTab| t.cycle(1, cx)))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::PrevTab| t.cycle(-1, cx)))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab1| {
                t.activate(0, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab2| {
                t.activate(1, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab3| {
                t.activate(2, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab4| {
                t.activate(3, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab5| {
                t.activate(4, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab6| {
                t.activate(5, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab7| {
                t.activate(6, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab8| {
                t.activate(7, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::GotoTab9| {
                t.activate(8, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::FocusLeft| {
                t.focus_dir(Direction::Left, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::FocusRight| {
                t.focus_dir(Direction::Right, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::FocusUp| {
                t.focus_dir(Direction::Up, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::FocusDown| {
                t.focus_dir(Direction::Down, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::ResizePaneLeft| {
                t.resize(Direction::Left, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::ResizePaneRight| {
                t.resize(Direction::Right, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::ResizePaneUp| {
                t.resize(Direction::Up, cx)
            }))
            .on_action(tab_action(&tabs, |t, cx, _: &cmd::ResizePaneDown| {
                t.resize(Direction::Down, cx)
            }))
            .child(TitleBar::new())
            .children(self.render_banners(cx))
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar.clone())
                    .child(div().flex_1().min_w_0().h_full().child(self.tabs.clone())),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, _, _| {
                        if !painted.replace(true) {
                            log_first_frame();
                        }
                    },
                )
                .absolute()
                .size_0(),
            )
    }
}

/// Action listener that forwards to the tabs view.
fn tab_action<A: gpui::Action>(
    tabs: &Entity<TabsView>,
    f: impl Fn(&mut TabsView, &mut Context<TabsView>, &A) + 'static,
) -> impl Fn(&A, &mut Window, &mut gpui::App) + 'static {
    let tabs = tabs.downgrade();
    move |action, _, cx| {
        tabs.update(cx, |t, cx| f(t, cx, action)).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Connection;

    fn conn(name: &str) -> Connection {
        Connection {
            name: name.into(),
            host: "h".into(),
            ..Default::default()
        }
    }

    fn workspace(dir: &Path) -> Workspace {
        Workspace::new(dir.to_path_buf(), store::load(&dir.join("config.toml")))
    }

    #[test]
    fn fresh_dir_is_writable_default_profile() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        assert_eq!(ws.profile_name, "default");
        assert_eq!(ws.issues().count(), 0);
        ws.edit_profile(|p| p.connections.push(conn("a"))).unwrap();
        let saved = store::load::<Profile>(&store::profile_path(d.path(), "default"));
        assert_eq!(saved.value().connections.len(), 1);
    }

    #[test]
    fn failed_save_rolls_back_the_edit() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        ws.edit_profile(|p| p.connections.push(conn("a"))).unwrap();
        // Make the next save fail: a folder where the file must go.
        let path = store::profile_path(d.path(), "default");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(ws.profile_writable());
        assert!(ws.edit_profile(|p| p.connections.clear()).is_err());
        assert_eq!(ws.profile.connections.len(), 1);
    }

    #[test]
    fn create_profile_leaves_no_orphan_when_current_save_fails() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        std::fs::create_dir_all(store::profile_path(d.path(), "default")).unwrap();
        assert!(ws.create_profile("work").is_err());
        assert_eq!(ws.profile_name, "default");
        assert!(!store::profile_path(d.path(), "work").exists());
    }

    #[test]
    fn unreadable_profile_is_never_saved() {
        let d = tempfile::tempdir().unwrap();
        // A folder at the profile path: reading fails with an IO error.
        let path = store::profile_path(d.path(), "default");
        std::fs::create_dir_all(&path).unwrap();
        let mut ws = workspace(d.path());
        assert!(!ws.profile_writable());
        assert!(matches!(ws.issues().next(), Some(Issue::ReadOnly { .. })));
        assert!(ws.edit_profile(|p| p.connections.push(conn("a"))).is_err());
        assert!(ws.profile.connections.is_empty());
        // Switching away does not try to save the unreadable one.
        ws.switch_profile("other").unwrap();
        assert_eq!(ws.profile_name, "other");
        assert!(path.is_dir());
        // Read-only banners cannot be dismissed.
        ws.switch_profile("default").unwrap();
        ws.dismiss_moved();
        assert_eq!(ws.issues().count(), 1);
    }

    #[test]
    fn corrupt_profile_is_moved_and_writable() {
        let d = tempfile::tempdir().unwrap();
        let path = store::profile_path(d.path(), "default");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[[connections]\nname=").unwrap();
        let mut ws = workspace(d.path());
        assert!(matches!(ws.issues().next(), Some(Issue::Moved { .. })));
        assert!(ws.profile_writable());
        ws.dismiss_moved();
        assert_eq!(ws.issues().count(), 0);
    }

    #[test]
    fn unreadable_config_is_never_saved() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("config.toml");
        std::fs::create_dir_all(&cfg).unwrap();
        let mut ws = workspace(d.path());
        assert!(matches!(ws.issues().next(), Some(Issue::ReadOnly { .. })));
        // Profiles still work; the active profile is just not remembered.
        ws.switch_profile("work").unwrap();
        assert_eq!(ws.profile_name, "work");
        assert!(cfg.is_dir());
    }

    #[test]
    fn switch_saves_current_and_loads_other() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        ws.edit_profile(|p| p.connections.push(conn("home-box")))
            .unwrap();
        ws.create_profile("work").unwrap();
        assert_eq!(ws.profile_name, "work");
        assert!(ws.profile.connections.is_empty());
        let cfg = store::load::<Config>(&d.path().join("config.toml")).into_value();
        assert_eq!(cfg.active_profile, "work");
        assert_eq!(ws.profile_names(), ["default", "work"]);
        ws.switch_profile("default").unwrap();
        assert_eq!(ws.profile.connections[0].name, "home-box");
        assert!(ws.switch_profile("..\\evil").is_err());
        assert_eq!(ws.profile_name, "default");
    }

    #[test]
    fn invalid_active_profile_falls_back_to_default() {
        let d = tempfile::tempdir().unwrap();
        let cfg = Config {
            active_profile: "..\\..\\x".into(),
            ..Default::default()
        };
        store::save(&d.path().join("config.toml"), &cfg).unwrap();
        let ws = workspace(d.path());
        assert_eq!(ws.profile_name, "default");
    }

    #[test]
    fn target_resolves_identity() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        let ident = crate::model::Identity::default();
        let mut c = conn("x");
        c.identity = Some(ident.id);
        let id = c.id;
        ws.edit_profile(|p| {
            p.identities.push(ident.clone());
            p.connections.push(c);
        })
        .unwrap();
        let t = ws.target(id).unwrap();
        assert_eq!(t.identity.unwrap().id, ident.id);
        assert!(ws.target(Uuid::new_v4()).is_none());
    }
}
