//! Reachability dots in the sidebar: a TCP connect to the host and port of each
//! connection (settings `tools.reachability*`, off by default).
//!
//! A full pass starts at once when the option is turned on, when the profile
//! switches, and once after the first frame (never on the startup path). A new
//! or edited connection is checked on its own. After that a pass runs at the
//! interval from the settings while the window is visible.
//!
//! Checks run in parallel on the tokio runtime and each dot changes as soon as
//! its own answer arrives. Until then it shows "checking". Results are kept per
//! profile, so switching back shows the last known state while it is checked
//! again. Connections behind a jump host are skipped, because Rift cannot reach
//! them directly.
//!
//! The rules are split into two plain structs that the tests use without a
//! window: [`Schedule`] decides what to check now, [`Results`] keeps the
//! answers. [`Reachability`] connects both to GPUI and the network.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use gpui::{Context, Entity, Task, Window};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use uuid::Uuid;

use super::app::Workspace;
use crate::model::Profile;
use crate::ssh::runtime;
use crate::tools::{Probe, resolve, tcp_probe};

/// How often the monitor looks at the interval and the window.
const TICK: Duration = Duration::from_secs(5);
/// Hosts checked at the same time.
const CONCURRENCY: usize = 16;
/// Upper bound for one check (name lookup and connect).
const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

/// What a dot shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// No answer yet.
    Checking,
    /// The port accepted a connection.
    Up,
    /// Refused, timed out, or the name could not be resolved.
    Down,
}

/// What one pass covers: id, host and port of each connection.
type Targets = Vec<(Uuid, String, u16)>;

/// Runs the checks for one window; the sidebar of that window asks it for the
/// dots.
pub struct Reachability {
    workspace: Entity<Workspace>,
    schedule: Schedule,
    results: Results,
    /// Running and finished passes. Dropping one cancels its checks, see
    /// [`AbortOnDrop`].
    jobs: Vec<Task<()>>,
    _tick: Task<()>,
    _observe: gpui::Subscription,
}

impl Reachability {
    /// Starts watching `workspace`. Nothing is checked before the first frame.
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Profile switch, option turned on, connection added or edited.
        let observe = cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.sync(window, cx)
        });
        // First pass once the first frame is out, never on the startup path.
        let this = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |this, cx| this.sync(window, cx));
        });
        // Wakes up more often than any pass is due. `sync` compares the clock,
        // so a changed interval or a window that becomes visible again takes
        // effect within one tick.
        let tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this
                    .update_in(cx, |this, window, cx| this.sync(window, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        Self {
            workspace,
            schedule: Schedule::default(),
            results: Results::default(),
            jobs: Vec::new(),
            _tick: tick,
            _observe: observe,
        }
    }

    /// The first pass has finished (screenshot tour).
    #[cfg(feature = "audit-tour")]
    pub fn tour_ready(&self) -> bool {
        self.results.pending.is_empty() && !self.results.current().is_empty()
    }

    /// The dot for a connection; `None` when off or not checked.
    pub fn status(&self, id: Uuid) -> Option<Reach> {
        self.schedule
            .enabled
            .then(|| self.results.get(id))
            .flatten()
    }

    /// Compares the settings, the profile and the clock with the last call and
    /// starts or cancels checks to match. Called on every workspace change and
    /// every [`TICK`]; mostly there is nothing to do.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let s = &ws.config.settings.tools;
        let action = self.schedule.decide(
            s.reachability,
            &ws.profile_name,
            targets(&ws.profile),
            window.is_visible(),
            s.reach_interval(),
            Instant::now(),
        );
        match action {
            Action::Idle => return,
            Action::Stop => {
                self.jobs.clear();
                self.results.stop();
            }
            Action::All(profile, targets) => {
                // Cancels the old profile's (or the last pass') checks.
                self.jobs.clear();
                let generation = self.results.start_all(&profile, &targets);
                self.spawn_job(generation, targets, cx);
            }
            Action::Some(targets) => {
                let generation = self.results.start_some(&targets);
                self.spawn_job(generation, targets, cx);
            }
        }
        cx.notify();
    }

    /// Checks `targets` in the background and applies the answers as they come
    /// in. `generation` is the pass they belong to; [`Results::apply`] ignores
    /// answers of a pass that was replaced meanwhile.
    fn spawn_job(&mut self, generation: u64, targets: Targets, cx: &mut Context<Self>) {
        if targets.is_empty() {
            return;
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        let checks = AbortOnDrop(runtime::get().spawn(check_each(targets, check, tx)));
        self.jobs.push(cx.spawn(async move |this, cx| {
            // Moved into this task, so dropping the task also stops the network
            // side.
            let _checks = checks;
            while let Some((id, up)) = rx.recv().await {
                let applied = this.update(cx, |this, cx| {
                    if this.results.apply(generation, id, up) {
                        cx.notify();
                    }
                });
                if applied.is_err() {
                    return;
                }
            }
        }));
    }
}

