//! Windows Hello lock for saved secrets (the setting `hello_required`).
//!
//! [`check`] is the gate. `secrets::get` and `key_cache::get` call it before
//! they hand out a saved secret or an unlocked key. If Rift is locked, the gate
//! shows one Windows Hello prompt and blocks until the user has answered, so it
//! must never run on the UI thread. After a successful check Rift stays
//! unlocked until the PC was idle for `hello_idle_minutes`, Windows was locked
//! or the PC went to sleep. A small thread, the watcher, looks for these three
//! while Rift is unlocked.
//!
//! The lock is meant for someone who sits down at the unlocked PC. It does not
//! stop a program that runs as the same user, because such a program can read
//! the secrets from Credential Manager without Rift.
//!
//! [`LockState`] holds the rules, [`Gate`] adds the prompt and the threads, and
//! the functions at the end of the file work on the one gate of the app. The
//! split lets the tests run with a fake prompt and a fake clock.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use gpui::AppContext as _;
use rust_i18n::t;

use crate::model::Settings;

/// How often the watcher looks at idle time, session lock and sleep.
const POLL: Duration = Duration::from_secs(5);
/// If the clock moved this much further than [`POLL`] between two looks, the PC
/// was asleep. Less than that can be a busy system.
const SLEEP_SLACK: Duration = Duration::from_secs(30);
/// How long the prompt of `hello_on_start` waits, so that the main window,
/// which owns the dialog, is on screen before it.
const START_PROMPT_DELAY: Duration = Duration::from_millis(300);

/// The Hello settings in the form the gate needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// The gate only asks if this is set, otherwise it lets everyone pass.
    pub required: bool,
    /// Rift locks itself after this long without activity.
    pub idle: Duration,
}

impl Policy {
    /// Hello switched off. The gate starts like this until [`apply`] ran.
    pub const OFF: Self = Self {
        required: false,
        idle: Duration::from_secs(15 * 60),
    };

    /// Reads the policy from the settings. The minutes are limited to the range
    /// the settings page allows, because `config.toml` can hold any number.
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            required: s.hello_required,
            idle: Duration::from_secs(u64::from(s.hello_idle_minutes.clamp(1, 240)) * 60),
        }
    }
}

/// The answer to one Hello prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Verified,
    /// The user closed the dialog.
    Cancelled,
    /// Hello is not set up or busy, there were too many attempts, or Windows
    /// reported an error. The text is for the user.
    Failed(String),
}

/// Why the gate kept a secret back. `secrets::get` returns it inside an
/// `anyhow::Error`; callers that treat a cancelled prompt differently find it
/// with `downcast_ref`.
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

/// Shows the Hello prompt and blocks until the answer is there. The app uses
/// [`SystemVerifier`], the tests a script of answers.
pub trait Verifier: Send + Sync {
    fn verify(&self, message: &str) -> Verdict;
}

/// What the watcher found out about the PC since its last look.
#[derive(Clone, Copy, Debug, Default)]
pub struct Observation {
    /// Time since the last keyboard or mouse input anywhere in this Windows
    /// session, not only in Rift. `None` if Windows did not say.
    pub idle: Option<Duration>,
    /// How far the clock on the wall moved since the last look. A gap much
    /// longer than [`POLL`] means that the PC slept.
    pub wall_gap: Duration,
    /// The Windows lock screen is shown.
    pub session_locked: bool,
}

/// The rules of the lock without prompts and without a clock. Every method gets
/// the current time from outside.
#[derive(Debug)]
struct LockState {
    policy: Policy,
    /// Time of the last verification or activity while unlocked. `None` means
    /// locked.
    active: Option<Instant>,
    /// Number of prompts that were answered. A caller that had to wait behind
    /// someone else's prompt sees here that there is a fresh answer in `last`,
    /// and takes that instead of asking the user a second time.
    prompts: u64,
    /// Why the last prompt failed, `None` if it was successful.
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

    /// Whether a secret may be handed out: Hello is off, or there was activity
    /// within the idle time.
    fn open(&self, now: Instant) -> bool {
        !self.policy.required
            || self
                .active
                .is_some_and(|t| now.saturating_duration_since(t) < self.policy.idle)
    }

    /// Reports activity at `at`, which extends the time Rift stays unlocked. If
    /// the idle time had already passed, this locks instead: late activity must
    /// not open the lock again.
    fn touch(&mut self, now: Instant, at: Instant) {
        if !self.open(now) {
            self.active = None;
        } else if let Some(t) = &mut self.active {
            *t = (*t).max(at.min(now));
        }
    }

    /// Whether a caller may pass. Passing counts as activity, so the idle time
    /// starts again.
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

    /// Locks until the next successful prompt.
    fn lock(&mut self) {
        self.active = None;
    }
}

/// Where the gate gets the time from. `Instant::now` outside of tests.
type Clock = Box<dyn Fn() -> Instant + Send + Sync>;
/// Something the gate calls without knowing what it does.
type Hook = Box<dyn Fn() + Send + Sync>;

/// The lock together with the prompt that opens it. All methods can be called
/// from several threads at once.
pub struct Gate {
    /// Only held for a moment, never while a prompt is shown.
    state: Mutex<LockState>,
    /// Held while a prompt is shown, so that there is only one dialog at a
    /// time.
    prompt: Mutex<()>,
    verifier: Box<dyn Verifier>,
    clock: Clock,
    /// Called after each verification that unlocked Rift. Starts the watcher.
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

