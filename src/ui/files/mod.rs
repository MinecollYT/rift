//! The file panel: browse, transfer and edit remote files. The files come over
//! SFTP, on the session of the SSH terminal next to it or on the files-only
//! session of an SFTP connection, or over FTP/FTPS. See [`Source`].
//!
//! All network work runs on the SSH runtime, this view only keeps state.
//! Browsing and transfers use separate connections (a second SFTP channel, or a
//! second FTP login with the password already given), so the listing stays
//! usable while a large file moves.
//!
//! How the parts work together:
//!
//! - [`FilePanelView::connect`] opens the browse connection, then `load` fills
//!   `entries`. `rebuild` filters and sorts them into `rows`, which is what the
//!   list shows and what `selected` and `cursor` count in.
//! - Uploads, downloads and edits become [`Job`]s in a queue that runs one at a
//!   time, see `jobs.rs`. Nothing on either side is replaced without a
//!   question.
//! - A file opened in an editor is a local copy that is looked at regularly.
//!   When it was saved, an upload is queued.
//!
//! Names and paths from the server are untrusted: see `transfer::path` and
//! `transfer::edit`.

mod jobs;
mod perms_dialog;

use std::cell::Cell;
use std::collections::{BTreeSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EntityId, ExternalPaths,
    FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement, PathPromptOptions, Pixels, Render, Role, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, UniformListScrollHandle,
    WeakEntity, Window, canvas, div, prelude::FluentBuilder as _, px, relative, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _,
};
use rust_i18n::t;
use tokio::sync::{Mutex, oneshot};
use zeroize::Zeroizing;

use self::jobs::{Job, JobKind, JobState, Outcome};
use super::app::Workspace;
use super::dialogs;
use super::icons::RiftIcon;
use super::menu::{ContextMenuExt as _, DropdownMenuExt as _, Menu, MenuItem};
use crate::credentials::Resolved;
use crate::model::{Auth, Connection};
use crate::secrets::{self, SecretKind};
use crate::ssh::runtime;
use crate::term::osc7::{Cwd, CwdSignal};
use crate::term::view::{SessionChanged, TerminalView};
use crate::transfer::edit::{self, LocalStamp, RemoteStamp, SaveWatch};
use crate::transfer::ftp::FtpTarget;
use crate::transfer::listing::{self, SortKey};
use crate::transfer::perms::{self, Accounts, PermState};
use crate::transfer::remote::{AttrChange, Opener, Remote};
use crate::transfer::{Entry, EntryKind, FileTransfer as _, TransferError, path};
use crate::ui::notice::{self, Tone};

/// Height of the header and of each row.
const ROW_H: f32 = 26.;
/// Rows Page up and Page down move the cursor by.
const PAGE_ROWS: isize = 10;
/// Column widths, shared by the header, the rows and [`columns_for`].
const SIZE_W: f32 = 70.;
const MODIFIED_W: f32 = 120.;
const PERMS_W: f32 = 84.;
/// Owner and group each.
const OWNER_W: f32 = 80.;
/// Gap between two columns (`gap_2`).
const COL_GAP: f32 = 8.;
/// How often the progress is redrawn while a job runs.
const TICK: Duration = Duration::from_millis(250);
/// Password prompts before an FTP login gives up.
const LOGIN_ATTEMPTS: usize = 3;
/// Width of one toolbar icon button, gap included.
const TOOL_W: f32 = 30.;
/// The path bar keeps at least this much of the toolbar.
const PATH_MIN_W: f32 = 140.;

/// Runs `fut` on the SSH runtime. The receiver can be awaited anywhere; it gets
/// an error if the task ended without a result.
fn on_runtime<T: Send + 'static>(
    fut: impl Future<Output = T> + Send + 'static,
) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    runtime::get().spawn(async move {
        let _ = tx.send(fut.await);
    });
    rx
}

/// Opens a connection and asks for the login folder ("/" if the server
/// does not tell).
async fn open_home(opener: Opener) -> Result<(Remote, String), TransferError> {
    let mut remote = opener.open().await?;
    let home = remote.home().await.unwrap_or_else(|_| "/".into());
    Ok((remote, home))
}

/// Where the files of a panel come from.
pub enum Source {
    /// SFTP on this terminal's session.
    Ssh(WeakEntity<TerminalView>),
    /// SFTP connection: its own files-only session, owned by the panel.
    /// The view draws the login prompts and notices while not connected.
    Sftp(Entity<TerminalView>),
    /// FTP / FTPS with this connection and its resolved login.
    Ftp {
        conn: Box<Connection>,
        login: Resolved,
    },
}

/// State of the browse connection.
#[derive(Clone, PartialEq)]
enum Phase {
    /// On the way, or waiting for a password.
    Connecting,
    /// The listing can be used.
    Ready,
    /// With the reason; "Retry" starts over.
    Failed(String),
    /// FTPS certificate changed since it was trusted: no retry.
    Blocked(String),
}

/// Where the error above the list came from. This decides when it goes away,
/// apart from its close button.
#[derive(Clone, Debug, PartialEq)]
enum PanelError {
    /// The folder could not be listed. Gone once a listing succeeds.
    Load(String),
    /// Something the user wanted to do failed. It survives a reload of the same
    /// folder, because a failed change starts one by itself. Gone with the next
    /// operation or in another folder.
    Operation(String),
}

impl PanelError {
    /// What is left of `error` after a folder was listed successfully.
    /// `same_folder`: it is the one that was already shown.
    fn after_load(error: Option<Self>, same_folder: bool) -> Option<Self> {
        error.filter(|e| same_folder && matches!(e, Self::Operation(_)))
    }

    fn message(&self) -> &str {
        match self {
            Self::Load(m) | Self::Operation(m) => m,
        }
    }
}

/// A remote file that is open in an editor as a local copy.
struct EditFile {
    id: u64,
    /// Full path on the server.
    remote: String,
    /// The copy the editor works on.
    local: PathBuf,
    /// The server's version the local copy is based on.
    stamp: RemoteStamp,
    /// Finds out when the copy was saved and the save is complete.
    watch: SaveWatch,
    /// A save of it is queued or running.
    busy: bool,
}

/// A question waiting for the user. They are asked one after the other, each
/// with the job that goes on if the answer is yes.
enum Question {
    /// Upload target exists.
    Overwrite(JobKind),
    /// The edited file changed on the server.
    Conflict(JobKind),
}

/// The file panel, as a pane next to a terminal or as a tab of its own.
pub struct FilePanelView {
    workspace: Entity<Workspace>,
    source: Source,
    /// Title for the FTP tab and the dialogs.
    name: String,
    /// Opens further connections to the same place (for transfers). `None`
    /// until the first one succeeded.
    opener: Option<Opener>,
    /// The connection for listings and small changes.
    browse: Option<Arc<Mutex<Remote>>>,
    /// The connection for transfers, opened by the first job.
    xfer: jobs::Shared,
    phase: Phase,
    /// Folder the login starts in; `~` in the path field means this.
    home: String,
    /// The folder that is shown.
    cwd: String,
    /// Listing of `cwd` as the server sent it.
    entries: Vec<Entry>,
    /// Filtered and sorted entries shown in the list.
    rows: Vec<Entry>,
    /// Column and whether it is ascending.
    sort: (SortKey, bool),
    show_hidden: bool,
    /// Selected rows (indices into `rows`).
    selected: BTreeSet<usize>,
    /// The row the keys act on, also an index into `rows`.
    cursor: Option<usize>,
    /// Where a selection with Shift started.
    anchor: Option<usize>,
    loading: bool,
    /// The error above the list, if there is one to show.
    error: Option<PanelError>,
    /// The path bar shows the text field instead of the folder buttons.
    editing_path: bool,
    path_input: Entity<InputState>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The queue in the order it was filled, finished jobs included.
    jobs: Vec<Job>,
    /// Id of the job that runs.
    running: Option<u64>,
    /// Next id for a job or an edited file.
    next_id: u64,
    /// Waiting questions, without the one on screen.
    questions: VecDeque<Question>,
    /// A question is on screen.
    asking: bool,
    /// Temporary folder for the edited files, created with the first one.
    edit_dir: Option<PathBuf>,
    /// Files open in an editor.
    edits: Vec<EditFile>,
    /// Folder downloads go to (Downloads until another is chosen).
    download_dir: Option<PathBuf>,
    /// Bumped per listing request; older answers are dropped.
    load_gen: u64,
    /// The folder that the terminal's shell reports (OSC 7).
    cwd_signal: Option<CwdSignal>,
    /// Host of the first report. Another one means a nested ssh.
    follow_host: Option<String>,
    /// The last report that was looked at.
    followed: Option<Cwd>,
    /// Timer for progress and edited files, see [`Self::ensure_ticker`].
    ticker: Option<Task<()>>,
    /// Follow the terminal's folder (side panels; from the setting at first).
    follow: bool,
    /// Users and groups of the server (SFTP), read once per connection.
    accounts: Option<Arc<Accounts>>,
    /// The open permissions dialog, for new account lists.
    perms_editor: Option<WeakEntity<perms_dialog::PermsEditor>>,
    /// Toolbar width of the last frame: how many tools fit.
    toolbar_w: Rc<Cell<Pixels>>,
    _subs: Vec<Subscription>,
}

impl FilePanelView {
    /// Panel for an SSH terminal (SFTP on its session).
    pub fn for_terminal(
        terminal: &Entity<TerminalView>,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = terminal
            .read(cx)
            .target()
            .map(|t| super::sidebar::display_name(&t.conn).to_string())
            .unwrap_or_default();
        let signal = terminal.read(cx).cwd_signal();
        let subs = vec![
            Self::reconnect_with(terminal, window, cx),
            // Every redraw of the terminal: cheap check of the OSC 7 slot.
            cx.observe(terminal, |this, _, cx| this.check_follow(cx)),
        ];
        let mut this = Self::build(
            Source::Ssh(terminal.downgrade()),
            name,
            workspace,
            subs,
            cx.focus_handle(),
            window,
            cx,
        );
        this.cwd_signal = Some(signal);
        this.follow = this.workspace.read(cx).config.settings.follow_terminal_dir;
        this.connect(window, cx);
        this
    }

    /// Panel for an FTP / FTPS connection (its own tab).
    pub fn for_ftp(
        conn: Connection,
        login: Resolved,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = super::sidebar::display_name(&conn).to_string();
        let mut this = Self::build(
            Source::Ftp {
                conn: Box::new(conn),
                login,
            },
            name,
            workspace,
            Vec::new(),
            cx.focus_handle(),
            window,
            cx,
        );
        // A login prompt gives the keys back to what had the focus before it,
        // and the tab has not focused the panel yet.
        this.focus.focus(window, cx);
        this.connect(window, cx);
        this
    }

    /// Panel for an SFTP connection (its own tab, its own SSH session
    /// without a shell). Prompts and Reconnect come from the session view.
    pub fn for_sftp(
        target: crate::term::view::Target,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = super::sidebar::display_name(&target.conn).to_string();
        let focus = cx.focus_handle();
        let settings = workspace.read(cx).config.settings.clone();
        let session = {
            let focus = focus.clone();
            cx.new(|cx| TerminalView::files_only(target, focus, &settings, window, cx))
        };
        let subs = vec![
            Self::reconnect_with(&session, window, cx),
            // Prompts and notices of the session are drawn by this panel.
            cx.observe(&session, |_, _, cx| cx.notify()),
        ];
        let mut this = Self::build(
            Source::Sftp(session),
            name,
            workspace,
            subs,
            focus,
            window,
            cx,
        );
        this.connect(window, cx);
        this
    }

