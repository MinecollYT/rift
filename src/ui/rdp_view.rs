//! An RDP tab: login, certificate check, the remote desktop and its input.
//!
//! The session (`crate::rdp`) runs on its own and decodes into a shared frame.
//! This view copies changed tiles of 256 px out of it into GPUI images and
//! draws them scaled to the pane. Keys come from a low-level hook
//! (`rdp::keys::hook`) while the view has the focus, so that Alt+Tab or the
//! Windows key reach the server; mouse and wheel come from GPUI.
//!
//! The usual way through [`State`]: `Loading` reads the saved password or leads
//! to `Login`, `Ready` waits until the pane has a size, then `Connecting` and
//! `Connected`. `Closed` and `Certificate` end the session. `Closed` and a
//! certificate the user decides to trust go back to the start with
//! [`RdpView::reconnect`]; a changed certificate only offers to edit the
//! connection.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{
    AnyElement, AnyWindowHandle, AppContext as _, Bounds, ClickEvent, ClipboardItem, Context,
    Corners, Entity, FocusHandle, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, NavigationDirection, ParentElement, Pixels, Point, Render,
    RenderImage, ScrollDelta, ScrollEvent, Size, Styled, Subscription, Task, Window, canvas, div,
    point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::spinner::Spinner;
use gpui_component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _};
use ironrdp_input::{MousePosition, Operation, WheelRotations};
use rust_i18n::t;
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use super::app::Workspace;
use crate::credentials::Resolved;
use crate::model::{Auth, Connection};
use crate::rdp::frame::{self, TILE};
use crate::rdp::keys::{self, Keyboard, RawKey};
use crate::rdp::{self, CertProblem, Closed, Command, Event, Handle};
use crate::secrets::{self, SecretKind};
use crate::ui::notice::{self, Tone};

/// A new desktop size is only asked for when the pane has kept its size for
/// this long, so dragging a divider or the window border asks only once.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(400);

/// Number for the next view. It tells the keyboard hook who holds it, so a view
/// can only release its own claim.
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

/// Where the tab is, see the module text.
enum State {
    /// Reading the saved password.
    Loading,
    /// User name and/or password to type.
    Login {
        user: Entity<InputState>,
        pass: Entity<InputState>,
        _subs: Vec<Subscription>,
    },
    /// Credentials ready, waiting for the pane's size.
    Ready(Zeroizing<String>),
    /// The session runs but has no picture yet.
    Connecting(Handle),
    /// The desktop is shown.
    Connected(Handle),
    /// The certificate failed the check (unknown, or a pin mismatch).
    Certificate(CertProblem),
    /// The session has ended, with the reason.
    Closed(Closed),
}

/// Where the desktop sits in the pane (window pixels) and its size.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Placement {
    origin: Point<Pixels>,
    size: Size<Pixels>,
    desktop: (u16, u16),
}

/// Fits a `desktop` (device pixels) into `pane` (window pixels at `scale`),
/// centered. It is shown 1:1 if it fits and otherwise made smaller with the
/// same proportions, but never enlarged.
fn place(pane: Bounds<Pixels>, scale: f32, desktop: (u16, u16)) -> Placement {
    let (dw, dh) = (f32::from(desktop.0.max(1)), f32::from(desktop.1.max(1)));
    let (pw, ph) = (pane.size.width.as_f32(), pane.size.height.as_f32());
    let natural = (dw / scale, dh / scale);
    let k = (pw / natural.0).min(ph / natural.1).clamp(0.0, 1.0);
    let (w, h) = (natural.0 * k, natural.1 * k);
    Placement {
        origin: point(
            pane.origin.x + px(((pw - w) / 2.).floor()),
            pane.origin.y + px(((ph - h) / 2.).floor()),
        ),
        size: size(px(w), px(h)),
        desktop,
    }
}

/// The desktop pixel under window point `p`. A point next to the desktop gives
/// the nearest pixel at its edge.
fn to_desktop(p: Point<Pixels>, at: Placement) -> MousePosition {
    let map = |v: Pixels, o: Pixels, len: Pixels, max: u16| {
        let len = len.as_f32().max(1.);
        let rel = ((v - o).as_f32() / len).clamp(0., 1.);
        ((rel * f32::from(max)) as u16).min(max.saturating_sub(1))
    };
    MousePosition {
        x: map(p.x, at.origin.x, at.size.width, at.desktop.0),
        y: map(p.y, at.origin.y, at.size.height, at.desktop.1),
    }
}

