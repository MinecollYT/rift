//! The root view of a Rift window ([`RiftApp`]) and the data all windows share
//! ([`Workspace`]).
//!
//! `RiftApp` draws the title bar, banners for files that could not be loaded,
//! the sidebar on the left and the tabs with the status bar on the right. It
//! owns no sessions itself. It connects the parts: the sidebar asks for a
//! connection to be opened, `RiftApp` builds the matching view and puts it into
//! a pane. Shortcuts for the whole window are handled here too, so they work
//! wherever the focus is (sidebar, search box, terminal).
//!
//! `Workspace` is config.toml plus the active profile in memory. Every change
//! goes through it, because it knows whether a file may be written at all, see
//! [`Issue`].
//!
//! Submodules: `local_tabs` opens local shells, `palette_entries` fills the
//! command palette, `tour` drives the app for screenshots (development only).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyView, App, AppContext as _, ClickEvent, Context, Div, Entity,
    FocusHandle, Focusable as _, ImageSource, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement, Render, RenderImage, Styled, StyledImage as _, Subscription, Task, WeakEntity,
    Window, canvas, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::Input;
use gpui_component::notification::Notification;
use gpui_component::{
    ActiveTheme as _, IconName, Sizable as _, StyledExt as _, TitleBar, WindowExt,
};
use rust_i18n::t;
use uuid::Uuid;

use super::background;
use super::connection_editor::ConnectionEditor;
use super::dialogs;
use super::files::FilePanelView;
use super::icons;
use super::macros::{self as macros_ui, RunItem};
use super::panes::{Axis, Direction};
use super::quick_connect::{self, QuickConnectEvent, QuickConnectView, SavedMatch};
use super::settings::{self, SettingsEvent, SettingsPage, SettingsView};
use super::sidebar::{SidebarEvent, SidebarView, display_name, duplicate_of};
use super::tabs::{PaneContent, PaneKind, PaneMeta, Place, TabsEvent, TabsView};
use super::tools::{OpenTools, OpenToolsBelow, OpenToolsRight, ToolsView};
use super::welcome::{Finished, WelcomeOutcome, WelcomeView};
use super::widgets::{CustomizeWidgets, WidgetArea, WidgetHub};
use crate::keymap::cmd;
use crate::macros::{self, Scope};
use crate::model::{
    Auth, Backdrop, Config, Connection, Identity, KeySource, Macro, PlainFtpWarning, Profile,
    Settings,
};
use crate::ssh::ConnectOptions;
use crate::store::{self, LoadResult};
use crate::term::view::{EditConnection, SaveQuickConnection, Target, TerminalView};
use crate::widgets::config::WidgetPlace;
use crate::{i18n, platform, update};

mod local_tabs;
mod palette_entries;
#[cfg(feature = "audit-tour")]
mod tour;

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
    /// The banner for the result of loading `file`, if it needs one.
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

    /// Whether the file must not be written, because it still holds data that
    /// Rift could not read.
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

/// Toast for something the welcome page could not save.
fn welcome_error(e: String, window: &mut Window, cx: &mut App) {
    window.push_notification(t!("app.welcome_save_failed", error = e).to_string(), cx);
}

/// The error for every refused write to a file with [`Issue::ReadOnly`].
fn read_only_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        t!("app.read_only_error").to_string(),
    )
}

/// The error for a profile name that cannot be a file name.
fn invalid_name_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        t!("app.invalid_profile_name").to_string(),
    )
}

/// Runs `f` for every item even if one fails; the last error is returned.
fn try_all<T>(
    items: impl IntoIterator<Item = T>,
    mut f: impl FnMut(T) -> anyhow::Result<()>,
) -> Result<(), String> {
    let mut result = Ok(());
    for item in items {
        if let Err(e) = f(item) {
            result = Err(format!("{e:#}"));
        }
    }
    result
}

/// Stores `conn` in the profile: replaces the connection with the same id,
/// or inserts it after `after` (appends if that is not found).
pub fn upsert_connection(p: &mut Profile, conn: Connection, after: Option<Uuid>) {
    if let Some(c) = p.connections.iter_mut().find(|c| c.id == conn.id) {
        *c = conn;
        return;
    }
    match after.and_then(|a| p.connections.iter().position(|c| c.id == a)) {
        Some(ix) => p.connections.insert(ix + 1, conn),
        None => p.connections.push(conn),
    }
}

/// Whether two identities use the same key: the same key file, or the same
/// public key.
fn same_key(a: &Identity, b: &Identity) -> bool {
    let file = |i: &Identity| match &i.login.auth {
        Auth::Key {
            source: KeySource::File { path },
            ..
        } => Some(path.clone()),
        _ => None,
    };
    let same_file = file(a).is_some() && file(a) == file(b);
    let same_public = match (&a.login.public_key, &b.login.public_key) {
        (Some(x), Some(y)) => x.trim() == y.trim(),
        _ => false,
    };
    same_file || same_public
}

/// Appends the identities whose key is not in `existing` yet (also skips
/// duplicates within `new`). Returns how many were added.
pub fn merge_identities(existing: &mut Vec<Identity>, new: Vec<Identity>) -> usize {
    let mut added = 0;
    for ident in new {
        if !existing.iter().any(|e| same_key(e, &ident)) {
            existing.push(ident);
            added += 1;
        }
    }
    added
}

/// Config and the active profile as loaded from disk, plus why a file is
/// not usable. All saving goes through here so a file that could not be
/// read is never overwritten with defaults.
pub struct Workspace {
    /// The config folder: config.toml and the profiles.
    pub dir: PathBuf,
    pub config: Config,
    /// Set while config.toml has a problem to show.
    config_issue: Option<Issue>,
    /// Name of the active profile (its file name without extension).
    pub profile_name: String,
    pub profile: Profile,
    /// Set while the active profile's file has a problem to show.
    profile_issue: Option<Issue>,
    /// Update install, shared by the update banner and Settings > Updates
    /// so only one install runs at a time.
    pub install: Option<Install>,
    /// Writes config.toml off the UI thread, see [`Self::edit_settings`].
    config_writer: Arc<ConfigWriter>,
}

/// config.toml text waiting to be written off the UI thread. Only the newest
/// text is kept; writes run one at a time, so the file ends up with the
/// last queued settings whichever thread gets there first.
#[derive(Default)]
struct ConfigWriter {
    /// File and text that still have to be written.
    pending: Mutex<Option<(PathBuf, String)>>,
    /// Held during a write, so that two writes never run at the same time.
    writing: Mutex<()>,
}

impl ConfigWriter {
    /// Replaces whatever was waiting; the new text contains it anyway.
    fn queue(&self, path: PathBuf, text: String) {
        *lock(&self.pending) = Some((path, text));
    }

    /// Takes the waiting text out, so nobody writes it any more.
    fn take(&self) -> Option<(PathBuf, String)> {
        lock(&self.pending).take()
    }

    /// Waits for a running write and keeps others out until the guard drops.
    fn lock_writes(&self) -> MutexGuard<'_, ()> {
        lock(&self.writing)
    }

    /// Writes the queued text, if any is left.
    fn flush(&self) -> io::Result<()> {
        // The lock comes before taking the text. The other way round, a newer
        // text could be written first and then be replaced by this older one.
        let _order = self.lock_writes();
        match self.take() {
            Some((path, text)) => store::save_text(&path, &text),
            None => Ok(()),
        }
    }
}

/// A poisoned lock only means a write panicked; the data is still usable.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A queued config.toml write ([`Workspace::edit_settings`]). `run` does the
/// disk I/O; it is `Send` for a background thread.
#[must_use = "run the write, or the change is only saved later"]
pub struct ConfigWrite(Arc<ConfigWriter>);

impl ConfigWrite {
    /// Writes the newest queued config.toml (Ok if a later write already did).
    pub fn run(self) -> io::Result<()> {
        self.0.flush()
    }
}

