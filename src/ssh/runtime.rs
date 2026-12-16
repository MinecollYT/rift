//! The one tokio runtime for everything in Rift that talks to the network
//! through async libraries (SSH sessions, file transfer, RDP, the tools page),
//! and for a small helper task of every local shell.
//!
//! russh and the other libraries need tokio, which GPUI does not provide. The
//! runtime is created when the first of them is used, so a start that opens
//! neither a connection nor a local shell does not pay for its threads.

use std::sync::OnceLock;

use tokio::runtime::{Builder, Runtime};
use tokio::sync::mpsc;

use super::session::{ConnectOptions, Hop, SessionEvent, SessionHandle, connect_via};
use crate::credentials::Resolved;
use crate::model::Connection;

/// Set by the first call of [`get`] and kept until Rift exits.
static RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// The shared runtime, created on first use. Panics if Windows cannot start
/// the worker threads; nothing that connects could work without them.
///
/// It has only two worker threads, because the sessions wait for the network
/// most of the time. Code that blocks (reading Credential Manager, deriving a
/// key from a passphrase, a Windows Hello prompt) must therefore go through
/// `spawn_blocking`, or it holds up the output of every other tab.
pub fn get() -> &'static Runtime {
    RUNTIME.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rift-ssh")
            .enable_all()
            .build()
            .expect("tokio runtime for SSH sessions")
    })
}

/// Starts an SSH session to `conn` through the jump hosts `jumps` (empty for a
/// direct connection) with a terminal of `size` (columns, rows).
///
/// May be called on the UI thread: `connect_via` only spawns the session task,
/// so `block_on` returns at once and all network work happens on the runtime.
pub fn start(
    jumps: Vec<Hop>,
    conn: Connection,
    login: Resolved,
    size: (u16, u16),
    opts: ConnectOptions,
) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
    get().block_on(connect_via(jumps, conn, login, size, opts))
}
