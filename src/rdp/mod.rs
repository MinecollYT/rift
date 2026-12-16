//! RDP sessions on IronRDP: connection (TLS, NLA/CredSSP), the decoded
//! desktop as a shared frame, input, resize and text clipboard. Runs on the
//! shared tokio runtime (`ssh::runtime`), created on first use, never on
//! the startup path. The view lives in `ui::rdp_view`.
//!
//! [`start`] spawns the session task (`session::run`) and returns a
//! [`Handle`]. From then on the view sends [`Command`]s, the session answers
//! with [`Event`]s, and the pixels travel outside of both channels: the
//! session decodes into the [`SharedFrame`] and only posts "redraw".

pub mod clipboard;
pub mod frame;
pub mod keys;
pub mod pin;
mod session;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ironrdp_pdu::input::fast_path::FastPathInputEvent;
use tokio::sync::mpsc;
use zeroize::Zeroizing;

pub use frame::SharedFrame;
pub use pin::CertProblem;
pub use session::clamp_size;

/// Everything a session needs; the password only in memory.
pub struct Params {
    pub host: String,
    pub port: u16,
    pub username: String,
    /// Empty: none (local account or a domain in the user name).
    pub domain: String,
    pub password: Zeroizing<String>,
    /// Desktop size to ask for, in device pixels.
    pub size: (u16, u16),
    /// 15, 16, 24 or 32.
    pub color_depth: u32,
    /// SHA-256 fingerprint of a certificate the user trusted.
    pub pin: Option<String>,
    /// Text clipboard in both directions.
    pub clipboard: bool,
}

/// What the view sends to the session.
#[derive(Debug)]
pub enum Command {
    /// Keys and mouse, already in RDP's form.
    Input(Vec<FastPathInputEvent>),
    /// New desktop size in device pixels (display control channel).
    Resize(u32, u32),
    /// The local clipboard holds this text: offer it to the server.
    CopyText(String),
    /// End the session.
    Close,
}

/// How a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Closed {
    /// The user closed it (tab, disconnect button).
    User,
    /// The server ended it (logoff, disconnect, another login).
    Server(String),
    /// Failed: `t!()` key of the summary and the technical details.
    Failed { key: &'static str, details: String },
}

/// What the session reports to the view.
#[derive(Debug)]
pub enum Event {
    /// The handshake refused the certificate; the session is over.
    Certificate(CertProblem),
    /// Logged in; the desktop has this size (device pixels).
    Connected { width: u16, height: u16 },
    /// The desktop changed size (resize, server side).
    Resized { width: u16, height: u16 },
    /// New pixels in the shared frame. Sent once, then not again until the
    /// view has called [`Handle::redraw_done`], however many updates arrive.
    Redraw,
    /// The server's clipboard has this text.
    RemoteText(String),
    /// The server cannot change the desktop size on the fly.
    ResizeUnsupported,
    /// The session is over; the last event, unless `Certificate` was.
    Closed(Closed),
}

/// The view's end of a running session. Cheap to clone; when the last clone
/// is dropped the session ends.
#[derive(Clone)]
pub struct Handle {
    tx: mpsc::UnboundedSender<Command>,
    frame: SharedFrame,
    /// An `Event::Redraw` is on its way that the view has not handled yet.
    redraw: Arc<AtomicBool>,
}

impl Handle {
    /// Sends a command; does nothing when the session is over.
    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    /// Sends keys and mouse events; an empty list is not worth a message.
    pub fn input(&self, events: Vec<FastPathInputEvent>) {
        if !events.is_empty() {
            self.send(Command::Input(events));
        }
    }

    pub fn close(&self) {
        self.send(Command::Close);
    }

    pub fn frame(&self) -> &SharedFrame {
        &self.frame
    }

    /// Lets the session post the next `Event::Redraw`. Until this is called,
    /// new pixels only mark the frame dirty and cause no event.
    pub fn redraw_done(&self) {
        self.redraw.store(false, Ordering::Release);
    }
}

/// Starts a session on the shared runtime; returns at once.
pub fn start(params: Params) -> (Handle, mpsc::UnboundedReceiver<Event>) {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let frame = frame::new_shared();
    let redraw = Arc::new(AtomicBool::new(false));
    let handle = Handle {
        tx: cmd_tx,
        frame: frame.clone(),
        redraw: redraw.clone(),
    };
    crate::ssh::runtime::get().spawn(session::run(params, cmd_rx, ev_tx, frame, redraw));
    (handle, ev_rx)
}

/// User name and domain for the login. `DOMAIN\user` is split when no domain
/// is set; an explicit domain wins and the user name stays as typed.
/// `user@domain` is never split.
pub fn split_user(username: &str, domain: &str) -> (String, Option<String>) {
    let user = username.trim();
    let domain = domain.trim();
    if !domain.is_empty() {
        return (user.to_string(), Some(domain.to_string()));
    }
    if let Some((d, u)) = user.split_once('\\')
        && !d.is_empty()
        && !u.is_empty()
    {
        return (u.to_string(), Some(d.to_string()));
    }
    // user@domain is a UPN: NTLM and Windows take it as the user name.
    (user.to_string(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_and_domain() {
        assert_eq!(split_user("bob", ""), ("bob".into(), None));
        assert_eq!(
            split_user("CORP\\bob", ""),
            ("bob".into(), Some("CORP".into()))
        );
        assert_eq!(
            split_user(" bob ", " CORP "),
            ("bob".into(), Some("CORP".into()))
        );
        // An explicit domain keeps the name as typed.
        assert_eq!(
            split_user("X\\bob", "CORP"),
            ("X\\bob".into(), Some("CORP".into()))
        );
        assert_eq!(
            split_user("bob@corp.example", ""),
            ("bob@corp.example".into(), None)
        );
        assert_eq!(split_user("\\bob", ""), ("\\bob".into(), None));
    }
}