/// State of an update install (see [`request_install`]).
#[derive(Clone)]
pub enum Install {
    /// Downloading and verifying; Rift exits once the installer runs.
    Running,
    /// The reason, shown next to the install button.
    Failed(String),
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
            install: None,
            config_writer: Arc::default(),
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
        // Unlocked keys belong to the identities of the old profile. Not in
        // tests: the cache is process-wide and workspace tests would race
        // the ssh key cache tests running in parallel.
        #[cfg(not(test))]
        crate::ssh::key_cache::clear();
        self.finish_migration();
    }

    /// A converted version 1 profile split identities per user: copy their
    /// secrets and save at once, so the copies keep their new ids.
    fn finish_migration(&mut self) {
        let copies = std::mem::take(&mut self.profile.migrated_secrets);
        if copies.is_empty() {
            return;
        }
        for (from, to) in copies {
            if let Err(e) = crate::secrets::copy(from, to) {
                eprintln!("could not copy secrets of a converted identity: {e:#}");
            }
        }
        if self.profile_writable()
            && let Err(e) = self.save_profile()
        {
            eprintln!("could not save the converted profile: {e}");
        }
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

    /// Whether an install that the user started is running.
    fn installing(&self) -> bool {
        matches!(self.install, Some(Install::Running))
    }

    /// Notes that an install starts. False if one is already running, then no
    /// second one may be started.
    fn begin_install(&mut self) -> bool {
        if self.installing() {
            return false;
        }
        self.install = Some(Install::Running);
        true
    }

    /// The download after the automatic check failed. It runs independently of
    /// an install the user has started meanwhile; that one keeps its state and
    /// reports its own result.
    fn auto_update_failed(&mut self, reason: String) {
        if !self.installing() {
            self.install = Some(Install::Failed(reason));
        }
    }

    /// Whether changes to the profile can be saved at the moment.
    pub fn profile_writable(&self) -> bool {
        !self
            .profile_issue
            .as_ref()
            .is_some_and(Issue::blocks_saving)
    }

    /// Whether changes to config.toml can be saved at the moment.
    pub fn config_writable(&self) -> bool {
        !self.config_issue.as_ref().is_some_and(Issue::blocks_saving)
    }

    /// Writes config.toml now. Refused while it is read-only. A queued
    /// background write ([`Self::edit_settings`]) is dropped: this one is newer.
    pub fn save_config(&self) -> io::Result<()> {
        if !self.config_writable() {
            return Err(read_only_error());
        }
        let _order = self.config_writer.lock_writes();
        self.config_writer.take();
        store::save(&self.config_path(), &self.config)
    }

    /// Path of config.toml.
    fn config_path(&self) -> PathBuf {
        self.dir.join("config.toml")
    }

    /// Applies `f` to the settings and queues config.toml for writing; run
    /// the returned [`ConfigWrite`] off the UI thread (a synced write takes
    /// milliseconds, more on a slow or synced folder). `None` if nothing
    /// changed. The change stays in memory even if saving fails (the
    /// settings page shows the error), like a setting that is not persisted.
    pub fn edit_settings(
        &mut self,
        f: impl FnOnce(&mut Settings),
    ) -> Option<io::Result<ConfigWrite>> {
        let before = self.config.settings.clone();
        f(&mut self.config.settings);
        (self.config.settings != before).then(|| self.queue_config())
    }

    /// Queues the current config for [`ConfigWrite::run`]. The text is made
    /// here on the UI thread, only the disk access is left for later.
    fn queue_config(&self) -> io::Result<ConfigWrite> {
        if !self.config_writable() {
            return Err(read_only_error());
        }
        let text = store::to_text(&self.config)?;
        self.config_writer.queue(self.config_path(), text);
        Ok(ConfigWrite(self.config_writer.clone()))
    }

    /// Writes whatever config.toml is still queued (quit, before the folder
    /// is copied elsewhere).
    pub fn pending_config_write(&self) -> ConfigWrite {
        ConfigWrite(self.config_writer.clone())
    }

    /// Renames profile `from`. Renaming the active one saves it first (so
    /// it has a file) and makes `to` the active profile; that needs a
    /// writable config.toml (it names the active profile). If saving
    /// config.toml fails, the rename is undone on disk and in memory.
    pub fn rename_profile(&mut self, from: &str, to: &str) -> io::Result<()> {
        let active = from == self.profile_name;
        if !active {
            self.refuse_active_name(to)?;
            return store::rename_profile(&self.dir, from, to);
        }
        if !self.config_writable() {
            return Err(read_only_error());
        }
        self.save_profile()?;
        store::rename_profile(&self.dir, from, to)?;
        self.profile_name = to.to_string();
        self.config.active_profile = to.to_string();
        if let Err(e) = self.save_config() {
            // If the undo fails too, memory keeps following the file (`to`).
            match store::rename_profile(&self.dir, to, from) {
                Ok(()) => {
                    self.profile_name = from.to_string();
                    self.config.active_profile = from.to_string();
                }
                Err(undo) => {
                    eprintln!("could not undo profile rename {to:?} -> {from:?}: {undo}")
                }
            }
            return Err(e);
        }
        Ok(())
    }

    /// The active profile may have no file (first run, or its file was
    /// corrupt and moved away), so the file system does not stop another
    /// profile from taking its name. The in-memory profile would then be
    /// saved over the moved data.
    fn refuse_active_name(&self, to: &str) -> io::Result<()> {
        if store::same_name(to, &self.profile_name) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("profile exists: {to}"),
            ));
        }
        Ok(())
    }

    /// Copies profile `from` to a new profile `to` (the active one is saved
    /// first, so the copy is current). The copy gets new ids and its own
    /// copies of the saved passwords and keys, so the two never share a
    /// secret.
    pub fn duplicate_profile(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.refuse_active_name(to)?;
        if from == self.profile_name {
            self.save_profile()?;
        }
        let owners = store::duplicate_profile(&self.dir, from, to)?;
        try_all(owners, |(old, new)| crate::secrets::copy(old, new)).map_err(io::Error::other)
    }

    /// Deletes a profile file and the secrets of its connections and
    /// identities (unless another profile uses the same ids); the active
    /// one is refused.
    pub fn delete_profile(&mut self, name: &str) -> io::Result<()> {
        let owners = store::exclusive_secret_owners(&self.dir, name, &self.profile);
        store::delete_profile(&self.dir, name, &self.profile_name)?;
        try_all(owners, crate::secrets::delete_all).map_err(io::Error::other)
    }

    /// Profile `name` as an export starts from: the active one from memory
    /// (what the user sees), any other from its file.
    pub fn export_source(&self, name: &str) -> io::Result<Profile> {
        if name == self.profile_name {
            Ok(self.profile.clone())
        } else {
            store::read_profile(&self.dir, name)
        }
    }

    /// Creates profile `name` from a prepared import (never over an
    /// existing file) and stores the secrets that came with it. Does not
    /// switch to it. `Ok(Some(error))`: the profile was created, but a
    /// secret could not be stored (every one is tried, the last error is
    /// returned).
    pub fn import_profile(
        &mut self,
        name: &str,
        profile: &Profile,
        secrets: &[crate::share::SharedSecret],
    ) -> io::Result<Option<String>> {
        self.refuse_active_name(name)?;
        store::create_profile_with(&self.dir, name, profile)?;
        let stored = try_all(secrets, |s| crate::secrets::put(s.owner, s.kind, &s.value));
        Ok(stored.err())
    }

    /// Writes the active profile now. Refused while it is read-only.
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

    /// Replaces the profile's global macros and saves (Settings > Macros).
    pub fn set_global_macros(&mut self, list: Vec<Macro>) -> io::Result<()> {
        if self.profile.macros == list {
            return Ok(());
        }
        self.edit_profile(|p| p.macros = list)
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

    /// Saves the current profile, loads `name` and makes it the active one. If
    /// the current profile cannot be saved, nothing switches. If only
    /// config.toml cannot be saved, the switch stays and the error is returned.
    pub fn switch_profile(&mut self, name: &str) -> io::Result<()> {
        if !store::validate_profile_name(name) {
            return Err(invalid_name_error());
        }
        if name == self.profile_name {
            return Ok(());
        }
        // A read-only profile has nothing to save: no edit was accepted.
        if self.profile_writable() {
            self.save_profile()?;
        }
        self.load_profile(name);
        self.config.active_profile = self.profile_name.clone();
        // Written now and not queued. This also drops a settings change that
        // still waits in the queue with the old profile name in its text.
        if self.config_writable() {
            self.save_config()?;
        }
        Ok(())
    }

    /// Creates an empty profile and switches to it.
    pub fn create_profile(&mut self, name: &str) -> io::Result<()> {
        if !store::validate_profile_name(name) {
            return Err(invalid_name_error());
        }
        // Save the current profile first: if that fails, no orphan file is
        // left behind and nothing switches.
        if self.profile_writable() {
            self.save_profile()?;
        }
        store::create_profile(&self.dir, name)?;
        self.switch_profile(name)
    }

    /// The config folder was moved to `dir` (copied, verified, registry
    /// written). Saves the in-memory state there once more: an edit made
    /// while the copy ran may have gone to the old folder after its file was
    /// copied. Memory is always current, every edit saves from it.
    pub fn moved_to(&mut self, dir: PathBuf) -> io::Result<()> {
        self.dir = dir;
        if self.config_writable() && self.config_path().exists() {
            self.save_config()?;
        }
        if self.profile_writable() && store::profile_path(&self.dir, &self.profile_name).exists() {
            self.save_profile()?;
        }
        Ok(())
    }

    /// Whether moving the config folder to `dir` would bring in a config.toml
    /// that is not ours (reinstall, second PC on a synced folder): the target
    /// has one and the current folder has none. Checked before the move.
    pub fn target_has_foreign_config(&self, dir: &Path) -> bool {
        dir.join("config.toml").exists() && !self.config_path().exists()
    }

    /// Saves what the welcome page collected. The config folder is always
    /// reloaded after a move (`moved` is `Some(Ok(dir))`), so data already in
    /// `dir` is never overwritten by in-memory defaults. If the target held
    /// a config.toml of its own (`foreign_config`, see
    /// [`Self::target_has_foreign_config`]) that config is kept and the
    /// welcome settings are dropped; the chosen keys are added either way.
    /// Returns the errors, and whether existing settings were kept.
    pub fn apply_welcome(
        &mut self,
        moved: Option<io::Result<PathBuf>>,
        foreign_config: bool,
        settings: Settings,
        identities: Vec<Identity>,
    ) -> (Vec<String>, bool) {
        let mut errors = Vec::new();
        let mut existing = false;
        match moved {
            Some(Ok(dir)) => {
                existing = foreign_config;
                self.dir = dir;
                // Never save the in-memory defaults over data in the new folder.
                self.reload();
            }
            Some(Err(e)) => errors.push(e.to_string()),
            None => {}
        }
        if !existing {
            self.config.settings = settings;
            if let Err(e) = self.save_config() {
                errors.push(e.to_string());
            }
        }
        if !identities.is_empty()
            && let Err(e) = self.edit_profile(|p| merge_identities(&mut p.identities, identities))
        {
            errors.push(e.to_string());
        }
        (errors, existing)
    }

    /// Reads config and profile again (the "Retry" button of a read-only
    /// banner). Settings that are already applied (language, keys) stay.
    pub fn reload(&mut self) {
        let path = self.config_path();
        let loaded = store::load::<Config>(&path);
        self.config_issue = Issue::of(&loaded, &path);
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
        // FTP and RDP never use an identity without a password (see resolve_ftp).
        let login = if conn.protocol.password_only() {
            crate::credentials::resolve_ftp(&conn, &self.profile.identities)
        } else {
            crate::credentials::resolve(&conn, &self.profile.identities)
        };
        let jumps = crate::model::jump_chain(&conn, &self.profile.connections)
            .map(|chain| {
                chain
                    .into_iter()
                    .map(|c| crate::ssh::Hop {
                        conn: c.clone(),
                        login: crate::credentials::resolve(c, &self.profile.identities),
                    })
                    .collect()
            })
            .map_err(|e| crate::ssh::error::jump_error(&e));
        Some(Target {
            conn,
            login,
            opts: ConnectOptions::from_settings(&self.config.settings),
            jumps,
            quick: false,
        })
    }

    /// An unsaved connection to `spec` (quick connect, link): defaults
    /// from the settings, agent keys first, then the password is asked.
    /// Nothing is saved: the fresh id owns no secrets.
    pub fn quick_target(&self, spec: &crate::link::HostSpec) -> Target {
        let s = &self.config.settings;
        let conn = Connection {
            host: spec.host.clone(),
            port: spec.port_or(s),
            protocol: if spec.sftp {
                crate::model::Protocol::Sftp
            } else {
                crate::model::Protocol::Ssh
            },
            credentials: crate::model::Credentials::Own(crate::model::Login {
                username: spec.user_or(s),
                auth: Auth::Agent,
                public_key: None,
            }),
            keepalive_secs: s.default_keepalive_secs,
            ..Connection::default()
        };
        Target {
            login: crate::credentials::resolve(&conn, &[]),
            conn,
            opts: ConnectOptions::from_settings(s),
            jumps: Ok(Vec::new()),
            quick: true,
        }
    }

    /// Puts `entry` first in the quick connect history (in config.toml).
    /// `None` if nothing changed; run the write like [`Self::edit_settings`].
    pub fn push_quick_history(&mut self, entry: String) -> Option<io::Result<ConfigWrite>> {
        let before = self.config.quick_connect_history.clone();
        crate::link::push_history(
            &mut self.config.quick_connect_history,
            entry,
            QUICK_HISTORY_LEN,
        );
        (self.config.quick_connect_history != before).then(|| self.queue_config())
    }

    /// Empties the quick connect history.
    pub fn clear_quick_history(&mut self) -> Option<io::Result<ConfigWrite>> {
        if self.config.quick_connect_history.is_empty() {
            return None;
        }
        self.config.quick_connect_history.clear();
        Some(self.queue_config())
    }
}

/// Entries kept in the quick connect history.
pub const QUICK_HISTORY_LEN: usize = 10;

/// Runs a queued config.toml write off the UI thread. A failure is only logged;
/// the value stays in memory until Rift quits.
fn write_config_later(write: Option<io::Result<ConfigWrite>>, cx: &App) {
    if let Some(Ok(write)) = write {
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = write.run() {
                    eprintln!("could not save config.toml: {e}");
                }
            })
            .detach();
    }
}

/// Live SSH, SFTP and RDP sessions (connecting or connected) and running
/// local shells in all tabs: what the close confirmation counts.
pub(super) fn open_sessions(tabs: &Entity<TabsView>, cx: &App) -> usize {
    tabs.read(cx)
        .views()
        .filter(|&v| {
            if let Ok(t) = v.clone().downcast::<TerminalView>() {
                return t.read(cx).is_open();
            }
            if let Ok(f) = v.clone().downcast::<FilePanelView>() {
                return f.read(cx).session_open(cx);
            }
            v.clone()
                .downcast::<super::rdp_view::RdpView>()
                .is_ok_and(|r| r.read(cx).is_open())
        })
        .count()
}

/// The terminal in the focused pane of `tabs`, if it shows one.
fn focused_terminal_of(tabs: &Entity<TabsView>, cx: &App) -> Option<Entity<TerminalView>> {
    let view = tabs.read(cx).focused_view()?.clone();
    view.downcast::<TerminalView>().ok()
}

/// Pane title, color and icon of a connection.
fn conn_meta(conn: &Connection, kind: PaneKind) -> PaneMeta {
    PaneMeta::new(display_name(conn).to_string(), kind).look(conn.color, conn.icon.clone())
}

/// Backdrop and dark mode as last set on each window, see
/// [`apply_window_theme`].
#[derive(Default)]
struct AppliedBackdrop(HashMap<gpui::WindowId, (Backdrop, bool)>);

impl gpui::Global for AppliedBackdrop {}

/// Applies theme, accent and backdrop of `settings` to `window`. The order
/// matters: the theme decides between light and dark, the Mica tint follows it,
/// and the translucent colors are derived from the theme at the end.
pub fn apply_window_theme(settings: &Settings, window: &mut Window, cx: &mut App) {
    settings::apply_theme(settings, Some(window), cx);
    // The DWM backdrop only when it changed: re-applying it on every setting
    // (an accent pick) makes DWM rebuild the window's material.
    let backdrop = (settings.backdrop, cx.theme().mode.is_dark());
    let id = window.window_handle().window_id();
    let applied = &mut cx.default_global::<AppliedBackdrop>().0;
    if applied.get(&id) != Some(&backdrop) {
        applied.insert(id, backdrop);
        platform::apply_backdrop(window, settings.backdrop);
        platform::set_dark_backdrop(window, backdrop.1);
    }
    crate::make_theme_translucent(cx, settings.backdrop);
    super::menu::apply_popup_theme(settings.backdrop, cx);
}

/// Applies the look of `settings` (language, theme, accent) to the app.
fn apply_look(settings: &Settings, window: &mut Window, cx: &mut App) {
    i18n::init(i18n::code_for(settings.language));
    apply_window_theme(settings, window, cx);
    cx.refresh_windows();
}

/// Install button of the update banner and of Settings > Updates.
/// Installing exits Rift, so open sessions get the "Close Rift?" prompt
/// first. The state lives in [`Workspace::install`]; while an install runs,
/// a second request does nothing.
pub fn request_install(
    workspace: &Entity<Workspace>,
    rel: update::Release,
    open_sessions: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let ws = workspace.read(cx);
    if ws.installing() {
        return;
    }
    if dialogs::should_confirm_close(&ws.config.settings, open_sessions) {
        let workspace = workspace.clone();
        dialogs::confirm_close(window, cx, open_sessions, move |_, cx| {
            start_install(&workspace, rel.clone(), cx)
        });
    } else {
        start_install(workspace, rel, cx);
    }
}

/// Downloads and verifies `rel` in the background, then quits Rift. The
/// installer itself starts while quitting.
fn start_install(workspace: &Entity<Workspace>, rel: update::Release, cx: &mut App) {
    // Checked again here: the other entry point may have started one while
    // the confirm dialog was open.
    let started = workspace.update(cx, |ws, cx| {
        cx.notify();
        ws.begin_install()
    });
    if !started {
        return;
    }
    let workspace = workspace.downgrade();
    cx.spawn(async move |cx| {
        let result = cx
            .background_executor()
            .spawn(async move { update::download_to(&update::cache_dir(), &rel) })
            .await;
        match result {
            // Quitting runs the verified installer (see `run_pending`).
            Ok(ready) => {
                update::set_pending(ready, true);
                cx.update(|cx| cx.quit());
            }
            Err(e) => {
                workspace
                    .update(cx, |ws, cx| {
                        ws.install = Some(Install::Failed(format!("{e:#}")));
                        cx.notify();
                    })
                    .ok();
            }
        }
    })
    .detach();
}