    /// The lock state. A panic in another thread does not matter here, because
    /// no method leaves the state half changed.
    fn state(&self) -> MutexGuard<'_, LockState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Applies new settings. Switching Hello off also forgets the verification,
    /// so that switching it on later needs a new one.
    pub fn set_policy(&self, policy: Policy) {
        let watch = {
            let mut s = self.state();
            if !policy.required {
                s.lock();
            }
            s.policy = policy;
            // The settings page asks with `confirm` before it switches Hello
            // on. `ask` started no watcher then, because Hello was still off.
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

    /// Returns `Ok` at once if Hello is off or Rift is unlocked. Otherwise it
    /// shows a prompt, blocks until the user has answered, and unlocks on
    /// success. Calls that arrive while a prompt is open wait for it and get
    /// the same answer.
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
        // Another call may have unlocked Rift while this one waited for the
        // prompt, so look again.
        {
            let mut s = self.state();
            if s.pass((self.clock)()) {
                return Ok(());
            }
            // A prompt ended without success while this call waited. Asking
            // again would show one dialog per waiting connection to a user
            // who just cancelled.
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

    /// Shows a prompt even if Rift is unlocked. The settings page uses it
    /// before it switches Hello on or off. Success also unlocks.
    pub fn confirm(&self, message: &str) -> Verdict {
        let _one = self.prompt.lock().unwrap_or_else(|e| e.into_inner());
        self.ask(message)
    }

    /// Shows the prompt, stores the answer and starts the watcher if Rift is
    /// unlocked now. The caller must hold `self.prompt`.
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

    /// Takes in what the watcher saw: a locked session or a PC that slept locks
    /// Rift, keyboard or mouse input keeps it unlocked. Returns whether the
    /// watcher should go on.
    pub fn observe(&self, o: Observation) -> bool {
        let mut s = self.state();
        let now = (self.clock)();
        if o.session_locked || o.wall_gap > POLL + SLEEP_SLACK {
            s.lock();
        }
        // Without an idle time from Windows nothing is extended, and `touch`
        // only checks whether the time is up.
        let last_input = o.idle.and_then(|idle| now.checked_sub(idle));
        let at = last_input.or(s.active).unwrap_or(now);
        s.touch(now, at);
        s.needs_watching(now)
    }
}

/// Window handle of the main window, which owns the Hello dialog so that it
/// opens in front of it. 0 until [`start`] ran.
static OWNER: AtomicIsize = AtomicIsize::new(0);
/// Set while a watcher thread runs, so there is never a second one.
static WATCHING: AtomicBool = AtomicBool::new(false);
/// The gate of the app. Tests make their own with [`Gate::new`].
static GATE: OnceLock<Gate> = OnceLock::new();

/// [`GATE`], created on first use.
fn gate() -> &'static Gate {
    GATE.get_or_init(|| {
        Gate::new(
            Box::new(SystemVerifier),
            Box::new(Instant::now),
            Box::new(start_watcher),
        )
    })
}

/// Asks with the real Windows Hello dialog.
struct SystemVerifier;

impl Verifier for SystemVerifier {
    fn verify(&self, message: &str) -> Verdict {
        crate::platform::hello_verify(OWNER.load(Ordering::Relaxed), message)
    }
}

/// Starts the thread that looks at idle time, session lock and sleep. It ends
/// by itself when Rift is locked or Hello is off, so it costs nothing then.
/// Does nothing if it is already running.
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
                // Rift may have been unlocked again between the last look and
                // the line above. `start_watcher` saw `WATCHING` still set
                // then and started nothing, so this thread has to go on.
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

/// Applies the Hello settings, at startup and after every change. Only writes a
/// few fields and asks Windows nothing, so it is fine on the startup path.
pub fn apply(s: &Settings) {
    gate().set_policy(Policy::from_settings(s));
}

/// Called once when the app starts: applies the settings and remembers the main
/// window as owner of the Hello dialog. With `hello_on_start` it also asks
/// shortly after the window is shown, in the background. If the user cancels
/// that, Rift runs on and stays locked.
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

/// [`Gate::check`] of the app's gate. Blocks while a prompt is shown, so call
/// it off the UI thread.
pub fn check() -> Result<(), Denied> {
    gate().check()
}

/// [`Gate::confirm`] of the app's gate. Blocks too.
pub fn confirm(message: &str) -> Verdict {
    gate().confirm(message)
}

/// The last answer of [`probe`], `None` before the first one. The text in `Err`
/// says why Hello cannot be used.
static AVAILABILITY: Mutex<Option<Result<(), String>>> = Mutex::new(None);
/// Set while a probe runs.
static PROBING: AtomicBool = AtomicBool::new(false);

/// Whether Windows Hello is set up, as far as known. `None` until a [`probe`]
/// has finished.
pub fn availability() -> Option<Result<(), String>> {
    AVAILABILITY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Asks Windows in the background whether Hello is set up, stores the answer
/// for [`availability`] and calls `done` on the UI thread. If a probe is
/// running already, this does nothing and `done` is not called.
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

    /// A gate with a scripted prompt, a clock the test moves, and counters.
    struct Rig {
        gate: Arc<Gate>,
        now: Arc<Mutex<Instant>>,
        asked: Arc<AtomicUsize>,
        /// How often the watcher would have been started.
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
