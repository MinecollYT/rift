//! Polls one session on the SSH runtime: the built-in snippet every
//! `interval`, each command widget on its own interval. Results go to the
//! UI through a channel. Dropping the [`Poller`] stops every task.

use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::MissedTickBehavior;
use uuid::Uuid;

use super::stats::{Parsed, SNIPPET, Stats, Tracker, parse};
use crate::ssh::{ExecError, SessionHandle, runtime};

/// What to poll.
#[derive(Debug, Clone, PartialEq)]
pub struct PollConfig {
    /// Interval of the built-in values; `None` = no built-in widget is on.
    pub builtin: Option<Duration>,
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
        self.builtin.is_none() && self.custom.is_empty()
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
    if let Some(every) = cfg.builtin {
        let (session, tx) = (session.clone(), tx.clone());
        tasks.push(rt.spawn(builtin_loop(session, every, tx)).abort_handle());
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

async fn builtin_loop(session: SessionHandle, every: Duration, tx: mpsc::UnboundedSender<Update>) {
    let mut tracker = Tracker::default();
    let mut tick = ticker(every);
    let mut polls = 0u32;
    loop {
        // The second poll comes after a second, so the CPU share (a
        // difference of two polls) shows without waiting a whole interval.
        if polls == 1 {
            tokio::time::sleep(every.min(Duration::from_secs(1))).await;
        } else {
            tick.tick().await;
        }
        polls = polls.saturating_add(1);
        let update = match run(&session, SNIPPET).await {
            Ok(out) => match parse(&out) {
                Some(Parsed::Sample(s)) => Update::Stats(Ok(tracker.push(s, Instant::now()))),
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
    fn first_lines_trims_and_cleans() {
        let out = "\n\x1b[1;32mup\x1b[0m\tok\r\nsecond  \nthird\nfourth\n";
        assert_eq!(first_lines(out, 3), "up ok\nsecond\nthird");
        assert_eq!(first_lines("\x1b]0;title\x07x", 1), "x");
        assert_eq!(first_lines("", 3), "");
        let long = "a".repeat(500);
        assert_eq!(first_lines(&long, 1).len(), MAX_LINE);
    }
}
