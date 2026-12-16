//! Windows Hello lock for saved secrets (`Settings::hello_required`).
//!
//! [`check`] is the one gate: `secrets::get` and `key_cache::get` call it
//! before they hand out a saved secret or an unlocked key. Locked, it shows
//! one Windows Hello prompt and blocks until the user answers, so it must
//! never run on the UI thread. Verified, Rift stays unlocked until the PC was
//! idle for `hello_idle_minutes`, Windows was locked or the PC slept.
//!
//! This guards against someone using Rift at the unlocked PC. It does not
//! guard against a program running as the user: the secrets themselves stay
//! readable in Credential Manager without Hello.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use gpui::AppContext as _;
use rust_i18n::t;

use crate::model::Settings;

/// How often the watcher looks at idle time, session lock and sleep.
const POLL: Duration = Duration::from_secs(5);
/// A wall clock jump this much longer than [`POLL`] means the PC slept.
const SLEEP_SLACK: Duration = Duration::from_secs(30);
/// With `hello_on_start`, the prompt waits this long so the main window is on
/// screen before the dialog that belongs to it.
const START_PROMPT_DELAY: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub required: bool,
    /// Locked again after this long without activity.
    pub idle: Duration,
}

impl Policy {
    pub const OFF: Self = Self {
        required: false,
        idle: Duration::from_secs(15 * 60),
    };

    pub fn from_settings(s: &Settings) -> Self {
        Self {
            required: s.hello_required,
            idle: Duration::from_secs(u64::from(s.hello_idle_minutes.clamp(1, 240)) * 60),
        }
    }
}

/// Answer of one Hello prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Verified,
    Cancelled,
    /// Not set up, busy, too many attempts or an API error.
    Failed(String),
}

/// Why the gate kept a secret back. Travels inside `anyhow::Error` from
/// `secrets::get`; callers find it with `downcast_ref`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Denied {
    Cancelled,
    Failed(String),
}

impl fmt::Display for Denied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str(&t!("hello.err.cancelled")),
            Self::Failed(e) => f.write_str(&t!("hello.err.failed", error = e)),
        }
    }
}

impl std::error::Error for Denied {}

/// Shows the Hello prompt and waits for the answer.
pub trait Verifier: Send + Sync {
    fn verify(&self, message: &str) -> Verdict;
}

/// What the watcher saw since its last look.
#[derive(Clone, Copy, Debug, Default)]
pub struct Observation {
    /// Time since the last keyboard or mouse input on the PC.
    pub idle: Option<Duration>,
    /// Wall clock time since the last look (much more than [`POLL`]: slept).
    pub wall_gap: Duration,
    pub session_locked: bool,
}

/// The lock without prompts or clocks: every call gets `now`.
#[derive(Debug)]
struct LockState {
    policy: Policy,
    /// Last verification or activity while unlocked; `None` = locked.
    active: Option<Instant>,
    /// Counts finished prompts; with `last` it lets callers that waited
    /// behind a prompt take its answer instead of asking again.
    prompts: u64,
    last: Option<Denied>,
}

impl LockState {
    fn new() -> Self {
        Self {
            policy: Policy::OFF,
            active: None,
            prompts: 0,
            last: None,
        }
    }

    fn open(&self, now: Instant) -> bool {
        !self.policy.required
            || self
                .active
                .is_some_and(|t| now.saturating_duration_since(t) < self.policy.idle)
    }

    /// Activity at `at` keeps an open lock open; an expired one locks.
    fn touch(&mut self, now: Instant, at: Instant) {
        if !self.open(now) {
            self.active = None;
        } else if let Some(t) = &mut self.active {
            *t = (*t).max(at.min(now));
        }
    }

    /// Whether a caller may pass at `now`. A pass counts as activity and
    /// restarts the idle time.
    fn pass(&mut self, now: Instant) -> bool {
        let open = self.open(now);
        if open {
            self.touch(now, now);
        }
        open
    }

    /// Whether the watcher has something to do: Hello is on and Rift is
    /// unlocked. Unlike [`Self::open`] this is false while Hello is off.
    fn needs_watching(&self, now: Instant) -> bool {
        self.policy.required && self.open(now)
    }

    fn lock(&mut self) {
        self.active = None;
    }
}

type Clock = Box<dyn Fn() -> Instant + Send + Sync>;
type Hook = Box<dyn Fn() + Send + Sync>;