/// Converts a GPUI scroll into wheel units, 120 per notch, or `None` if nothing
/// is left to scroll.
///
/// GPUI reports lines: notches times the lines per notch set in Windows, 3 by
/// default. 40 units per line therefore make 120 per notch. GPUI also turns
/// Shift+wheel into a horizontal scroll. That is undone here, because the
/// server gets the Shift key itself and would turn it a second time.
fn wheel(delta: ScrollDelta, shift: bool) -> Option<WheelRotations> {
    let (x, y) = match delta {
        ScrollDelta::Lines(p) => (p.x * 40., p.y * 40.),
        ScrollDelta::Pixels(p) => (p.x.as_f32() * 2., p.y.as_f32() * 2.),
    };
    let (is_vertical, v) = if shift || y == 0. {
        (shift, if shift { x } else { -x })
    } else {
        (true, y)
    };
    // The protocol has 9 bits with a sign for the rotation.
    let units = v.round().clamp(-255., 255.) as i16;
    (units != 0).then_some(WheelRotations {
        is_vertical,
        rotation_units: units,
    })
}

/// The mouse button as RDP knows it, `None` for others.
fn rdp_button(b: MouseButton) -> Option<ironrdp_input::MouseButton> {
    use ironrdp_input::MouseButton as R;
    Some(match b {
        MouseButton::Left => R::Left,
        MouseButton::Right => R::Right,
        MouseButton::Middle => R::Middle,
        MouseButton::Navigate(NavigationDirection::Back) => R::X1,
        MouseButton::Navigate(NavigationDirection::Forward) => R::X2,
    })
}

/// The GPUI images of the desktop, one per tile, row by row. Only changed tiles
/// are copied and uploaded to the GPU again.
#[derive(Default)]
struct Tiles {
    /// The frame the images were made from. The session counts it up when the
    /// desktop gets a new size.
    generation: u64,
    /// Tiles per row.
    cols: u16,
    images: Vec<Option<Arc<RenderImage>>>,
}

impl Tiles {
    /// Copies the changed tiles out of `f` and empties its list of changes.
    /// Returns the images that were replaced; the caller has to drop them, GPUI
    /// keeps the textures otherwise.
    fn update(&mut self, f: &mut frame::Frame) -> Vec<Arc<RenderImage>> {
        let (w, h) = (f.width(), f.height());
        let cols = w.div_ceil(TILE);
        let rows = h.div_ceil(TILE);
        let mut todo = BTreeSet::new();
        let mut old = Vec::new();
        // Another size: none of the old tiles fits, so start over with the
        // whole frame.
        if f.generation != self.generation || self.cols != cols {
            old.extend(self.images.drain(..).flatten());
            self.images = vec![None; usize::from(cols) * usize::from(rows)];
            self.generation = f.generation;
            self.cols = cols;
            f.dirty.clear();
            f.dirty.push(f.full());
        }
        for r in f.dirty.drain(..) {
            todo.extend(frame::tiles_of(r));
        }
        let stride = f.image.stride();
        let data = f.image.data();
        for (col, row) in todo {
            let ix = usize::from(row) * usize::from(cols) + usize::from(col);
            let Some(slot) = self.images.get_mut(ix) else {
                continue;
            };
            let (tw, th, px) = frame::copy_tile(data, stride, w, h, col, row);
            let Some(buf) = image::RgbaImage::from_raw(tw, th, px) else {
                continue;
            };
            let img = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
            old.extend(slot.replace(img));
        }
        old
    }

    /// Takes all images out. The generation no longer matches any frame after
    /// this, so the next [`Self::update`] copies everything again.
    fn take_all(&mut self) -> Vec<Arc<RenderImage>> {
        self.generation = u64::MAX;
        self.images.drain(..).flatten().collect()
    }
}

/// View of one RDP tab.
pub struct RdpView {
    conn: Connection,
    /// User name and where the password is saved.
    login: Resolved,
    workspace: Entity<Workspace>,
    /// `host:port` for the texts.
    title: String,
    focus: FocusHandle,
    state: State,
    /// Keys and mouse buttons the server believes to be pressed.
    keyboard: Keyboard,
    /// Our number for the keyboard hook.
    owner: u64,
    /// The window the view is drawn in (changes when the tab moves).
    host: Rc<Cell<AnyWindowHandle>>,
    /// Keys from the hook while captured.
    keys_tx: mpsc::UnboundedSender<RawKey>,
    /// Whether we hold the keyboard hook.
    captured: bool,
    tiles: Rc<RefCell<Tiles>>,
    /// Last pane bounds and scale, from the canvas.
    pane: Rc<Cell<(Bounds<Pixels>, f32)>>,
    /// Where the desktop was drawn last, to translate the mouse position.
    placement: Placement,
    /// Desktop size last asked for (fit mode), in device pixels.
    asked: (u32, u32),
    /// False once the server has said that it cannot change the desktop size.
    resizable: bool,
    /// Waits for [`RESIZE_DEBOUNCE`]; replacing it starts the wait again.
    resize_task: Option<Task<()>>,
    /// Text last exchanged with the server's clipboard (no echo).
    clip_seen: Option<String>,
    /// The technical details of an error are shown.
    details_open: bool,
    /// Passes the session's events on to [`Self::on_event`].
    _pump: Option<Task<()>>,
    /// Reads the saved password.
    _load: Option<Task<()>>,
    /// Passes the keys of the hook on to [`Self::on_key`].
    _keys: Task<()>,
    _subs: Vec<Subscription>,
}

