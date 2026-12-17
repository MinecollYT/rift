//! Everything about the terminal of a tab.
//!
//! - `core`: one session's screen and scrollback (`alacritty_terminal`) with its
//!   VT parser. `snapshot` turns it into what one frame draws, `highlight` adds
//!   the colors of the highlighting rules, `search` finds text in it.
//! - `osc7`, `osc133`: read the shell's reports from the output (current folder,
//!   command marks). `blocks` builds command blocks from the marks.
//! - `setup`: installs the shell integration after login, and in the shell of
//!   another user that `switch` recognises. `history`, `fix` and `correction` use
//!   the commands that were seen that way.
//! - `input`: keys and clipboard to bytes. `log`: the session log file.
//! - `view`: the GPUI view that connects all of this with a session.

pub mod blocks;
pub mod core;
pub mod correction;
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
pub mod switch;
pub mod view;

// Control characters that begin, end or abort an escape sequence, for the two
// OSC scanners.
/// Ends an OSC (the short form of `ESC \`).
const BEL: u8 = 0x07;
/// CAN and SUB abort a sequence, whatever state it is in.
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
/// Begins every sequence, and the terminator `ESC \`.
const ESC: u8 = 0x1b;

/// The byte that exactly two hex digits stand for. `from_str_radix` would also
/// take a sign (`+1`).
pub fn hex_byte(digits: &[u8]) -> Option<u8> {
    let &[hi, lo] = digits else { return None };
    let value = |d: u8| char::from(d).to_digit(16);
    u8::try_from(value(hi)? << 4 | value(lo)?).ok()
}
