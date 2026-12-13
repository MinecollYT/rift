//! Polls one session on the SSH runtime: the built-in values in one exec
//! per second at most, each read only when its widget's interval is due
//! ([`due`]), and each command widget on its own interval. Results go to
//! the UI through a channel. Dropping the [`Poller`] stops every task.

use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::MissedTickBehavior;
use uuid::Uuid;

use super::config::WidgetKind;
use super::stats::{Parsed, Stats, Tracker, parse, snippet};
use crate::ssh::{ExecError, SessionHandle, runtime};

/// What to poll.
#[derive(Debug, Clone, PartialEq)]
pub struct PollConfig {
    /// Enabled built-in widgets with their interval in seconds (at least 1).
    pub builtin: Vec<(WidgetKind, u32)>,
    pub custom: Vec<CustomPoll>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CustomPoll {
    pub id: Uuid,
    pub command: String,
    pub interval: Duration,
    pub lines: usize,
}

impl PollConfig {
    pub fn is_empty(&self) -> bool {
        self.builtin.is_empty() && self.custom.is_empty()
    }
}

/// Why a poll gave no values.
#[derive(Debug, Clone, PartialEq)]
pub enum PollError {
    Exec(ExecError),
    /// The output was not the snippet's (no `sh`, broken shell).
    Garbled,
}

#[derive(Debug)]
pub enum Update {
    Stats(Result<Stats, PollError>),
    /// The server has no /proc; built-in polling stopped.
    Unsupported,
    Custom(Uuid, Result<String, ExecError>),
}

/// Running poll tasks; dropped = stopped.
pub struct Poller {
    tasks: Vec<AbortHandle>,
}

impl Drop for Poller {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// Starts polling `session`. Must be called from the UI thread (it only
/// spawns onto the SSH runtime, which exists once a session is connected).
pub fn start(
    session: &SessionHandle,
    cfg: &PollConfig,
    tx: mpsc::UnboundedSender<Update>,
) -> Poller {
    let rt = runtime::get();
    let mut tasks = Vec::new();
    if !cfg.builtin.is_empty() {
        let (session, tx, kinds) = (session.clone(), tx.clone(), cfg.builtin.clone());
        tasks.push(rt.spawn(builtin_loop(session, kinds, tx)).abort_handle());
    }
    for c in &cfg.custom {
        let (session, tx, c) = (session.clone(), tx.clone(), c.clone());
        tasks.push(rt.spawn(custom_loop(session, c, tx)).abort_handle());
    }
    Poller { tasks }
}

fn ticker(every: Duration) -> tokio::time::Interval {
    let mut t = tokio::time::interval(every);
    // A slow poll pushes the next one back instead of bunching them up.
    t.set_missed_tick_behavior(MissedTickBehavior::Delay);
    t
}

async fn run(session: &SessionHandle, command: &str) -> Result<String, ExecError> {
    session
        .exec(command.to_string())
        .await
        .unwrap_or(Err(ExecError::NotConnected))
}

/// Built-in kinds to read at second `t` since polling started: those whose
/// interval divides `t` (all at 0). Rates (CPU, network) need two reads, so
/// they are read again at second 1 instead of a whole interval later.
pub fn due(kinds: &[(WidgetKind, u32)], t: u64) -> Vec<WidgetKind> {
    kinds
        .iter()
        .filter(|(k, secs)| {
            t.is_multiple_of(u64::from((*secs).max(1)))
                || (t == 1 && matches!(k, WidgetKind::Cpu | WidgetKind::Network))
        })
        .map(|(k, _)| *k)
        .collect()
}

async fn builtin_loop(
    session: SessionHandle,
    kinds: Vec<(WidgetKind, u32)>,
    tx: mpsc::UnboundedSender<Update>,
) {
    let mut tracker = Tracker::default();
    // Wakes every second but execs only when something is due; a slow exec
    // pushes the schedule back instead of bunching reads up.
    let mut tick = ticker(Duration::from_secs(1));
    for t in 0u64.. {
        tick.tick().await;
        let now = due(&kinds, t);
        if now.is_empty() {
            continue;
        }
        let update = match run(&session, &snippet(&now)).await {
            Ok(out) => match parse(&out) {
                Some(Parsed::Sample(s)) => Update::Stats(Ok(tracker.push(s, &now, Instant::now()))),
                Some(Parsed::Unsupported) => {
                    let _ = tx.send(Update::Unsupported);
                    return;
                }
                None => Update::Stats(Err(PollError::Garbled)),
            },
            Err(e) => {
                let gone = e == ExecError::NotConnected;
                let _ = tx.send(Update::Stats(Err(PollError::Exec(e))));
                if gone {
                    return;
                }
                continue;
            }
        };
        if tx.send(update).is_err() {
            return;
        }
    }
}

async fn custom_loop(session: SessionHandle, c: CustomPoll, tx: mpsc::UnboundedSender<Update>) {
    let mut tick = ticker(c.interval);
    loop {
        tick.tick().await;
        let r = run(&session, &c.command).await;
        let gone = r == Err(ExecError::NotConnected);
        let r = r.map(|out| first_lines(&out, c.lines));
        if tx.send(Update::Custom(c.id, r)).is_err() || gone {
            return;
        }
    }
}

/// Longest line a command widget shows.
const MAX_LINE: usize = 200;

/// The first `n` non-empty-at-the-end lines of `out`, without terminal
/// escape sequences and control characters, each cut at [`MAX_LINE`].
pub fn first_lines(out: &str, n: usize) -> String {
    let clean = strip_escapes(out);
    let lines: Vec<String> = clean
        .trim_matches(|c| c == '\n' || c == '\r')
        .lines()
        .take(n)
        .map(|l| l.trim_end().chars().take(MAX_LINE).collect())
        .collect();
    lines.join("\n")
}

/// Drops CSI/OSC escape sequences and control characters (tabs become a space).
fn strip_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI: parameters up to a final byte in @..~
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ESC \
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => out.push(' '),
            '\n' => out.push('\n'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_by_interval() {
        use WidgetKind::*;
        let kinds = [(Cpu, 2), (Memory, 10), (Disks, 60), (Network, 2), (Os, 0)];
        // Everything at the start; `Os` with 0 counts as every second.
        assert_eq!(due(&kinds, 0), [Cpu, Memory, Disks, Network, Os]);
        // Second read of the rates right after the first.
        assert_eq!(due(&kinds, 1), [Cpu, Network, Os]);
        assert_eq!(due(&kinds, 2), [Cpu, Network, Os]);
        assert_eq!(due(&kinds, 10), [Cpu, Memory, Network, Os]);
        assert_eq!(due(&kinds, 60), [Cpu, Memory, Disks, Network, Os]);
        let slow = [(Disks, 60), (Uptime, 30)];
        assert!(due(&slow, 1).is_empty());
        assert!(due(&slow, 45).is_empty());
        assert_eq!(due(&slow, 30), [Uptime]);
        assert_eq!(due(&slow, 120), [Disks, Uptime]);
    }

    #[test]
    fn first_lines_trims_and_cleans() {
        let out = "\n\x1b[1;32mup\x1b[0m\tok\r\nsecond  \nthird\nfourth\n";
        assert_eq!(first_lines(out, 3), "up ok\nsecond\nthird");
        assert_eq!(first_lines("\x1b]0;title\x07x", 1), "x");
        assert_eq!(first_lines("", 3), "");
        let long = "a".repeat(500);
        assert_eq!(first_lines(&long, 1).len(), MAX_LINE);
    }
}