/// Aborts the tokio task when it is dropped. GPUI cancels a dropped task by
/// itself, tokio would let it run on.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What the current state asks for.
#[derive(Debug, PartialEq)]
enum Action {
    Idle,
    /// Option turned off: cancel and forget.
    Stop,
    /// Check every connection of this profile, cancelling what runs.
    All(String, Targets),
    /// Check only these (new or edited), next to what runs.
    Some(Targets),
}

/// Decides when to check what. Remembers what the last call saw.
#[derive(Default)]
struct Schedule {
    enabled: bool,
    /// Profile of the last full pass.
    profile: Option<String>,
    /// Connections at the last call, to find new and edited ones.
    targets: Targets,
    /// Start of the last full pass; the interval counts from here.
    last_full: Option<Instant>,
}

impl Schedule {
    /// Takes the current state and returns what to do about it. `visible`:
    /// whether the window can be seen at the moment.
    fn decide(
        &mut self,
        enabled: bool,
        profile: &str,
        targets: Targets,
        visible: bool,
        interval: Duration,
        now: Instant,
    ) -> Action {
        if !enabled {
            let was = self.enabled;
            *self = Self::default();
            return if was { Action::Stop } else { Action::Idle };
        }
        // Just turned on or another profile: check everything now, even in a
        // hidden window. The regular passes wait until it is visible.
        let fresh = !self.enabled || self.profile.as_deref() != Some(profile);
        let due = self
            .last_full
            .is_none_or(|t| now.saturating_duration_since(t) >= interval);
        // Compares id, host and port, so renaming a connection checks nothing.
        let changed: Targets = targets
            .iter()
            .filter(|t| !self.targets.contains(t))
            .cloned()
            .collect();
        self.enabled = true;
        self.targets = targets;
        if fresh || (visible && due) {
            self.profile = Some(profile.to_string());
            self.last_full = Some(now);
            return Action::All(profile.to_string(), self.targets.clone());
        }
        if changed.is_empty() {
            Action::Idle
        } else {
            Action::Some(changed)
        }
    }
}

/// Last known answers per profile, and which ones are still out.
#[derive(Default)]
struct Results {
    /// Last answer per profile name and connection (true: reachable).
    cache: HashMap<String, HashMap<Uuid, bool>>,
    /// The profile that is shown.
    profile: String,
    /// Connections whose answer is still out.
    pending: HashSet<Uuid>,
    /// Bumped by a full pass: answers of an older one are dropped.
    generation: u64,
}

impl Results {
    /// Answers of the profile that is shown.
    fn current(&self) -> &HashMap<Uuid, bool> {
        static EMPTY: std::sync::LazyLock<HashMap<Uuid, bool>> =
            std::sync::LazyLock::new(HashMap::new);
        self.cache.get(&self.profile).unwrap_or(&EMPTY)
    }

    /// What the dot shows. An old answer wins over "checking", so the dots do
    /// not flicker on every pass.
    fn get(&self, id: Uuid) -> Option<Reach> {
        match self.current().get(&id) {
            Some(true) => Some(Reach::Up),
            Some(false) => Some(Reach::Down),
            None => self.pending.contains(&id).then_some(Reach::Checking),
        }
    }

    /// A full pass begins: cached answers stay visible until the new ones
    /// arrive. Returns the generation its answers have to carry.
    fn start_all(&mut self, profile: &str, targets: &Targets) -> u64 {
        self.generation += 1;
        self.profile = profile.to_string();
        self.pending = targets.iter().map(|t| t.0).collect();
        // Deleted connections drop out of the cache.
        if let Some(c) = self.cache.get_mut(profile) {
            c.retain(|id, _| self.pending.contains(id));
        }
        self.generation
    }

