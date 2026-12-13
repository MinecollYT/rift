//! SSH support: host key verification shared with OpenSSH, sessions, auth.

pub mod agent;
mod agent_forward;
mod auth;
pub mod error;
mod forward;
pub mod key_cache;
// Not wired into the UI yet; consumed by the connection tasks.
#[allow(dead_code)]
pub mod known_hosts;
pub mod runtime;
pub mod session;
pub(crate) mod tcp;

pub use error::ConnectError;
#[allow(unused_imports)]
// consumed by the terminal view (Task 8) and the main window (Task 10)
pub use session::{
    ConnectOptions, ExecError, Hop, SessionEvent, SessionHandle, SftpChannel, connect,
};

#[cfg(test)]
mod tests;