impl RdpView {
    /// Creates the view and starts with the saved password or the login card.
    /// The session itself starts after the first layout.
    pub fn new(
        conn: Connection,
        login: Resolved,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let host = Rc::new(Cell::new(window.window_handle()));
        let (keys_tx, keys_rx) = mpsc::unbounded_channel();
        let subs = Self::focus_subscriptions(&focus, window, cx);
        // The tab was closed: give the keyboard back, end the session and free
        // the textures.
        cx.on_release(|v: &mut Self, cx| {
            keys_release(v.owner);
            if let Some(h) = v.handle() {
                h.close();
            }
            for img in v.tiles.borrow_mut().take_all() {
                cx.drop_image(img, None);
            }
        })
        .detach();
        let keys = Self::pump(keys_rx, host.clone(), Self::on_key, cx);
        let title = format!("{}:{}", conn.host.trim(), conn.port);
        let mut v = Self {
            conn,
            login,
            workspace,
            title,
            focus,
            state: State::Loading,
            keyboard: Keyboard::default(),
            owner: NEXT_OWNER.fetch_add(1, Ordering::Relaxed),
            host,
            keys_tx,
            captured: false,
            tiles: Rc::default(),
            pane: Rc::new(Cell::new((Bounds::default(), 1.))),
            placement: Placement::default(),
            asked: (0, 0),
            resizable: true,
            resize_task: None,
            clip_seen: None,
            details_open: false,
            _pump: None,
            _load: None,
            _keys: keys,
            _subs: subs,
        };
        v.load_password(window, cx);
        v
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Connecting or connected: counts for the close confirmation.
    pub fn is_open(&self) -> bool {
        matches!(
            self.state,
            State::Connecting(_) | State::Connected(_) | State::Ready(_) | State::Loading
        )
    }

    /// The running session, if there is one.
    fn handle(&self) -> Option<&Handle> {
        match &self.state {
            State::Connecting(h) | State::Connected(h) => Some(h),
            _ => None,
        }
    }

    /// The tab moved to another window. Textures and the key hook belong to a
    /// window, so both are given up here; the next frame and the next focus get
    /// new ones.
    pub fn move_to_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_keys();
        self.host.set(window.window_handle());
        for img in self.tiles.borrow_mut().take_all() {
            cx.drop_image(img, None);
        }
        self._subs = Self::focus_subscriptions(&self.focus, window, cx);
        cx.notify();
    }

    /// Follows the focus of the view and of `window`. Bound to that window,
    /// so a move to another one needs new subscriptions.
    fn focus_subscriptions(
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        vec![
            cx.on_focus(focus, window, |v, w, cx| {
                v.sync_capture(w, cx);
                v.focus_login(w, cx);
            }),
            cx.on_blur(focus, window, |v, w, cx| v.sync_capture(w, cx)),
            cx.observe_window_activation(window, |v, w, cx| v.sync_capture(w, cx)),
        ]
    }