pub struct Gate {
    state: Mutex<LockState>,
    /// Held while a prompt is shown: one dialog at a time.
    prompt: Mutex<()>,
    verifier: Box<dyn Verifier>,
    clock: Clock,
    /// Runs after every successful verification (starts the watcher).
    on_unlock: Hook,
}

impl Gate {
    fn new(verifier: Box<dyn Verifier>, clock: Clock, on_unlock: Hook) -> Self {
        Self {
            state: Mutex::new(LockState::new()),
            prompt: Mutex::new(()),
            verifier,
            clock,
            on_unlock,
        }
    }

    fn state(&self) -> MutexGuard<'_, LockState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_policy(&self, policy: Policy) {
        let watch = {
            let mut s = self.state();
            if !policy.required {
                s.lock();
            }
            s.policy = policy;
            // Just switched on after `confirm`: unlocked, so watch it.
            s.needs_watching((self.clock)())
        };
        if watch {
            (self.on_unlock)();
        }
    }

    /// See [`LockState::needs_watching`].
    fn needs_watching(&self) -> bool {
        self.state().needs_watching((self.clock)())
    }

    #[cfg(test)]
    fn is_open(&self) -> bool {
        self.state().open((self.clock)())
    }

    /// Ok when Hello is off or Rift is unlocked; otherwise prompts once
    /// (blocking) and unlocks on success.
    pub fn check(&self) -> Result<(), Denied> {
        let seen = {
            let mut s = self.state();
            if s.pass((self.clock)()) {
                return Ok(());
            }
            s.lock();
            s.prompts
        };
        let _one = self.prompt.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut s = self.state();
            if s.pass((self.clock)()) {
                return Ok(());
            }
            // A prompt finished while this call waited: same answer.
            if s.prompts != seen
                && let Some(denied) = s.last.clone()
            {
                return Err(denied);
            }
        }
        match self.ask(&t!("hello.prompt")) {
            Verdict::Verified => Ok(()),
            Verdict::Cancelled => Err(Denied::Cancelled),
            Verdict::Failed(e) => Err(Denied::Failed(e)),
        }
    }

    /// Prompts now, whatever the state (switching the setting on or off).
    /// Success also unlocks.
    pub fn confirm(&self, message: &str) -> Verdict {
        let _one = self.prompt.lock().unwrap_or_else(|e| e.into_inner());
        self.ask(message)
    }

    /// Shows the prompt; the caller holds `self.prompt`.
    fn ask(&self, message: &str) -> Verdict {
        let verdict = self.verifier.verify(message);
        let verified = {
            let mut s = self.state();
            s.prompts += 1;
            match &verdict {
                Verdict::Verified => {
                    s.active = Some((self.clock)());
                    s.last = None;
                }
                Verdict::Cancelled => s.last = Some(Denied::Cancelled),
                Verdict::Failed(e) => s.last = Some(Denied::Failed(e.clone())),
            }
            verdict == Verdict::Verified && s.policy.required
        };
        if verified {
            (self.on_unlock)();
        }
        verdict
    }

    /// Feeds one watcher look into the lock. Returns whether the watcher
    /// should keep going (Hello on and still unlocked).
    pub fn observe(&self, o: Observation) -> bool {
        let mut s = self.state();
        let now = (self.clock)();
        if o.session_locked || o.wall_gap > POLL + SLEEP_SLACK {
            s.lock();
        }
        // Unknown idle time: no extension, only the expiry check.
        let last_input = o.idle.and_then(|idle| now.checked_sub(idle));
        let at = last_input.or(s.active).unwrap_or(now);
        s.touch(now, at);
        s.needs_watching(now)
    }
}

// ---- the app's gate ----

/// HWND of the main window, owner of the Hello dialog (0 = none yet).
static OWNER: AtomicIsize = AtomicIsize::new(0);
static WATCHING: AtomicBool = AtomicBool::new(false);
static GATE: OnceLock<Gate> = OnceLock::new();

fn gate() -> &'static Gate {
    GATE.get_or_init(|| {
        Gate::new(
            Box::new(SystemVerifier),
            Box::new(Instant::now),
            Box::new(start_watcher),
        )
    })
}

struct SystemVerifier;

impl Verifier for SystemVerifier {
    fn verify(&self, message: &str) -> Verdict {
        crate::platform::hello_verify(OWNER.load(Ordering::Relaxed), message)
    }
}

