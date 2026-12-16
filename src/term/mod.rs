//! Terminal glue: `alacritty_terminal` state, keyboard input mapping and
//! clipboard behaviour. The GPUI renderer builds on top of this.

pub mod blocks;
pub mod core;
#[allow(dead_code, reason = "wired to the terminal view in a later commit")]
pub mod fix;
pub mod highlight;
pub mod history;
pub mod input;
pub mod log;
pub mod osc133;
pub mod osc7;
pub mod search;
pub mod setup;
pub mod snapshot;
pub mod view;
