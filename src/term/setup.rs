//! Automatic shell integration setup of one SSH session, as a state machine
//! without UI or network: it is told what the user types, what the server
//! answered and how late it is, and returns the bytes to write to the shell.
//!
//! The flow, each step with its own time limit:
//!
//! 1. Ask the server for the login shell (separate exec channel) and wait
//!    until the output has been quiet for a moment, i.e. the prompt is there.
//! 2. Type the probe line (see `crate::shell_integration`), which reports the
//!    running shell and then reads one line.
//! 3. Answer it with the snippet for that shell and wait for the prompt that
//!    carries Rift's marks.
//!
//! Meanwhile input is held back and written afterwards, in order and
//! unchanged. Without that, a key typed before the probe could end up in front
//! of it on the same line, and one typed after it would be read by the probe in
//! place of Rift's answer. Every way the setup can end releases the held input,
//! and nobody has to wait for long: a login that asks a question is reachable
//! after [`HOLD_LIMIT`] or at once with Ctrl+C.
//!
//! Held input may be a password. It is never logged, wiped from memory when it
//! was written or dropped, and never carried over to another session.

use std::time::{Duration, Instant};

use zeroize::{Zeroize as _, Zeroizing};

use super::core::TermCore;
use crate::shell_integration::{self, Probe, Shell};

/// How long the output must be quiet before the probe is typed.
const QUIET: Duration = Duration::from_millis(400);
/// Give up if the probe could not be typed by then (endless login output).
const SETUP_DEADLINE: Duration = Duration::from_secs(20);
/// Longest wait between the first held key and the probe. An ordinary login is
/// through in about a second. A server that asks something instead (a new
/// password, a menu) must get its answer soon, so the setup is skipped then.
const HOLD_LIMIT: Duration = Duration::from_secs(3);
/// How long the probe may take to report when nobody is waiting.
const READY_DEADLINE: Duration = Duration::from_secs(8);
/// The same while input is held. The report needs one round trip to a shell
/// that has already shown its prompt, so this still covers slow links.
const READY_DEADLINE_HELD: Duration = Duration::from_secs(4);
/// How long the snippet may take to bring back a prompt with marks.
const PROMPT_DEADLINE: Duration = Duration::from_secs(3);
/// After the line that releases the probe: the shell is back once its output
/// paused this long, or after [`SETTLE_MAX`] if it prints nothing.
const SETTLE: Duration = Duration::from_millis(150);
const SETTLE_MAX: Duration = Duration::from_secs(1);
/// Input held at most. More than this is a large paste, which is written rather
/// than kept, and the setup is given up.
const MAX_HELD: usize = 64 * 1024;
/// Input held for longer than this is worth a hint on screen.
const HINT_AFTER: Duration = Duration::from_millis(300);
/// What Ctrl+C sends.
const CTRL_C: &[u8] = b"\x03";

/// Bytes to write to the shell now (often none). Wiped when dropped.
pub type Write = Zeroizing<Vec<u8>>;

fn nothing() -> Write {
    Write::default()
}

/// Where the setup is.
enum Stage {
    /// Not running: input goes straight through.
    Off,
    /// Waiting for the login shell's name and for the output to pause.
    Login { shell: Option<Shell> },
    /// The probe is typed, its report is due.
    Probed(Option<Probe>),
    /// The snippet is sent, the prompt with marks is due.
    Answered,
    /// The probe got its line without a setup; the shell's prompt is due.
    Releasing,
}

/// The setup of one session. See the module text.
pub struct Setup {
    stage: Stage,
    /// When the current stage began.
    since: Instant,
    /// Output generation before the session's first output.
    before: u64,
    /// Last seen output generation, and when it changed.
    generation: u64,
    changed: Instant,
    /// Input to write once the setup is over, and when its first byte came.
    held: Write,
    first_key: Option<Instant>,
}

impl Setup {
    /// No setup for this session.
    pub fn off() -> Self {
        Self::new(Stage::Off, Instant::now())
    }

    /// A setup that begins now, right after login. `generation` is the
    /// terminal's output generation before this session wrote anything (not 0
    /// after a reconnect, which keeps the screen).
    pub fn start(now: Instant, generation: u64) -> Self {
        Self {
            before: generation,
            generation,
            ..Self::new(Stage::Login { shell: None }, now)
        }
    }

