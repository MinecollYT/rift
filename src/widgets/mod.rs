//! Server widgets: live values of the active tab's server, read over an
//! extra exec channel of its existing SSH connection.
//!
//! `config` is what is stored, `stats` reads and parses the values,
//! `poller` runs the polls on the SSH runtime. The views are in
//! `ui::widgets`.

pub mod config;
pub mod poller;
pub mod stats;
