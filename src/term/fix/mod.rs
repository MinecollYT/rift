//! Corrections for failed commands: `gti status` -> `git status`. Pure logic,
//! no I/O: it sees the command line, its exit code, its output and this
//! connection's earlier commands, nothing else. A suggestion is shown and
//! typed on request, never run.
//!
//! The rules follow nvbn/thefuck (MIT, Copyright (c) 2015-2022 Vladimir
//! Iakovlev, https://github.com/nvbn/thefuck, see `THIRD_PARTY.md`), reworked
//! for a client that cannot look at the server: no file, `PATH` or process
//! lookups and no extra commands there.
//!
//! The output is whatever the server sends, so it is not trusted: it mostly
//! selects among words the user typed and lists in here ([`data`]). A word
//! that does come from the output has to be plain ([`words::clean`]) and close
//! to the typed one. Commands may hold secrets: nothing in here logs.

mod data;
mod parse;
mod rules;
#[cfg(test)]
mod tests;
mod words;

#[cfg(test)]
use rules::RULES;

use super::history::is_safe;
use parse::{Part, parse};

/// Bytes of output looked at, from the end, where errors are. Bounds the time
/// a hostile or just very long output can cost.
const MAX_OUTPUT: usize = 16 * 1024;
/// Earlier commands looked at, newest first.
const MAX_HISTORY: usize = 200;
/// Longer earlier commands are skipped.
const MAX_HISTORY_LEN: usize = 512;
/// Suggestions returned.
const MAX_FIXES: usize = 3;

/// The shell a command ran in, as far as known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shell {
    /// Told from the output: PowerShell's and cmd's messages are distinctive.
    #[default]
    Unknown,
    /// Local PowerShell or cmd: `\` is no escape, there is no `sudo`.
    Windows,
}

/// A command that failed. No `Debug`: command lines may hold secrets.
pub struct Failed<'a> {
    /// The command line as the user entered it.
    pub command: &'a str,
    /// `None` when the shell did not report one. Then only a clear "command
    /// not found" leads to a suggestion.
    pub exit: Option<i32>,
    /// Its output as text, wrapped rows joined.
    pub output: &'a str,
    /// Earlier commands of this connection that worked, oldest first.
    pub history: &'a [&'a str],
    pub shell: Shell,
}

/// A corrected command. No `Debug`, for the same reason.
#[derive(Clone, PartialEq, Eq)]
pub struct Fix {
    /// The whole command line.
    pub command: String,
    /// Which rule found it, one of [`RULES`].
    pub rule: &'static str,
    /// Runs with more rights or can destroy something: show that.
    pub risky: bool,
}

/// What a rule sees: one simple command of the line, and its surroundings.
struct Cx<'a> {
    /// The whole line; corrections are edits of it.
    line: &'a str,
    /// All simple commands of the line.
    parts: &'a [Part],
    /// The one the rule looks at.
    part: &'a Part,
    /// Output, quotes made uniform.
    out: &'a str,
    /// Earlier commands, newest first.
    history: &'a [&'a str],
    /// PowerShell or cmd, where some corrections do not exist.
    windows: bool,
}

/// Whether `code` is worth a look at all. Ctrl+C and crashes are not typos: 130
/// and up is 128 plus the signal that ended the command (INT, QUIT, ABRT, KILL,
/// SEGV, PIPE, TERM).
pub fn failed(code: Option<i32>) -> bool {
    /// Ctrl+C on Windows (`STATUS_CONTROL_C_EXIT`).
    const CTRL_C: i32 = 0xC000_013A_u32 as i32;
    !matches!(
        code,
        Some(0 | 130 | 131 | 134 | 137 | 139 | 141 | 143 | CTRL_C)
    )
}

/// Corrected commands for a failed one, best first, at most three. Empty
/// whenever there is doubt.
pub fn suggest(failed_command: &Failed) -> Vec<Fix> {
    let line = failed_command.command;
    if !failed(failed_command.exit) || line.trim().is_empty() || !is_safe(line) {
        return Vec::new();
    }
    // Cut the output down first, so everything after this has bounded cost.
    let out = words::normalize(words::tail(failed_command.output, MAX_OUTPUT));
    let windows = failed_command.shell == Shell::Windows || rules::windows_message(&out);
    let Some(parts) = parse(line, windows) else {
        return Vec::new();
    };
    // Earlier commands can end up in a suggestion, so they are checked as well.
    let history: Vec<&str> = failed_command
        .history
        .iter()
        .rev()
        .take(MAX_HISTORY)
        .copied()
        .filter(|c| c.len() <= MAX_HISTORY_LEN && *c != line && is_safe(c))
        .collect();
    // Exactly one simple command may be the culprit.
    let mut found: Vec<Fix> = Vec::new();
    for part in &parts {
        let cx = Cx {
            line,
            parts: &parts,
            part,
            out: &out,
            history: &history,
            windows,
        };
        let fixes = rules::run(&cx, failed_command.exit.is_some());
        if fixes.is_empty() {
            continue;
        }
        // Two parts could be meant: no telling which one failed.
        if !found.is_empty() {
            return Vec::new();
        }
        found = fixes;
    }
    checked(found, line, windows)
}

/// The last check, the same for every rule: a correction of `line` has to be
/// new, complete and safe to type. Adds the warning where one is due.
fn checked(found: Vec<Fix>, line: &str, windows: bool) -> Vec<Fix> {
    let mut out: Vec<Fix> = Vec::new();
    for mut fix in found {
        let same = fix.command.split_whitespace().eq(line.split_whitespace());
        // Half a quote or the like would leave the shell waiting.
        let whole = parse(&fix.command, windows).is_some();
        if same || !whole || !is_safe(&fix.command) || out.iter().any(|f| f.command == fix.command)
        {
            continue;
        }
        fix.risky |= rules::raises_risk(&fix.command, windows);
        out.push(fix);
        if out.len() == MAX_FIXES {
            break;
        }
    }
    out
}