/// "Restart now" for an update that is already downloaded: asks like
/// closing Rift when sessions are open, then quits; the installer starts
/// Rift again when it is done.
pub fn request_restart(
    open_sessions: usize,
    settings: &Settings,
    window: &mut Window,
    cx: &mut App,
) {
    if update::pending_version().is_none() {
        return;
    }
    let restart = |cx: &mut App| {
        update::request_relaunch();
        cx.quit();
    };
    if dialogs::should_confirm_close(settings, open_sessions) {
        dialogs::confirm_close(window, cx, open_sessions, move |_, cx| restart(cx));
    } else {
        restart(cx);
    }
}

/// What the update check after the start found.
enum UpdateFound {
    /// Up to date, switched off, or the check failed.
    Nothing,
    /// A newer release that the user has to install.
    Offer(update::Release),
    /// A newer release, already downloaded and verified.
    Ready(update::Ready),
    /// The download failed, with the reason.
    Failed(String),
}

/// The update toast: a release to install, or one already downloaded.
#[derive(Clone)]
pub(super) enum UpdateToast {
    Offer(update::Release),
    /// Already downloaded; the version.
    Ready(String),
}

/// Root view of a Rift window. Every window has its own sidebar, tabs and
/// widgets; the workspace is shared.
pub struct RiftApp {
    workspace: Entity<Workspace>,
    sidebar: Entity<SidebarView>,
    /// Tab bar and panes.
    tabs: Entity<TabsView>,
    /// Server widgets of the active terminal; the sidebar holds the
    /// sidebar area, `status_bar` is drawn under the tabs.
    widgets: Entity<WidgetHub>,
    status_bar: Entity<WidgetArea>,
    /// The settings tab, while it is open. Weak, so that closing the tab drops
    /// the view.
    settings: Option<WeakEntity<SettingsView>>,
    /// Listens to the open settings tab.
    _settings_sub: Option<Subscription>,
    /// The tools tab, while it is open.
    tools: Option<WeakEntity<ToolsView>>,
    /// Shown instead of the sidebar and tabs (first run, Settings > About).
    welcome: Option<Entity<WelcomeView>>,
    /// Version the update toast was shown for (once per version and run).
    update_toasted: Option<String>,
    /// Set once the first frame was painted (startup log).
    painted: Rc<Cell<bool>>,
    /// The background picture, if one is set.
    background: Background,
    /// Terminal font family the open terminals draw with. A newly typed
    /// family is resolved off the UI thread first (see [`Self::sync_term_font`]).
    term_font: String,
    _term_font_task: Option<Task<()>>,
    /// Plain FTP connections whose cleartext warning was accepted since
    /// Rift started (with [`PlainFtpWarning::OncePerRun`]; never stored).
    plain_ftp_confirmed: HashSet<Uuid>,
    /// Quick connect field (drawn by the sidebar).
    quick: Entity<QuickConnectView>,
    /// `ssh://` link from the command line, handled once the window is up.
    pending_link: Option<String>,
    /// `ssh_link_handler` as last applied to the registry.
    link_handler: bool,
    /// Receives links handed over by later starts (see `platform::instance`).
    _link_task: Task<()>,
    _subs: Vec<Subscription>,
}

/// Whether opening `conn` must first show the plain FTP warning: the
/// setting `mode`, unless the connection turned it off for itself.
fn needs_plain_warning(
    conn: &Connection,
    mode: PlainFtpWarning,
    confirmed: &HashSet<Uuid>,
) -> bool {
    if !conn.protocol.is_plain() || conn.skip_plain_warning {
        return false;
    }
    match mode {
        PlainFtpWarning::Always => true,
        PlainFtpWarning::OncePerRun => !confirmed.contains(&conn.id),
        PlainFtpWarning::Never => false,
    }
}

/// Waits this long after the last font family change before resolving it,
/// so typing a name does not look up every partial name.
const FONT_SETTLE: Duration = Duration::from_millis(150);

/// Waits this long after a change of the background settings before the picture
/// is built again. The steps of a slider come quickly, in particular from the
/// keyboard.
const BLUR_SETTLE: Duration = Duration::from_millis(120);

/// How long the background picture takes to fade in when it appears.
const BACKGROUND_FADE: Duration = Duration::from_millis(250);

/// The update check waits this long after the start, so it does not slow the
/// start down.
const UPDATE_CHECK_DELAY: Duration = Duration::from_secs(5);

/// Distance of the toasts from the bottom of the window in px.
const TOAST_MARGIN: f32 = 16.;

/// Resize steps that move the divider of a new file panel from the middle to
/// the right. Each step is 5 % of the width, so the terminal ends up with 65 %.
const FILE_PANEL_RESIZE_STEPS: usize = 3;

/// Loads the installed `family` in the variants the terminal grid draws
/// (regular, bold, italic, bold italic) into GPUI's font cache, so the next
/// paint finds them. Never call it with a family that is not installed: GPUI
/// then rescans all system fonts per variant while holding its text lock.
fn resolve_term_font(text_system: &gpui::TextSystem, family: &str) {
    for weight in [gpui::FontWeight::NORMAL, gpui::FontWeight::BOLD] {
        for style in [gpui::FontStyle::Normal, gpui::FontStyle::Italic] {
            text_system.resolve_font(&gpui::Font {
                weight,
                style,
                ..gpui::font(family.to_owned())
            });
        }
    }
}

/// The background picture as drawn (Backdrop::Image).
#[derive(Default)]
struct Background {
    /// Copy name and blur the picture is (being) made for; `None` = no picture.
    key: Option<(String, u8)>,
    /// The finished picture. The old one stays until a new one is ready.
    image: Option<Arc<RenderImage>>,
    /// Bumped on every change; a load that finishes late is dropped.
    generation: u64,
    /// Fade-in animation id: changes only when a picture appears, not when
    /// a new blur replaces the one on screen.
    fade: u64,
}

/// Fallback when no window entity is left at quit: settings from disk.
/// Must be registered after [`RiftApp::finish_on_quit`], which takes the
/// update first.
fn install_update_on_quit(config: PathBuf, cx: &App) {
    cx.on_app_quit(move |_| {
        let config = config.clone();
        async move {
            let p = update::prefs(&config);
            update::run_pending(p.check && p.auto_install);
        }
    })
    .detach();
}

impl RiftApp {
    /// Root of the first window. `config` was already loaded in main.
    pub fn new(
        dir: PathBuf,
        config: LoadResult<Config>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // No config.toml at all: first run, show the welcome page.
        let first_run = matches!(config, LoadResult::Missing(_));
        let workspace = cx.new(|_| Workspace::new(dir, config));
        Self::build(workspace, first_run, true, window, cx)
    }

    /// Root of another window (a torn-off tab), on the same workspace.
    /// No update check and no welcome page there.
    pub fn secondary(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(workspace, false, false, window, cx)
    }

