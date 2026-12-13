//! Reachability dots in the sidebar: a TCP connect to each connection's
//! host:port every N seconds (settings `tools.reachability*`, off by
//! default). Only while the window is visible; the first round runs one tick
//! after start, never on the startup path. Connections behind a jump host
//! are skipped (Rift cannot reach them directly).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use gpui::{Context, Entity, Task, Window};
use tokio::task::JoinSet;
use uuid::Uuid;

use super::app::Workspace;
use crate::model::Profile;
use crate::ssh::runtime;
use crate::tools::{Probe, resolve, tcp_probe};

/// How often the monitor looks at the setting and the window.
const TICK: Duration = Duration::from_secs(5);
/// Hosts checked at the same time.
const CONCURRENCY: usize = 16;
/// Upper bound for one connect.
const MAX_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Reachability {
    workspace: Entity<Workspace>,
    status: HashMap<Uuid, bool>,
    _task: Task<()>,
}

/// What one round checks.
type Targets = Vec<(Uuid, String, u16)>;

impl Reachability {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let task = cx.spawn_in(window, async move |this, cx| {
            let mut last: Option<Instant> = None;
            loop {
                cx.background_executor().timer(TICK).await;
                let plan = this.update_in(cx, |this, window, cx| this.plan(last, window, cx));
                let Ok(plan) = plan else { return };
                let Some((targets, timeout)) = plan else {
                    continue;
                };
                last = Some(Instant::now());
                let results = runtime::get()
                    .spawn(check_all(targets, timeout))
                    .await
                    .unwrap_or_default();
                let applied = this.update(cx, |this, cx| {
                    this.status = results;
                    cx.notify();
                });
                if applied.is_err() {
                    return;
                }
            }
        });
        Self {
            workspace,
            status: HashMap::new(),
            _task: task,
        }
    }

    /// The first round has finished (screenshot tour).
    #[cfg(feature = "audit-tour")]
    pub fn tour_ready(&self) -> bool {
        !self.status.is_empty()
    }

    /// `Some(true)` reachable, `Some(false)` not, `None` unknown or off.
    pub fn status(&self, id: Uuid) -> Option<bool> {
        self.status.get(&id).copied()
    }

    /// The next round's targets, or `None` when nothing is due.
    fn plan(
        &mut self,
        last: Option<Instant>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Targets, Duration)> {
        let ws = self.workspace.read(cx);
        let s = &ws.config.settings;
        if !s.tools.reachability {
            if !self.status.is_empty() {
                self.status.clear();
                cx.notify();
            }
            return None;
        }
        if !window.is_visible() || last.is_some_and(|t| t.elapsed() < s.tools.reach_interval()) {
            return None;
        }
        let timeout = Duration::from_secs(s.connect_timeout_secs.max(1) as u64).min(MAX_TIMEOUT);
        Some((targets(&ws.profile), timeout))
    }
}

fn targets(p: &Profile) -> Targets {
    p.connections
        .iter()
        .filter(|c| c.jump_host.is_none() && !c.host.trim().is_empty() && c.port > 0)
        .map(|c| (c.id, c.host.trim().to_string(), c.port))
        .collect()
}

async fn check_all(targets: Targets, timeout: Duration) -> HashMap<Uuid, bool> {
    let mut out = HashMap::new();
    let mut set = JoinSet::new();
    let mut todo = targets.into_iter();
    loop {
        while set.len() < CONCURRENCY {
            let Some((id, host, port)) = todo.next() else {
                break;
            };
            set.spawn(async move {
                let up = match resolve(&host).await.ok().and_then(|a| a.first().copied()) {
                    Some(a) => matches!(
                        tcp_probe(SocketAddr::new(a.ip(), port), timeout).await,
                        Probe::Open(_)
                    ),
                    None => false,
                };
                (id, up)
            });
        }
        match set.join_next().await {
            Some(Ok((id, up))) => {
                out.insert(id, up);
            }
            Some(Err(_)) => {}
            None => return out,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Connection;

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
    fn open_port_is_up() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            let id = Uuid::new_v4();
            let r = check_all(vec![(id, "127.0.0.1".into(), port)], Duration::from_secs(2)).await;
            assert_eq!(r.get(&id), Some(&true));
        });
    }
}