    /// Starts over whenever the SSH session behind the panel changes state
    /// (connected, closed, reconnected).
    fn reconnect_with(
        session: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            session,
            window,
            |this, _, _: &SessionChanged, window, cx| {
                this.reset_connection();
                this.connect(window, cx);
            },
        )
    }

    /// The session of an SFTP panel while it is connecting or connected:
    /// the close confirmation counts it.
    pub fn session_open(&self, cx: &App) -> bool {
        match &self.source {
            Source::Sftp(t) => t.read(cx).is_open(),
            _ => false,
        }
    }

    /// The SFTP session view, while it is not connected (it then shows
    /// the prompts, the progress or why it ended with Reconnect).
    fn session_notice(&self, cx: &App) -> Option<Entity<TerminalView>> {
        match &self.source {
            Source::Sftp(t) if !t.read(cx).is_connected() => Some(t.clone()),
            _ => None,
        }
    }

    /// The common part of the constructors. `subs` are the subscriptions that
    /// the kind of source needs.
    fn build(
        source: Source,
        name: String,
        workspace: Entity<Workspace>,
        mut subs: Vec<Subscription>,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path_input = cx.new(|cx| InputState::new(window, cx));
        subs.push(cx.subscribe_in(
            &path_input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    let typed = input.read(cx).value().to_string();
                    this.editing_path = false;
                    match path::resolve_remote(&this.cwd, &this.home, &typed) {
                        Some(p) => this.load(p, None, cx),
                        None => this.fail(t!("files.bad_path").to_string(), cx),
                    }
                    this.focus.focus(window, cx);
                }
                InputEvent::Blur => {
                    this.editing_path = false;
                    cx.notify();
                }
                _ => {}
            },
        ));
        Self {
            workspace,
            source,
            name,
            opener: None,
            browse: None,
            xfer: Arc::new(Mutex::new(None)),
            phase: Phase::Connecting,
            home: "/".into(),
            cwd: "/".into(),
            entries: Vec::new(),
            rows: Vec::new(),
            sort: (SortKey::Name, true),
            show_hidden: false,
            selected: BTreeSet::new(),
            cursor: None,
            anchor: None,
            loading: false,
            error: None,
            editing_path: false,
            path_input,
            focus,
            scroll: UniformListScrollHandle::new(),
            jobs: Vec::new(),
            running: None,
            next_id: 1,
            questions: VecDeque::new(),
            asking: false,
            edit_dir: None,
            edits: Vec::new(),
            download_dir: None,
            load_gen: 0,
            cwd_signal: None,
            follow_host: None,
            followed: None,
            ticker: None,
            follow: false,
            accounts: None,
            perms_editor: None,
            toolbar_w: Rc::new(Cell::new(px(10_000.))),
            _subs: subs,
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Entity id of the terminal this panel belongs to (SSH panels).
    pub fn terminal_id(&self) -> Option<EntityId> {
        match &self.source {
            Source::Ssh(t) => Some(t.entity_id()),
            Source::Sftp(_) | Source::Ftp { .. } => None,
        }
    }

    /// Side panel of an SSH terminal (not a tab of its own).
    fn attached(&self) -> bool {
        matches!(self.source, Source::Ssh(_))
    }

    /// Forgets both connections, because the session behind them has changed. A
    /// running job keeps the one it uses until it ends.
    fn reset_connection(&mut self) {
        self.browse = None;
        self.opener = None;
        self.xfer = Arc::new(Mutex::new(None));
        self.accounts = None;
    }

    /// Opens the browse connection for the panel's source. Also used to start
    /// over after an error.
    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.phase = Phase::Connecting;
        self.error = None;
        cx.notify();
        match &self.source {
            Source::Ssh(term) => {
                let session = term
                    .upgrade()
                    .and_then(|t| t.read(cx).live_session().cloned());
                match session {
                    Some(s) => self.open_with(Opener::Sftp(s), window, cx),
                    None => {
                        self.phase = Phase::Failed(t!("files.not_connected").to_string());
                    }
                }
            }
            Source::Sftp(term) => {
                // Not connected yet (or any more): the session view shows
                // why; its Connected or Closed brings us back here.
                let session = term.read(cx).live_session().cloned();
                if let Some(s) = session {
                    self.open_with(Opener::Sftp(s), window, cx);
                }
            }
            Source::Ftp { conn, login } => {
                let (conn, login) = (conn.clone(), login.clone());
                self.ftp_login(*conn, login, window, cx);
            }
        }
    }

    /// FTP: user name (asked if empty), then the saved password or a
    /// prompt, then connect.
    fn ftp_login(
        &mut self,
        conn: Connection,
        login: Resolved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if login.login.username.trim().is_empty() {
            let this = cx.entity().downgrade();
            dialogs::text_prompt(
                window,
                cx,
                dialogs::TextPrompt {
                    title: t!("files.login_title", name = self.name).to_string(),
                    label: t!("files.username").to_string(),
                    initial: String::new(),
                    masked: false,
                    ok_label: t!("files.connect").to_string(),
                },
                move |answer, window, cx| {
                    let conn = conn.clone();
                    let mut login = login.clone();
                    this.update(cx, |this, cx| match answer {
                        Some(user) => {
                            login.login.username = user.trim().to_string();
                            this.ftp_login(conn, login, window, cx);
                        }
                        None => this.cancelled_login(cx),
                    })
                    .ok();
                },
            );
            return;
        }
        let saved = matches!(login.login.auth, Auth::Password { save: true });
        if saved {
            let owner = login.owner;
            let rx = on_runtime(async move { secrets::get(owner, SecretKind::Password) });
            cx.spawn_in(window, async move |this, cx| {
                let pw = rx.await.ok().and_then(Result::ok).flatten();
                this.update_in(cx, |this, window, cx| match pw {
                    Some(pw) => this.ftp_connect(conn, login, pw, true, 0, window, cx),
                    None => this.ask_password(conn, login, 0, window, cx),
                })
                .ok();
            })
            .detach();
        } else {
            self.ask_password(conn, login, 0, window, cx);
        }
    }

    /// Asks for the FTP password. `attempt` counts the ones already refused;
    /// after [`LOGIN_ATTEMPTS`] the login fails.
    fn ask_password(
        &mut self,
        conn: Connection,
        login: Resolved,
        attempt: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if attempt >= LOGIN_ATTEMPTS {
            self.phase = Phase::Failed(TransferError::Login.message());
            cx.notify();
            return;
        }
        let this = cx.entity().downgrade();
        let label = if attempt > 0 {
            t!("files.password_again", user = login.login.username).to_string()
        } else {
            t!("files.password_for", user = login.login.username).to_string()
        };
        dialogs::text_prompt(
            window,
            cx,
            dialogs::TextPrompt {
                title: t!("files.login_title", name = self.name).to_string(),
                label,
                initial: String::new(),
                masked: true,
                ok_label: t!("files.connect").to_string(),
            },
            move |answer, window, cx| {
                let (conn, login) = (conn.clone(), login.clone());
                this.update(cx, |this, cx| match answer {
                    Some(pw) => this.ftp_connect(conn, login, pw, false, attempt, window, cx),
                    None => this.cancelled_login(cx),
                })
                .ok();
            },
        );
    }

    /// The user closed a login prompt.
    fn cancelled_login(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Failed(t!("files.login_cancelled").to_string());
        cx.notify();
    }

    /// Logs in with `password` and shows the start folder. `saved`: it came
    /// from Credential Manager and was not typed.
    #[allow(clippy::too_many_arguments)]
    fn ftp_connect(
        &mut self,
        conn: Connection,
        login: Resolved,
        password: Zeroizing<String>,
        saved: bool,
        attempt: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = &self.workspace.read(cx).config.settings;
        let timeout = Duration::from_secs(u64::from(settings.connect_timeout_secs.max(1)));
        let Some(target) = FtpTarget::from_connection(
            &conn,
            login.login.username.clone(),
            timeout,
            settings.ftps_pin_mode,
        ) else {
            return;
        };
        self.phase = Phase::Connecting;
        cx.notify();
        let opener = Opener::Ftp { target, password };
        let rx = on_runtime(open_home(opener.clone()));
        cx.spawn_in(window, async move |this, cx| {
            let result = rx.await.unwrap_or(Err(TransferError::Cancelled));
            this.update_in(cx, |this, window, cx| match result {
                Ok((remote, home)) => this.connected(opener, remote, home, cx),
                Err(TransferError::Login) => {
                    // A saved password that fails is not counted as a try.
                    let next = if saved { attempt } else { attempt + 1 };
                    this.ask_password(conn, login, next, window, cx);
                }
                Err(TransferError::CertUntrusted {
                    fingerprint,
                    reason,
                }) => this.ask_trust(conn, login, fingerprint, reason, window, cx),
                Err(e) => {
                    this.phase = match &e {
                        TransferError::CertMismatch { pinned, presented } => Phase::Blocked(
                            t!(
                                "files.cert_blocked",
                                error = e.message(),
                                pinned = pinned,
                                presented = presented
                            )
                            .to_string(),
                        ),
                        _ => Phase::Failed(e.message()),
                    };
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// FTPS certificate not trusted: show the fingerprint; "Trust" pins it
    /// on the connection (saved in the profile) and connects again.
    fn ask_trust(
        &mut self,
        conn: Connection,
        login: Resolved,
        fingerprint: String,
        reason: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.phase = Phase::Failed(
            TransferError::CertUntrusted {
                fingerprint: fingerprint.clone(),
                reason: reason.clone(),
            }
            .message(),
        );
        cx.notify();
        let this = cx.entity().downgrade();
        let body = t!(
            "files.trust_body",
            host = conn.host,
            reason = reason,
            fingerprint = fingerprint
        )
        .to_string();
        dialogs::confirm(
            window,
            cx,
            t!("files.trust_title").to_string(),
            body,
            t!("files.trust_ok").to_string(),
            move |window, cx| {
                let (mut conn, login, fp) = (conn.clone(), login.clone(), fingerprint.clone());
                this.update(cx, |this, cx| {
                    this.pin_certificate(&mut conn, fp, window, cx);
                    this.ftp_login(conn, login, window, cx);
                })
                .ok();
            },
        );
    }

    /// Stores the trusted fingerprint on the connection: in the profile, in
    /// `conn` and in the panel's own copy. If the profile cannot be saved,
    /// the pin still holds as long as this panel is open.
    fn pin_certificate(
        &mut self,
        conn: &mut Connection,
        fingerprint: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = conn.id;
        let saved = self.workspace.update(cx, |ws, cx| {
            let r = ws.edit_profile(|p| {
                if let Some(c) = p.connections.iter_mut().find(|c| c.id == id) {
                    c.tls_pin = Some(fingerprint.clone());
                }
            });
            cx.notify();
            r
        });
        if let Err(e) = saved {
            window.push_notification(e.to_string(), cx);
        }
        conn.tls_pin = Some(fingerprint);
        if let Source::Ftp { conn: own, .. } = &mut self.source {
            own.tls_pin = conn.tls_pin.clone();
        }
    }

    /// SFTP over a terminal's session. A server without a working SFTP
    /// subsystem ends in the "no SFTP" notice, never an endless "Connecting".
    fn open_with(&mut self, opener: Opener, window: &mut Window, cx: &mut Context<Self>) {
        let rx = {
            let opener = opener.clone();
            on_runtime(async move {
                let limit = crate::ssh::session::EXEC_TIMEOUT * 2;
                tokio::time::timeout(limit, open_home(opener))
                    .await
                    .unwrap_or(Err(TransferError::SftpUnavailable))
            })
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = rx.await.unwrap_or(Err(TransferError::Cancelled));
            this.update(cx, |this, cx| match result {
                Ok((remote, home)) => this.connected(opener, remote, home, cx),
                Err(e) => {
                    this.phase = Phase::Failed(e.message());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The browse connection is open: shows the first folder and reads the
    /// account names in the background.
    fn connected(&mut self, opener: Opener, remote: Remote, home: String, cx: &mut Context<Self>) {
        self.opener = Some(opener);
        self.browse = Some(Arc::new(Mutex::new(remote)));
        self.xfer = Arc::new(Mutex::new(None));
        self.phase = Phase::Ready;
        let home = path::resolve_remote("/", "/", &home).unwrap_or_else(|| "/".into());
        self.home = home.clone();
        // Reconnect keeps the folder; the first connect starts at home (or
        // the folder the shell reported already, when following).
        let start = if self.entries.is_empty() && self.cwd == "/" {
            self.follow_target().unwrap_or(home)
        } else {
            self.cwd.clone()
        };
        self.load(start, None, cx);
        // Owner and group names for the listing (SFTP gives only numbers).
        if let Some(rx) = self.read_accounts() {
            cx.spawn(async move |this, cx| {
                let acc = rx.await.ok().map(Arc::new);
                this.update(cx, |this, cx| {
                    // The permissions dialog may have read newer ones
                    // meanwhile.
                    if this.accounts.is_none() {
                        this.accounts = acc;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Reads the server's users and groups (SFTP only).
    fn read_accounts(&self) -> Option<oneshot::Receiver<Accounts>> {
        let opener = self.opener.as_ref().filter(|o| o.is_sftp())?;
        let session = opener.session().cloned();
        self.browse(move |b| async move {
            let mut r = b.lock().await;
            crate::transfer::remote::load_accounts(&mut r, session.as_ref()).await
        })
    }

    /// The permissions dialog's Refresh: reads the lists again.
    fn reload_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rx) = self.read_accounts() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let acc = rx.await.ok().map(Arc::new);
            this.update_in(cx, |this, window, cx| {
                this.accounts = acc.clone();
                if let Some(ed) = this.perms_editor.as_ref().and_then(WeakEntity::upgrade) {
                    ed.update(cx, |ed, cx| ed.set_accounts(acc, window, cx));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Owner and group of `e` as the listing shows them.
    fn owner_texts(&self, e: &Entry) -> (String, String) {
        let acc = self.accounts.as_deref();
        let owner = e
            .owner
            .clone()
            .or_else(|| Some(acc?.user_name(e.uid?)?.to_string()));
        let group = e
            .group
            .clone()
            .or_else(|| Some(acc?.group_name(e.gid?)?.to_string()));
        (
            perms::owner_text(owner.as_deref(), e.uid),
            perms::owner_text(group.as_deref(), e.gid),
        )
    }

    /// Whether the listing has owner information to show.
    fn has_owners(&self) -> bool {
        self.rows
            .iter()
            .any(|e| e.uid.is_some() || e.owner.is_some())
    }

    /// Runs `f` with the browse connection on the runtime. `None` if there is
    /// no connection.
    fn browse<T, Fut>(
        &self,
        f: impl FnOnce(Arc<Mutex<Remote>>) -> Fut,
    ) -> Option<oneshot::Receiver<T>>
    where
        T: Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let b = self.browse.clone()?;
        Some(on_runtime(f(b)))
    }

    /// Lists `dir`. On success it becomes the current folder with the entry
    /// named `select` selected, or the first one. If the listing fails, the old
    /// folder stays and the error is shown above it.
    fn load(&mut self, dir: String, select: Option<String>, cx: &mut Context<Self>) {
        self.load_gen += 1;
        let generation = self.load_gen;
        let d = dir.clone();
        let Some(rx) = self.browse(|b| async move { b.lock().await.list(&d).await }) else {
            return;
        };
        self.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = rx.await.unwrap_or(Err(TransferError::Cancelled));
            this.update(cx, |this, cx| {
                // The user went on to another folder while this one was
                // loading.
                if this.load_gen != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(entries) => {
                        // Reloading the same folder keeps the cursor where it
                        // is.
                        let same = this.cwd == dir;
                        let keep = select.or_else(|| {
                            same.then(|| this.cursor_entry().map(|e| e.name.clone()))
                                .flatten()
                        });
                        this.cwd = dir;
                        this.entries = entries;
                        this.error = PanelError::after_load(this.error.take(), same);
                        this.rebuild(keep.as_deref());
                    }
                    Err(e) => this.error = Some(PanelError::Load(e.message())),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Lists the current folder again.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        self.load(cwd, None, cx);
    }

    /// Filters and sorts `entries` into `rows`. The selection starts over,
    /// since its indices no longer fit: only `select` is selected, or the first
    /// row.
    fn rebuild(&mut self, select: Option<&str>) {
        let mut rows: Vec<Entry> = self
            .entries
            .iter()
            .filter(|e| self.show_hidden || !listing::is_hidden(e))
            .cloned()
            .collect();
        listing::sort(&mut rows, self.sort.0, self.sort.1);
        self.rows = rows;
        self.selected.clear();
        self.anchor = None;
        let at = select
            .and_then(|n| self.rows.iter().position(|e| e.name == n))
            .or_else(|| (!self.rows.is_empty()).then_some(0));
        self.cursor = at;
        if let Some(ix) = at {
            self.selected.insert(ix);
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    /// The entry under the cursor.
    fn cursor_entry(&self) -> Option<&Entry> {
        self.rows.get(self.cursor?)
    }

    /// Selected entries, in list order.
    fn selection(&self) -> Vec<Entry> {
        self.selected
            .iter()
            .filter_map(|&i| self.rows.get(i).cloned())
            .collect()
    }

    /// Path of `name` in the current folder. `None` if it is not a valid name
    /// for a single file.
    fn full_path(&self, name: &str) -> Option<String> {
        path::remote_join(&self.cwd, name)
    }

    /// Shows `message` above the list, as the error of an operation.
    fn fail(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = Some(PanelError::Operation(message));
        cx.notify();
    }

    /// The user starts something new: the error of the last operation goes. One
    /// from loading stays, the list is still out of date.
    fn start_operation(&mut self, cx: &mut Context<Self>) {
        if matches!(self.error, Some(PanelError::Operation(_))) {
            self.error = None;
            cx.notify();
        }
    }

    /// Sorts by `key`, or turns the order around if that is already the column.
    fn set_sort(&mut self, key: SortKey, cx: &mut Context<Self>) {
        self.sort = if self.sort.0 == key {
            (key, !self.sort.1)
        } else {
            (key, true)
        };
        let keep = self.cursor_entry().map(|e| e.name.clone());
        self.rebuild(keep.as_deref());
        cx.notify();
    }

    /// Shows or hides entries such as dotfiles.
    fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.show_hidden = !self.show_hidden;
        let keep = self.cursor_entry().map(|e| e.name.clone());
        self.rebuild(keep.as_deref());
        cx.notify();
    }

    /// Moves the cursor by `delta` rows and stops at the ends. `extend`: the
    /// selection grows with it (Shift).
    fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() as isize - 1;
        let from = self.cursor.map_or(-1, |c| c as isize);
        let to = (from + delta).clamp(0, last) as usize;
        self.select_to(to, extend, false, cx);
    }

    /// Moves the cursor to `ix`: alone, extending from the anchor (Shift),
    /// or toggling `ix` (Ctrl).
    fn select_to(&mut self, ix: usize, extend: bool, toggle: bool, cx: &mut Context<Self>) {
        if extend {
            let anchor = *self.anchor.get_or_insert(self.cursor.unwrap_or(ix));
            self.selected = (anchor.min(ix)..=anchor.max(ix)).collect();
        } else if toggle {
            if !self.selected.remove(&ix) {
                self.selected.insert(ix);
            }
            self.anchor = Some(ix);
        } else {
            self.selected = BTreeSet::from([ix]);
            self.anchor = Some(ix);
        }
        self.cursor = Some(ix);
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Keys of the list. Those that mean nothing here go on to the next
    /// handler.
    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        if m.platform {
            return;
        }
        if m.control && !m.alt {
            match key {
                "a" => {
                    self.selected = (0..self.rows.len()).collect();
                    cx.notify();
                }
                "h" => self.toggle_hidden(cx),
                "u" => self.pick_upload(window, cx),
                "d" => self.download_selected(m.shift, window, cx),
                "e" => self.edit_selected(window, cx),
                "l" => self.edit_path(window, cx),
                "r" => self.refresh(cx),
                "home" => self.move_cursor(isize::MIN / 2, m.shift, cx),
                "end" => self.move_cursor(isize::MAX / 2, m.shift, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if m.alt {
            match key {
                "up" => self.go_up(cx),
                "enter" => self.chmod_selected(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        match key {
            "down" => self.move_cursor(1, m.shift, cx),
            "up" => self.move_cursor(-1, m.shift, cx),
            "home" => self.move_cursor(isize::MIN / 2, m.shift, cx),
            "end" => self.move_cursor(isize::MAX / 2, m.shift, cx),
            "pagedown" => self.move_cursor(PAGE_ROWS, m.shift, cx),
            "pageup" => self.move_cursor(-PAGE_ROWS, m.shift, cx),
            "space" => {
                if let Some(c) = self.cursor {
                    self.select_to(c, false, true, cx);
                }
            }
            "enter" => self.open_cursor(window, cx),
            "backspace" => self.go_up(cx),
            "f2" => self.rename_cursor(window, cx),
            "f5" => self.refresh(cx),
            "f7" => self.new_folder(window, cx),
            "delete" => self.delete_selected(window, cx),
            "escape" if self.selected.len() > 1 => {
                if let Some(c) = self.cursor {
                    self.select_to(c, false, false, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Shows the parent folder with the cursor on the one just left.
    fn go_up(&mut self, cx: &mut Context<Self>) {
        if let Some(parent) = path::remote_parent(&self.cwd) {
            let from = path::remote_file_name(&self.cwd).to_string();
            self.load(parent, Some(from), cx);
        }
    }

    /// Double-click or Enter: opens a folder, or a file in the editor.
    fn open_entry(&mut self, e: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(full) = self.full_path(&e.name) else {
            return;
        };
        match e.kind {
            EntryKind::Dir => self.load(full, None, cx),
            // A link may point at a folder: try to list it, else edit it.
            EntryKind::Symlink => {
                let p = full.clone();
                let Some(rx) = self.browse(|b| async move { b.lock().await.stat(&p).await }) else {
                    return;
                };
                let entry = e.clone();
                cx.spawn_in(window, async move |this, cx| {
                    let target = rx.await.ok().and_then(Result::ok);
                    this.update_in(cx, |this, window, cx| match target {
                        Some(t) if t.kind == EntryKind::Dir => this.load(full, None, cx),
                        _ => this.open_in_editor(&entry, window, cx),
                    })
                    .ok();
                })
                .detach();
            }
            _ => self.open_in_editor(e, window, cx),
        }
    }

    /// [`Self::open_entry`] for the entry under the cursor.
    fn open_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.cursor_entry().cloned() {
            self.open_entry(&e, window, cx);
        }
    }

    /// Turns the path bar into a text field with the current path selected.
    fn edit_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_path = true;
        let cwd = self.cwd.clone();
        self.path_input.update(cx, |s, cx| {
            s.set_value(cwd, window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        cx.notify();
    }

    /// Runs a change on the browse connection, then lists the folder again with
    /// `select` selected. It reloads after an error as well, because part of
    /// the change may have been made. The error is shown above the list and
    /// stays there when the reload succeeds.
    fn change<Fut>(
        &mut self,
        select: Option<String>,
        f: impl FnOnce(Arc<Mutex<Remote>>) -> Fut,
        cx: &mut Context<Self>,
    ) where
        Fut: Future<Output = Result<(), TransferError>> + Send + 'static,
    {
        let Some(rx) = self.browse(f) else {
            return;
        };
        self.start_operation(cx);
        cx.spawn(async move |this, cx| {
            let result = rx.await.unwrap_or(Err(TransferError::Cancelled));
            this.update(cx, |this, cx| {
                let cwd = this.cwd.clone();
                this.load(cwd, select, cx);
                if let Err(e) = result {
                    this.fail(e.message(), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks for a name and creates a folder.
    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase != Phase::Ready {
            return;
        }
        let this = cx.entity().downgrade();
        dialogs::text_prompt(
            window,
            cx,
            dialogs::TextPrompt {
                title: t!("files.new_folder").to_string(),
                label: t!("files.folder_name").to_string(),
                initial: String::new(),
                masked: false,
                ok_label: t!("files.create").to_string(),
            },
            move |answer, _, cx| {
                let Some(name) = answer else { return };
                let name = name.trim().to_string();
                this.update(cx, |this, cx| {
                    let Some(full) = this.full_path(&name) else {
                        this.fail(t!("files.bad_name", name = name).to_string(), cx);
                        return;
                    };
                    this.change(
                        Some(name),
                        |b| async move { b.lock().await.mkdir(&full).await },
                        cx,
                    );
                })
                .ok();
            },
        );
    }

    /// Asks for a new name for the entry under the cursor.
    fn rename_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.cursor_entry().cloned() else {
            return;
        };
        let this = cx.entity().downgrade();
        dialogs::text_prompt(
            window,
            cx,
            dialogs::TextPrompt {
                title: t!("files.rename").to_string(),
                label: t!("files.rename_label", name = e.name).to_string(),
                initial: e.name.clone(),
                masked: false,
                ok_label: t!("files.rename").to_string(),
            },
            move |answer, _, cx| {
                let Some(new) = answer else { return };
                let new = new.trim().to_string();
                if new == e.name {
                    return;
                }
                let old = e.name.clone();
                this.update(cx, |this, cx| {
                    let (Some(from), Some(to)) = (this.full_path(&old), this.full_path(&new))
                    else {
                        this.fail(t!("files.bad_name", name = new).to_string(), cx);
                        return;
                    };
                    this.change(
                        Some(new),
                        |b| async move { b.lock().await.rename(&from, &to).await },
                        cx,
                    );
                })
                .ok();
            },
        );
    }

    /// Asks, then deletes the selection, folders with everything in them.
    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection();
        if sel.is_empty() {
            return;
        }
        let body = match sel.as_slice() {
            [one] if one.kind == EntryKind::Dir => {
                t!("files.delete_folder_body", name = one.name).to_string()
            }
            [one] => t!("files.delete_body", name = one.name).to_string(),
            many => t!("files.delete_many_body", count = many.len()).to_string(),
        };
        let paths: Vec<String> = sel.iter().filter_map(|e| self.full_path(&e.name)).collect();
        let this = cx.entity().downgrade();
        dialogs::confirm(
            window,
            cx,
            t!("files.delete_title").to_string(),
            body,
            t!("files.delete").to_string(),
            move |_, cx| {
                let paths = paths.clone();
                this.update(cx, |this, cx| {
                    this.change(
                        None,
                        |b| async move {
                            let mut r = b.lock().await;
                            for p in paths {
                                r.remove_tree(&p).await?;
                            }
                            Ok(())
                        },
                        cx,
                    );
                })
                .ok();
            },
        );
    }

    /// Whether permissions can be changed at the moment.
    fn can_chmod(&self) -> bool {
        self.phase == Phase::Ready && self.opener.is_some()
    }

    /// The permissions dialog for the selection: octal and checkboxes,
    /// owner and group (SFTP), recursive (SFTP folders).
    fn chmod_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection();
        if sel.is_empty() || !self.can_chmod() {
            return;
        }
        let sftp = self.opener.as_ref().is_some_and(Opener::is_sftp);
        let target = self.perms_target(&sel, sftp);
        let title = match sel.as_slice() {
            [one] => t!("files.perms.title_one", name = one.name).to_string(),
            many => t!("files.perms.title_many", count = many.len()).to_string(),
        };
        let items: Vec<(String, Entry)> = sel
            .iter()
            .filter_map(|e| Some((self.full_path(&e.name)?, e.clone())))
            .collect();
        // The selection can change while the dialog is open, so it works on the
        // paths collected here.
        let keep = self.cursor_entry().map(|e| e.name.clone());
        let panel = cx.entity().downgrade();
        let refresh = {
            let panel = panel.clone();
            move |window: &mut Window, cx: &mut App| {
                panel.update(cx, |p, cx| p.reload_accounts(window, cx)).ok();
            }
        };
        let accounts = self.accounts.clone();
        let editor =
            cx.new(|cx| perms_dialog::PermsEditor::new(target, accounts, refresh, window, cx));
        self.perms_editor = Some(editor.downgrade());
        let view = editor.downgrade();
        if sftp && self.accounts.is_none() {
            self.reload_accounts(window, cx);
        }
        let apply = Rc::new(move |cx: &mut App| -> bool {
            let change = match editor.read(cx).collect(cx) {
                Ok(c) => c,
                Err(e) => {
                    editor.update(cx, |ed, cx| {
                        ed.error = Some(e);
                        cx.notify();
                    });
                    return false;
                }
            };
            // Nothing was changed: just close.
            if change == AttrChange::default() {
                return true;
            }
            let (items, keep) = (items.clone(), keep.clone());
            panel
                .update(cx, |this, cx| this.apply_perms(items, change, keep, cx))
                .ok();
            true
        });
        perms_dialog::open(title, view, apply, window, cx);
    }

    /// What the permissions dialog starts from: values all of `sel` share
    /// are filled in, the others stay open.
    fn perms_target(&self, sel: &[Entry], sftp: bool) -> perms_dialog::PermsTarget {
        let same = |texts: Vec<String>| -> Option<String> {
            let first = texts.first()?.clone();
            (!first.is_empty() && texts.iter().all(|t| *t == first)).then_some(first)
        };
        let (owners, groups) = sel.iter().map(|e| self.owner_texts(e)).unzip();
        perms_dialog::PermsTarget {
            state: PermState::merge(sel.iter().filter_map(|e| e.perms)),
            owner: same(owners),
            group: same(groups),
            can_owner: sftp,
            can_recurse: sftp && sel.iter().any(|e| e.kind == EntryKind::Dir),
            has_link: sel.iter().any(|e| e.kind == EntryKind::Symlink),
            unknown: sel.iter().all(|e| e.perms.is_none()),
        }
    }

    /// Applies `change` to every item in turn and stops at the first error.
    fn apply_perms(
        &mut self,
        items: Vec<(String, Entry)>,
        change: AttrChange,
        keep: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.change(
            keep,
            move |b| async move {
                let mut r = b.lock().await;
                let mut skipped = 0;
                for (p, e) in &items {
                    skipped += r.apply_attrs(p, e, &change).await?.skipped;
                }
                if skipped > 0 {
                    return Err(TransferError::Remote(
                        t!("files.perms.skipped", count = skipped).into(),
                    ));
                }
                Ok(())
            },
            cx,
        );
    }

    /// Copies the full remote path of the entry under the cursor.
    fn copy_path(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.cursor_entry().and_then(|e| self.full_path(&e.name)) {
            cx.write_to_clipboard(ClipboardItem::new_string(p));
        }
    }

    /// Opens the Windows file dialog and uploads the chosen files.
    fn pick_upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase != Phase::Ready {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("files.upload").to_string().into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.upload_paths(paths, window, cx))
                .ok();
        })
        .detach();
    }

    /// Queues uploads of local files into the current folder. Names that
    /// exist there are asked about first; folders are refused.
    fn upload_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase != Phase::Ready {
            return;
        }
        self.start_operation(cx);
        for local in paths {
            if local.is_dir() {
                self.fail(
                    t!("files.no_folder_upload", name = local.display()).to_string(),
                    cx,
                );
                continue;
            }
            let Some(name) = local
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
            else {
                continue;
            };
            let Some(remote) = self.full_path(&name) else {
                self.fail(t!("files.bad_name", name = name).to_string(), cx);
                continue;
            };
            let exists = self.entries.iter().any(|e| e.name == name);
            let kind = JobKind::Upload {
                local,
                remote,
                overwrite: false,
            };
            if exists {
                self.questions.push_back(Question::Overwrite(kind));
            } else {
                self.enqueue(kind, window, cx);
            }
        }
        self.ask_next(window, cx);
    }

    /// Downloads the selected files, folders are left out. `choose`: ask for
    /// the target folder, otherwise it is the one chosen last or the Downloads
    /// folder.
    fn download_selected(&mut self, choose: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.start_operation(cx);
        let files: Vec<String> = self
            .selection()
            .iter()
            .filter(|e| e.kind != EntryKind::Dir)
            .filter_map(|e| self.full_path(&e.name))
            .collect();
        if files.is_empty() {
            if self.selection().iter().any(|e| e.kind == EntryKind::Dir) {
                self.fail(t!("files.no_folder_download").to_string(), cx);
            }
            return;
        }
        let current = self.download_dir.clone().or_else(downloads_dir);
        match current {
            Some(dir) if !choose => self.enqueue_downloads(files, &dir, window, cx),
            _ => {
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some(t!("files.download_to").to_string().into()),
                });
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(Ok(Some(paths))) = rx.await else {
                        return;
                    };
                    let Some(dir) = paths.into_iter().next() else {
                        return;
                    };
                    this.update_in(cx, |this, window, cx| {
                        this.enqueue_downloads(files, &dir, window, cx);
                        this.download_dir = Some(dir);
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Queues one download into `dir` per remote path in `files`.
    fn enqueue_downloads(
        &mut self,
        files: Vec<String>,
        dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for remote in files {
            let dir = dir.to_path_buf();
            self.enqueue(JobKind::Download { remote, dir }, window, cx);
        }
    }

    /// Opens the file under the cursor in the editor.
    fn edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.cursor_entry().cloned()
            && e.kind != EntryKind::Dir
        {
            self.open_in_editor(&e, window, cx);
        }
    }

    /// Downloads `e` into a temporary copy; the editor starts when that is done
    /// (see [`Self::job_done`]). Files above the size limit from the settings
    /// are refused.
    fn open_in_editor(&mut self, e: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = self.full_path(&e.name) else {
            return;
        };
        self.start_operation(cx);
        // Already open: show the local copy again.
        if let Some(f) = self.edits.iter().find(|f| f.remote == remote) {
            let local = f.local.clone();
            self.launch(&local, cx);
            return;
        }
        let max = self.workspace.read(cx).config.settings.edit_max_mb;
        if !edit::within_limit(e.size, max) {
            self.fail(
                t!(
                    "files.too_large",
                    name = e.name,
                    size = listing::format_size(e.size),
                    max = max
                )
                .to_string(),
                cx,
            );
            return;
        }
        let name = e.name.clone();
        let dir = self.edit_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    let dir = match dir {
                        Some(d) => d,
                        None => edit::new_session_dir()?,
                    };
                    let local = edit::local_copy_path(&dir, &name)?;
                    Ok::<_, std::io::Error>((dir, local))
                })
                .await;
            this.update_in(cx, |this, window, cx| match made {
                Ok((dir, local)) => {
                    this.edit_dir = Some(dir);
                    this.enqueue(JobKind::EditOpen { remote, local }, window, cx);
                }
                Err(e) => this.fail(TransferError::Local(e).message(), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Opens `local` with the editor from the settings. Without one, harmless
    /// text files open in their default program and everything else in Notepad,
    /// see `edit::launch`.
    fn launch(&mut self, local: &Path, cx: &mut Context<Self>) {
        let editor = self.workspace.read(cx).config.settings.editor_path.clone();
        match edit::launch(local, &editor) {
            Ok(edit::Launch::DefaultApp) => cx.open_with_system(local),
            Ok(edit::Launch::Started) => {}
            Err(e) => self.fail(
                t!("files.editor_failed", editor = editor, error = e).to_string(),
                cx,
            ),
        }
    }

    /// Compares every edited file with its last known state and queues an
    /// upload for saves that are complete. `stamps` was read off the UI thread.
    fn poll_edits(
        &mut self,
        stamps: Vec<(u64, LocalStamp)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let mut due = Vec::new();
        for (id, stamp) in stamps {
            if let Some(f) = self.edits.iter_mut().find(|f| f.id == id)
                && !f.busy
                && f.watch.poll(stamp, now)
            {
                f.busy = true;
                due.push(JobKind::EditSave {
                    edit: f.id,
                    remote: f.remote.clone(),
                    local: f.local.clone(),
                    known: f.stamp,
                    local_stamp: stamp,
                    force: false,
                });
            }
        }
        for kind in due {
            self.enqueue(kind, window, cx);
        }
    }

    /// Puts a job at the end of the queue.
    fn enqueue(&mut self, kind: JobKind, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        self.jobs.push(Job::new(id, kind));
        self.pump(window, cx);
        cx.notify();
    }

    /// Starts the next queued job if none is running. Called whenever one was
    /// added or has ended.
    fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(opener) = self.opener.clone() else {
            return;
        };
        let Some(job) = self.jobs.iter_mut().find(|j| j.state == JobState::Queued) else {
            return;
        };
        job.state = JobState::Running;
        let (id, kind) = (job.id, job.kind.clone());
        self.running = Some(id);
        let rx = on_runtime(jobs::run(
            self.xfer.clone(),
            opener,
            kind.clone(),
            job.cancel.clone(),
            job.meter.clone(),
        ));
        self.ensure_ticker(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = rx
                .await
                .unwrap_or(Outcome::Failed(TransferError::Cancelled));
            this.update_in(cx, |this, window, cx| {
                this.finished(id, kind, outcome, window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Job `id` has ended: notes the result, asks if there is a question, and
    /// lets the next one start.
    fn finished(
        &mut self,
        id: u64,
        kind: JobKind,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.running = None;
        // A question replaces its job, which should not linger as cancelled.
        let asked = matches!(outcome, Outcome::Exists | Outcome::Conflict);
        let state = match outcome {
            Outcome::Done(stamp) => {
                self.job_done(&kind, stamp, cx);
                JobState::Done
            }
            Outcome::Exists => {
                self.questions.push_back(Question::Overwrite(kind.clone()));
                JobState::Cancelled
            }
            Outcome::Conflict => {
                self.questions.push_back(Question::Conflict(kind.clone()));
                JobState::Cancelled
            }
            Outcome::Failed(TransferError::Cancelled) => {
                self.save_settled(&kind);
                JobState::Cancelled
            }
            Outcome::Failed(e) => {
                self.save_settled(&kind);
                JobState::Failed(e.message())
            }
        };
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.state = state;
        }
        if asked {
            self.jobs.retain(|j| j.id != id);
        }
        self.pump(window, cx);
        self.ask_next(window, cx);
        cx.notify();
    }

    /// An edit save ended without an upload (error, cancelled, skipped). The
    /// same save is not tried again by itself, only the next one is.
    fn save_settled(&mut self, kind: &JobKind) {
        if let JobKind::EditSave {
            edit, local_stamp, ..
        } = kind
            && let Some(f) = self.edits.iter_mut().find(|f| f.id == *edit)
        {
            f.busy = false;
            f.watch.uploaded(*local_stamp);
        }
    }

    /// What follows a successful job, depending on its kind.
    fn job_done(&mut self, kind: &JobKind, stamp: Option<RemoteStamp>, cx: &mut Context<Self>) {
        match kind {
            JobKind::Upload { remote, .. } => {
                if path::remote_parent(remote).as_deref() == Some(self.cwd.as_str()) {
                    let name = path::remote_file_name(remote).to_string();
                    let cwd = self.cwd.clone();
                    self.load(cwd, Some(name), cx);
                }
            }
            // The copy came from another machine. With this mark Windows treats
            // it like a downloaded file when the editor opens it.
            JobKind::EditOpen { remote, local } => {
                edit::mark_of_the_web(local);
                let Ok(local_stamp) = LocalStamp::read(local) else {
                    return;
                };
                let Some(stamp) = stamp else { return };
                let id = self.next_id;
                self.next_id += 1;
                self.edits.push(EditFile {
                    id,
                    remote: remote.clone(),
                    local: local.clone(),
                    stamp,
                    watch: SaveWatch::new(local_stamp, Instant::now()),
                    busy: false,
                });
                let local = local.clone();
                self.launch(&local, cx);
            }
            JobKind::EditSave {
                edit, local_stamp, ..
            } => {
                if let Some(f) = self.edits.iter_mut().find(|f| f.id == *edit) {
                    f.busy = false;
                    f.watch.uploaded(*local_stamp);
                    if let Some(s) = stamp {
                        f.stamp = s;
                    }
                }
                let cwd = self.cwd.clone();
                let keep = self.cursor_entry().map(|e| e.name.clone());
                self.load(cwd, keep, cx);
            }
            JobKind::Download { .. } => {}
        }
    }

    /// Cancels a job. A running one stops at its next chunk and then reports
    /// back to [`Self::finished`].
    fn cancel_job(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            match job.state {
                JobState::Queued => {
                    job.state = JobState::Cancelled;
                    let kind = job.kind.clone();
                    self.save_settled(&kind);
                }
                JobState::Running => job.cancel.cancel(),
                _ => {}
            }
        }
        cx.notify();
    }

    /// Removes the jobs from the list that have ended.
    fn clear_finished(&mut self, cx: &mut Context<Self>) {
        self.jobs.retain(|j| !j.state.finished());
        cx.notify();
    }

    /// Starts the timer that redraws the progress and looks at the edited
    /// files. It runs until the panel is gone, since an editor can save at any
    /// time.
    fn ensure_ticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn_in(window, async move |this, cx| {
            let mut last_poll = Instant::now();
            loop {
                cx.background_executor().timer(TICK).await;
                let poll = last_poll.elapsed() >= edit::POLL;
                // The stamps are read from disk off the UI thread, so the paths
                // are copied out first.
                let files = this.update(cx, |this, cx| {
                    if this.running.is_some() {
                        cx.notify();
                    }
                    poll.then(|| {
                        this.edits
                            .iter()
                            .map(|f| (f.id, f.local.clone()))
                            .collect::<Vec<_>>()
                    })
                });
                let Ok(files) = files else { break };
                let Some(files) = files else { continue };
                last_poll = Instant::now();
                let stamps = cx
                    .background_executor()
                    .spawn(async move {
                        files
                            .into_iter()
                            .filter_map(|(id, p)| LocalStamp::read(&p).ok().map(|s| (id, s)))
                            .collect::<Vec<_>>()
                    })
                    .await;
                if this
                    .update_in(cx, |this, window, cx| this.poll_edits(stamps, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// Shows the next waiting question, unless one is already on screen.
    fn ask_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let Some(q) = self.questions.pop_front() else {
            return;
        };
        self.asking = true;
        let this = cx.entity().downgrade();
        let (title, body, kind) = match q {
            Question::Overwrite(kind) => (
                t!("files.overwrite_title").to_string(),
                t!("files.overwrite_body", name = kind.name()).to_string(),
                kind,
            ),
            Question::Conflict(kind) => (
                t!("files.conflict_title").to_string(),
                t!("files.conflict_body", name = kind.name()).to_string(),
                kind,
            ),
        };
        let yes = t!("files.overwrite").to_string();
        let more = !self.questions.is_empty();
        let answer = Rc::new(move |choice: Choice, window: &mut Window, cx: &mut App| {
            let kind = kind.clone();
            this.update(cx, |this, cx| {
                this.asking = false;
                match choice {
                    Choice::Yes => this.enqueue(forced(kind), window, cx),
                    Choice::YesAll => {
                        this.enqueue(forced(kind), window, cx);
                        // Every question that is still waiting gets the same
                        // answer.
                        for q in std::mem::take(&mut this.questions) {
                            let (Question::Overwrite(k) | Question::Conflict(k)) = q;
                            this.enqueue(forced(k), window, cx);
                        }
                    }
                    Choice::No => this.save_settled(&kind),
                }
                this.ask_next(window, cx);
                cx.notify();
            })
            .ok();
        });
        three_way(window, cx, title, body, yes, more, answer);
    }

    /// The folder the shell reported last, when following is on and it is
    /// from the session's own host.
    fn follow_target(&mut self) -> Option<String> {
        if !self.follow {
            return None;
        }
        let cwd = self.cwd_signal.as_ref()?.lock().ok()?.clone()?;
        let host = self.follow_host.get_or_insert_with(|| cwd.host.clone());
        // Another host: a nested ssh inside the terminal.
        if *host != cwd.host {
            return None;
        }
        self.followed = Some(cwd.clone());
        path::resolve_remote("/", &self.home, &cwd.path)
    }

    /// Follows the shell to its folder if it has reported a new one. Runs on
    /// every redraw of the terminal, so it has to be cheap when nothing
    /// changed.
    fn check_follow(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Ready {
            return;
        }
        let latest = self
            .cwd_signal
            .as_ref()
            .and_then(|s| s.lock().ok().and_then(|g| g.clone()));
        if latest.is_none() || latest == self.followed {
            return;
        }
        if let Some(dir) = self.follow_target()
            && dir != self.cwd
        {
            self.load(dir, None, cx);
        }
    }

    /// Side panel of a terminal: following its folder is possible.
    pub fn can_follow(&self) -> bool {
        self.attached()
    }

    /// Whether the panel follows the terminal's folder at the moment.
    pub fn is_following(&self) -> bool {
        self.follow
    }

    /// The toolbar's and the palette's "Follow terminal folder". Turning
    /// it on goes to the shell's folder at once, if it reported one.
    pub fn toggle_follow(&mut self, cx: &mut Context<Self>) {
        if !self.can_follow() {
            return;
        }
        self.follow = !self.follow;
        if self.follow {
            // Forget the last report, so the current one counts as new.
            self.followed = None;
            self.check_follow(cx);
        }
        cx.notify();
    }

    /// The toolbar actions after up, refresh and the path bar, in the
    /// order they give way to the "more" menu on a narrow pane (last first).
    fn tools(&self) -> Vec<Tool> {
        let ready = self.phase == Phase::Ready;
        let has_sel = !self.selected.is_empty();
        let cursor = self.cursor_entry();
        let one_file = self.selected.len() == 1 && cursor.is_some_and(|e| e.kind != EntryKind::Dir);
        let mut tools = vec![Tool {
            id: "files-hidden",
            icon: if self.show_hidden {
                IconName::Eye.into()
            } else {
                IconName::EyeOff.into()
            },
            label: t!("files.show_hidden").to_string(),
            enabled: true,
            pressed: Some(self.show_hidden),
            key: Some(t!("files.key_show_hidden").to_string()),
            run: |this, _, cx| this.toggle_hidden(cx),
        }];
        if self.can_follow() {
            tools.push(Tool {
                id: "files-follow",
                icon: RiftIcon::Crosshair.into(),
                label: t!("files.follow").to_string(),
                enabled: true,
                pressed: Some(self.follow),
                key: None,
                run: |this, _, cx| this.toggle_follow(cx),
            });
        }
        tools.extend([
            Tool {
                id: "files-new-folder",
                icon: RiftIcon::FolderPlus.into(),
                label: t!("files.new_folder").to_string(),
                enabled: ready,
                pressed: None,
                key: Some("F7".into()),
                run: |this, window, cx| this.new_folder(window, cx),
            },
            Tool {
                id: "files-upload",
                icon: RiftIcon::CloudUpload.into(),
                label: t!("files.upload").to_string(),
                enabled: ready,
                pressed: None,
                key: Some(t!("files.key_upload").to_string()),
                run: |this, window, cx| this.pick_upload(window, cx),
            },
            Tool {
                id: "files-download",
                icon: RiftIcon::Download.into(),
                label: t!("files.download").to_string(),
                enabled: ready && self.selection().iter().any(|e| e.kind != EntryKind::Dir),
                pressed: None,
                key: Some(t!("files.key_download").to_string()),
                run: |this, window, cx| this.download_selected(false, window, cx),
            },
            Tool {
                id: "files-edit",
                icon: RiftIcon::SquarePen.into(),
                label: t!("files.open_in_editor").to_string(),
                enabled: ready && one_file,
                pressed: None,
                key: Some(t!("files.key_open_in_editor").to_string()),
                run: |this, window, cx| this.edit_selected(window, cx),
            },
            Tool {
                id: "files-perms",
                icon: RiftIcon::Lock.into(),
                label: t!("files.chmod").to_string(),
                enabled: has_sel && self.can_chmod(),
                pressed: None,
                key: Some(t!("files.key_chmod").to_string()),
                run: |this, window, cx| this.chmod_selected(window, cx),
            },
            Tool {
                id: "files-copy-path",
                icon: IconName::Copy.into(),
                label: t!("files.copy_path").to_string(),
                enabled: ready && cursor.is_some(),
                pressed: None,
                key: None,
                run: |this, _, cx| this.copy_path(cx),
            },
        ]);
        tools
    }

    /// Up, refresh, the path bar and as many tools as fit; the others are in
    /// the "more" menu.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.phase == Phase::Ready;
        let tool = |id: &'static str, icon: Icon, label: String| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label.clone())
                .accessibility_label(label)
        };
        let tools = self.tools();
        let fit = tools_that_fit(f32::from(self.toolbar_w.get()), tools.len());
        let more: Vec<Tool> = tools[fit..].to_vec();
        let width = self.toolbar_w.clone();
        let measured = cx.entity().downgrade();
        div()
            .relative()
            .h_flex()
            .gap_1()
            .px_1()
            .py_1()
            .child(
                // Measures the toolbar: how many tools fit next frame.
                canvas(
                    move |bounds, _, cx| {
                        if width.get() != bounds.size.width {
                            width.set(bounds.size.width);
                            // Notify, not refresh: a cached view would keep
                            // the header's stale columns while rows (laid
                            // out later in this frame) already use the new ones.
                            let _ = measured.update(cx, |_, cx| cx.notify());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                tool(
                    "files-up",
                    Icon::new(IconName::ArrowUp),
                    t!("files.up").to_string(),
                )
                .disabled(!ready || path::remote_parent(&self.cwd).is_none())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_up(cx))),
            )
            .child(
                tool(
                    "files-refresh",
                    Icon::new(IconName::RefreshCw),
                    t!("files.refresh").to_string(),
                )
                .disabled(matches!(self.phase, Phase::Connecting | Phase::Blocked(_)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    if this.phase == Phase::Ready {
                        this.refresh(cx);
                    } else if !matches!(this.phase, Phase::Blocked(_)) {
                        this.connect(window, cx);
                    }
                })),
            )
            .child(self.render_path_bar(cx))
            .children(tools.into_iter().take(fit).map(|t| {
                let run = t.run;
                let tip = match &t.key {
                    Some(k) => format!("{} ({k})", t.label),
                    None => t.label.clone(),
                };
                tool(t.id, t.icon, tip)
                    .disabled(!t.enabled)
                    .when_some(t.pressed, |b, on| b.selected(on))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| run(this, window, cx)),
                    )
                    .into_any_element()
            }))
            .when(!more.is_empty(), |d| {
                d.child(more_button(more, cx.entity().downgrade()))
            })
    }

    /// The path as a row of buttons, one per folder, or the text field.
    fn render_path_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        if self.editing_path {
            return div()
                .flex_1()
                .min_w_0()
                .child(
                    Input::new(&self.path_input)
                        .small()
                        .aria_label(t!("files.path").to_string()),
                )
                .into_any_element();
        }
        let crumbs = path::crumbs(&self.cwd);
        let last = crumbs.len().saturating_sub(1);
        div()
            .id("files-crumbs")
            .flex_1()
            .min_w_0()
            .h_flex()
            .overflow_x_hidden()
            .gap_0p5()
            .text_sm()
            .children(crumbs.into_iter().enumerate().map(|(i, (label, p))| {
                div()
                    .h_flex()
                    .flex_none()
                    .when(i > 1, |d| {
                        d.child(Icon::new(IconName::ChevronRight).xsmall().text_color(muted))
                    })
                    .child(
                        Button::new(("crumb", i))
                            .ghost()
                            .xsmall()
                            .label(label.clone())
                            // The current folder in full text color, no pill
                            // (a lone "/" looked like a stray button).
                            .when(i != last, |b| b.text_color(muted))
                            .accessibility_label(t!("files.go_to", path = p.as_str()).to_string())
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.load(p.clone(), None, cx)
                            })),
                    )
            }))
            .child(
                Button::new("files-edit-path")
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(RiftIcon::Pencil))
                    .tooltip(t!("files.edit_path").to_string())
                    .accessibility_label(t!("files.edit_path").to_string())
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.edit_path(window, cx)),
                    ),
            )
            .into_any_element()
    }

    /// Which optional columns fit the panel: the name column keeps at
    /// least [`NAME_MIN_W`]; owner/group give way first, then
    /// permissions, then the date.
    fn columns(&self) -> Columns {
        columns_for(f32::from(self.toolbar_w.get()), self.has_owners())
    }

    /// The column titles. A click sorts by that column, except for owner and
    /// group.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let cols = self.columns();
        let col = |id: &'static str, key: SortKey, label: String| {
            let active = self.sort.0 == key;
            let arrow = if self.sort.1 {
                IconName::SortAscending
            } else {
                IconName::SortDescending
            };
            div()
                .id(id)
                .role(Role::ColumnHeader)
                .aria_label(label.clone())
                .h_flex()
                .gap_1()
                .cursor_pointer()
                .child(label)
                .when(active, |d| d.child(Icon::new(arrow).xsmall()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_sort(key, cx)))
        };
        div()
            .h_flex()
            .h(px(ROW_H))
            .px_2()
            .gap_2()
            .text_xs()
            .text_color(muted)
            .child(
                col("col-name", SortKey::Name, t!("files.col_name").to_string())
                    .flex_1()
                    .min_w_0(),
            )
            .child(
                col("col-size", SortKey::Size, t!("files.col_size").to_string())
                    .w(px(SIZE_W))
                    .flex_none()
                    .justify_end(),
            )
            .when(cols.modified, |d| {
                d.child(
                    col(
                        "col-modified",
                        SortKey::Modified,
                        t!("files.col_modified").to_string(),
                    )
                    .w(px(MODIFIED_W))
                    .flex_none(),
                )
            })
            .when(cols.perms, |d| {
                d.child(
                    col(
                        "col-perms",
                        SortKey::Perms,
                        t!("files.col_perms").to_string(),
                    )
                    .w(px(PERMS_W))
                    .flex_none(),
                )
            })
            .when(cols.owners, |d| {
                d.child(
                    div()
                        .id("col-owner")
                        .role(Role::ColumnHeader)
                        .w(px(OWNER_W))
                        .child(t!("files.col_owner").to_string()),
                )
                .child(
                    div()
                        .id("col-group")
                        .role(Role::ColumnHeader)
                        .w(px(OWNER_W))
                        .child(t!("files.col_group").to_string()),
                )
            })
    }

    /// One file or folder. The columns have to match [`Self::render_header`].
    fn render_row(&self, ix: usize, focused: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let e = &self.rows[ix];
        let surf = super::style::surfaces(cx);
        let theme = cx.theme();
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        let selected = self.selected.contains(&ix);
        let is_cursor = self.cursor == Some(ix);
        let icon = match e.kind {
            EntryKind::Dir => IconName::Folder,
            EntryKind::Symlink => IconName::ExternalLink,
            _ => IconName::File,
        };
        let size = match e.kind {
            EntryKind::Dir => String::new(),
            _ => listing::format_size(e.size),
        };
        let modified = e.modified.map(listing::format_time).unwrap_or_default();
        let perms = e
            .perms
            .map(|p| listing::format_perms(e.kind, p))
            // Not reported by the server (many FTP servers): a dash, not a gap.
            .unwrap_or_else(|| "-".into());
        let kind_label = match e.kind {
            EntryKind::Dir => t!("files.kind_folder"),
            EntryKind::Symlink => t!("files.kind_link"),
            _ => t!("files.kind_file"),
        };
        let owners = self.has_owners().then(|| self.owner_texts(e));
        let cols = self.columns();
        let aria = match &owners {
            Some((o, g)) => format!("{}, {kind_label}, {size}, {modified}, {o}:{g}", e.name),
            None => format!("{}, {kind_label}, {size}, {modified}", e.name),
        };
        div()
            .id(("file-row", ix))
            .role(Role::ListBoxOption)
            .aria_label(aria)
            .aria_selected(selected)
            .when(is_cursor && focused, |d| d.aria_active_descendant())
            .h(px(ROW_H))
            .w_full()
            .h_flex()
            .gap_2()
            .px_2()
            .rounded_sm()
            .text_sm()
            .text_color(fg)
            .map(|d| {
                // Accent-tinted, so a selection reads apart from hover.
                if selected {
                    d.bg(if focused {
                        theme.primary.opacity(0.2)
                    } else {
                        theme.primary.opacity(0.12)
                    })
                } else {
                    d.hover(|s| s.bg(surf.hover))
                }
            })
            .when(is_cursor && focused, |d| {
                d.border_1().border_color(theme.ring)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    let m = ev.modifiers;
                    this.select_to(ix, m.shift, m.control, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    // A right click on a selected row keeps the selection, so
                    // the menu acts on all of it.
                    if !this.selected.contains(&ix) {
                        this.select_to(ix, false, false, cx);
                    }
                }),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2
                    && let Some(e) = this.rows.get(ix).cloned()
                {
                    this.open_entry(&e, window, cx);
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .gap_1p5()
                    .child(Icon::new(icon).small().text_color(muted))
                    .child(div().min_w_0().truncate().child(e.name.clone())),
            )
            .child(
                div()
                    .w(px(SIZE_W))
                    .flex_none()
                    .text_right()
                    .text_color(muted)
                    .child(size),
            )
            .when(cols.modified, |d| {
                d.child(
                    div()
                        .w(px(MODIFIED_W))
                        .flex_none()
                        .truncate()
                        .text_color(muted)
                        .child(modified),
                )
            })
            .when(cols.perms, |d| {
                d.child(
                    div()
                        .w(px(PERMS_W))
                        .flex_none()
                        .font_family("Cascadia Mono")
                        .text_xs()
                        .text_color(muted)
                        .child(perms),
                )
            })
            .when_some(owners.filter(|_| cols.owners), |d, (owner, group)| {
                let cell = |text: String| {
                    div()
                        .w(px(OWNER_W))
                        .flex_none()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(text)
                };
                d.child(cell(owner)).child(cell(group))
            })
            .into_any_element()
    }

    /// Context menu of the list, for the current selection.
    fn row_menu(&self, menu: Menu, this: WeakEntity<Self>) -> Menu {
        let sel = self.selection();
        let one = sel.len() == 1;
        let has_file = sel.iter().any(|e| e.kind != EntryKind::Dir);
        type Act = fn(&mut FilePanelView, &mut Window, &mut Context<FilePanelView>);
        let item = |label: String, icon: Icon, enabled: bool, f: Act| {
            let this = this.clone();
            MenuItem::new(label)
                .icon(icon)
                .disabled(!enabled)
                .on_click(move |window, cx| {
                    this.update(cx, |this, cx| f(this, window, cx)).ok();
                })
        };
        menu.item(item(
            t!("files.open").to_string(),
            Icon::new(IconName::FolderOpen),
            one,
            |this, window, cx| this.open_cursor(window, cx),
        ))
        .item(
            item(
                t!("files.open_in_editor").to_string(),
                Icon::new(RiftIcon::SquarePen),
                one && has_file,
                |this, window, cx| this.edit_selected(window, cx),
            )
            .shortcut(t!("files.key_open_in_editor").to_string()),
        )
        .separator()
        .item(
            item(
                t!("files.download").to_string(),
                Icon::new(RiftIcon::Download),
                has_file,
                |this, window, cx| this.download_selected(false, window, cx),
            )
            .shortcut(t!("files.key_download").to_string()),
        )
        .item(item(
            t!("files.download_to").to_string(),
            Icon::new(RiftIcon::Download),
            has_file,
            |this, window, cx| this.download_selected(true, window, cx),
        ))
        .separator()
        .item(
            item(
                t!("files.rename").to_string(),
                Icon::new(RiftIcon::Pencil),
                one,
                |this, window, cx| this.rename_cursor(window, cx),
            )
            .shortcut("F2"),
        )
        .item(
            item(
                t!("files.chmod").to_string(),
                Icon::new(RiftIcon::Lock),
                !sel.is_empty() && self.can_chmod(),
                |this, window, cx| this.chmod_selected(window, cx),
            )
            .shortcut(t!("files.key_chmod").to_string()),
        )
        .item(item(
            t!("files.copy_path").to_string(),
            Icon::new(IconName::Copy),
            one,
            |this, _, cx| this.copy_path(cx),
        ))
        .separator()
        .item(
            item(
                t!("files.delete").to_string(),
                Icon::new(RiftIcon::Trash),
                !sel.is_empty(),
                |this, window, cx| this.delete_selected(window, cx),
            )
            .shortcut(t!("files.key_delete").to_string()),
        )
    }

    /// The rows. Files can be dropped here from the Explorer to upload them.
    fn render_list(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let muted = cx.theme().muted_foreground;
        let focused = self.focus.contains_focused(window, cx);
        let count = self.rows.len();
        let body = if count == 0 {
            div()
                .p_3()
                .text_sm()
                .text_color(muted)
                .child(if self.loading {
                    t!("files.loading").to_string()
                } else {
                    t!("files.empty").to_string()
                })
                .into_any_element()
        } else {
            uniform_list(
                "file-rows",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range.map(|ix| this.render_row(ix, focused, cx)).collect()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        let accent = cx.theme().ring;
        let this = cx.entity().downgrade();
        div()
            .id("file-list")
            .role(Role::ListBox)
            .aria_label(t!("files.list_label", path = self.cwd.as_str()).to_string())
            .key_context("FileList")
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .v_flex()
            .px_1()
            .on_key_down(cx.listener(Self::key_down))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.border_2().border_color(accent))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.upload_paths(paths.paths().to_vec(), window, cx)
            }))
            .child(body)
            .context_menu(move |menu, _, cx| match this.upgrade() {
                Some(view) => view.read(cx).row_menu(menu, this.clone()),
                None => menu,
            })
            .into_any_element()
    }

    /// The transfers below the list; nothing while there are none.
    fn render_queue(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.jobs.is_empty() {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let surf = super::style::surfaces(cx);
        let finished = self.jobs.iter().any(|j| j.state.finished());
        let rows: Vec<_> = self.jobs.iter().map(|job| render_job(job, cx)).collect();
        Some(
            div()
                .flex_none()
                .v_flex()
                .border_t_1()
                .border_color(surf.layer_border)
                .child(
                    div()
                        .h_flex()
                        .px_2()
                        .pt_1()
                        .text_xs()
                        .text_color(muted)
                        .child(div().flex_1().child(t!("files.queue").to_string()))
                        .when(finished, |d| {
                            d.child(
                                Button::new("clear-jobs")
                                    .ghost()
                                    .xsmall()
                                    .label(t!("files.clear_finished").to_string())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.clear_finished(cx)
                                    })),
                            )
                        }),
                )
                .child(
                    div()
                        .id("job-list")
                        .role(Role::List)
                        .aria_label(t!("files.queue").to_string())
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    /// The list, or what there is to say instead of it.
    fn render_body(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        match &self.phase {
            Phase::Ready => div()
                .flex_1()
                .min_h_0()
                .v_flex()
                .child(self.render_header(cx))
                .child(self.render_list(window, cx))
                .into_any_element(),
            Phase::Connecting => div()
                .p_3()
                .text_sm()
                .text_color(muted)
                .child(t!("files.connecting", name = self.name.as_str()).to_string())
                .into_any_element(),
            // The shared notice card, like the terminal's connection errors.
            Phase::Failed(msg) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(
                    notice::card(Some(Tone::Danger), cx)
                        .min_w(px(280.))
                        .child(notice::message(
                            t!("files.failed_title").to_string(),
                            Some(notice::sentence(msg)),
                            Tone::Danger,
                            cx,
                        ))
                        .child(
                            notice::actions().child(
                                Button::new("files-retry")
                                    .primary()
                                    .label(t!("files.retry").to_string())
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.connect(window, cx)
                                    })),
                            ),
                        ),
                )
                .into_any_element(),
            Phase::Blocked(msg) => div()
                .p_3()
                .text_sm()
                .text_color(danger)
                .child(msg.clone())
                .into_any_element(),
        }
    }
}

/// One transfer in the queue: name, status, cancel button and, while it
/// runs, a progress bar.
fn render_job(job: &Job, cx: &mut Context<FilePanelView>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let surf = super::style::surfaces(cx);
    let (muted, danger, accent) = (theme.muted_foreground, theme.danger, theme.primary);
    let id = job.id;
    let name = job.kind.name();
    let (done, total) = job.meter.get();
    let fraction = job.meter.fraction();
    let status = match &job.state {
        JobState::Queued => t!("files.job_queued").to_string(),
        JobState::Running => match total {
            Some(t) => format!(
                "{} / {}",
                listing::format_size(done),
                listing::format_size(t)
            ),
            None => listing::format_size(done),
        },
        JobState::Done => t!("files.job_done").to_string(),
        JobState::Cancelled => t!("files.job_cancelled").to_string(),
        JobState::Failed(e) => e.clone(),
    };
    let failed = matches!(job.state, JobState::Failed(_));
    let direction = if job.kind.is_upload() {
        t!("files.job_upload")
    } else {
        t!("files.job_download")
    };
    let pct = fraction.unwrap_or(0.0);
    div()
        .id(("job", id))
        .role(Role::ListItem)
        .aria_label(format!("{direction}: {name}, {status}"))
        .v_flex()
        .gap_0p5()
        .px_2()
        .py_1()
        .child(
            div()
                .h_flex()
                .gap_2()
                .text_xs()
                .child(
                    Icon::new(if job.kind.is_upload() {
                        RiftIcon::CloudUpload
                    } else {
                        RiftIcon::Download
                    })
                    .xsmall()
                    .text_color(muted),
                )
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(
                    div()
                        .flex_none()
                        .max_w(px(260.))
                        .truncate()
                        .text_color(if failed { danger } else { muted })
                        .child(status.clone()),
                )
                .when(!job.state.finished(), |d| {
                    let label = t!("files.cancel_job", name = name.as_str()).to_string();
                    d.child(
                        Button::new(("cancel-job", id))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip(label.clone())
                            .accessibility_label(label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.cancel_job(id, cx)
                            })),
                    )
                }),
        )
        .when(job.state == JobState::Running, |d| {
            d.child(
                div()
                    .id(("job-progress", id))
                    .role(Role::ProgressIndicator)
                    .aria_label(name.clone())
                    .aria_numeric_value(f64::from(pct) * 100.0)
                    .h(px(3.))
                    .w_full()
                    .rounded_full()
                    .bg(surf.divider)
                    .child(div().h_full().rounded_full().bg(accent).w(relative(pct))),
            )
        })
}

/// The last error above the list, with a close button.
fn error_line(error: String, cx: &mut Context<FilePanelView>) -> impl IntoElement + use<> {
    div()
        .id("files-error")
        .role(Role::Alert)
        .h_flex()
        .gap_2()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(cx.theme().danger)
        .child(div().flex_1().child(error))
        .child(
            Button::new("files-error-close")
                .ghost()
                .xsmall()
                .icon(IconName::Close)
                .accessibility_label(t!("files.dismiss").to_string())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.error = None;
                    cx.notify();
                })),
        )
}

/// The "waiting for the shell" line: the panel should follow the terminal, but
/// the shell does not report its folder. The button explains how to set that
/// up.
fn follow_hint_line(cx: &App) -> impl IntoElement + use<> {
    div()
        .h_flex()
        .gap_2()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().child(t!("files.follow_waiting").to_string()))
        .child(
            Button::new("files-follow-help")
                .ghost()
                .xsmall()
                .label(t!("files.shell_help").to_string())
                .on_click(|_: &ClickEvent, window, cx| shell_help(window, cx)),
        )
}

impl Render for FilePanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surf = super::style::surfaces(cx);
        let follow_hint = follow_hint(
            self.attached(),
            self.phase == Phase::Ready,
            self.follow,
            self.followed.is_some(),
        );
        div()
            .id("file-panel")
            .role(Role::Region)
            .aria_label(t!("files.panel_label", name = self.name.as_str()).to_string())
            .size_full()
            .v_flex()
            .when(!self.attached(), |d| d.bg(surf.layer))
            .child(self.render_toolbar(cx))
            .when_some(self.error.as_ref(), |d, err| {
                d.child(error_line(err.message().to_string(), cx))
            })
            .when(follow_hint, |d| d.child(follow_hint_line(cx)))
            .child(match self.session_notice(cx) {
                // The pane's focus lives here until the list shows, so the
                // session's prompts get the keys.
                Some(session) => div()
                    .track_focus(&self.focus)
                    .flex_1()
                    .min_h_0()
                    .child(session)
                    .into_any_element(),
                None => self.render_body(window, cx),
            })
            .children(self.render_queue(cx))
    }
}

impl Drop for FilePanelView {
    fn drop(&mut self) {
        // The panel was closed: transfers stop with it.
        for job in &self.jobs {
            job.cancel.cancel();
        }
        // Editors may still hold a file open; whatever is left goes when
        // Rift quits (or with the next run's sweep).
        if let Some(dir) = self.edit_dir.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
        // Log out politely (FTP QUIT, SFTP channel close) off the UI thread.
        let browse = self.browse.take();
        let xfer = self.xfer.clone();
        runtime::get().spawn(async move {
            if let Some(b) = browse.and_then(|b| Arc::try_unwrap(b).ok()) {
                b.into_inner().close().await;
            }
            if let Some(x) = xfer.lock().await.take() {
                x.close().await;
            }
        });
    }
}

/// One toolbar action (also an entry of the "more" menu).
#[derive(Clone)]
struct Tool {
    id: &'static str,
    icon: Icon,
    label: String,
    enabled: bool,
    /// A toggle and whether it is on.
    pressed: Option<bool>,
    /// Keyboard shortcut: in the tooltip, and in the menu's shortcut column.
    key: Option<String>,
    /// What a click does.
    run: fn(&mut FilePanelView, &mut Window, &mut Context<FilePanelView>),
}

/// The "more" menu with the tools that do not fit the toolbar.
fn more_button(tools: Vec<Tool>, this: WeakEntity<FilePanelView>) -> impl IntoElement {
    let label = t!("files.more").to_string();
    Button::new("files-more")
        .ghost()
        .small()
        .icon(IconName::Ellipsis)
        .tooltip(label.clone())
        .accessibility_label(label)
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |mut menu, _, _| {
            for t in &tools {
                let (this, run) = (this.clone(), t.run);
                let mut item = MenuItem::new(t.label.clone())
                    .icon(t.icon.clone())
                    .disabled(!t.enabled)
                    .on_click(move |window, cx| {
                        this.update(cx, |this, cx| run(this, window, cx)).ok();
                    });
                if let Some(on) = t.pressed {
                    item = item.checked(on);
                }
                if let Some(k) = &t.key {
                    item = item.shortcut(k.clone());
                }
                menu = menu.item(item);
            }
            menu
        })
}

/// Narrowest the name column gets before other columns hide.
const NAME_MIN_W: f32 = 180.;

/// Optional columns of the file list shown at the current width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Columns {
    modified: bool,
    perms: bool,
    owners: bool,
}

/// The columns that fit a panel of `width` px. 0 means that it has not been
/// measured yet, then all of them are shown.
fn columns_for(width: f32, has_owners: bool) -> Columns {
    // Row padding, scrollbar, name and size come first. Each further column
    // adds its width and one gap, and is only shown if those before it fit.
    let mut need = 16. + 12. + NAME_MIN_W + SIZE_W + COL_GAP;
    let fits = |need: f32| width <= 0. || need <= width;
    need += MODIFIED_W + COL_GAP;
    let modified = fits(need);
    need += PERMS_W + COL_GAP;
    let perms = modified && fits(need);
    need += 2. * (OWNER_W + COL_GAP);
    let owners = has_owners && perms && fits(need);
    Columns {
        modified,
        perms,
        owners,
    }
}

/// How many of `n` tools fit next to up, refresh and the path bar in a
/// toolbar `width` wide; the rest go into the "more" menu (which takes a
/// slot itself).
fn tools_that_fit(width: f32, n: usize) -> usize {
    let room = width - 2. * TOOL_W - PATH_MIN_W - 8.;
    let slots = |room: f32| (room / TOOL_W).floor().max(0.) as usize;
    if slots(room) >= n {
        n
    } else {
        slots(room - TOOL_W).min(n)
    }
}

/// The "waiting for the shell" hint: a side panel that follows, is
/// connected and has not heard from the shell yet.
fn follow_hint(attached: bool, ready: bool, follow: bool, seen: bool) -> bool {
    attached && ready && follow && !seen
}

/// Answer of a [`three_way`] question.
#[derive(Clone, Copy)]
enum Choice {
    Yes,
    /// Yes for this and every other pending question.
    YesAll,
    No,
}

type Answer = Rc<dyn Fn(Choice, &mut Window, &mut App)>;

/// The same job, now allowed to replace the file on the server.
fn forced(kind: JobKind) -> JobKind {
    match kind {
        JobKind::Upload { local, remote, .. } => JobKind::Upload {
            local,
            remote,
            overwrite: true,
        },
        JobKind::EditSave {
            edit,
            remote,
            local,
            known,
            local_stamp,
            ..
        } => JobKind::EditSave {
            edit,
            remote,
            local,
            known,
            local_stamp,
            force: true,
        },
        other => other,
    }
}

/// Asks with "Skip" and the red button `yes`, plus "for all" when `more`
/// questions wait. `answer` runs exactly once. Closing the dialog counts as
/// "Skip".
fn three_way(
    window: &mut Window,
    cx: &mut App,
    title: String,
    body: String,
    yes: String,
    more: bool,
    answer: Answer,
) {
    let done = Rc::new(std::cell::Cell::new(false));
    // A button closes the dialog, which also calls `on_close`. Only the first
    // answer counts.
    let once = {
        let done = done.clone();
        Rc::new(move |c: Choice, window: &mut Window, cx: &mut App| {
            if !done.replace(true) {
                answer(c, window, cx);
            }
        })
    };
    window.open_dialog(cx, move |dialog, _, cx| {
        let (a, b, c, closed) = (once.clone(), once.clone(), once.clone(), once.clone());
        dialog
            .title(title.clone())
            .w(px(460.))
            .bg(cx.theme().popover)
            .child(div().text_sm().child(body.clone()))
            .footer(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("q-no")
                            .label(t!("files.skip").to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                window.close_dialog(cx);
                                a(Choice::No, window, cx);
                            }),
                    )
                    .when(more, |d| {
                        d.child(
                            Button::new("q-all")
                                .danger()
                                .label(t!("files.overwrite_all").to_string())
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    window.close_dialog(cx);
                                    b(Choice::YesAll, window, cx);
                                }),
                        )
                    })
                    .child(Button::new("q-yes").danger().label(yes.clone()).on_click(
                        move |_: &ClickEvent, window, cx| {
                            window.close_dialog(cx);
                            c(Choice::Yes, window, cx);
                        },
                    )),
            )
            .on_close(move |_: &ClickEvent, window, cx| closed(Choice::No, window, cx))
    });
}

/// Snippets that make a shell report its folder (OSC 7), for the user to
/// add to their rc file themselves. Rift never changes remote files. The
/// folder is encoded as in `crate::shell_integration`.
pub(crate) const SHELL_SNIPPETS: &[(&str, &str, &str)] = &[
    (
        "bash",
        "~/.bashrc",
        r#"_rift_osc7() { local d; d=${PWD//\%/%25}; d=${d//$'\e'/%1B}; d=${d//$'\a'/%07}; d=${d//$'\030'/%18}; d=${d//$'\032'/%1A}; printf '\033]7;file://%s%s\033\\' "$HOSTNAME" "$d"; }; PROMPT_COMMAND="_rift_osc7${PROMPT_COMMAND:+;$PROMPT_COMMAND}""#,
    ),
    (
        "zsh",
        "~/.zshrc",
        r#"autoload -Uz add-zsh-hook; _rift_osc7() { local d; d=${PWD//\%/%25}; d=${d//$'\e'/%1B}; d=${d//$'\a'/%07}; d=${d//$'\030'/%18}; d=${d//$'\032'/%1A}; printf '\e]7;file://%s%s\e\\' "$HOST" "$d"; }; add-zsh-hook precmd _rift_osc7"#,
    ),
    (
        "fish",
        "~/.config/fish/config.fish",
        r#"function __rift_osc7 --on-event fish_prompt; printf '\e]7;file://%s%s\e\\' "$hostname" (string escape --style=url -- "$PWD"); end"#,
    ),
];

/// Dialog with the snippets from [`SHELL_SNIPPETS`] and a copy button for each.
fn shell_help(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let surf = super::style::surfaces(cx);
        dialog
            .title(t!("files.shell_help").to_string())
            .w(px(640.))
            .bg(cx.theme().popover)
            .child(
                div()
                    .v_flex()
                    .gap_3()
                    .text_sm()
                    .child(t!("files.shell_help_body").to_string())
                    .children(
                        SHELL_SNIPPETS
                            .iter()
                            .enumerate()
                            .map(|(i, (shell, rc, code))| {
                                let label = t!("files.copy_snippet", shell = *shell).to_string();
                                div()
                                    .v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap_2()
                                            .child(div().font_semibold().child(*shell))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child(*rc),
                                            )
                                            .child(
                                                Button::new(("copy-snippet", i))
                                                    .xsmall()
                                                    .icon(IconName::Copy)
                                                    .label(t!("files.copy").to_string())
                                                    .accessibility_label(label)
                                                    .on_click(move |_: &ClickEvent, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                (*code).to_string(),
                                                            ),
                                                        );
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .p_2()
                                            .rounded_md()
                                            .bg(surf.card)
                                            .font_family("Cascadia Mono")
                                            .text_xs()
                                            .child(SharedString::from(*code)),
                                    )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(t!("files.shell_help_note").to_string()),
                    ),
            )
    });
}

/// The user's Downloads folder (Explorer's setting), else
/// `%USERPROFILE%\Downloads`.
fn downloads_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders";
        if let Ok(k) = windows_registry::CURRENT_USER.open(key)
            && let Ok(p) = k.get_string("{374DE290-123F-4565-9164-39C4925E467B}")
        {
            let p = PathBuf::from(p);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    let p = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads");
    p.is_dir().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_errors_survive_the_reload_after_them() {
        let op = || Some(PanelError::Operation("denied".into()));
        let load = || Some(PanelError::Load("gone".into()));
        assert_eq!(PanelError::after_load(op(), true), op());
        // Another folder: the error is about something that is out of sight.
        assert_eq!(PanelError::after_load(op(), false), None);
        assert_eq!(PanelError::after_load(load(), true), None);
        assert_eq!(PanelError::after_load(load(), false), None);
        assert_eq!(PanelError::after_load(None, true), None);
    }

    #[test]
    fn narrow_lists_hide_columns_before_the_name_shrinks() {
        let all = columns_for(1200., true);
        assert!(all.modified && all.perms && all.owners);
        let mid = columns_for(560., true);
        assert!(mid.modified && mid.perms && !mid.owners);
        let narrow = columns_for(450., true);
        assert!(narrow.modified && !narrow.perms);
        let tiny = columns_for(300., true);
        assert!(!tiny.modified && !tiny.perms && !tiny.owners);
        assert!(columns_for(0., false).perms);
    }

    #[test]
    fn narrow_toolbars_move_tools_into_the_menu() {
        let n = 8;
        // Wide: everything, no menu.
        assert_eq!(tools_that_fit(2000., n), n);
        let exact = 2. * TOOL_W + PATH_MIN_W + 8. + n as f32 * TOOL_W;
        assert_eq!(tools_that_fit(exact, n), n);
        // One slot short: the menu takes a slot as well.
        assert_eq!(tools_that_fit(exact - 1., n), n - 2);
        // Very narrow: only the menu.
        assert_eq!(tools_that_fit(100., n), 0);
        assert_eq!(tools_that_fit(0., n), 0);
    }

    #[test]
    fn follow_hint_only_while_waiting_for_the_shell() {
        assert!(follow_hint(true, true, true, false));
        // Already heard from the shell, following off, not connected yet,
        // or no terminal (FTP, SFTP tab): no hint.
        assert!(!follow_hint(true, true, true, true));
        assert!(!follow_hint(true, true, false, false));
        assert!(!follow_hint(true, false, true, false));
        assert!(!follow_hint(false, true, true, false));
    }
}