/// Polls idle time, session lock and sleep while Hello is on and unlocked.
fn start_watcher() {
    if WATCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("rift-hello".into())
        .spawn(|| {
            loop {
                watch_until_locked();
                WATCHING.store(false, Ordering::Release);
                // Unlocked again between the last look and the store above:
                // keep watching instead of leaving it unwatched.
                if !gate().needs_watching() || WATCHING.swap(true, Ordering::AcqRel) {
                    return;
                }
            }
        });
    if spawned.is_err() {
        WATCHING.store(false, Ordering::Release);
    }
}

/// Looks at the PC every [`POLL`] and returns once Rift is locked or Hello was
/// switched off.
fn watch_until_locked() {
    let mut last_look = std::time::SystemTime::now();
    loop {
        std::thread::sleep(POLL);
        let now = std::time::SystemTime::now();
        let seen = Observation {
            idle: crate::platform::input_idle_time(),
            wall_gap: now.duration_since(last_look).unwrap_or_default(),
            session_locked: crate::platform::session_locked(),
        };
        last_look = now;
        if !gate().observe(seen) {
            return;
        }
    }
}

/// Applies the Hello settings (startup and every settings change). Cheap:
/// no system call.
pub fn apply(s: &Settings) {
    gate().set_policy(Policy::from_settings(s));
}

/// At app start: applies the settings, remembers the main window as owner
/// of the Hello dialog and, with `hello_on_start`, asks shortly after the
/// window is shown (off the UI thread; cancel leaves Rift locked).
pub fn start(s: &Settings, window: &gpui::Window, cx: &gpui::App) {
    apply(s);
    OWNER.store(crate::platform::window_handle(window), Ordering::Relaxed);
    if s.hello_required && s.hello_on_start {
        let ex = cx.background_executor().clone();
        cx.background_spawn(async move {
            ex.timer(START_PROMPT_DELAY).await;
            let _ = check();
        })
        .detach();
    }
}

/// The gate. Blocks while a prompt is shown: call it off the UI thread.
pub fn check() -> Result<(), Denied> {
    gate().check()
}

/// Prompts now (switching the setting on or off). Blocking.
pub fn confirm(message: &str) -> Verdict {
    gate().confirm(message)
}

static AVAILABILITY: Mutex<Option<Result<(), String>>> = Mutex::new(None);
static PROBING: AtomicBool = AtomicBool::new(false);