    /// New or edited connections: their old answer no longer applies. They join
    /// the running generation, so a pass in progress goes on.
    fn start_some(&mut self, targets: &Targets) -> u64 {
        let cache = self.cache.entry(self.profile.clone()).or_default();
        for (id, ..) in targets {
            cache.remove(id);
            self.pending.insert(*id);
        }
        self.generation
    }

    /// One answer; `false` when it belongs to a cancelled pass.
    fn apply(&mut self, generation: u64, id: Uuid, up: bool) -> bool {
        if generation != self.generation {
            return false;
        }
        self.pending.remove(&id);
        self.cache
            .entry(self.profile.clone())
            .or_default()
            .insert(id, up);
        true
    }

    /// Forgets everything. The generation still moves on, so answers that are
    /// already on their way are ignored.
    fn stop(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Self::default()
        };
    }
}

/// The connections Rift can check: with a host and a port, and not behind a
/// jump host.
fn targets(p: &Profile) -> Targets {
    p.connections
        .iter()
        .filter(|c| c.jump_host.is_none() && !c.host.trim().is_empty() && c.port > 0)
        .map(|c| (c.id, c.host.trim().to_string(), c.port))
        .collect()
}

/// Name lookup and one TCP connect, together at most [`CHECK_TIMEOUT`].
async fn check(host: String, port: u16) -> bool {
    let probe = async {
        // Only the first address is tried; the port comes from the connection.
        let addr = resolve(&host).await.ok()?.first().copied()?;
        let probe = tcp_probe(SocketAddr::new(addr.ip(), port), CHECK_TIMEOUT).await;
        Some(matches!(probe, Probe::Open(_)))
    };
    matches!(
        tokio::time::timeout(CHECK_TIMEOUT, probe).await,
        Ok(Some(true))
    )
}