    fn new(stage: Stage, now: Instant) -> Self {
        Self {
            stage,
            since: now,
            before: 0,
            generation: 0,
            changed: now,
            held: nothing(),
            first_key: None,
        }
    }

    /// Whether the setup still runs (and input is held).
    pub fn active(&self) -> bool {
        !matches!(self.stage, Stage::Off)
    }

    /// Whether input has been waiting long enough to say so on screen.
    pub fn shows_hint(&self, now: Instant) -> bool {
        self.active() && self.first_key.is_some_and(|t| now - t >= HINT_AFTER)
    }

    /// Takes user input (keys, paste, macros) and returns what to write now:
    /// the input itself without a running setup, otherwise usually nothing.
    pub fn input(&mut self, bytes: Vec<u8>, now: Instant) -> Write {
        let bytes = Zeroizing::new(bytes);
        if !self.active() {
            return bytes;
        }
        self.first_key.get_or_insert(now);
        self.hold(&bytes);
        // Ctrl+C means "let me in now", and a large paste is not worth keeping.
        if bytes.as_slice() == CTRL_C || self.held.len() > MAX_HELD {
            return self.give_up(now);
        }
        nothing()
    }

    /// Appends to the held input. A `Vec` that grows leaves its old memory
    /// behind as it is, so the old buffer is replaced and wiped here.
    fn hold(&mut self, bytes: &[u8]) {
        let len = self.held.len() + bytes.len();
        if len > self.held.capacity() {
            let mut larger = Zeroizing::new(Vec::with_capacity((len * 2).max(1024)));
            larger.extend_from_slice(&self.held);
            self.held = larger;
        }
        self.held.extend_from_slice(bytes);
    }

    /// Stops the setup early. Before the probe that is immediate. Once the
    /// probe is typed, it first has to get the line it waits for, otherwise it
    /// would read the user's input; `tick` writes the rest when it is through.
    fn give_up(&mut self, now: Instant) -> Write {
        match &mut self.stage {
            Stage::Login { .. } => self.finish(),
            Stage::Probed(probe) => {
                let line = shell_integration::reply_to_timeout(probe).unwrap_or_default();
                self.go(Stage::Releasing, now);
                Zeroizing::new(line.into())
            }
            // Already on the way back to the prompt, which takes a moment.
            Stage::Off | Stage::Answered | Stage::Releasing => nothing(),
        }
    }

    /// The session ended or starts over: forget everything, write nothing.
    pub fn cancel(&mut self) {
        self.finish().zeroize();
    }

    /// The login shell's path, or `None` if the server did not tell.
    pub fn login_shell(&mut self, path: Option<&str>) -> Write {
        let found = path.and_then(Shell::from_login);
        match &mut self.stage {
            Stage::Login { shell } if found.is_some() => {
                *shell = found;
                nothing()
            }
            Stage::Login { .. } => self.finish(),
            _ => nothing(),
        }
    }

    /// The probe's report arrived (or something that looks like one).
    pub fn report(&mut self, value: &str, term: &mut TermCore, now: Instant) -> Write {
        let Stage::Probed(probe) = &mut self.stage else {
            return nothing();
        };
        let nonce = shell_integration::new_nonce();
        let Some(reply) = shell_integration::reply_to_ready(probe, value, &nonce) else {
            return nothing();
        };
        term.set_shell_nonce(nonce);
        // An empty line means that the running shell is not one Rift knows.
        let unknown = reply.trim().is_empty();
        let next = if unknown {
            Stage::Releasing
        } else {
            Stage::Answered
        };
        self.go(next, now);
        Zeroizing::new(reply.into_bytes())
    }