    /// Saved password (off the UI thread, Windows Hello gated) or the login
    /// prompt.
    fn load_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let user_known = !self.login.login.username.trim().is_empty();
        let saved = matches!(self.login.login.auth, Auth::Password { save: true });
        if !(user_known && saved) {
            self.ask_login(window, cx);
            return;
        }
        self.state = State::Loading;
        let owner = self.login.owner;
        let host = self.host.clone();
        let read = cx
            .background_executor()
            .spawn(async move { secrets::get(owner, SecretKind::Password) });
        self._load = Some(cx.spawn(async move |this, cx| {
            let got = read.await;
            let _ = cx.update_window(host.get(), |_, window, cx| {
                this.update(cx, |v, cx| match got {
                    Ok(Some(pw)) => {
                        v.state = State::Ready(pw);
                        v.try_start(cx);
                    }
                    Ok(None) => v.ask_login(window, cx),
                    Err(e) => {
                        v.state = State::Closed(Closed::Failed {
                            key: "rdp.error.secret",
                            details: format!("{e:#}"),
                        });
                        cx.notify();
                    }
                })
            });
        }));
        cx.notify();
    }

    /// Shows the login card, with the known user name filled in.
    fn ask_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let username = self.login.login.username.clone();
        let user = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("editor.user").to_string())
                .default_value(username)
        });
        let pass = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t!("editor.password").to_string())
        });
        let enter = |v: &mut Self,
                     _: &Entity<InputState>,
                     ev: &InputEvent,
                     w: &mut Window,
                     cx: &mut Context<Self>| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                v.submit_login(w, cx);
            }
        };
        let subs = vec![
            cx.subscribe_in(&user, window, enter),
            cx.subscribe_in(&pass, window, enter),
        ];
        self.state = State::Login {
            user,
            pass,
            _subs: subs,
        };
        // Deferred: whoever opened the pane focuses it after this, and the
        // pane's focus is forwarded here (`focus_login`).
        let this = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = this.update(cx, |v, cx| v.focus_login(window, cx));
        });
        cx.notify();
    }

    /// While the login card shows, the pane's focus goes to its first empty
    /// field (the password once the user name is known).
    fn focus_login(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let State::Login { user, pass, .. } = &self.state {
            let first = if user.read(cx).value().trim().is_empty() {
                user
            } else {
                pass
            };
            first.update(cx, |i, cx| i.focus(window, cx));
        }
    }

    /// Cancel on the login card: clears the typed password and closes the
    /// session.
    fn cancel_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let State::Login { pass, .. } = &self.state {
            pass.update(cx, |i, cx| i.set_value("", window, cx));
        }
        self.state = State::Closed(Closed::User);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Connect on the login card. Without a user name nothing happens.
    fn submit_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Login { user, pass, .. } = &self.state else {
            return;
        };
        let name = user.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        let pw = Zeroizing::new(pass.read(cx).value().to_string());
        // The typed password lives on in the session only.
        pass.update(cx, |i, cx| i.set_value("", window, cx));
        self.login.login.username = name;
        self.state = State::Ready(pw);
        window.focus(&self.focus, cx);
        self.try_start(cx);
    }

    /// Starts the session if the password is there and the pane has a size,
    /// which the desktop size depends on. Otherwise it waits:
    /// [`Self::layout_changed`] tries again.
    fn try_start(&mut self, cx: &mut Context<Self>) {
        let (pane, scale) = self.pane.get();
        if pane.size.width <= px(0.) {
            cx.notify();
            return;
        }
        let State::Ready(pw) = std::mem::replace(&mut self.state, State::Loading) else {
            return;
        };
        let opts = &self.conn.rdp;
        let size = opts
            .fixed_size()
            .unwrap_or_else(|| device_size(pane, scale));
        let (username, domain) = rdp::split_user(&self.login.login.username, &opts.domain);
        let (handle, events) = rdp::start(rdp::Params {
            host: self.conn.host.trim().to_string(),
            port: self.conn.port,
            username,
            domain: domain.unwrap_or_default(),
            password: pw,
            size,
            color_depth: opts.color_depth(),
            pin: self.conn.tls_pin.clone(),
            clipboard: opts.clipboard,
        });
        self.asked = (u32::from(size.0), u32::from(size.1));
        self.resizable = true;
        self.state = State::Connecting(handle);
        self._pump = Some(Self::pump(events, self.host.clone(), Self::on_event, cx));
        cx.notify();
    }

    /// Passes everything that arrives in `items` to `handle`, on the UI thread
    /// and in the window that shows the view at that moment. Ends with the
    /// sender, the view or the window.
    fn pump<T: 'static>(
        mut items: mpsc::UnboundedReceiver<T>,
        host: Rc<Cell<AnyWindowHandle>>,
        handle: fn(&mut Self, T, &mut Window, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(item) = items.recv().await {
                let alive = cx.update_window(host.get(), |_, window, cx| {
                    this.update(cx, |v, cx| handle(v, item, window, cx)).is_ok()
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        })
    }

    /// Something happened in the session.
    fn on_event(&mut self, ev: Event, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            Event::Redraw => {}
            Event::Connected { width, height } => {
                if let State::Connecting(h) = &self.state {
                    self.state = State::Connected(h.clone());
                }
                self.asked = (width.into(), height.into());
                self.sync_capture(window, cx);
                // The pane may have changed while logging in.
                self.layout_changed(cx);
            }
            Event::Resized { width, height } => self.asked = (width.into(), height.into()),
            Event::ResizeUnsupported => self.resizable = false,
            // Remembered, so that it is not sent back as something copied here.
            Event::RemoteText(text) => {
                self.clip_seen = Some(text.clone());
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            Event::Certificate(problem) => {
                self.release_keys();
                self.state = State::Certificate(problem);
            }
            Event::Closed(how) => {
                self.release_keys();
                self.state = State::Closed(how);
            }
        }
        cx.notify();
    }

    /// A key from the hook. Arrives for press and release.
    fn on_key(&mut self, k: RawKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.handle().cloned() else {
            return;
        };
        let Some(key) = keys::translate(k, keys::vk_to_scan) else {
            return;
        };
        if !k.is_up() && self.keyboard.is_release_combo(key) {
            // Ctrl+Alt+Home: the keyboard goes back to Rift.
            h.input(self.keyboard.release_all());
            window.blur(cx);
            return;
        }
        h.input(self.keyboard.key(key, k.is_up()));
    }

    /// Takes the keyboard or gives it back. We want it while connected, with
    /// the focus on the desktop and the window in front. Called whenever one of
    /// these may have changed.
    fn sync_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = matches!(self.state, State::Connected(_))
            && self.focus.is_focused(window)
            && window.is_window_active();
        if want == self.captured {
            return;
        }
        if !want {
            self.release_keys();
            return;
        }
        let hwnd = crate::platform::window_handle(window);
        self.captured = keys_capture(self.owner, hwnd, self.keys_tx.clone());
        if let Some(h) = self.handle().cloned() {
            // The lock keys may have changed while another program had the
            // keyboard.
            let (caps, num, scroll) = keys::local_locks();
            h.input(vec![keys::sync_event(caps, num, scroll)]);
            // Text copied here since the last look goes to the server.
            if self.conn.rdp.clipboard
                && let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
                && self.clip_seen.as_ref() != Some(&text)
            {
                self.clip_seen = Some(text.clone());
                h.send(Command::CopyText(text));
            }
        }
        cx.notify();
    }

    /// Gives the keyboard back, if we have it, and releases every key on the
    /// server. Without that a held Alt or Ctrl would stay pressed there.
    fn release_keys(&mut self) {
        if !self.captured {
            return;
        }
        self.captured = false;
        keys_release(self.owner);
        if let Some(h) = self.handle().cloned() {
            h.input(self.keyboard.release_all());
        }
    }

    /// The pane has a new size or scale: starts a waiting session, or asks the
    /// server for a desktop that fits. A desktop with a fixed size is only
    /// scaled.
    fn layout_changed(&mut self, cx: &mut Context<Self>) {
        match &self.state {
            State::Ready(_) => self.try_start(cx),
            State::Connected(_) if self.resizable && self.conn.rdp.fixed_size().is_none() => {
                let (pane, scale) = self.pane.get();
                let (w, h) = device_size(pane, scale);
                let (w, h) = rdp::clamp_size(w.into(), h.into());
                let want = (u32::from(w), u32::from(h));
                if want == self.asked {
                    return;
                }
                self.resize_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(RESIZE_DEBOUNCE).await;
                    let _ = this.update(cx, |v, _| {
                        if let Some(h) = v.handle().cloned() {
                            v.asked = want;
                            h.send(Command::Resize(want.0, want.1));
                        }
                    });
                }));
            }
            _ => {}
        }
    }

    /// Starts over with the same connection.
    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The old session's last events must not land on the new state.
        self._pump = None;
        if let Some(h) = self.handle() {
            h.close();
        }
        self.details_open = false;
        self.keyboard = Keyboard::default();
        // Picks up edits (pin, options) made since.
        if let Some(c) = self
            .workspace
            .read(cx)
            .profile
            .connections
            .iter()
            .find(|c| c.id == self.conn.id)
        {
            self.conn = c.clone();
        }
        self.load_password(window, cx);
        window.focus(&self.focus, cx);
    }

    /// Pins the presented certificate in the profile and connects again.
    fn trust(&mut self, fingerprint: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.conn.id;
        let fp = fingerprint.clone();
        let saved = self.workspace.update(cx, |ws, cx| {
            let r = ws.edit_profile(|p| {
                if let Some(c) = p.connections.iter_mut().find(|c| c.id == id) {
                    c.tls_pin = Some(fp);
                }
            });
            cx.notify();
            r
        });
        // Without a saved pin nothing connects; the question stays on screen.
        if let Err(e) = saved {
            window.push_notification(e.to_string(), cx);
            return;
        }
        self.conn.tls_pin = Some(fingerprint);
        self.reconnect(window, cx);
    }

    /// The Disconnect button.
    fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.release_keys();
        if let Some(h) = self.handle() {
            h.close();
        }
        self.state = State::Closed(Closed::User);
        cx.notify();
    }

    /// Sends mouse input while connected. The database leaves out what does not
    /// change anything, such as a move to the same pixel.
    fn mouse(&mut self, ops: Vec<Operation>) {
        if let (Some(h), State::Connected(_)) = (self.handle().cloned(), &self.state) {
            h.input(self.keyboard.database().apply(ops).into_vec());
        }
    }

    /// The mouse moved over the desktop.
    fn mouse_moved(&mut self, e: &MouseMoveEvent, window: &Window) {
        // The server cursor is drawn into the picture; hide ours.
        if matches!(self.state, State::Connected(_)) {
            crate::platform::hide_cursor(crate::platform::window_handle(window));
        }
        let p = to_desktop(e.position, self.placement);
        let mut ops = vec![Operation::MouseMove(p)];
        // Released outside the desktop: let go there too.
        if e.pressed_button.is_none() {
            use ironrdp_input::MouseButton as B;
            let db = self.keyboard.database();
            ops.extend(
                [B::Left, B::Right, B::Middle]
                    .into_iter()
                    .filter(|b| db.is_mouse_button_pressed(*b))
                    .map(Operation::MouseButtonReleased),
            );
        }
        self.mouse(ops);
    }

    /// Draws the desktop. The first closure of the canvas runs during layout
    /// and notices size changes, the second one paints.
    fn render_desktop(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.handle().map(|h| (h.frame().clone(), h.clone()));
        let tiles = self.tiles.clone();
        let pane = self.pane.clone();
        let this = cx.entity().downgrade();
        canvas(
            move |bounds, window, cx| {
                let scale = window.scale_factor();
                if pane.get() != (bounds, scale) {
                    pane.set((bounds, scale));
                    // Deferred, because the view cannot be changed in the
                    // middle of a frame.
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |v, cx| v.layout_changed(cx));
                    });
                }
            },
            move |bounds, (), window, cx| {
                let Some((shared, handle)) = frame else {
                    return;
                };
                // The session writes into the same frame, so the lock is only
                // held for copying.
                let (dropped, desktop) = {
                    let mut f = frame::lock(&shared);
                    let d = tiles.borrow_mut().update(&mut f);
                    (d, (f.width(), f.height()))
                };
                // From now on the session may announce new pixels again.
                handle.redraw_done();
                for img in dropped {
                    cx.drop_image(img, Some(window));
                }
                let at = place(bounds, window.scale_factor(), desktop);
                // Window pixels per desktop pixel.
                let k = at.size.width.as_f32() / f32::from(desktop.0.max(1));
                let tiles = tiles.borrow();
                for (ix, img) in tiles.images.iter().enumerate() {
                    let Some(img) = img else { continue };
                    let cols = usize::from(tiles.cols.max(1));
                    let (col, row) = ((ix % cols) as f32, (ix / cols) as f32);
                    let s = img.size(0);
                    let t = f32::from(TILE) * k;
                    let b = Bounds::new(
                        point(at.origin.x + px(col * t), at.origin.y + px(row * t)),
                        size(px(s.width.0 as f32 * k), px(s.height.0 as f32 * k)),
                    );
                    let _ = window.paint_image(b, b, Corners::default(), img.clone(), 0, false);
                }
            },
        )
        .absolute()
        .size_full()
    }

    /// What lies over the desktop in every state but `Connected`: progress,
    /// login, certificate, or why the session ended.
    fn render_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = match &self.state {
            State::Connected(_) => return None,
            State::Loading | State::Ready(_) | State::Connecting(_) => div()
                .h_flex()
                .gap_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Spinner::new().small())
                .child(t!("rdp.connecting", host = self.title).to_string())
                .into_any_element(),
            State::Login { user, pass, .. } => self.render_login(user, pass, cx),
            State::Certificate(problem) => self.render_certificate(problem, cx),
            State::Closed(how) => self.render_closed(how, cx),
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(card)
                .into_any_element(),
        )
    }

    /// The login card with user name and password.
    fn render_login(
        &self,
        user: &Entity<InputState>,
        pass: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        notice::card(None, cx)
            .min_w(px(320.))
            .child(notice::prompt_label(
                t!("rdp.login_body", host = self.title).to_string(),
            ))
            .child(notice::field(
                t!("editor.user").to_string(),
                Input::new(user).aria_label(t!("editor.user").to_string()),
            ))
            .child(notice::field(
                t!("editor.password").to_string(),
                Input::new(pass)
                    .mask_toggle()
                    .aria_label(t!("editor.password").to_string()),
            ))
            .child(
                notice::actions()
                    .child(
                        Button::new("rdp-login-cancel")
                            .label(t!("terminal.cancel").to_string())
                            .on_click(
                                cx.listener(|v, _: &ClickEvent, w, cx| v.cancel_login(w, cx)),
                            ),
                    )
                    .child(
                        Button::new("rdp-login")
                            .primary()
                            .label(t!("rdp.connect").to_string())
                            .on_click(
                                cx.listener(|v, _: &ClickEvent, w, cx| v.submit_login(w, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The certificate failed the check. An unknown one can be trusted; a
    /// changed one blocks, only the connection editor can clear the pin.
    fn render_certificate(&self, problem: &CertProblem, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let mono = |text: String| div().font_family("Consolas").text_sm().child(text);
        // Same look as the terminal's notices.
        let title = |text: String, tone: Tone| div().child(notice::message(text, None, tone, cx));
        let body = |text: String| div().text_sm().text_color(muted).child(text);
        match problem {
            CertProblem::Unknown {
                fingerprint,
                reason,
            } => {
                let fp = fingerprint.clone();
                notice::card(None, cx)
                    .child(title(
                        t!("rdp.cert.unknown_title").to_string(),
                        Tone::Warning,
                    ))
                    .child(body(
                        t!("rdp.cert.unknown_body", host = self.title).to_string(),
                    ))
                    .child(body(t!("rdp.cert.reason", reason = reason).to_string()))
                    .child(body(t!("terminal.host_key.fingerprint").to_string()))
                    .child(mono(fingerprint.clone()))
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("rdp-cert-cancel")
                                    .ghost()
                                    .label(t!("rdp.cancel").to_string())
                                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| {
                                        v.state = State::Closed(Closed::User);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("rdp-cert-trust")
                                    .primary()
                                    .label(t!("terminal.host_key.trust").to_string())
                                    .on_click(cx.listener(move |v, _: &ClickEvent, w, cx| {
                                        v.trust(fp.clone(), w, cx)
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            CertProblem::Changed { pinned, presented } => notice::card(None, cx)
                .child(title(
                    t!("rdp.cert.changed_title").to_string(),
                    Tone::Danger,
                ))
                .child(body(
                    t!("rdp.cert.changed_body", host = self.title).to_string(),
                ))
                .child(body(t!("rdp.cert.pinned").to_string()))
                .child(mono(pinned.clone()))
                .child(body(t!("rdp.cert.presented").to_string()))
                .child(mono(presented.clone()))
                .child(div().h_flex().justify_end().child(self.edit_button()))
                .into_any_element(),
        }
    }

    /// Why the session ended, with Edit and Reconnect.
    fn render_closed(&self, how: &Closed, cx: &mut Context<Self>) -> AnyElement {
        let (headline, details, tone) = match how {
            Closed::User => (t!("rdp.closed.user").to_string(), None, Tone::Info),
            Closed::Server(reason) => (
                t!("rdp.closed.server").to_string(),
                Some(reason.clone()),
                Tone::Info,
            ),
            Closed::Failed { key, details } => {
                (t!(*key).to_string(), Some(details.clone()), Tone::Danger)
            }
        };
        let failed = tone == Tone::Danger;
        let hint = match how {
            Closed::Failed { key, .. } => rdp_hint(key).map(|k| t!(k).to_string()),
            _ => None,
        };
        let open = self.details_open;
        let this = cx.entity().downgrade();
        notice::card(failed.then_some(Tone::Danger), cx)
            .min_w(px(320.))
            .child(notice::message(headline, hint, tone, cx))
            .when_some(details.filter(|d| !d.is_empty()), |c, d| {
                c.child(notice::details(
                    "rdp",
                    d.clone(),
                    d,
                    open,
                    "Consolas".into(),
                    move |_, cx| {
                        let _ = this.update(cx, |v, cx| {
                            v.details_open = !v.details_open;
                            cx.notify();
                        });
                    },
                    cx,
                ))
            })
            .child(
                notice::actions()
                    .when(failed, |d| d.child(notice::close_button("rdp-close")))
                    .child(self.edit_button())
                    .child(
                        Button::new("rdp-reconnect")
                            .primary()
                            .label(t!("terminal.reconnect").to_string())
                            .on_click(cx.listener(|v, _: &ClickEvent, w, cx| v.reconnect(w, cx))),
                    ),
            )
            .into_any_element()
    }

    /// Button that opens the connection editor.
    fn edit_button(&self) -> Button {
        notice::edit_button("rdp-edit", self.conn.id)
    }

    /// The line above the desktop: who gets the keys, Ctrl+Alt+Del, disconnect.
    /// Windows keeps the real Ctrl+Alt+Del to itself, so it needs a button.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let hint = if self.captured {
            t!("rdp.keys_captured")
        } else {
            t!("rdp.keys_click")
        };
        div()
            .h_flex()
            .flex_none()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(muted)
            .child(div().flex_1().min_w_0().truncate().child(hint.to_string()))
            .child(
                Button::new("rdp-cad")
                    .ghost()
                    .xsmall()
                    .label(t!("rdp.ctrl_alt_del").to_string())
                    .on_click(cx.listener(|v, _: &ClickEvent, _, _| {
                        if let Some(h) = v.handle().cloned() {
                            h.input(v.keyboard.ctrl_alt_del());
                        }
                    })),
            )
            .child(
                Button::new("rdp-disconnect")
                    .ghost()
                    .xsmall()
                    .label(t!("rdp.disconnect").to_string())
                    .on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.disconnect(cx))),
            )
    }
}

/// Locale key of the advice under an error headline, if there is any for it.
fn rdp_hint(key: &str) -> Option<&'static str> {
    match key {
        "rdp.error.auth" => Some("rdp.hint.auth"),
        "rdp.error.connect" | "rdp.error.timeout" => Some("rdp.failed_hint"),
        "rdp.error.denied" => Some("rdp.hint.denied"),
        "rdp.error.negotiation" | "rdp.error.tls" => Some("rdp.hint.security"),
        "rdp.error.secret" => Some("rdp.hint.secret"),
        _ => None,
    }
}

/// Size of `pane` in device pixels, as RDP takes it.
fn device_size(pane: Bounds<Pixels>, scale: f32) -> (u16, u16) {
    let d = |v: Pixels| (v.as_f32() * scale).round().clamp(0., f32::from(u16::MAX)) as u16;
    (d(pane.size.width), d(pane.size.height))
}

/// [`keys::hook::capture`]; there is only a hook on Windows.
#[cfg(windows)]
fn keys_capture(owner: u64, hwnd: isize, tx: mpsc::UnboundedSender<RawKey>) -> bool {
    keys::hook::capture(owner, hwnd, tx)
}

#[cfg(not(windows))]
fn keys_capture(_: u64, _: isize, _: mpsc::UnboundedSender<RawKey>) -> bool {
    false
}

/// [`keys::hook::release`].
#[cfg(windows)]
fn keys_release(owner: u64) {
    keys::hook::release(owner);
}

#[cfg(not(windows))]
fn keys_release(_: u64) {}

impl gpui::Focusable for RdpView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RdpView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Login card: the pane itself (or nothing) holding focus means the
        // focus belongs in the first empty field. Catches focus moves that
        // land after `ask_login`'s deferred focus.
        if matches!(self.state, State::Login { .. })
            && (self.focus.is_focused(window) || window.focused(cx).is_none())
        {
            self.focus_login(window, cx);
        }
        let connected = matches!(self.state, State::Connected(_));
        // The mouse handlers need the placement of the frame that is about to
        // be drawn.
        if connected && let Some(h) = self.handle() {
            let desktop = {
                let f = frame::lock(h.frame());
                (f.width(), f.height())
            };
            let (pane, scale) = self.pane.get();
            self.placement = place(pane, scale.max(0.1), desktop);
        }
        let overlay = self.render_overlay(cx);
        div()
            .v_flex()
            .size_full()
            .when(connected, |d| d.child(self.render_toolbar(cx)))
            .child(
                div()
                    .id("rdp-desktop")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .track_focus(&self.focus)
                    .child(self.render_desktop(cx))
                    .children(overlay)
                    .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, w, _| v.mouse_moved(e, w)))
                    .on_any_mouse_down(cx.listener(|v, e: &MouseDownEvent, w, cx| {
                        if !matches!(v.state, State::Connected(_)) {
                            return;
                        }
                        w.focus(&v.focus, cx);
                        if let Some(b) = rdp_button(e.button) {
                            let p = to_desktop(e.position, v.placement);
                            v.mouse(vec![
                                Operation::MouseMove(p),
                                Operation::MouseButtonPressed(b),
                            ]);
                        }
                    }))
                    .capture_any_mouse_up(cx.listener(|v, e: &MouseUpEvent, _, _| {
                        if let Some(b) = rdp_button(e.button) {
                            let p = to_desktop(e.position, v.placement);
                            v.mouse(vec![
                                Operation::MouseMove(p),
                                Operation::MouseButtonReleased(b),
                            ]);
                        }
                    }))
                    .on_scroll(cx.listener(|v, e: &ScrollEvent, _, _| {
                        if let Some(r) = wheel(e.delta, e.modifiers.shift) {
                            v.mouse(vec![Operation::WheelRotations(r)]);
                        }
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(10.), px(20.)), size(px(w), px(h)))
    }

    #[test]
    fn desktop_fits_the_pane() {
        // 1:1 at 100 %: centered.
        let at = place(pane(1000., 800.), 1., (800, 600));
        assert_eq!(at.size, size(px(800.), px(600.)));
        assert_eq!(at.origin, point(px(110.), px(120.)));
        // 150 % display: a fitting desktop fills the pane exactly.
        let at = place(pane(1000., 800.), 1.5, (1500, 1200));
        assert_eq!(at.size, size(px(1000.), px(800.)));
        // Too big: shrunk keeping the ratio.
        let at = place(pane(500., 800.), 1., (1000, 500));
        assert_eq!(at.size, size(px(500.), px(250.)));
    }

    #[test]
    fn mouse_maps_into_the_desktop() {
        let at = place(pane(500., 800.), 1., (1000, 500));
        let p = to_desktop(point(px(10. + 250.), at.origin.y + px(125.)), at);
        assert_eq!((p.x, p.y), (500, 250));
        // Outside: clamped to the edge.
        let p = to_desktop(point(px(-50.), px(5000.)), at);
        assert_eq!((p.x, p.y), (0, 499));
    }

    #[test]
    fn wheel_notches() {
        let up = wheel(ScrollDelta::Lines(point(0., 3.)), false).unwrap();
        assert!(up.is_vertical);
        assert_eq!(up.rotation_units, 120);
        // Shift+wheel comes as x from GPUI and stays vertical.
        let s = wheel(ScrollDelta::Lines(point(-3., 0.)), true).unwrap();
        assert!(s.is_vertical);
        assert_eq!(s.rotation_units, -120);
        assert!(wheel(ScrollDelta::Lines(point(0., 0.)), false).is_none());
        let h = wheel(ScrollDelta::Lines(point(3., 0.)), false).unwrap();
        assert!(!h.is_vertical);
        assert_eq!(h.rotation_units, -120);
    }

    #[test]
    fn device_size_rounds() {
        assert_eq!(device_size(pane(100.5, 50.), 2.), (201, 100));
    }
}
