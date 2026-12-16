//! SSH support on top of `russh`.
//!
//! A connection runs like this: the UI calls [`runtime::start`], which spawns
//! [`session::connect_via`] on the shared tokio runtime. The session opens the
//! TCP connection (`tcp`), checks the host key ([`known_hosts`]), logs in
//! (`auth`, with [`agent`] and [`key_cache`]), opens the shell and starts the
//! port forwards (`forward`). The UI only ever talks to it through a
//! [`SessionHandle`] and the [`SessionEvent`]s coming back. Whatever ends a
//! session is reported as a [`ConnectError`] ([`error`]).

pub mod agent;
mod agent_forward;
mod auth;
pub mod error;
mod forward;
pub mod key_cache;
pub mod known_hosts;
pub mod runtime;
pub mod session;
pub(crate) mod tcp;

pub use error::ConnectError;
pub use session::{ConnectOptions, ExecError, Hop, SessionEvent, SessionHandle};

#[cfg(test)]
mod tests;