    /// Creates the parts of the window and connects them. `first_window`: also
    /// do what Rift does once per run (update check, pipe for links).
    fn build(
        workspace: Entity<Workspace>,
        first_run: bool,
        first_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sidebar = cx.new(|cx| SidebarView::new(workspace.clone(), window, cx));
        let tabs = cx.new(TabsView::new);
        cx.set_global(super::key_manager::LiveTabs(tabs.downgrade()));
        let widgets = cx.new(|cx| WidgetHub::new(workspace.clone(), window, cx));
        let side_area = cx.new(|cx| WidgetArea::new(widgets.clone(), WidgetPlace::Sidebar, cx));
        sidebar.update(cx, |s, cx| s.set_widgets(side_area.into(), cx));
        // Only a timer until the setting is on; checks start after the first frame.
        let reach = cx.new(|cx| super::reach::Reachability::new(workspace.clone(), window, cx));
        sidebar.update(cx, |s, cx| s.set_reachability(reach, cx));
        let status_bar = cx.new(|cx| WidgetArea::new(widgets.clone(), WidgetPlace::StatusBar, cx));
        let quick = cx.new(|cx| QuickConnectView::new(workspace.clone(), window, cx));
        sidebar.update(cx, |s, cx| s.set_quick(quick.clone().into(), cx));
        sync_macro_keys(&workspace, cx);
        let subs = vec![
            cx.subscribe_in(&quick, window, Self::on_quick),
            cx.subscribe_in(&tabs, window, Self::on_tabs),
            cx.subscribe_in(&sidebar, window, Self::on_sidebar),
            cx.observe(&workspace, |_, ws, cx| {
                sync_macro_keys(&ws, cx);
                cx.notify()
            }),
            cx.subscribe_in(
                &widgets,
                window,
                |this, _, _: &CustomizeWidgets, window, cx| {
                    this.open_settings(Some(SettingsPage::Widgets), window, cx)
                },
            ),
            // The widgets follow the terminal of the active tab's focused pane.
            cx.observe(&tabs, |this, tabs, cx| {
                let term = focused_terminal_of(&tabs, cx);
                this.widgets
                    .update(cx, |hub, cx| hub.set_terminal(term, cx));
            }),
        ];
        super::tab_window::register(window, cx.weak_entity(), &tabs, cx);
        Self::finish_on_quit(cx);
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |app, cx| app.should_close(window, cx))
                .unwrap_or(true)
        });
        if first_window {
            install_update_on_quit(workspace.read(cx).config_path(), cx);
            Self::check_for_update(window, cx);
        }
        // ponytail: only the first window owns the single-instance pipe.
        let link_task = if first_window {
            Self::listen_for_links(window, cx)
        } else {
            Task::ready(())
        };
        let settings = workspace.read(cx).config.settings.clone();
        let mut app = Self {
            workspace,
            sidebar,
            tabs,
            widgets,
            status_bar,
            settings: None,
            _settings_sub: None,
            tools: None,
            welcome: None,
            update_toasted: None,
            painted: Rc::new(Cell::new(false)),
            background: Background::default(),
            term_font: settings.font_family.clone(),
            _term_font_task: None,
            plain_ftp_confirmed: HashSet::new(),
            quick,
            pending_link: None,
            link_handler: settings.ssh_link_handler,
            _link_task: link_task,
            _subs: subs,
        };
        crate::hello::start(&settings, window, cx);
        app.sync_background(&settings, true, window, cx);
        app.init_local_shells(cx);
        if first_run {
            app.open_welcome(true, window, cx);
        }
        #[cfg(feature = "audit-tour")]
        if first_window {
            tour::maybe_start(window, cx);
        }
        app
    }

    /// Registers the work that has to happen when Rift quits: delete the local
    /// copies of edited remote files, write settings that are still queued, and
    /// start the installer of a downloaded update.
    fn finish_on_quit(cx: &mut Context<Self>) {
        // A settings change right before quitting may still be queued.
        cx.on_app_quit(|app, cx| {
            let ws = app.workspace.read(cx);
            let write = ws.pending_config_write();
            let s = &ws.config.settings;
            let auto_install = s.check_updates && s.auto_install_updates;
            async move {
                crate::transfer::edit::remove_process_root();
                if let Err(e) = write.run() {
                    eprintln!("could not save config.toml: {e}");
                }
                // A downloaded update installs now (after the config write).
                update::run_pending(auto_install);
            }
        })
        .detach();
    }

    /// The tab bar of this window.
    pub fn tabs(&self) -> &Entity<TabsView> {
        &self.tabs
    }

    /// Whether this window has the settings tab open.
    pub fn has_settings(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|s| s.upgrade().is_some())
    }

    /// Requests of the tab bar.
    fn on_tabs(
        &mut self,
        tabs: &Entity<TabsView>,
        ev: &TabsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            TabsEvent::TearOff { what, at } => {
                let ws = self.workspace.clone();
                super::tab_window::tear_off(ws, tabs, *what, *at, window, cx);
            }
        }
    }

    /// Element that keyboard focus starts in.
    pub fn initial_focus(&self, cx: &App) -> FocusHandle {
        match &self.welcome {
            Some(w) => w.focus_handle(cx),
            None => self.sidebar.read(cx).list_focus().clone(),
        }
    }

    /// An `ssh://` link from the command line; its confirm dialog opens
    /// with the first frame (dialogs need the window's root).
    pub fn queue_link(&mut self, url: String) {
        self.pending_link = Some(url);
    }

    /// Starts the single-instance pipe (background thread) and hands its
    /// links to [`Self::handle_link`], with the window brought to the front.
    fn listen_for_links(window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        platform::instance::serve(move |url| {
            let _ = tx.send(url);
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(url) = rx.recv().await {
                let alive = this.update_in(cx, |app, window, cx| {
                    window.activate_window();
                    app.handle_link(&url, window, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    /// Requests of the quick connect field.
    fn on_quick(
        &mut self,
        _: &Entity<QuickConnectView>,
        ev: &QuickConnectEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            QuickConnectEvent::Connect(text) => match crate::link::parse(text) {
                Ok(spec) => self.quick_connect(&spec, window, cx),
                Err(e) => window
                    .push_notification(t!("quick.invalid", reason = t!(e.key())).to_string(), cx),
            },
            QuickConnectEvent::ClearHistory => {
                let write = self.workspace.update(cx, |ws, cx| {
                    cx.notify();
                    ws.clear_quick_history()
                });
                write_config_later(write, cx);
            }
        }
    }

    /// Opens an unsaved session to `spec` and remembers it in the history.
    fn quick_connect(
        &mut self,
        spec: &crate::link::HostSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.workspace.read(cx).quick_target(spec);
        let write = self.workspace.update(cx, |ws, cx| {
            cx.notify();
            ws.push_quick_history(spec.canonical())
        });
        write_config_later(write, cx);
        self.open(target, Place::Tab, window, cx);
    }

    /// An `ssh://` link (start argument or handed over): never connects
    /// without a click. Invalid links only get a notification.
    fn handle_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let spec = match crate::link::parse(url) {
            Ok(spec) => spec,
            Err(e) => {
                window.push_notification(
                    t!("quick.link_invalid", reason = t!(e.key())).to_string(),
                    cx,
                );
                return;
            }
        };
        let ws = self.workspace.read(cx);
        let settings = &ws.config.settings;
        let target = spec.effective(settings);
        let saved = spec
            .matches(&ws.profile, settings)
            .first()
            .map(|c| SavedMatch {
                id: c.id,
                name: display_name(c).to_string(),
            });
        let (this, this2) = (cx.weak_entity(), cx.weak_entity());
        quick_connect::confirm_link(
            window,
            cx,
            target,
            saved,
            move |window, cx| {
                this.update(cx, |app, cx| app.quick_connect(&spec, window, cx))
                    .ok();
            },
            move |id, window, cx| {
                this2
                    .update(cx, |app, cx| {
                        if let Some(target) = app.workspace.read(cx).target(id) {
                            app.open(target, Place::Tab, window, cx);
                        }
                    })
                    .ok();
            },
        );
    }

    /// Registers or removes the `ssh://` handler when the setting changed.
    fn sync_link_handler(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on == self.link_handler {
            return;
        }
        self.link_handler = on;
        let result = if on {
            std::env::current_exe().and_then(|exe| platform::ssh_handler::register(&exe))
        } else {
            platform::ssh_handler::unregister()
        };
        if let Err(e) = result {
            window.push_notification(
                t!("quick.handler_error", error = e.to_string()).to_string(),
                cx,
            );
        }
    }

    /// Requests of the sidebar, mostly from its context menu.
    fn on_sidebar(
        &mut self,
        _: &Entity<SidebarView>,
        ev: &SidebarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            SidebarEvent::Open { ids, place } => {
                // All of them are resolved first, then opened.
                let targets: Vec<Target> = {
                    let ws = self.workspace.read(cx);
                    ids.iter().filter_map(|id| ws.target(*id)).collect()
                };
                for target in targets {
                    self.open(target, *place, window, cx);
                }
            }
            SidebarEvent::Edit(id) => {
                if let Some(conn) = self.connection(*id, cx) {
                    self.open_editor(conn, false, None, Some(*id), window, cx);
                }
            }
            SidebarEvent::Duplicate(id) => {
                if let Some(conn) = self.connection(*id, cx) {
                    let copy = duplicate_of(&conn, &t!("sidebar.copy_suffix"));
                    self.open_editor(copy, true, Some(*id), Some(*id), window, cx);
                }
            }
            SidebarEvent::NewConnection(folder) => self.new_connection(*folder, window, cx),
            SidebarEvent::ManageProfiles => {
                self.open_settings(Some(SettingsPage::Profiles), window, cx)
            }
            SidebarEvent::CheckPort(id) => {
                if let Some(conn) = self.connection(*id, cx) {
                    let tools = self.open_tools(window, cx);
                    tools.update(cx, |t, cx| t.check_port(&conn.host, conn.port, window, cx));
                }
            }
        }
    }

    /// A copy of the saved connection `id`.
    fn connection(&self, id: Uuid, cx: &App) -> Option<Connection> {
        let ws = self.workspace.read(cx);
        ws.profile.connections.iter().find(|c| c.id == id).cloned()
    }

    /// Opens the editor with an empty connection that goes into `folder`.
    fn new_connection(
        &mut self,
        folder: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let conn =
            ConnectionEditor::new_connection(&self.workspace.read(cx).config.settings, folder);
        self.open_editor(conn, true, None, None, window, cx);
    }

    /// Connection editor dialog. Saving upserts by id (a new connection goes
    /// right after `after`, if given) and selects it in the sidebar.
    /// `secrets_of`: whose saved secrets the own credentials use (see
    /// [`ConnectionEditor::open`]).
    fn open_editor(
        &mut self,
        conn: Connection,
        is_new: bool,
        after: Option<Uuid>,
        secrets_of: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace.read(cx);
        if !ws.profile_writable() {
            // The sidebar disables its entries, but shortcuts still land here.
            window.push_notification(read_only_error().to_string(), cx);
            return;
        }
        let profile = ws.profile.clone();
        let keymap = crate::keymap::effective(&ws.config.settings);
        let workspace = self.workspace.downgrade();
        let sidebar = self.sidebar.downgrade();
        let on_save = move |conn: Connection, _: &mut Window, cx: &mut App| {
            let id = conn.id;
            let ws = workspace
                .upgrade()
                .ok_or_else(|| anyhow::anyhow!("window closed"))?;
            ws.update(cx, |ws, cx| {
                let r = ws.edit_profile(|p| upsert_connection(p, conn, after));
                cx.notify();
                r
            })?;
            sidebar.update(cx, |s, cx| s.select(id, cx)).ok();
            Ok(())
        };
        ConnectionEditor::open(
            window, cx, conn, is_new, secrets_of, &profile, keymap, on_save,
        );
    }

    /// Opens the settings tab, or switches to it if it is already open, also in
    /// another window. With `page` it also switches to that page.
    pub(super) fn open_settings(
        &mut self,
        page: Option<SettingsPage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One settings tab for all windows.
        if !self.has_settings()
            && let Some((other, app)) =
                super::tab_window::settings_window(window.window_handle(), cx)
        {
            other
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    app.update(cx, |app, cx| app.open_settings(page, window, cx));
                })
                .ok();
            return;
        }
        // Already open here: show it. If no pane has it any more, the tab was
        // just closed and a new one is made below.
        if let Some(view) = self.settings.as_ref().and_then(WeakEntity::upgrade) {
            let any: AnyView = view.clone().into();
            if self
                .tabs
                .update(cx, |tabs, cx| tabs.activate_view(&any, cx))
            {
                if let Some(p) = page {
                    view.update(cx, |v, cx| v.show_page(p, window, cx));
                }
                return;
            }
        }
        let workspace = self.workspace.clone();
        let view = cx.new(|cx| {
            let view = SettingsView::new(
                workspace,
                // Installing an update ends the sessions of every window.
                super::tab_window::all_open_sessions,
                window,
                cx,
            );
            match page {
                Some(p) => view.with_page(p),
                None => view,
            }
        });
        self._settings_sub = Some(cx.subscribe_in(&view, window, Self::on_settings));
        self.settings = Some(view.downgrade());
        self.put(
            PaneMeta::new(t!("app.settings").to_string(), PaneKind::Settings),
            view.into(),
            None,
            Place::Tab,
            cx,
        );
    }

    /// Opens the tools tab (or switches to it if it is open).
    fn open_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<ToolsView> {
        self.open_tools_at(Place::Tab, window, cx)
    }

    /// Opens the tools at `place` (or focuses them where they are: there is
    /// one tools view per window).
    pub(super) fn open_tools_at(
        &mut self,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ToolsView> {
        if let Some(view) = self.tools.as_ref().and_then(WeakEntity::upgrade) {
            let any: AnyView = view.clone().into();
            if self
                .tabs
                .update(cx, |tabs, cx| tabs.activate_view(&any, cx))
            {
                return view;
            }
        }
        let workspace = self.workspace.clone();
        let view = cx.new(|cx| ToolsView::new(workspace, window, cx));
        self.tools = Some(view.downgrade());
        self.put(
            PaneMeta::new(t!("tools.title").to_string(), PaneKind::Tools),
            view.clone().into(),
            None,
            place,
            cx,
        );
        view
    }

    /// Puts a view into a pane at `place`.
    fn put(
        &mut self,
        meta: PaneMeta,
        view: AnyView,
        focus: Option<FocusHandle>,
        place: Place,
        cx: &mut Context<Self>,
    ) {
        let content = PaneContent { meta, view, focus };
        self.tabs
            .update(cx, |tabs, cx| tabs.open(content, place, cx));
    }

    /// Something was changed on the settings page. It is already saved, only
    /// the effect is missing.
    fn on_settings(
        &mut self,
        _: &Entity<SettingsView>,
        ev: &SettingsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            SettingsEvent::Changed(s) => self.apply_settings(s, window, cx),
            SettingsEvent::ShowWelcome => self.open_welcome(false, window, cx),
        }
    }

    /// Makes changed settings take effect: what belongs to the process first
    /// (unlocked keys, Windows Hello, `ssh://` links, shortcuts), then the look
    /// of every window.
    fn apply_settings(&mut self, s: &Settings, window: &mut Window, cx: &mut Context<Self>) {
        crate::ssh::key_cache::apply_setting(s.remember_unlocked_keys);
        crate::hello::apply(s);
        self.sync_link_handler(s.ssh_link_handler, window, cx);
        let keys = macros::shortcuts(&self.workspace.read(cx).profile);
        crate::keymap::rebind(s, &keys, cx);
        self.apply_settings_here(s, window, cx);
        super::tab_window::broadcast_settings(s, window.window_handle(), cx);
    }

    /// The part of [`Self::apply_settings`] that belongs to this window.
    pub fn apply_settings_here(
        &mut self,
        s: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        apply_window_theme(s, window, cx);
        self.sync_background(s, false, window, cx);
        // The language may have changed.
        if let Some(view) = self.settings.as_ref().and_then(WeakEntity::upgrade) {
            let view: AnyView = view.into();
            self.tabs.update(cx, |tabs, cx| {
                tabs.set_view_title(&view, t!("app.settings").to_string(), cx)
            });
        }
        self.sync_term_font(s, window, cx);
        self.apply_terminal_settings(s, window, cx);
    }

    /// `s` with the font family the terminals can draw without a lookup on
    /// the UI thread.
    fn terminal_settings(&self, s: &Settings) -> Settings {
        Settings {
            font_family: self.term_font.clone(),
            ..s.clone()
        }
    }

    /// Hands the settings to all open terminals of this window.
    fn apply_terminal_settings(&self, s: &Settings, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.terminal_settings(s);
        for t in self.terminal_views(cx) {
            t.update(cx, |t, cx| t.apply_settings(&s, window, cx));
        }
    }

    /// The terminals in all panes of this window.
    fn terminal_views(&self, cx: &App) -> Vec<Entity<TerminalView>> {
        self.tabs
            .read(cx)
            .views()
            .filter_map(|v| v.clone().downcast::<TerminalView>().ok())
            .collect()
    }

    /// A new terminal font family reaches the terminals only once it is known
    /// to be installed, checked and loaded on a background thread. GPUI looks
    /// up a family that is not installed (every partial name while typing
    /// one) with a full DirectWrite font rescan under its text system lock,
    /// which froze the window; until a valid name is typed the terminals keep
    /// their font.
    fn sync_term_font(&mut self, s: &Settings, window: &mut Window, cx: &mut Context<Self>) {
        if s.font_family == self.term_font {
            // Typed back to the current family: drop a pending lookup.
            self._term_font_task = None;
            return;
        }
        let family = s.font_family.clone();
        let text_system = cx.text_system().clone();
        // Replacing the task cancels the lookup of the previous keystroke.
        self._term_font_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FONT_SETTLE).await;
            let name = family.clone();
            let installed = cx
                .background_executor()
                .spawn(async move {
                    let installed = platform::font_family_installed(&name);
                    if installed {
                        resolve_term_font(&text_system, &name);
                    }
                    installed
                })
                .await;
            if !installed {
                return;
            }
            this.update_in(cx, |app, window, cx| {
                app.term_font = family;
                let s = app.workspace.read(cx).config.settings.clone();
                app.apply_terminal_settings(&s, window, cx);
            })
            .ok();
        }));
    }

    /// Loads or rebuilds the background picture when the picture or its blur
    /// changed. Decoding and blurring run on a background thread; at
    /// `startup` the cached picture is loaded (built only if it is missing),
    /// the first frame shows the plain backdrop and the picture fades in.
    fn sync_background(
        &mut self,
        s: &Settings,
        startup: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let want = match (&s.backdrop, &s.background_image) {
            (Backdrop::Image, Some(name)) => Some((name.clone(), s.background_blur)),
            _ => None,
        };
        if want == self.background.key {
            return;
        }
        self.background.key = want.clone();
        self.background.generation += 1;
        // Anything that finishes with an older generation is thrown away.
        let generation = self.background.generation;
        let Some((name, blur)) = want else {
            if let Some(old) = self.background.image.take() {
                cx.drop_image(old, Some(window));
            }
            cx.notify();
            return;
        };
        let dir = self.workspace.read(cx).dir.clone();
        let screen = screen_pixels(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if !startup {
                // Debounce: slider steps from the keyboard come quickly.
                cx.background_executor().timer(BLUR_SETTLE).await;
                let current = this
                    .read_with(cx, |app, _| app.background.generation == generation)
                    .unwrap_or(false);
                if !current {
                    return;
                }
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    // The cached picture already has the right blur and size,
                    // see `background::build_cache`.
                    match startup
                        .then(|| background::load_cache(&dir, &name))
                        .flatten()
                    {
                        Some(img) => Ok(img),
                        None => background::build_cache(&dir, &name, blur, screen),
                    }
                })
                .await;
            this.update_in(cx, |app, window, cx| {
                if app.background.generation != generation {
                    return;
                }
                match result {
                    Ok(img) => {
                        // The old texture has to be freed by hand. Only a
                        // picture that appears on an empty background fades in,
                        // a changed blur just replaces it.
                        match app.background.image.replace(img) {
                            Some(old) => cx.drop_image(old, Some(window)),
                            None => app.background.fade = generation,
                        }
                        cx.notify();
                    }
                    Err(e) => eprintln!("background image: {e:#}"),
                }
            })
            .ok();
        })
        .detach();
    }

    /// The background picture with the dim layer over it, behind everything.
    fn render_background(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let image = self.background.image.clone()?;
        let s = &self.workspace.read(cx).config.settings;
        let dim = f32::from(s.background_dim.min(100)) / 100.;
        let veil = if cx.theme().is_dark() {
            gpui::hsla(0., 0., 0.08, dim)
        } else {
            gpui::hsla(0., 0., 0.97, dim)
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    img(ImageSource::Render(image))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .child(div().absolute().inset_0().bg(veil))
                .with_animation(
                    ("background-fade", self.background.fade),
                    Animation::new(BACKGROUND_FADE),
                    |d, t| d.opacity(t),
                ),
        )
    }

    /// Shows the welcome page. On the first run, Skip still writes a default
    /// config.toml so the page does not come back.
    fn open_welcome(&mut self, first_run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.workspace.read(cx).config.settings.clone();
        let this = cx.weak_entity();
        let view = cx.new(|cx| {
            WelcomeView::new(
                base,
                apply_look,
                move |outcome, window, cx| {
                    // Not while the welcome view is being updated: it is dropped.
                    let this = this.clone();
                    window.defer(cx, move |window, cx| {
                        this.update(cx, |app, cx| {
                            app.finish_welcome(outcome, first_run, window, cx)
                        })
                        .ok();
                    });
                },
                window,
                cx,
            )
        });
        self.welcome = Some(view);
        cx.notify();
    }

    /// The welcome page is done: saves or skips what it collected and shows the
    /// normal window.
    fn finish_welcome(
        &mut self,
        outcome: WelcomeOutcome,
        first_run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.welcome = None;
        match outcome {
            WelcomeOutcome::Skipped => {
                if first_run && let Err(e) = self.workspace.read(cx).save_config() {
                    welcome_error(e.to_string(), window, cx);
                }
            }
            WelcomeOutcome::Finished(f) => {
                let mut f = *f;
                match f.config_dir.take() {
                    Some(dir) => self.move_then_apply_welcome(f, dir, window, cx),
                    None => self.apply_welcome(f, None, false, window, cx),
                }
            }
        }
        let focus = self.sidebar.read(cx).list_focus().clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Moves the config folder to `dir` first, then saves the choices there.
    /// Copying the files can be slow (network folder): off the UI thread,
    /// like Settings > Storage > Move.
    fn move_then_apply_welcome(
        &mut self,
        f: Finished,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let foreign = self.workspace.read(cx).target_has_foreign_config(&dir);
        cx.spawn_in(window, async move |this, cx| {
            let moved = cx
                .background_executor()
                .spawn({
                    let dir = dir.clone();
                    async move { platform::set_config_dir(&dir) }
                })
                .await
                .map(|()| dir);
            this.update_in(cx, |app, window, cx| {
                app.apply_welcome(f, Some(moved), foreign, window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Saves what the welcome page collected: into the new config folder if
    /// `moved` is `Some(Ok(_))`, the current one otherwise.
    fn apply_welcome(
        &mut self,
        f: Finished,
        moved: Option<io::Result<PathBuf>>,
        foreign_config: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let import = f.import;
        let (errors, existing, settings) = self.workspace.update(cx, |ws, cx| {
            let (errors, existing) =
                ws.apply_welcome(moved, foreign_config, f.settings, f.identities);
            cx.notify();
            (errors, existing, ws.config.settings.clone())
        });
        if existing {
            // The welcome page previewed its own look; show the loaded one.
            apply_look(&settings, window, cx);
            window.push_notification(t!("app.welcome_existing_loaded").to_string(), cx);
        }
        self.apply_settings(&settings, window, cx);
        for e in errors {
            welcome_error(e, window, cx);
        }
        // "Import connections from ..." on the welcome page: the usual
        // preview, nothing is added until the user confirms it.
        if let Some(source) = import
            && self.workspace.read(cx).profile_writable()
        {
            self.sidebar
                .update(cx, |s, cx| s.start_import(source, window, cx));
        }
    }

    /// Asks before closing the window while sessions are open.
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let n = open_sessions(&self.tabs, cx);
        if !dialogs::should_confirm_close(&self.workspace.read(cx).config.settings, n) {
            return true;
        }
        dialogs::confirm_close(window, cx, n, |window, _| window.remove_window());
        false
    }

    /// Looks for a newer release 5 s after start, off the startup path.
    /// Respects `settings.check_updates`. With `auto_install_updates` the
    /// release is downloaded and verified in the background and installs on
    /// quit; otherwise a toast offers the one-click install.
    fn check_for_update(window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(UPDATE_CHECK_DELAY).await;
            let Ok(config) = this.update(cx, |app, cx| app.workspace.read(cx).config_path()) else {
                return;
            };
            let outcome = cx
                .background_executor()
                .spawn(async move { Self::find_update(&config).await })
                .await;
            this.update_in(cx, |app, window, cx| {
                app.on_update_found(outcome, window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Background half of [`Self::check_for_update`] (network and disk).
    async fn find_update(config: &Path) -> UpdateFound {
        let prefs = update::prefs(config);
        if !prefs.check {
            return UpdateFound::Nothing;
        }
        let found = match update::check(env!("CARGO_PKG_VERSION")).await {
            Ok(found) => found,
            Err(e) => {
                eprintln!("update check skipped: {e:#}");
                return UpdateFound::Nothing;
            }
        };
        let dir = update::cache_dir();
        match update::plan(prefs, found) {
            update::Plan::Nothing => {
                // Up to date: leftovers of an installed update go.
                update::prune(&dir);
                UpdateFound::Nothing
            }
            update::Plan::Offer(rel) => UpdateFound::Offer(rel),
            update::Plan::Prepare(rel) => {
                let ready = match update::cached(&dir, &rel.version) {
                    Some(ready) => Ok(ready),
                    None => update::download_to(&dir, &rel),
                };
                match ready {
                    Ok(ready) => UpdateFound::Ready(ready),
                    Err(e) => {
                        eprintln!("update download failed: {e:#}");
                        UpdateFound::Failed(format!("{e:#}"))
                    }
                }
            }
        }
    }

    /// UI half of [`Self::check_for_update`].
    fn on_update_found(&mut self, found: UpdateFound, window: &mut Window, cx: &mut Context<Self>) {
        match found {
            UpdateFound::Nothing => {}
            UpdateFound::Offer(rel) => self.update_toast(UpdateToast::Offer(rel), window, cx),
            UpdateFound::Ready(ready) => {
                let version = ready.version.clone();
                update::set_pending(ready, false);
                self.workspace.update(cx, |_, cx| cx.notify());
                self.update_toast(UpdateToast::Ready(version), window, cx);
            }
            // Quiet: Settings > Updates shows it, no popup.
            UpdateFound::Failed(e) => self.workspace.update(cx, |ws, cx| {
                ws.auto_update_failed(e);
                cx.notify();
            }),
        }
    }

    /// Shows the update toast, at most once per version and run. Toasts with a
    /// button do not hide by themselves, so it stays until it is dismissed.
    pub(super) fn update_toast(
        &mut self,
        toast: UpdateToast,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let version = match &toast {
            UpdateToast::Offer(rel) => rel.version.clone(),
            UpdateToast::Ready(v) => v.clone(),
        };
        if self.update_toasted.as_deref() == Some(version.as_str()) {
            return;
        }
        self.update_toasted = Some(version.clone());
        let workspace = self.workspace.clone();
        let (message, label) = match &toast {
            UpdateToast::Offer(_) => (
                t!("settings.updates.available", version = version),
                t!("settings.updates.install"),
            ),
            UpdateToast::Ready(_) => (
                t!("app.update_ready", version = version),
                t!("settings.updates.restart_now"),
            ),
        };
        let (message, label) = (message.to_string(), label.to_string());
        let note = Notification::new()
            .id::<UpdateToast>()
            .message(message)
            .action(move |_, _, cx| {
                let (workspace, toast) = (workspace.clone(), toast.clone());
                let note = cx.entity().downgrade();
                Button::new("update-toast-action")
                    .primary()
                    .small()
                    .label(label.clone())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let n = super::tab_window::all_open_sessions(cx);
                        match &toast {
                            UpdateToast::Offer(rel) => {
                                request_install(&workspace, rel.clone(), n, window, cx)
                            }
                            UpdateToast::Ready(_) => {
                                let settings = workspace.read(cx).config.settings.clone();
                                request_restart(n, &settings, window, cx)
                            }
                        }
                        note.update(cx, |n, cx| n.dismiss(window, cx)).ok();
                    })
            });
        window.push_notification(note, cx);
    }

    /// Toasts sit in the bottom right corner. At the top they covered page
    /// headers (Settings' "Reset this page") and, sliding 96 px in and out,
    /// the tab and title bar; at the bottom they slide out of the window.
    fn place_notifications(&self, cx: &mut Context<Self>) {
        let n = &cx.theme().notification;
        if n.placement != gpui::Anchor::BottomRight || n.margins.bottom != px(TOAST_MARGIN) {
            let n = &mut gpui_component::Theme::global_mut(cx).notification;
            n.placement = gpui::Anchor::BottomRight;
            n.margins.bottom = px(TOAST_MARGIN);
        }
    }

    /// Opens `target` (SSH terminal, RDP desktop or FTP/SFTP file panel) at
    /// `place`.
    fn open(&mut self, target: Target, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if target.conn.protocol.is_ftp() {
            self.open_files(&target.conn, place, window, cx);
            return;
        }
        if target.conn.protocol.is_sftp() {
            let meta = conn_meta(&target.conn, PaneKind::Files);
            let workspace = self.workspace.clone();
            let view = cx.new(|cx| FilePanelView::for_sftp(target, workspace, window, cx));
            let focus = view.read(cx).focus_handle().clone();
            self.put(meta, view.into(), Some(focus), place, cx);
            return;
        }
        if target.conn.protocol.is_rdp() {
            self.open_rdp(target, place, window, cx);
            return;
        }
        let meta = conn_meta(&target.conn, PaneKind::Terminal);
        let settings = self.terminal_settings(&self.workspace.read(cx).config.settings);
        let view = cx.new(|cx| TerminalView::connect(target, &settings, window, cx));
        let focus = view.read(cx).focus_handle().clone();
        self.put(meta, view.into(), Some(focus), place, cx);
    }

    /// A remote desktop at `place`.
    fn open_rdp(
        &mut self,
        target: Target,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let meta = conn_meta(&target.conn, PaneKind::Rdp);
        let workspace = self.workspace.clone();
        let view = cx.new(|cx| {
            super::rdp_view::RdpView::new(target.conn, target.login, workspace, window, cx)
        });
        let focus = view.read(cx).focus_handle().clone();
        self.put(meta, view.into(), Some(focus), place, cx);
    }

    /// A file (FTP/FTPS) connection. Plain FTP asks first as the setting
    /// says; ticking "don't ask again" stores that on the connection. Then
    /// its file panel opens at `place`.
    fn open_files(
        &mut self,
        conn: &Connection,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = display_name(conn).to_string();
        let mode = self.workspace.read(cx).config.settings.plain_ftp_warning;
        if needs_plain_warning(conn, mode, &self.plain_ftp_confirmed) {
            let (id, this) = (conn.id, cx.entity().downgrade());
            let body = t!("transfer.plain_dialog_body", name = name).to_string();
            dialogs::confirm_with_option(
                window,
                cx,
                dialogs::OptionConfirm {
                    title: t!("transfer.plain_dialog_title").to_string(),
                    body,
                    option: t!("transfer.plain_dialog_skip").to_string(),
                    ok_label: t!("transfer.plain_dialog_ok").to_string(),
                },
                move |skip, window, cx| {
                    let saved = this.update(cx, |app, cx| app.accept_plain_ftp(id, skip, cx));
                    if let Ok(Err(e)) = saved {
                        window.push_notification(e.to_string(), cx);
                    }
                    this.update(cx, |app, cx| app.open_ftp_pane(id, place, window, cx))
                        .ok();
                },
            );
            return;
        }
        self.open_ftp_pane(conn.id, place, window, cx);
    }

    /// The user accepted the cleartext warning of connection `id`: not asked
    /// again in this run, and never again if `skip` is set (saved on the
    /// connection).
    fn accept_plain_ftp(&mut self, id: Uuid, skip: bool, cx: &mut Context<Self>) -> io::Result<()> {
        self.plain_ftp_confirmed.insert(id);
        if !skip {
            return Ok(());
        }
        self.workspace.update(cx, |ws, cx| {
            let r = ws.edit_profile(|p| {
                if let Some(c) = p.connections.iter_mut().find(|c| c.id == id) {
                    c.skip_plain_warning = true;
                }
            });
            cx.notify();
            r
        })
    }

    /// The file panel of an FTP connection at `place`.
    fn open_ftp_pane(
        &mut self,
        id: Uuid,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.workspace.read(cx).target(id) else {
            return;
        };
        let meta = conn_meta(&target.conn, PaneKind::Files);
        let workspace = self.workspace.clone();
        let view =
            cx.new(|cx| FilePanelView::for_ftp(target.conn, target.login, workspace, window, cx));
        let focus = view.read(cx).focus_handle().clone();
        self.put(meta, view.into(), Some(focus), place, cx);
    }

    /// Opens the file panel next to the focused SSH terminal, or closes it
    /// (also when the panel itself is focused).
    fn toggle_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(focused) = self.tabs.read(cx).focused_view().cloned() else {
            return;
        };
        if let Ok(panel) = focused.clone().downcast::<FilePanelView>() {
            // An FTP tab is the panel itself; only side panels toggle.
            if panel.read(cx).terminal_id().is_some() {
                self.close_view(&focused, cx);
            }
            return;
        }
        let Ok(term) = focused.downcast::<TerminalView>() else {
            return;
        };
        let open = self.tabs.read(cx).views().find_map(|v| {
            let panel = v.clone().downcast::<FilePanelView>().ok()?;
            (panel.read(cx).terminal_id() == Some(term.entity_id())).then(|| v.clone())
        });
        match open {
            Some(panel) => self.close_view(&panel, cx),
            None => self.open_side_panel(&term, window, cx),
        }
    }

    /// Closes the pane that shows `view`.
    fn close_view(&mut self, view: &AnyView, cx: &mut Context<Self>) {
        self.tabs.update(cx, |tabs, cx| {
            if tabs.activate_view(view, cx) {
                tabs.close_focused_pane(cx);
            }
        });
    }

    /// Opens the file panel of `term` in a split to its right.
    fn open_side_panel(
        &mut self,
        term: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The panel shows the connection's name and color with a folder.
        let meta = match term.read(cx).target() {
            Some(t) => conn_meta(&t.conn, PaneKind::Files).look(t.conn.color, None),
            None => PaneMeta::new(t!("files.toggle").to_string(), PaneKind::Files),
        };
        let workspace = self.workspace.clone();
        let panel = cx.new(|cx| FilePanelView::for_terminal(term, workspace, window, cx));
        let focus = panel.read(cx).focus_handle().clone();
        let content = PaneContent {
            meta,
            view: panel.into(),
            focus: Some(focus),
        };
        self.tabs.update(cx, |tabs, cx| {
            tabs.open(content, Place::Split(Axis::Horizontal), cx);
            // Terminal 65 %, panel 35 %.
            for _ in 0..FILE_PANEL_RESIZE_STEPS {
                tabs.resize(Direction::Right, cx);
            }
        });
    }

    /// Target of the terminal in the focused pane, if any.
    fn focused_target(&self, cx: &App) -> Option<Target> {
        self.focused_terminal(cx)?.read(cx).target().cloned()
    }

    /// New tab: the connection selected in the sidebar, otherwise the
    /// search box takes focus to pick one.
    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.sidebar.read(cx).selected_connection();
        match selected.and_then(|id| self.workspace.read(cx).target(id)) {
            Some(target) => self.open(target, Place::Tab, window, cx),
            None => self.focus_search(window, cx),
        }
    }

    /// Opens the focused shell or connection once more in a new tab. Nothing
    /// happens for other panes.
    fn duplicate_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(launch) = self.focused_local(cx) {
            self.open_local(launch, None, window, cx);
            return;
        }
        if let Some(target) = self.focused_target(cx) {
            self.open(target, Place::Tab, window, cx);
        }
    }

    /// Splits the focused pane; a terminal pane gets a new session to the
    /// same host, like Windows Terminal duplicating the profile.
    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(launch) = self.focused_local(cx) {
            self.open_local(launch, Some(axis), window, cx);
            return;
        }
        let Some(target) = self.focused_target(cx) else {
            self.tabs.update(cx, |tabs, cx| tabs.split_empty(axis, cx));
            return;
        };
        self.open(target, Place::Split(axis), window, cx);
    }

    /// Puts the keyboard focus into the search box of the sidebar.
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.focus_search(window, cx));
    }

    /// The terminal in the focused pane, if any.
    fn focused_terminal(&self, cx: &App) -> Option<Entity<TerminalView>> {
        focused_terminal_of(&self.tabs, cx)
    }

    /// "Run macro...": the macros of the focused session (or the global
    /// ones without a terminal) in a list with search.
    fn run_macro_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn = self.focused_target(cx).map(|t| t.conn.id);
        let p = &self.workspace.read(cx).profile;
        let items: Vec<RunItem> = macros::for_connection(p, conn)
            .into_iter()
            .map(|(scope, m)| RunItem {
                mac: m.clone(),
                origin: origin_label(p, scope),
            })
            .collect();
        let this = cx.weak_entity();
        macros_ui::open_runner(window, cx, items, move |mac, several, window, cx| {
            this.update(cx, |app, cx| app.start_macro(mac, several, window, cx))
                .ok();
        });
    }

    /// A macro shortcut: runs the focused session's macro on that key.
    /// Without one the keystroke goes on to the terminal.
    fn macro_shortcut(&mut self, keys: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(term) = self.focused_terminal(cx) else {
            cx.propagate();
            return;
        };
        let conn = term.read(cx).target().map(|t| t.conn.id);
        let p = &self.workspace.read(cx).profile;
        let Some(mac) = macros::by_shortcut(&macros::for_connection(p, conn), keys).cloned() else {
            cx.propagate();
            return;
        };
        if term.read(cx).is_connected() {
            let focus = term.read(cx).focus_handle().clone();
            deliver(vec![term], mac, Some(focus), window, cx);
        }
    }

    /// Sends `mac` to the focused session, or (`several`, or no session
    /// focused) to the sessions the user picks, after a confirmation when
    /// more than one receives it.
    fn start_macro(
        &mut self,
        mac: Macro,
        several: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self
            .focused_terminal(cx)
            .filter(|t| t.read(cx).is_connected());
        let refocus = focused.as_ref().map(|t| t.read(cx).focus_handle().clone());
        if !several && let Some(t) = focused {
            deliver(vec![t], mac, refocus, window, cx);
            return;
        }
        let mut sessions = self.terminal_views(cx);
        sessions.retain(|t| t.read(cx).is_connected());
        if sessions.is_empty() {
            window.push_notification(t!("macros.no_session").to_string(), cx);
            return;
        }
        let names = session_names(&sessions, cx);
        macros_ui::choose_targets(window, cx, names.clone(), move |chosen, window, cx| {
            let targets: Vec<Entity<TerminalView>> =
                chosen.iter().map(|i| sessions[*i].clone()).collect();
            // "Ask before running" lists the sessions in its own dialog.
            if targets.len() < 2 || macros::needs_confirm(&mac, &[]) {
                deliver(targets, mac.clone(), refocus.clone(), window, cx);
                return;
            }
            let list: Vec<&str> = chosen.iter().map(|i| names[*i].as_str()).collect();
            let (mac, refocus) = (mac.clone(), refocus.clone());
            dialogs::confirm(
                window,
                cx,
                t!("macros.confirm_title", count = targets.len()).to_string(),
                t!(
                    "macros.confirm_body",
                    name = macros_ui::label(&mac),
                    list = list.join(", ")
                )
                .to_string(),
                t!("macros.send").to_string(),
                move |window, cx| {
                    deliver(targets.clone(), mac.clone(), refocus.clone(), window, cx)
                },
            );
        });
    }

    /// Custom title bar: logo, title of the active view, the settings
    /// search while the settings tab is shown, window controls.
    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted) = (theme.foreground, theme.muted_foreground);
        let active = if self.welcome.is_some() {
            None
        } else {
            self.tabs
                .read(cx)
                .active_tab()
                .map(|m| (m.title.clone(), m.kind))
        };
        // The settings page has its search field up here, next to the title.
        let search = match &active {
            Some((_, PaneKind::Settings)) => self
                .settings
                .as_ref()
                .and_then(WeakEntity::upgrade)
                .map(|s| s.read(cx).search_input().clone()),
            _ => None,
        };
        let title = div()
            .h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .text_sm()
            .child(img(icons::LOGO).flex_none().size(px(16.)).mr_1())
            .map(|d| match active {
                Some((title, kind)) => d
                    .child(kind.icon().small().flex_none().text_color(muted))
                    .child(div().min_w_0().truncate().text_color(fg).child(title)),
                None => d.child(
                    div()
                        .text_color(fg)
                        .child(t!("app.window_title").to_string()),
                ),
            });
        TitleBar::new()
            .border_b_0()
            .child(title)
            .when_some(search, |bar, search| {
                bar.child(
                    // Occludes the drag area so clicks reach the field.
                    div()
                        .id("title-search")
                        .occlude()
                        .flex_shrink(1.)
                        .w(px(440.))
                        .min_w(px(160.))
                        .child(
                            Input::new(&search).small().cleanable(true).prefix(
                                gpui_component::Icon::new(IconName::Search)
                                    .small()
                                    .text_color(muted),
                            ),
                        ),
                )
            })
            .child(div().flex_1())
    }

    /// The bar for files that could not be loaded. If one of them is read-only
    /// it has a "Retry" button, otherwise the bar can just be closed.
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
                    Self::banner_retry(cx)
                } else {
                    Self::banner_dismiss(cx)
                }),
        )
    }

    /// Window-wide commands that the app itself handles.
    fn window_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(|this, _: &cmd::NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(
                cx.listener(|this, _: &cmd::DuplicateTab, window, cx| {
                    this.duplicate_tab(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &cmd::FocusSearch, window, cx| this.focus_search(window, cx)),
            )
            .on_action(cx.listener(|this, _: &cmd::NewConnection, window, cx| {
                this.new_connection(None, window, cx)
            }))
            .on_action(cx.listener(|this, a: &EditConnection, window, cx| {
                if let Some(conn) = this.connection(a.id, cx) {
                    this.open_editor(conn, false, None, Some(a.id), window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &cmd::RunMacro, window, cx| this.run_macro_popup(window, cx)),
            )
            .on_action(cx.listener(|this, _: &cmd::QuickConnect, window, cx| {
                this.quick.update(cx, |q, cx| q.focus(window, cx))
            }))
            .on_action(cx.listener(|this, a: &SaveQuickConnection, window, cx| {
                this.open_editor(a.conn.clone(), true, None, None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &cmd::NewLocalTab, window, cx| {
                this.open_local_shell(None, None, window, cx)
            }))
            .on_action(cx.listener(|this, a: &cmd::OpenLocalShell, window, cx| {
                let id = crate::local::ShellId::parse(&a.id);
                this.open_local_shell(id, None, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &cmd::ToggleFiles, window, cx| this.toggle_files(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &cmd::ShellIntegrationHelp, window, cx| {
                    let font = this.workspace.read(cx).config.settings.font_family.clone();
                    crate::ui::shell_help::open(font.into(), window, cx)
                }),
            )
            .on_action(cx.listener(|this, a: &cmd::MacroKey, window, cx| {
                this.macro_shortcut(&a.keys, window, cx)
            }))
            .on_action(cx.listener(|this, _: &cmd::CommandPalette, window, cx| {
                this.open_palette(window, cx)
            }))
            .on_action(cx.listener(|this, _: &cmd::OpenSettings, window, cx| {
                this.open_settings(None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenTools, window, cx| {
                this.open_tools(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenToolsRight, window, cx| {
                this.open_tools_at(Place::Split(Axis::Horizontal), window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenToolsBelow, window, cx| {
                this.open_tools_at(Place::Split(Axis::Vertical), window, cx);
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
    }

    /// Reads the files again, for problems the user fixes outside Rift.
    fn banner_retry(cx: &mut Context<Self>) -> Button {
        Button::new("banner-retry")
            .small()
            .label(t!("app.banner.retry").to_string())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.workspace.update(cx, |ws, cx| {
                    ws.reload();
                    cx.notify();
                });
            }))
    }

    /// Closes the banners of files that were moved away.
    fn banner_dismiss(cx: &mut Context<Self>) -> Button {
        Button::new("banner-dismiss")
            .ghost()
            .xsmall()
            .icon(IconName::Close)
            .tooltip(t!("app.banner.dismiss").to_string())
            .accessibility_label(t!("app.banner.dismiss").to_string())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.workspace.update(cx, |ws, cx| {
                    ws.dismiss_moved();
                    cx.notify();
                });
            }))
    }
}

/// Logs the time from process start to the first painted frame.
fn log_first_frame() {
    let age = crate::platform::process_age().unwrap_or(Duration::ZERO);
    eprintln!("first frame after {} ms", age.as_millis());
}

impl Render for RiftApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // From the command line. The dialog needs the window's root view, which
        // exists after this first render.
        if let Some(url) = self.pending_link.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.handle_link(&url, window, cx)
            });
        }
        let probe = first_frame_probe(self.painted.clone());
        if let Some(welcome) = self.welcome.clone() {
            // No window shortcuts while the welcome page is up.
            return div()
                .relative()
                .v_flex()
                .size_full()
                .child(super::menu::layer(window, cx))
                .children(self.render_background(cx))
                .child(self.render_title_bar(cx))
                .child(div().flex_1().min_h_0().child(welcome))
                .child(probe)
                .into_any_element();
        }
        self.place_notifications(cx);
        // No background on the root so the Mica material (or the background
        // picture, drawn first) shows through.
        div()
            .relative()
            .v_flex()
            .size_full()
            .child(super::menu::layer(window, cx))
            .children(self.render_background(cx))
            .key_context("Rift")
            .map(|root| Self::window_actions(root, cx))
            .map(|root| tab_actions(root, &self.tabs))
            .map(|root| pane_actions(root, &self.tabs))
            .child(self.render_title_bar(cx))
            .children(self.render_banners(cx))
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.sidebar.clone())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .v_flex()
                            .child(div().flex_1().min_h_0().child(self.tabs.clone()))
                            .child(self.status_bar.clone()),
                    ),
            )
            .child(probe)
            .into_any_element()
    }
}

/// Size of the window's display in physical pixels (the background picture
/// is cached at that size).
fn screen_pixels(window: &Window, cx: &App) -> (u32, u32) {
    let size = window
        .display(cx)
        .map(|d| d.bounds().size)
        .unwrap_or_else(|| window.viewport_size());
    let scale = window.scale_factor();
    (
        (f32::from(size.width) * scale).round() as u32,
        (f32::from(size.height) * scale).round() as u32,
    )
}

/// Invisible element that logs the first painted frame.
fn first_frame_probe(painted: Rc<Cell<bool>>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, _, _| {
            if !painted.replace(true) {
                log_first_frame();
            }
        },
    )
    .absolute()
    .size_0()
}

/// Binds the macro shortcuts of the profile (only rebinds when they or
/// the keymap changed).
fn sync_macro_keys(workspace: &Entity<Workspace>, cx: &mut App) {
    let ws = workspace.read(cx);
    let keys = macros::shortcuts(&ws.profile);
    let settings = ws.config.settings.clone();
    crate::keymap::rebind(&settings, &keys, cx);
}

/// Where a macro in the run list comes from.
fn origin_label(p: &Profile, scope: Scope) -> String {
    match scope {
        Scope::Connection(_) => t!("macros.origin.connection").to_string(),
        Scope::Folder(id) => p
            .folders
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.name.clone())
            .unwrap_or_default(),
        Scope::Global => t!("macros.origin.global").to_string(),
    }
}

/// "name (user@host)" per session; repeated names get "#2", "#3".
fn session_names(sessions: &[Entity<TerminalView>], cx: &App) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    sessions
        .iter()
        .map(|t| {
            let v = t.read(cx).macro_vars();
            let base = if v.user.is_empty() {
                format!("{} ({})", v.name, v.host)
            } else {
                format!("{} ({}@{})", v.name, v.user, v.host)
            };
            let n = seen.entry(base.clone()).or_default();
            *n += 1;
            if *n > 1 { format!("{base} #{n}") } else { base }
        })
        .collect()
}

/// Asks for the `{input:...}` values (if any), then, for a macro with
/// "Ask before running", shows the final text and waits for Run, then types
/// `mac` into every target with its own placeholder values, and gives
/// `refocus` the focus back (dialogs took it).
fn deliver(
    targets: Vec<Entity<TerminalView>>,
    mac: Macro,
    refocus: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    let labels = macros::inputs(&mac.text);
    let title = t!("macros.inputs_title", name = macros_ui::label(&mac)).to_string();
    let names = session_names(&targets, cx);
    // Exactly the bytes computed below are typed, the same ones the
    // confirmation shows.
    let send = {
        let targets = targets.clone();
        Rc::new(move |sent: &[Vec<u8>], window: &mut Window, cx: &mut App| {
            for (t, bytes) in targets.iter().zip(sent) {
                t.update(cx, |t, cx| t.send_macro(bytes.clone(), cx));
            }
            if let Some(f) = refocus.clone() {
                window.defer(cx, move |window, cx| window.focus(&f, cx));
            }
        })
    };
    let run = move |values: HashMap<String, String>, window: &mut Window, cx: &mut App| {
        let sent: Vec<Vec<u8>> = targets
            .iter()
            .map(|t| macros::sent_bytes(&mac, &t.read(cx).macro_vars(), &values))
            .collect();
        if !macros::needs_confirm(&mac, &sent) {
            send(&sent, window, cx);
            return;
        }
        let list: Vec<(String, Vec<u8>)> = names.iter().cloned().zip(sent.clone()).collect();
        let send = send.clone();
        macros_ui::confirm_run(
            window,
            cx,
            macros_ui::label(&mac),
            macros::preview(&list),
            move |window, cx| send(&sent, window, cx),
        );
    };
    if labels.is_empty() {
        run(HashMap::new(), window, cx);
        return;
    }
    macros_ui::ask_inputs(window, cx, title, labels, run);
}

/// Commands for whole tabs: close, cycle, go to tab 1 to 9.
fn tab_actions(root: Div, tabs: &Entity<TabsView>) -> Div {
    root.on_action(tab_action(tabs, |t, cx, _: &cmd::CloseTab| {
        t.close_active_tab(cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::ClosePane| {
        t.close_focused_pane(cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::NextTab| t.cycle(1, cx)))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::PrevTab| t.cycle(-1, cx)))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab1| {
        t.activate(0, cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab2| {
        t.activate(1, cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab3| {
        t.activate(2, cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab4| {
        t.activate(3, cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab5| {
        t.activate(4, cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab6| {
        t.activate(5, cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab7| {
        t.activate(6, cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab8| {
        t.activate(7, cx)
    }))
    .on_action(tab_action(tabs, |t, cx, _: &cmd::GotoTab9| {
        t.activate(8, cx)
    }))
}

/// Commands for the panes of the active tab: focus, resize, maximize.
fn pane_actions(root: Div, tabs: &Entity<TabsView>) -> Div {
    root.on_action(pane_action(tabs, |t, cx, _: &cmd::FocusLeft| {
        t.focus_dir(Direction::Left, cx)
    }))
    .on_action(pane_action(tabs, |t, cx, _: &cmd::FocusRight| {
        t.focus_dir(Direction::Right, cx)
    }))
    .on_action(pane_action(tabs, |t, cx, _: &cmd::FocusUp| {
        t.focus_dir(Direction::Up, cx)
    }))
    .on_action(pane_action(tabs, |t, cx, _: &cmd::FocusDown| {
        t.focus_dir(Direction::Down, cx)
    }))
    .on_action(pane_action(tabs, |t, cx, _: &cmd::ResizePaneLeft| {
        t.resize(Direction::Left, cx)
    }))
    .on_action(pane_action(tabs, |t, cx, _: &cmd::ResizePaneRight| {
        t.resize(Direction::Right, cx)
    }))
    .on_action(pane_action(tabs, |t, cx, _: &cmd::ResizePaneUp| {
        t.resize(Direction::Up, cx)
    }))
    .on_action(pane_action(tabs, |t, cx, _: &cmd::ResizePaneDown| {
        t.resize(Direction::Down, cx)
    }))
    .on_action(pane_action(tabs, |t, cx, _: &cmd::TogglePaneZoom| {
        t.toggle_zoom(cx)
    }))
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

/// Like [`tab_action`] for pane focus and resize: when there is no pane or
/// divider in that direction the keystroke goes on to the terminal (Alt+arrows
/// are word movement in many shells), instead of being swallowed.
fn pane_action<A: gpui::Action>(
    tabs: &Entity<TabsView>,
    f: impl Fn(&mut TabsView, &mut Context<TabsView>, &A) -> bool + 'static,
) -> impl Fn(&A, &mut Window, &mut gpui::App) + 'static {
    let tabs = tabs.downgrade();
    move |action, _, cx| {
        let done = tabs.update(cx, |t, cx| f(t, cx, action)).unwrap_or(false);
        if !done {
            cx.propagate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Connection, Credentials};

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
    fn failed_auto_update_leaves_a_running_install_alone() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        assert!(ws.begin_install());
        ws.auto_update_failed("offline".into());
        assert!(ws.installing());
        assert!(!ws.begin_install());
        // Without a running install the reason is shown, and a new try works.
        ws.install = None;
        ws.auto_update_failed("offline".into());
        assert!(matches!(&ws.install, Some(Install::Failed(e)) if e == "offline"));
        assert!(ws.begin_install());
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

    fn ident(name: &str, auth: Auth, key: Option<&str>) -> Identity {
        Identity {
            name: name.into(),
            login: crate::model::Login {
                auth,
                public_key: key.map(Into::into),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn upsert_replaces_by_id_or_inserts_after() {
        let mut p = Profile::default();
        let (a, b) = (conn("a"), conn("b"));
        upsert_connection(&mut p, a.clone(), None);
        upsert_connection(&mut p, b.clone(), None);
        // A retry of the same save replaces, never adds a second entry.
        let mut a2 = a.clone();
        a2.host = "new".into();
        upsert_connection(&mut p, a2.clone(), None);
        upsert_connection(&mut p, a2, None);
        assert_eq!(p.connections.len(), 2);
        assert_eq!(p.connections[0].host, "new");
        // A duplicate goes right after its original.
        let copy = duplicate_of(&a, " (copy)");
        upsert_connection(&mut p, copy.clone(), Some(a.id));
        let ids: Vec<Uuid> = p.connections.iter().map(|c| c.id).collect();
        assert_eq!(ids, [a.id, copy.id, b.id]);
    }

    #[test]
    fn identity_delete_moves_connections_in_the_same_save() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        let mut id = ident("k", Auth::Agent, None);
        id.login.username = "deploy".into();
        let mut c = conn("x");
        c.credentials = Credentials::Identity { id: id.id };
        ws.edit_profile(|p| {
            p.identities.push(id.clone());
            p.connections.push(c);
        })
        .unwrap();
        ws.edit_profile(|p| p.remove_identity(id.id)).unwrap();
        let saved = store::load::<Profile>(&store::profile_path(d.path(), "default")).into_value();
        assert!(saved.identities.is_empty());
        assert_eq!(
            saved.connections[0].credentials,
            Credentials::Own(crate::model::Login {
                username: "deploy".into(),
                ..Default::default()
            })
        );
    }

    #[test]
    fn profile_duplicate_copies_identity_secrets_to_new_ids() {
        let d = tempfile::tempdir().unwrap();
        let owned = crate::secrets::TestSecrets::default();
        let mut ws = workspace(d.path());
        let id = ident(
            "stored",
            Auth::Key {
                source: KeySource::Imported,
                save_passphrase: false,
            },
            None,
        );
        owned.own(id.id);
        let mut c = conn("x");
        c.credentials = Credentials::Identity { id: id.id };
        ws.edit_profile(|p| {
            p.identities.push(id.clone());
            p.connections.push(c);
        })
        .unwrap();
        let key = zeroize::Zeroizing::new("PRIVATE KEY TEXT".to_string());
        crate::secrets::put(id.id, crate::secrets::SecretKind::PrivateKey, &key).unwrap();
        ws.duplicate_profile("default", "copy").unwrap();
        let copy = store::load::<Profile>(&store::profile_path(d.path(), "copy")).into_value();
        for o in copy.secret_owners() {
            owned.own(o);
        }
        let new_id = copy.identities[0].id;
        assert_ne!(new_id, id.id);
        assert_eq!(
            copy.connections[0].credentials,
            Credentials::Identity { id: new_id }
        );
        let copied = crate::secrets::get(new_id, crate::secrets::SecretKind::PrivateKey)
            .unwrap()
            .unwrap();
        assert_eq!(copied.as_str(), key.as_str());
    }

    #[test]
    fn converted_profile_copies_secrets_of_split_identities() {
        let d = tempfile::tempdir().unwrap();
        let owned = crate::secrets::TestSecrets::default();
        let shared = Uuid::new_v4();
        owned.own(shared);
        let v1 = format!(
            r#"version = 1
[[identities]]
id = "{shared}"
name = "k"
[identities.kind]
type = "imported"
[[connections]]
host = "a"
user = "root"
identity = "{shared}"
[[connections]]
host = "b"
user = "admin"
identity = "{shared}"
"#
        );
        std::fs::create_dir_all(d.path().join("profiles")).unwrap();
        std::fs::write(store::profile_path(d.path(), "default"), v1).unwrap();
        let key = zeroize::Zeroizing::new("KEY".to_string());
        crate::secrets::put(shared, crate::secrets::SecretKind::PrivateKey, &key).unwrap();
        let ws = workspace(d.path());
        assert_eq!(ws.profile.identities.len(), 2);
        let copy = ws.profile.identities[1].id;
        owned.own(copy);
        assert!(ws.profile.migrated_secrets.is_empty());
        let got = crate::secrets::get(copy, crate::secrets::SecretKind::PrivateKey)
            .unwrap()
            .unwrap();
        assert_eq!(got.as_str(), "KEY");
        // Saved right away: loading again keeps the copy's id.
        let again = store::load::<Profile>(&store::profile_path(d.path(), "default")).into_value();
        assert_eq!(again.version, crate::model::PROFILE_VERSION);
        assert_eq!(again.identities[1].id, copy);
    }

    #[test]
    fn merge_skips_known_keys() {
        let path = |n: &str| Auth::Key {
            source: KeySource::File {
                path: PathBuf::from(n),
            },
            save_passphrase: false,
        };
        let mut list = vec![
            ident("a", path("C:\\k\\id_a"), Some("ssh-ed25519 AAAA a")),
            ident("agent", Auth::Agent, Some("ssh-ed25519 BBBB")),
        ];
        let new = vec![
            // Same file again.
            ident("a again", path("C:\\k\\id_a"), None),
            // Same public key as the agent entry (file of that key).
            ident("b", path("C:\\k\\id_b"), Some("ssh-ed25519 BBBB ")),
            // New, twice in the same batch.
            ident("c", path("C:\\k\\id_c"), Some("ssh-ed25519 CCCC")),
            ident("c agent", Auth::Agent, Some("ssh-ed25519 CCCC")),
            // Agent identity without a key is never a duplicate by key.
            ident("plain agent", Auth::Agent, None),
        ];
        assert_eq!(merge_identities(&mut list, new), 2);
        let names: Vec<&str> = list.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["a", "agent", "c", "plain agent"]);
    }

    #[test]
    fn rename_active_profile_follows_and_keeps_content() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        // The active profile has no file yet; renaming writes it first.
        ws.profile.connections.push(conn("a"));
        ws.rename_profile("default", "home").unwrap();
        assert_eq!(ws.profile_name, "home");
        assert!(!store::profile_path(d.path(), "default").exists());
        let cfg = store::load::<Config>(&d.path().join("config.toml")).into_value();
        assert_eq!(cfg.active_profile, "home");
        let saved = store::load::<Profile>(&store::profile_path(d.path(), "home")).into_value();
        assert_eq!(saved.connections.len(), 1);
        ws.duplicate_profile("home", "copy").unwrap();
        assert!(ws.delete_profile("home").is_err(), "active one is refused");
        ws.delete_profile("copy").unwrap();
        assert_eq!(ws.profile_names(), ["home"]);
    }

    /// First run, welcome page moves the config folder onto a folder that
    /// already holds Rift data: it must be loaded, not overwritten.
    #[test]
    fn welcome_move_onto_existing_data_keeps_it() {
        let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut cfg = Config::default();
        cfg.settings.keymap_preset = crate::model::KeymapPreset::Tmux;
        store::save(&new.path().join("config.toml"), &cfg).unwrap();
        let mut existing = Profile::default();
        existing.connections.push(conn("server"));
        store::save(&store::profile_path(new.path(), "default"), &existing).unwrap();

        let mut ws = workspace(old.path());
        let foreign = ws.target_has_foreign_config(new.path());
        assert!(foreign);
        let key = Identity {
            name: "id_ed25519".into(),
            login: crate::model::Login {
                public_key: Some("ssh-ed25519 AAAA".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let (errors, kept) = ws.apply_welcome(
            Some(Ok(new.path().to_path_buf())),
            foreign,
            Settings::default(),
            vec![key],
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert!(kept);

        let cfg = store::load::<Config>(&new.path().join("config.toml")).into_value();
        assert_eq!(cfg.settings.keymap_preset, crate::model::KeymapPreset::Tmux);
        let saved =
            store::load::<Profile>(&store::profile_path(new.path(), "default")).into_value();
        assert_eq!(saved.connections.len(), 1, "connections must survive");
        assert_eq!(saved.identities.len(), 1, "chosen key is added");
        assert_eq!(ws.profile, saved);
    }

    #[test]
    fn welcome_move_onto_empty_folder_applies_choices() {
        let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut ws = workspace(old.path());
        let foreign = ws.target_has_foreign_config(new.path());
        let settings = Settings {
            font_size: 17.0,
            ..Default::default()
        };
        let (errors, kept) = ws.apply_welcome(
            Some(Ok(new.path().to_path_buf())),
            foreign,
            settings,
            vec![],
        );
        assert!(errors.is_empty() && !kept);
        let cfg = store::load::<Config>(&new.path().join("config.toml")).into_value();
        assert_eq!(cfg.settings.font_size, 17.0);
    }

    /// The active profile has no file (its corrupt file was moved away):
    /// another profile must not take its name, or the in-memory empty
    /// profile is saved over the moved data later.
    #[test]
    fn profile_ops_refuse_the_active_name_without_file() {
        let d = tempfile::tempdir().unwrap();
        let mut work = Profile::default();
        work.connections.push(conn("a"));
        store::save(&store::profile_path(d.path(), "work"), &work).unwrap();
        let mut ws = workspace(d.path());
        assert!(!store::profile_path(d.path(), "default").exists());

        let err = ws.rename_profile("work", "default").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(ws.rename_profile("work", "DEFAULT").is_err());
        let err = ws.duplicate_profile("work", "default").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(store::profile_path(d.path(), "work").exists());
        assert!(!store::profile_path(d.path(), "default").exists());
    }

    #[test]
    fn move_resaves_memory_into_the_new_folder() {
        let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut ws = workspace(old.path());
        ws.edit_profile(|p| p.connections.push(conn("a"))).unwrap();
        ws.save_config().unwrap();
        // The move copied this state, then an edit landed in the old folder.
        std::fs::copy(
            old.path().join("config.toml"),
            new.path().join("config.toml"),
        )
        .unwrap();
        std::fs::create_dir(new.path().join("profiles")).unwrap();
        std::fs::copy(
            store::profile_path(old.path(), "default"),
            store::profile_path(new.path(), "default"),
        )
        .unwrap();
        ws.edit_profile(|p| p.connections.push(conn("b"))).unwrap();

        ws.moved_to(new.path().to_path_buf()).unwrap();
        let saved =
            store::load::<Profile>(&store::profile_path(new.path(), "default")).into_value();
        assert_eq!(saved.connections.len(), 2);
    }

    #[test]
    fn rename_active_profile_rolls_back_if_config_save_fails() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        // A folder in place of config.toml: loading worked, saving fails.
        std::fs::create_dir(d.path().join("config.toml")).unwrap();
        assert!(ws.rename_profile("default", "home").is_err());
        assert_eq!(ws.profile_name, "default");
        assert_eq!(ws.config.active_profile, "default");
        assert!(store::profile_path(d.path(), "default").exists());
        assert!(!store::profile_path(d.path(), "home").exists());
    }

    #[test]
    fn rename_active_profile_needs_writable_config() {
        let d = tempfile::tempdir().unwrap();
        // Unreadable config.toml (a folder): read-only for this session.
        std::fs::create_dir(d.path().join("config.toml")).unwrap();
        let mut ws = workspace(d.path());
        assert!(!ws.config_writable());
        assert!(ws.rename_profile("default", "home").is_err());
        assert_eq!(ws.profile_name, "default");
        assert!(!store::profile_path(d.path(), "home").exists());
    }

    #[test]
    fn settings_edit_saves_only_on_change() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        assert!(ws.edit_settings(|_| {}).is_none());
        assert!(!d.path().join("config.toml").exists());
        let write = ws.edit_settings(|s| s.font_size = 17.0).unwrap().unwrap();
        // Queued, not written on the calling (UI) thread.
        assert!(!d.path().join("config.toml").exists());
        write.run().unwrap();
        let cfg = store::load::<Config>(&d.path().join("config.toml")).into_value();
        assert_eq!(cfg.settings.font_size, 17.0);
    }

    #[test]
    fn queued_config_writes_keep_the_newest() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("config.toml");
        let mut ws = workspace(d.path());
        let first = ws.edit_settings(|s| s.font_size = 17.0).unwrap().unwrap();
        let second = ws.edit_settings(|s| s.font_size = 18.0).unwrap().unwrap();
        // The older job runs last, as on a busy thread pool: still the newest.
        second.run().unwrap();
        first.run().unwrap();
        let size = |p: &Path| store::load::<Config>(p).into_value().settings.font_size;
        assert_eq!(size(&path), 18.0);
        // A direct save drops what is queued, so it is not overwritten later.
        let stale = ws.edit_settings(|s| s.font_size = 19.0).unwrap().unwrap();
        ws.config.settings.font_size = 20.0;
        ws.save_config().unwrap();
        stale.run().unwrap();
        assert_eq!(size(&path), 20.0);
        // Quit: nothing left to write is fine.
        ws.pending_config_write().run().unwrap();
    }

    #[test]
    fn profile_switch_is_not_undone_by_an_older_queued_write() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        // Queued while "default" is active, written only after the switch.
        let stale = ws.edit_settings(|s| s.font_size = 17.0).unwrap().unwrap();
        ws.switch_profile("other").unwrap();
        stale.run().unwrap();
        let saved = store::load::<Config>(&d.path().join("config.toml"));
        assert_eq!(saved.value().active_profile, "other");
        assert_eq!(saved.value().settings.font_size, 17.0);
    }

    #[test]
    fn read_only_config_queues_nothing() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("config.toml")).unwrap();
        let mut ws = workspace(d.path());
        assert!(ws.edit_settings(|s| s.font_size = 17.0).unwrap().is_err());
        assert_eq!(ws.config.settings.font_size, 17.0);
    }

    #[test]
    fn plain_ftp_warns_until_confirmed() {
        use crate::model::Protocol;
        let once = PlainFtpWarning::OncePerRun;
        let mut c = conn("x");
        let mut confirmed = HashSet::new();
        assert!(
            !needs_plain_warning(&c, once, &confirmed),
            "SSH never warns"
        );
        c.protocol = Protocol::Ftps;
        assert!(
            !needs_plain_warning(&c, once, &confirmed),
            "FTPS is encrypted"
        );
        c.protocol = Protocol::Ftp;
        assert!(needs_plain_warning(&c, once, &confirmed));
        confirmed.insert(c.id);
        assert!(!needs_plain_warning(&c, once, &confirmed));
        let other = Connection {
            protocol: Protocol::Ftp,
            ..conn("y")
        };
        assert!(
            needs_plain_warning(&other, once, &confirmed),
            "per connection"
        );
    }

    #[test]
    fn plain_ftp_warning_follows_setting_and_connection() {
        use crate::model::Protocol;
        let mut c = Connection {
            protocol: Protocol::Ftp,
            ..conn("x")
        };
        let mut confirmed = HashSet::new();
        assert!(needs_plain_warning(&c, PlainFtpWarning::Always, &confirmed));
        assert!(!needs_plain_warning(&c, PlainFtpWarning::Never, &confirmed));
        confirmed.insert(c.id);
        assert!(
            needs_plain_warning(&c, PlainFtpWarning::Always, &confirmed),
            "every connect, even after a yes"
        );
        // "Don't ask again" on the connection wins over every mode.
        c.skip_plain_warning = true;
        confirmed.clear();
        for mode in [
            PlainFtpWarning::Always,
            PlainFtpWarning::OncePerRun,
            PlainFtpWarning::Never,
        ] {
            assert!(!needs_plain_warning(&c, mode, &confirmed), "{mode:?}");
        }
    }

    #[test]
    fn skip_plain_warning_is_saved_on_the_connection() {
        use crate::model::Protocol;
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        let c = Connection {
            protocol: Protocol::Ftp,
            ..conn("x")
        };
        let id = c.id;
        ws.edit_profile(|p| p.connections.push(c)).unwrap();
        ws.edit_profile(|p| p.connections[0].skip_plain_warning = true)
            .unwrap();
        let again = workspace(d.path());
        let saved = again.profile.connections.iter().find(|c| c.id == id);
        assert!(saved.unwrap().skip_plain_warning);
    }

    #[test]
    fn target_resolves_identity() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        let ident = crate::model::Identity::default();
        let mut c = conn("x");
        c.credentials = Credentials::Identity { id: ident.id };
        let id = c.id;
        ws.edit_profile(|p| {
            p.identities.push(ident.clone());
            p.connections.push(c);
        })
        .unwrap();
        let t = ws.target(id).unwrap();
        assert_eq!(t.login.owner, ident.id);
        assert_eq!(t.login.login, ident.login);
        assert!(ws.target(Uuid::new_v4()).is_none());
    }

    #[test]
    fn ftp_target_skips_identity_without_password() {
        use crate::model::Protocol;
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        let mut ident = crate::model::Identity::default();
        ident.login.username = "deploy".into();
        ident.login.auth = Auth::Agent;
        let mut c = conn("x");
        c.protocol = Protocol::Ftps;
        c.credentials = Credentials::Identity { id: ident.id };
        let id = c.id;
        ws.edit_profile(|p| {
            p.identities.push(ident.clone());
            p.connections.push(c);
        })
        .unwrap();
        let t = ws.target(id).unwrap();
        assert_eq!(t.login.owner, id, "never the identity's secrets");
        assert_eq!(t.login.login.username, "deploy");
        assert_eq!(t.login.login.auth, Auth::Password { save: false });
        // With a password the identity is used as is.
        ws.edit_profile(|p| p.identities[0].login.auth = Auth::Password { save: true })
            .unwrap();
        assert_eq!(ws.target(id).unwrap().login.owner, ident.id);
    }

    #[test]
    fn target_resolves_jump_hosts_and_rejects_cycles() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = workspace(d.path());
        let ident = crate::model::Identity::default();
        let mut bastion = conn("bastion");
        bastion.credentials = Credentials::Identity { id: ident.id };
        let mut db = conn("db");
        db.jump_host = Some(bastion.id);
        let (bastion_id, db_id) = (bastion.id, db.id);
        ws.edit_profile(|p| {
            p.identities.push(ident.clone());
            p.connections.push(bastion);
            p.connections.push(db);
        })
        .unwrap();
        let t = ws.target(db_id).unwrap();
        let jumps = t.jumps.as_ref().unwrap();
        assert_eq!(jumps.len(), 1);
        assert_eq!(jumps[0].conn.id, bastion_id);
        // Each hop logs in with its own credentials.
        assert_eq!(jumps[0].login.owner, ident.id);

        ws.edit_profile(|p| p.connections[0].jump_host = Some(db_id))
            .unwrap();
        let t = ws.target(db_id).unwrap();
        let reason = t.jumps.as_ref().unwrap_err();
        assert_eq!(reason.kind, crate::ssh::error::ErrorKind::JumpConfig);
        // Starting it fails at once, without a runtime or network.
        let (_h, mut rx) = t.start((80, 24));
        match rx.try_recv() {
            Ok(crate::ssh::SessionEvent::Closed { reason }) => {
                assert_eq!(reason.kind, crate::ssh::error::ErrorKind::JumpConfig);
                assert!(
                    reason.details_text().contains("db -> bastion -> db"),
                    "{reason:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }
}
