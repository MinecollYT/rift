//! Terminal glue: `alacritty_terminal` state, keyboard input mapping and
//! clipboard behaviour. The GPUI renderer builds on top of this.

pub mod core;
pub mod highlight;
pub mod input;
pub mod log;
pub mod osc7;
pub mod search;
pub mod snapshot;
pub mod view;