    /// Moves on with time and output. Call it every few dozen milliseconds
    /// while [`active`](Self::active), and after new output.
    pub fn tick(&mut self, term: &mut TermCore, now: Instant) -> Write {
        if self.generation != term.generation() {
            self.generation = term.generation();
            self.changed = now;
        }
        let quiet = now - self.changed;
        let elapsed = now - self.since;
        match &mut self.stage {
            Stage::Off => nothing(),
            Stage::Login { shell } => {
                let waited = self.first_key.is_some_and(|t| now - t >= HOLD_LIMIT);
                // A shell with marks of its own (starship, fish 4) needs no
                // setup, and a full-screen program would get the probe as keys.
                if term.integrated() || term.alt_screen() || waited || elapsed > SETUP_DEADLINE {
                    return self.finish();
                }
                match *shell {
                    // Quiet after some output: this is the prompt.
                    Some(shell) if self.generation != self.before && quiet >= QUIET => {
                        let probe = Probe::fresh();
                        let line = probe.line(shell);
                        // The terminal removes the echo of this line again.
                        term.arm_erase(Some((
                            line.trim_end().chars().count(),
                            probe.token().to_string(),
                        )));
                        self.go(Stage::Probed(Some(probe)), now);
                        Zeroizing::new(line.into_bytes())
                    }
                    _ => nothing(),
                }
            }
            Stage::Probed(_) => {
                let late = match self.first_key {
                    // Whoever types later than the probe also waits that long
                    // at most, but not longer than without typing.
                    Some(t) => {
                        (now - t.max(self.since) > READY_DEADLINE_HELD) || elapsed > READY_DEADLINE
                    }
                    None => elapsed > READY_DEADLINE,
                };
                if late || term.alt_screen() {
                    // Whatever ran instead of the probe keeps its echo.
                    term.arm_erase(None);
                    return self.give_up(now);
                }
                nothing()
            }
            Stage::Answered => {
                let back = term.open_prompt().is_some();
                if back || term.alt_screen() || elapsed > PROMPT_DEADLINE {
                    return self.finish();
                }
                nothing()
            }
            Stage::Releasing => {
                term.arm_erase(None);
                let answered = self.changed > self.since && quiet >= SETTLE;
                if answered || elapsed >= SETTLE_MAX {
                    return self.finish();
                }
                nothing()
            }
        }
    }

    /// Ends the setup and returns the held input.
    fn finish(&mut self) -> Write {
        self.stage = Stage::Off;
        self.first_key = None;
        std::mem::take(&mut self.held)
    }