/// Runs `probe` for every target, [`CONCURRENCY`] at a time, and sends each
/// answer as soon as it is in.
async fn check_each<F, Fut>(targets: Targets, probe: F, tx: mpsc::UnboundedSender<(Uuid, bool)>)
where
    F: Fn(String, u16) -> Fut,
    Fut: Future<Output = bool> + Send + 'static,
{
    let mut set = JoinSet::new();
    let mut todo = targets.into_iter();
    loop {
        // Keep the slots full: one finished check makes room for the next.
        while set.len() < CONCURRENCY {
            let Some((id, host, port)) = todo.next() else {
                break;
            };
            let fut = probe(host, port);
            set.spawn(async move { (id, fut.await) });
        }
        match set.join_next().await {
            Some(Ok(answer)) => {
                // Nobody listens any more: the pass was cancelled.
                if tx.send(answer).is_err() {
                    return;
                }
            }
            // A check that panicked has no answer; its dot stays on "checking".
            Some(Err(_)) => {}
            None => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Connection;

    fn t(host: &str) -> (Uuid, String, u16) {
        (Uuid::new_v4(), host.to_string(), 22)
    }

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn skips_jump_hosts_and_empty_hosts() {
        let direct = Connection {
            host: " a ".into(),
            port: 22,
            ..Default::default()
        };
        let behind = Connection {
            host: "b".into(),
            port: 22,
            jump_host: Some(direct.id),
            ..Default::default()
        };
        let empty = Connection::default();
        let p = Profile {
            connections: vec![direct.clone(), behind, empty],
            ..Default::default()
        };
        assert_eq!(targets(&p), vec![(direct.id, "a".to_string(), 22)]);
    }

    #[test]
    fn first_sync_and_turning_on_check_at_once() {
        let mut s = Schedule::default();
        let now = Instant::now();
        let a = vec![t("a")];
        // Off: nothing.
        assert_eq!(
            s.decide(false, "p", a.clone(), true, MIN, now),
            Action::Idle
        );
        // Turned on: a full pass right away, even while hidden.
        assert_eq!(
            s.decide(true, "p", a.clone(), false, MIN, now),
            Action::All("p".into(), a.clone())
        );
        // Not due yet.
        assert_eq!(s.decide(true, "p", a.clone(), true, MIN, now), Action::Idle);
        // Due after the interval, but only while visible.
        let later = now + MIN;
        assert_eq!(
            s.decide(true, "p", a.clone(), false, MIN, later),
            Action::Idle
        );
        assert_eq!(
            s.decide(true, "p", a.clone(), true, MIN, later),
            Action::All("p".into(), a.clone())
        );
        // Off and on again within the interval: at once again.
        assert_eq!(
            s.decide(false, "p", a.clone(), true, MIN, later),
            Action::Stop
        );
        assert_eq!(
            s.decide(true, "p", a.clone(), true, MIN, later),
            Action::All("p".into(), a)
        );
    }

    #[test]
    fn profile_switch_checks_at_once() {
        let mut s = Schedule::default();
        let now = Instant::now();
        let (a, b) = (vec![t("a")], vec![t("b")]);
        s.decide(true, "p", a, true, MIN, now);
        assert_eq!(
            s.decide(true, "q", b.clone(), true, MIN, now),
            Action::All("q".into(), b)
        );
    }

    #[test]
    fn added_or_edited_connection_is_checked_alone() {
        let mut s = Schedule::default();
        let now = Instant::now();
        let a = t("a");
        s.decide(true, "p", vec![a.clone()], true, MIN, now);
        let b = t("b");
        assert_eq!(
            s.decide(true, "p", vec![a.clone(), b.clone()], true, MIN, now),
            Action::Some(vec![b.clone()])
        );
        let edited = (a.0, "a2".to_string(), 22);
        assert_eq!(
            s.decide(true, "p", vec![edited.clone(), b], true, MIN, now),
            Action::Some(vec![edited])
        );
    }

    #[test]
    fn profile_switch_cancels_and_cache_survives() {
        let mut r = Results::default();
        let (a, b) = (t("a"), t("b"));
        let g1 = r.start_all("p", &vec![a.clone()]);
        assert_eq!(r.get(a.0), Some(Reach::Checking));
        assert!(r.apply(g1, a.0, true));
        assert_eq!(r.get(a.0), Some(Reach::Up));

        // Switch to q while p's second pass is out.
        let g2 = r.start_all("p", &vec![a.clone()]);
        let g3 = r.start_all("q", &vec![b.clone()]);
        assert_eq!(r.get(b.0), Some(Reach::Checking));
        // A late answer of the cancelled pass is dropped.
        assert!(!r.apply(g2, a.0, false));
        assert!(r.apply(g3, b.0, false));
        assert_eq!(r.get(b.0), Some(Reach::Down));

        // Back to p: last known state at once, while checking again.
        r.start_all("p", &vec![a.clone()]);
        assert_eq!(r.get(a.0), Some(Reach::Up));
        assert!(r.pending.contains(&a.0));
    }

    #[test]
    fn edited_connection_drops_its_old_answer() {
        let mut r = Results::default();
        let a = t("a");
        let g = r.start_all("p", &vec![a.clone()]);
        r.apply(g, a.0, true);
        let g = r.start_some(&vec![a.clone()]);
        assert_eq!(r.get(a.0), Some(Reach::Checking));
        assert!(r.apply(g, a.0, false));
        assert_eq!(r.get(a.0), Some(Reach::Down));
    }

    #[test]
    fn each_answer_is_sent_as_soon_as_it_is_in() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (fast, slow) = (t("fast"), t("slow"));
            let (tx, mut rx) = mpsc::unbounded_channel();
            let (slow_go, slow_wait) = tokio::sync::oneshot::channel::<()>();
            let slow_wait = std::sync::Mutex::new(Some(slow_wait));
            let job = tokio::spawn(check_each(
                vec![slow.clone(), fast.clone()],
                move |host, _| {
                    let wait = (host == "slow").then(|| slow_wait.lock().unwrap().take().unwrap());
                    async move {
                        if let Some(w) = wait {
                            let _ = w.await;
                        }
                        true
                    }
                },
                tx,
            ));
            // The fast answer arrives while the slow check still hangs.
            assert_eq!(rx.recv().await, Some((fast.0, true)));
            slow_go.send(()).unwrap();
            assert_eq!(rx.recv().await, Some((slow.0, true)));
            assert_eq!(rx.recv().await, None);
            job.await.unwrap();
        });
    }

    #[test]
    fn open_port_is_up() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            assert!(check("127.0.0.1".into(), port).await);
        });
    }
}
