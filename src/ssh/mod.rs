//! SSH support: host key verification shared with OpenSSH, sessions, auth.

pub mod agent;
mod auth;
// Not wired into the UI yet; consumed by the connection tasks.
#[allow(dead_code)]
pub mod known_hosts;
pub mod runtime;
#[allow(dead_code)] // consumed by the terminal view (Task 8) and the main window (Task 10)
pub mod session;

#[allow(unused_imports)]
// consumed by the terminal view (Task 8) and the main window (Task 10)
pub use session::{ConnectOptions, SessionEvent, SessionHandle, connect};

#[cfg(test)]
mod tests;
