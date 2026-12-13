//! The one tokio runtime all SSH sessions share. GPUI has no tokio runtime,
//! so it is created lazily when the first connection opens, never on the
//! startup path.

use std::sync::OnceLock;

use tokio::runtime::{Builder, Runtime};
use tokio::sync::mpsc;

use super::session::{ConnectOptions, Hop, SessionEvent, SessionHandle, connect_via};
use crate::credentials::Resolved;
use crate::model::Connection;

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// The shared runtime, created on first use.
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

/// Starts a session on the shared runtime. Returns at once: `connect` only
/// spawns the session task, all network work happens on the runtime.
pub fn start(
    jumps: Vec<Hop>,
    conn: Connection,
    login: Resolved,
    size: (u16, u16),
    opts: ConnectOptions,
) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
    get().block_on(connect_via(jumps, conn, login, size, opts))
}