/// Last known answer of [`probe`]; `None` until one finished.
pub fn availability() -> Option<Result<(), String>> {
    AVAILABILITY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Asks Windows whether Hello is set up, off the UI thread, then calls
/// `done` on the UI thread. Only one probe runs at a time.
pub fn probe(cx: &mut gpui::App, done: impl FnOnce(&mut gpui::AsyncApp) + 'static) {
    if PROBING.swap(true, Ordering::AcqRel) {
        return;
    }
    let task = cx.background_spawn(async { crate::platform::hello_available() });
    cx.spawn(async move |cx| {
        let r = task.await;
        *AVAILABILITY.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        PROBING.store(false, Ordering::Release);
        done(cx);
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Barrier};

    const IDLE: Duration = Duration::from_secs(15 * 60);

    /// Answers from a script, counts prompts, can hold a prompt open.
    struct Fake {
        answers: Mutex<Vec<Verdict>>,
        asked: Arc<AtomicUsize>,
        hold: Option<Arc<Barrier>>,
    }

    impl Verifier for Fake {
        fn verify(&self, _: &str) -> Verdict {
            self.asked.fetch_add(1, Ordering::SeqCst);
            if let Some(b) = &self.hold {
                b.wait();
                // Give the other callers time to queue up on the prompt.
                std::thread::sleep(Duration::from_millis(300));
            }
            self.answers.lock().unwrap().remove(0)
        }
    }

    struct Rig {
        gate: Arc<Gate>,
        now: Arc<Mutex<Instant>>,
        asked: Arc<AtomicUsize>,
        unlocks: Arc<AtomicUsize>,
    }

    impl Rig {
        fn advance(&self, d: Duration) {
            *self.now.lock().unwrap() += d;
        }
        fn asked(&self) -> usize {
            self.asked.load(Ordering::SeqCst)
        }
    }

    fn rig_with(answers: Vec<Verdict>, hold: Option<Arc<Barrier>>) -> Rig {
        let now = Arc::new(Mutex::new(Instant::now()));
        let asked = Arc::new(AtomicUsize::new(0));
        let unlocks = Arc::new(AtomicUsize::new(0));
        let clock = now.clone();
        let count = unlocks.clone();
        let gate = Gate::new(
            Box::new(Fake {
                answers: Mutex::new(answers),
                asked: asked.clone(),
                hold,
            }),
            Box::new(move || *clock.lock().unwrap()),
            Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            }),
        );
        gate.set_policy(Policy {
            required: true,
            idle: IDLE,
        });
        Rig {
            gate: Arc::new(gate),
            now,
            asked,
            unlocks,
        }
    }

    fn rig(answers: Vec<Verdict>) -> Rig {
        rig_with(answers, None)
    }

    #[test]
    fn off_never_prompts() {
        let r = rig(vec![]);
        r.gate.set_policy(Policy::OFF);
        assert_eq!(r.gate.check(), Ok(()));
        assert_eq!(r.asked(), 0);
    }

    #[test]
    fn verified_stays_unlocked_until_idle_timeout() {
        let r = rig(vec![Verdict::Verified, Verdict::Verified]);
        assert_eq!(r.gate.check(), Ok(()));
        assert_eq!(r.unlocks.load(Ordering::SeqCst), 1);
        r.advance(IDLE - Duration::from_secs(1));
        assert_eq!(r.gate.check(), Ok(()));
        assert_eq!(r.asked(), 1);
        // The pass above was activity: the timeout starts again from there.
        r.advance(IDLE - Duration::from_secs(1));
        assert_eq!(r.gate.check(), Ok(()));
        assert_eq!(r.asked(), 1);
        r.advance(IDLE);
        assert_eq!(r.gate.check(), Ok(()));
        assert_eq!(r.asked(), 2);
    }

    #[test]
    fn cancel_denies_and_asks_again_next_time() {
        let r = rig(vec![Verdict::Cancelled, Verdict::Verified]);
        assert_eq!(r.gate.check(), Err(Denied::Cancelled));
        assert!(!r.gate.is_open());
        assert_eq!(r.unlocks.load(Ordering::SeqCst), 0);
        assert_eq!(r.gate.check(), Ok(()));
        assert_eq!(r.asked(), 2);
    }

    #[test]
    fn failure_is_denied_with_reason() {
        let r = rig(vec![Verdict::Failed("not set up".into())]);
        assert_eq!(r.gate.check(), Err(Denied::Failed("not set up".into())));
        assert!(!r.gate.is_open());
    }

    /// Callers queued behind one prompt share its answer: one dialog.
    fn concurrent(answer: Verdict) -> (Rig, Vec<Result<(), Denied>>) {
        let hold = Arc::new(Barrier::new(2));
        let r = rig_with(vec![answer], Some(hold.clone()));
        let first = {
            let g = r.gate.clone();
            std::thread::spawn(move || g.check())
        };
        // The first prompt is open now.
        hold.wait();
        let others: Vec<_> = (0..3)
            .map(|_| {
                let g = r.gate.clone();
                std::thread::spawn(move || g.check())
            })
            .collect();
        let mut results = vec![first.join().unwrap()];
        results.extend(others.into_iter().map(|h| h.join().unwrap()));
        (r, results)
    }

    #[test]
    fn concurrent_callers_share_one_verified_prompt() {
        let (r, results) = concurrent(Verdict::Verified);
        assert!(results.iter().all(|x| x.is_ok()), "{results:?}");
        assert_eq!(r.asked(), 1);
    }

    #[test]
    fn concurrent_callers_share_one_cancel() {
        let (r, results) = concurrent(Verdict::Cancelled);
        assert!(
            results.iter().all(|x| *x == Err(Denied::Cancelled)),
            "{results:?}"
        );
        assert_eq!(r.asked(), 1);
    }

    #[test]
    fn turning_off_locks_and_on_again_asks() {
        let r = rig(vec![Verdict::Verified, Verdict::Verified]);
        r.gate.check().unwrap();
        r.gate.set_policy(Policy::OFF);
        r.gate.set_policy(Policy {
            required: true,
            idle: IDLE,
        });
        assert!(!r.gate.is_open());
        r.gate.check().unwrap();
        assert_eq!(r.asked(), 2);
    }

    #[test]
    fn confirm_unlocks_without_extra_prompt() {
        let r = rig(vec![Verdict::Verified]);
        assert_eq!(r.gate.confirm("x"), Verdict::Verified);
        assert_eq!(r.gate.check(), Ok(()));
        assert_eq!(r.asked(), 1);
    }

    /// Switching on: the check before the switch unlocks and starts the
    /// watcher, so the first connect does not ask again.
    #[test]
    fn enabling_after_confirm_is_unlocked_and_watched() {
        let r = rig(vec![Verdict::Verified]);
        r.gate.set_policy(Policy::OFF);
        assert_eq!(r.gate.confirm("x"), Verdict::Verified);
        assert_eq!(r.unlocks.load(Ordering::SeqCst), 0);
        r.gate.set_policy(Policy {
            required: true,
            idle: IDLE,
        });
        assert_eq!(r.unlocks.load(Ordering::SeqCst), 1);
        assert_eq!(r.gate.check(), Ok(()));
        assert_eq!(r.asked(), 1);
    }

    #[test]
    fn confirm_cancel_keeps_locked() {
        let r = rig(vec![Verdict::Cancelled]);
        assert_eq!(r.gate.confirm("x"), Verdict::Cancelled);
        assert!(!r.gate.is_open());
    }

    fn unlocked() -> Rig {
        let r = rig(vec![Verdict::Verified]);
        r.gate.check().unwrap();
        r
    }

    fn look(idle: Option<Duration>) -> Observation {
        Observation {
            idle,
            wall_gap: POLL,
            session_locked: false,
        }
    }

    #[test]
    fn input_on_the_pc_keeps_it_unlocked() {
        let r = unlocked();
        r.advance(IDLE - Duration::from_secs(10));
        // Someone typed 2 s ago.
        assert!(r.gate.observe(look(Some(Duration::from_secs(2)))));
        r.advance(IDLE - Duration::from_secs(10));
        assert!(r.gate.is_open());
    }

    #[test]
    fn idle_pc_locks() {
        let r = unlocked();
        r.advance(IDLE);
        assert!(!r.gate.observe(look(Some(IDLE))));
        assert!(!r.gate.is_open());
    }

    #[test]
    fn old_input_does_not_reopen() {
        let r = unlocked();
        r.advance(IDLE + Duration::from_secs(1));
        // Input long ago: expired stays expired.
        assert!(!r.gate.observe(look(Some(Duration::from_secs(1)))));
        assert!(!r.gate.is_open());
    }

    #[test]
    fn session_lock_locks() {
        let r = unlocked();
        assert!(!r.gate.observe(Observation {
            session_locked: true,
            ..look(Some(Duration::ZERO))
        }));
        assert!(!r.gate.is_open());
    }

    #[test]
    fn sleep_locks() {
        let r = unlocked();
        assert!(!r.gate.observe(Observation {
            wall_gap: Duration::from_secs(3600),
            ..look(Some(Duration::ZERO))
        }));
        assert!(!r.gate.is_open());
        // A normal late tick is not sleep.
        let r = unlocked();
        assert!(r.gate.observe(Observation {
            wall_gap: POLL + Duration::from_secs(2),
            ..look(Some(Duration::ZERO))
        }));
    }

    #[test]
    fn unknown_idle_time_does_not_extend() {
        let r = unlocked();
        r.advance(IDLE - Duration::from_secs(1));
        assert!(r.gate.observe(look(None)));
        r.advance(Duration::from_secs(2));
        assert!(!r.gate.observe(look(None)));
    }

    #[test]
    fn watcher_stops_when_off() {
        let r = unlocked();
        assert!(r.gate.needs_watching());
        r.gate.set_policy(Policy::OFF);
        assert!(!r.gate.observe(look(Some(Duration::ZERO))));
        // Open for every caller, but there is nothing left to watch.
        assert!(r.gate.is_open());
        assert!(!r.gate.needs_watching());
    }

    #[test]
    fn policy_clamps_minutes() {
        let mut s = Settings::default();
        assert!(!Policy::from_settings(&s).required);
        assert_eq!(Policy::from_settings(&s).idle, IDLE);
        s.hello_idle_minutes = 0;
        assert_eq!(Policy::from_settings(&s).idle, Duration::from_secs(60));
        s.hello_idle_minutes = 10_000;
        assert_eq!(
            Policy::from_settings(&s).idle,
            Duration::from_secs(240 * 60)
        );
    }
}