    fn go(&mut self, stage: Stage, now: Instant) {
        self.stage = stage;
        self.since = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMPT: &[u8] = b"me@host:~$ ";

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// A session driven by a fake clock.
    struct Sim {
        setup: Setup,
        term: TermCore,
        now: Instant,
        sent: Vec<u8>,
    }

    impl Sim {
        fn new() -> Self {
            let now = Instant::now();
            Self {
                setup: Setup::start(now, 0),
                term: TermCore::new(120, 24, 100),
                now,
                sent: Vec::new(),
            }
        }

        fn key(&mut self, bytes: &[u8]) {
            let out = self.setup.input(bytes.to_vec(), self.now);
            self.sent.extend_from_slice(&out);
        }

        /// Lets `time` pass in the steps the view uses.
        fn pass(&mut self, time: u64) {
            for _ in 0..time.div_ceil(50) {
                self.now += ms(50);
                let out = self.setup.tick(&mut self.term, self.now);
                self.sent.extend_from_slice(&out);
            }
        }

        fn shell(&mut self, path: Option<&str>) {
            let out = self.setup.login_shell(path);
            self.sent.extend_from_slice(&out);
        }

        fn output(&mut self, bytes: &[u8]) {
            self.term.feed(bytes);
        }

        fn sent(&mut self) -> String {
            String::from_utf8(std::mem::take(&mut self.sent)).unwrap()
        }

        /// Up to the typed probe; returns its token.
        fn probed() -> (Self, String) {
            let mut s = Self::new();
            s.output(PROMPT);
            s.shell(Some("/bin/bash"));
            s.key(b"ls");
            s.pass(600);
            let sent = s.sent();
            let token = sent.split("RiftReady=").nth(1).expect("the probe");
            let token = token.split(',').next().unwrap().to_string();
            assert!(sent.ends_with('\r') && !sent.contains("ls\r"), "{sent:?}");
            (s, token)
        }

        fn report(&mut self, value: &str) -> String {
            let out = self.setup.report(value, &mut self.term, self.now);
            String::from_utf8(out.to_vec()).unwrap()
        }
    }

    /// The reported bug: typing right after login must not prevent the setup.
    #[test]
    fn input_waits_until_the_marked_prompt() {
        let (mut s, token) = Sim::probed();
        s.key(b" -l");
        s.key(b"\r");
        s.pass(200);
        assert_eq!(s.sent(), "");
        assert!(s.setup.shows_hint(s.now));
        let reply = s.report(&format!("{token},5.2,,"));
        assert!(reply.contains("__rift_si") && !reply.contains("ls -l"));
        s.pass(100);
        assert_eq!(s.sent(), "");
        // The prompt with marks is back: everything in order, once.
        s.output(b"\x1b]133;A\x07me@host:~$ \x1b]133;B\x07");
        s.pass(50);
        assert_eq!(s.sent(), "ls -l\r");
        assert!(!s.setup.active());
        s.key(b"x");
        assert_eq!(s.sent(), "x");
    }

    #[test]
    fn nothing_is_held_without_a_setup() {
        let mut s = Setup::off();
        let now = Instant::now();
        assert!(!s.active() && !s.shows_hint(now));
        assert_eq!(*s.input(b"ls\r".to_vec(), now), b"ls\r");
    }

    /// Every way to end before the probe writes the input at once.
    #[test]
    fn endings_before_the_probe_release_the_input() {
        // Exec channel failed, or a shell without a snippet.
        for shell in [None, Some("/bin/sh"), Some("")] {
            let mut s = Sim::new();
            s.key(b"ls\r");
            s.shell(shell);
            assert_eq!(s.sent(), "ls\r", "{shell:?}");
            assert!(!s.setup.active());
        }
        // Marks of its own, a full-screen program.
        for out in [&b"\x1b]133;A\x07$ \x1b]133;B\x07"[..], b"\x1b[?1049h"] {
            let mut s = Sim::new();
            s.key(b"ls\r");
            s.shell(Some("/bin/zsh"));
            s.output(out);
            s.pass(50);
            assert_eq!(s.sent(), "ls\r");
        }
    }

    /// A login that asks something is not locked out.
    #[test]
    fn a_question_at_login_gets_its_answer() {
        let mut s = Sim::new();
        s.output(b"Current password: ");
        s.pass(5000);
        s.key(b"old\r");
        s.pass(2900);
        assert_eq!(s.sent(), "");
        s.pass(100);
        assert_eq!(s.sent(), "old\r");
        // Too late for a setup now, even if the shell becomes known.
        s.shell(Some("/bin/bash"));
        s.pass(2000);
        assert_eq!(s.sent(), "");
    }

    /// The screen of a reused terminal is no prompt of the new session.
    #[test]
    fn a_reconnect_waits_for_new_output() {
        let mut s = Sim::new();
        s.output(b"\x1b]133;A\x07old $ \x1b]133;B\x07");
        s.term.new_session();
        s.setup = Setup::start(s.now, s.term.generation());
        s.shell(Some("/bin/bash"));
        s.pass(2000);
        assert_eq!(s.sent(), "");
        assert!(s.setup.active());
        s.output(PROMPT);
        s.pass(500);
        assert!(s.sent().contains("RiftReady"));
    }

    #[test]
    fn endless_login_output_ends_the_setup() {
        let mut s = Sim::new();
        s.shell(Some("/bin/bash"));
        for _ in 0..82 {
            s.output(b"line\r\n");
            s.pass(250);
        }
        assert!(!s.setup.active());
        assert_eq!(s.sent(), "");
    }

    #[test]
    fn a_silent_probe_is_released_before_the_input() {
        let (mut s, _) = Sim::probed();
        s.pass(3700);
        assert_eq!(s.sent(), "");
        s.pass(400);
        assert_eq!(s.sent(), "\n");
        // The shell prints its prompt, then the input follows.
        s.output(PROMPT);
        s.pass(100);
        assert_eq!(s.sent(), "");
        s.pass(150);
        assert_eq!(s.sent(), "ls");
        assert!(!s.setup.active());
    }

    /// Nobody types: the probe has longer, and nothing but the line is sent.
    #[test]
    fn a_silent_probe_without_input() {
        let mut s = Sim::new();
        s.output(PROMPT);
        s.shell(Some("/usr/bin/fish"));
        s.pass(500);
        assert!(s.sent().contains("RiftReady"));
        s.pass(7800);
        assert_eq!(s.sent(), "");
        s.pass(2000);
        assert_eq!(s.sent(), "\n");
        assert!(!s.setup.active());
    }

    #[test]
    fn an_unknown_running_shell_gets_an_empty_line_then_the_input() {
        let (mut s, token) = Sim::probed();
        assert_eq!(s.report(&format!("{token},,,")), "\n");
        s.output(PROMPT);
        s.pass(250);
        assert_eq!(s.sent(), "ls");
    }

    /// Only the report with the token of this probe counts, and only once.
    #[test]
    fn foreign_reports_change_nothing() {
        let (mut s, token) = Sim::probed();
        assert_eq!(s.report("0000,5.2,,"), "");
        assert_eq!(s.report("5.2,,"), "");
        assert!(s.report(&format!("{token},5.2,,")).contains("__rift_si"));
        assert_eq!(s.report(&format!("{token},5.2,,")), "");
        let mut off = Setup::off();
        let mut term = TermCore::new(80, 24, 0);
        assert!(off.report("x,5.2,,", &mut term, Instant::now()).is_empty());
    }

    /// The snippet ran, but no marked prompt follows.
    #[test]
    fn a_snippet_without_effect_does_not_keep_the_input() {
        let (mut s, token) = Sim::probed();
        s.report(&format!("{token},,5.9,"));
        s.pass(2900);
        assert_eq!(s.sent(), "");
        s.pass(200);
        assert_eq!(s.sent(), "ls");
    }

    #[test]
    fn ctrl_c_cancels_the_setup() {
        // Before the probe: at once, with everything typed so far.
        let mut s = Sim::new();
        s.key(b"ls");
        s.key(b"\x03");
        assert_eq!(s.sent(), "ls\x03");
        assert!(!s.setup.active());
        // After it: the probe first gets its line.
        let (mut s, _) = Sim::probed();
        s.key(b"\x03");
        assert_eq!(s.sent(), "\n");
        s.output(PROMPT);
        s.pass(250);
        assert_eq!(s.sent(), "ls\x03");
        // After the answer the shell is already on its way back.
        let (mut s, token) = Sim::probed();
        s.report(&format!("{token},5.2,,"));
        s.key(b"\x03");
        assert_eq!(s.sent(), "");
        s.output(b"\x1b]133;A\x07$ \x1b]133;B\x07");
        s.pass(50);
        assert_eq!(s.sent(), "ls\x03");
    }

    #[test]
    fn a_full_screen_program_after_the_probe_gets_the_input() {
        let (mut s, _) = Sim::probed();
        s.output(b"\x1b[?1049h");
        s.pass(50);
        assert_eq!(s.sent(), "\n");
        s.pass(1000);
        assert_eq!(s.sent(), "ls");
    }

    /// A paste above the limit is written in full, not cut.
    #[test]
    fn too_much_input_ends_the_setup_without_loss() {
        let big = vec![b'x'; MAX_HELD];
        let mut s = Sim::new();
        s.key(b"a");
        s.key(&big);
        assert_eq!(s.sent().len(), MAX_HELD + 1);
        assert!(!s.setup.active());
        let (mut s, _) = Sim::probed();
        s.key(&big);
        s.key(b"z");
        assert_eq!(s.sent(), "\n");
        s.pass(1000);
        let sent = s.sent();
        assert_eq!(sent.len(), MAX_HELD + 3);
        assert!(sent.starts_with("lsx") && sent.ends_with("xz"));
    }

    /// Disconnect: the input is gone and does not reach the next session.
    #[test]
    fn a_cancelled_setup_forgets_the_input() {
        let (mut s, token) = Sim::probed();
        s.key(b"secret\r");
        s.setup.cancel();
        assert!(!s.setup.active() && s.setup.held.is_empty());
        assert_eq!(s.report(&format!("{token},5.2,,")), "");
        s.pass(10_000);
        assert_eq!(s.sent(), "");
    }

    /// Growing the buffer keeps the order.
    #[test]
    fn many_keys_stay_in_order() {
        let mut s = Sim::new();
        let text: String = (0..3000).map(|i| format!("{i} ")).collect();
        for c in text.as_bytes() {
            s.key(&[*c]);
        }
        assert_eq!(s.sent(), "");
        s.shell(None);
        assert_eq!(s.sent(), text);
    }

    #[test]
    fn the_hint_waits_a_moment() {
        let mut s = Sim::new();
        s.pass(1000);
        assert!(!s.setup.shows_hint(s.now));
        s.key(b"l");
        assert!(!s.setup.shows_hint(s.now));
        s.pass(300);
        assert!(s.setup.shows_hint(s.now));
    }
}
