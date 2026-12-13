//! The Tools tab: port scan, ping, DNS lookup, password generator. The
//! network work runs on the shared tokio runtime (`ssh::runtime`, created on
//! first use); results come back over a channel. Closing the tab or pressing
//! Stop aborts the running task.

use std::collections::{BTreeMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState, NumberInput};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _,
};
use rust_i18n::t;
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use super::app::Workspace;
use super::conn_icons;
use super::style;
use crate::ssh::runtime;
use crate::tools::passgen::{self, Options};
use crate::tools::ping::{self, LostReason, PingStats, Reply};
use crate::tools::ports::{self, PortError, PortState};
use crate::tools::{ToolSettings, dns, resolve};

gpui::actions!(rift_tools, [OpenTools, OpenToolsRight, OpenToolsBelow]);

/// Ping series length without "continuous".
const PING_COUNT: u32 = 4;
const PING_INTERVAL: Duration = Duration::from_secs(1);
const PING_TIMEOUT: Duration = Duration::from_secs(2);
/// Ping lines kept on screen.
const PING_LINES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolPage {
    Ports,
    Ping,
    Dns,
    Password,
}

impl ToolPage {
    const ALL: [ToolPage; 4] = [
        ToolPage::Ports,
        ToolPage::Ping,
        ToolPage::Dns,
        ToolPage::Password,
    ];

    fn title(self) -> String {
        t!(match self {
            ToolPage::Ports => "tools.page.ports",
            ToolPage::Ping => "tools.page.ping",
            ToolPage::Dns => "tools.page.dns",
            ToolPage::Password => "tools.page.password",
        })
        .to_string()
    }

    fn icon(self) -> Icon {
        conn_icons::connection_icon(Some(match self {
            ToolPage::Ports => "ethernet-port",
            ToolPage::Ping => "activity",
            ToolPage::Dns => "globe",
            ToolPage::Password => "dice-5",
        }))
    }
}

/// A job on the tokio runtime plus the UI task reading its results; both
/// end when this is dropped.
struct Job {
    abort: tokio::task::AbortHandle,
    _ui: Task<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

/// Starts `work` on the runtime; every message it sends goes to `on_msg`.
/// `on_msg` gets `None` once the work has ended (done, failed or aborted).
fn start_job<T: Send + 'static, V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    work: impl FnOnce(mpsc::UnboundedSender<T>) -> BoxFuture,
    on_msg: impl Fn(&mut V, Option<T>, &mut Context<V>) + 'static,
) -> Job {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = runtime::get().spawn(work(tx));
    let abort = handle.abort_handle();
    let ui = cx.spawn_in(window, async move |this, cx| {
        while let Some(msg) = rx.recv().await {
            if this.update(cx, |v, cx| on_msg(v, Some(msg), cx)).is_err() {
                return;
            }
        }
        this.update(cx, |v, cx| on_msg(v, None, cx)).ok();
    });
    Job { abort, _ui: ui }
}

type BoxFuture = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

enum ScanMsg {
    Resolved(IpAddr),
    Port(u16, PortState),
    Failed(String),
}

#[derive(Default)]
struct Scan {
    job: Option<Job>,
    host: String,
    ip: Option<IpAddr>,
    total: usize,
    results: BTreeMap<u16, PortState>,
    error: Option<String>,
}

impl Scan {
    fn count(&self, state: PortState) -> usize {
        self.results.values().filter(|s| **s == state).count()
    }
}

enum PingMsg {
    Resolved(IpAddr),
    Reply(Reply),
    Failed(String),
}

#[derive(Default)]
struct PingRun {
    job: Option<Job>,
    target: Option<String>,
    stats: PingStats,
    lines: VecDeque<String>,
    error: Option<String>,
}

#[derive(Default)]
struct DnsRun {
    job: Option<Job>,
    result: Option<dns::Lookup>,
    error: Option<String>,
}

pub struct ToolsView {
    workspace: Entity<Workspace>,
    page: ToolPage,
    scan_host: Entity<InputState>,
    scan_ports: Entity<InputState>,
    show_closed: bool,
    scan: Scan,
    ping_host: Entity<InputState>,
    ping_port: Entity<InputState>,
    ping_icmp: bool,
    ping_continuous: bool,
    ping: PingRun,
    dns_query: Entity<InputState>,
    dns: DnsRun,
    pass_len: Entity<InputState>,
    pass_words: Entity<InputState>,
    pass_opts: Options,
    password: Option<Zeroizing<String>>,
    _subs: Vec<Subscription>,
}

impl ToolsView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input =
            |placeholder: &str, value: &str, window: &mut Window, cx: &mut Context<Self>| {
                let (placeholder, value) = (t!(placeholder).to_string(), value.to_string());
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(value)
                })
            };
        let scan_host = input("tools.host_placeholder", "", window, cx);
        let scan_ports = input("tools.ports.placeholder", "22,80,443", window, cx);
        let ping_host = input("tools.host_placeholder", "", window, cx);
        let ping_port = input("tools.ping.port", "22", window, cx);
        let dns_query = input("tools.dns.placeholder", "", window, cx);
        let pass_opts = Options::default();
        let pass_len = cx.new(|cx| {
            InputState::new(window, cx)
                .min(passgen::MIN_LEN as f64)
                .max(passgen::MAX_LEN as f64)
                .step(1.)
                .default_value(pass_opts.length.to_string())
        });
        let pass_words = cx.new(|cx| {
            InputState::new(window, cx)
                .min(passgen::MIN_WORDS as f64)
                .max(passgen::MAX_WORDS as f64)
                .step(1.)
                .default_value(pass_opts.words.to_string())
        });
        let enter = |input: &Entity<InputState>,
                     f: fn(&mut Self, &mut Window, &mut Context<Self>),
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.subscribe_in(
                input,
                window,
                move |this, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        f(this, window, cx)
                    }
                },
            )
        };
        let subs = vec![
            enter(&scan_host, Self::start_scan, window, cx),
            enter(&scan_ports, Self::start_scan, window, cx),
            enter(&ping_host, Self::start_ping, window, cx),
            enter(&ping_port, Self::start_ping, window, cx),
            enter(&dns_query, Self::start_dns, window, cx),
            cx.subscribe(&pass_len, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Ok(n) = input.read(cx).value().trim().parse::<usize>()
                    && (passgen::MIN_LEN..=passgen::MAX_LEN).contains(&n)
                    && n != this.pass_opts.length
                {
                    this.pass_opts.length = n;
                    this.generate(cx);
                }
            }),
            cx.subscribe(&pass_words, |this, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Ok(n) = input.read(cx).value().trim().parse::<usize>()
                    && (passgen::MIN_WORDS..=passgen::MAX_WORDS).contains(&n)
                    && n != this.pass_opts.words
                {
                    this.pass_opts.words = n;
                    this.generate(cx);
                }
            }),
        ];
        let mut this = Self {
            workspace,
            page: ToolPage::Ports,
            scan_host,
            scan_ports,
            show_closed: false,
            scan: Scan::default(),
            ping_host,
            ping_port,
            ping_icmp: false,
            ping_continuous: false,
            ping: PingRun::default(),
            dns_query,
            dns: DnsRun::default(),
            pass_len,
            pass_words,
            pass_opts,
            password: None,
            _subs: subs,
        };
        this.generate(cx);
        this
    }

    fn settings(&self, cx: &App) -> ToolSettings {
        self.workspace.read(cx).config.settings.tools.clone()
    }

    pub fn show_page(&mut self, page: ToolPage, cx: &mut Context<Self>) {
        self.page = page;
        cx.notify();
    }

    /// Screenshot tour only: fills in and runs a page against local hosts.
    #[cfg(feature = "audit-tour")]
    pub fn tour_run(&mut self, page: ToolPage, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        match page {
            ToolPage::Ports => {
                self.scan_host
                    .update(cx, |s, cx| s.set_value("127.0.0.1", window, cx));
                self.scan_ports.update(cx, |s, cx| {
                    s.set_value("21,22,80,443,2121,2222,3389", window, cx)
                });
                self.show_closed = true;
                self.start_scan(window, cx);
            }
            ToolPage::Ping => {
                self.ping_host
                    .update(cx, |s, cx| s.set_value("127.0.0.1", window, cx));
                self.ping_port
                    .update(cx, |s, cx| s.set_value("2222", window, cx));
                self.start_ping(window, cx);
            }
            ToolPage::Dns => {
                self.dns_query
                    .update(cx, |s, cx| s.set_value("localhost", window, cx));
                self.start_dns(window, cx);
            }
            ToolPage::Password => self.generate(cx),
        }
        cx.notify();
    }

    /// Screenshot tour only: a port check of `host` for `ports`.
    #[cfg(feature = "audit-tour")]
    pub fn tour_scan(
        &mut self,
        host: &str,
        ports: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page = ToolPage::Ports;
        self.scan_host
            .update(cx, |s, cx| s.set_value(host, window, cx));
        self.scan_ports
            .update(cx, |s, cx| s.set_value(ports, window, cx));
        self.show_closed = true;
        self.start_scan(window, cx);
        cx.notify();
    }

    /// Screenshot tour only: password generator in passphrase mode.
    #[cfg(feature = "audit-tour")]
    pub fn tour_passphrase(&mut self, on: bool, cx: &mut Context<Self>) {
        self.page = ToolPage::Password;
        self.pass_opts.passphrase = on;
        self.generate(cx);
        cx.notify();
    }

    /// "Is port X open on Y": fills in the port scan and starts it.
    pub fn check_port(
        &mut self,
        host: &str,
        port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page = ToolPage::Ports;
        self.scan_host
            .update(cx, |s, cx| s.set_value(host.to_string(), window, cx));
        self.scan_ports
            .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
        self.start_scan(window, cx);
    }

    // ---- port scan ----

    fn start_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.scan_host.read(cx).value().trim().to_string();
        let list = parse_error_text(ports::parse_ports(&self.scan_ports.read(cx).value()));
        self.scan = Scan::default();
        let ports = match list {
            _ if host.is_empty() => {
                self.scan.error = Some(t!("tools.error.no_host").to_string());
                return cx.notify();
            }
            Err(e) => {
                self.scan.error = Some(e);
                return cx.notify();
            }
            Ok(p) => p,
        };
        let s = self.settings(cx);
        let (concurrency, timeout) = (s.concurrency(), s.scan_timeout());
        self.scan.host = host.clone();
        self.scan.total = ports.len();
        self.scan.job = Some(start_job(
            window,
            cx,
            move |tx: mpsc::UnboundedSender<ScanMsg>| {
                Box::pin(async move {
                    let ip = match first_addr(&host, false).await {
                        Ok(ip) => ip,
                        Err(e) => {
                            tx.send(ScanMsg::Failed(e)).ok();
                            return;
                        }
                    };
                    tx.send(ScanMsg::Resolved(ip)).ok();
                    let (ptx, mut prx) = mpsc::unbounded_channel();
                    let forward = async {
                        while let Some((p, st)) = prx.recv().await {
                            if tx.send(ScanMsg::Port(p, st)).is_err() {
                                break;
                            }
                        }
                    };
                    tokio::join!(ports::scan(ip, ports, concurrency, timeout, ptx), forward);
                })
            },
            |this: &mut Self, msg, cx| {
                match msg {
                    Some(ScanMsg::Resolved(ip)) => this.scan.ip = Some(ip),
                    Some(ScanMsg::Port(p, st)) => {
                        this.scan.results.insert(p, st);
                    }
                    Some(ScanMsg::Failed(e)) => this.scan.error = Some(e),
                    None => this.scan.job = None,
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn stop_scan(&mut self, cx: &mut Context<Self>) {
        self.scan.job = None;
        cx.notify();
    }

    fn scan_report(&self) -> String {
        let s = &self.scan;
        let mut out = format!(
            "{} {}\n",
            s.host,
            s.ip.map(|ip| format!("({ip})")).unwrap_or_default()
        );
        for (port, state) in &s.results {
            if *state == PortState::Closed && !self.show_closed {
                continue;
            }
            out.push_str(&format!(
                "{port}\t{}\t{}\n",
                state_label(*state),
                ports::service_name(*port).unwrap_or("")
            ));
        }
        out.push_str(&format!(
            "{}\n",
            t!(
                "tools.ports.summary",
                open = s.count(PortState::Open),
                closed = s.count(PortState::Closed),
                filtered = s.count(PortState::Filtered),
                done = s.results.len(),
                total = s.total
            )
        ));
        out
    }

    // ---- ping ----

    fn start_ping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.ping_host.read(cx).value().trim().to_string();
        self.ping = PingRun::default();
        if host.is_empty() {
            self.ping.error = Some(t!("tools.error.no_host").to_string());
            return cx.notify();
        }
        let port = if self.ping_icmp {
            0
        } else {
            match self.ping_port.read(cx).value().trim().parse::<u16>() {
                Ok(p) if p > 0 => p,
                _ => {
                    self.ping.error = Some(t!("tools.error.port").to_string());
                    return cx.notify();
                }
            }
        };
        let (icmp, count) = (
            self.ping_icmp,
            (!self.ping_continuous).then_some(PING_COUNT),
        );
        self.ping.job = Some(start_job(
            window,
            cx,
            move |tx: mpsc::UnboundedSender<PingMsg>| {
                Box::pin(async move {
                    let ip = match first_addr(&host, icmp).await {
                        Ok(ip) => ip,
                        Err(e) => {
                            tx.send(PingMsg::Failed(e)).ok();
                            return;
                        }
                    };
                    tx.send(PingMsg::Resolved(ip)).ok();
                    let mut n = 0;
                    loop {
                        let started = tokio::time::Instant::now();
                        let reply = if icmp {
                            match tokio::task::spawn_blocking(move || ping::icmp(ip, PING_TIMEOUT))
                                .await
                            {
                                Ok(Ok(r)) => r,
                                _ => {
                                    tx.send(PingMsg::Failed(
                                        t!("tools.ping.icmp_unsupported").to_string(),
                                    ))
                                    .ok();
                                    return;
                                }
                            }
                        } else {
                            ping::tcp(SocketAddr::new(ip, port), PING_TIMEOUT).await
                        };
                        if tx.send(PingMsg::Reply(reply)).is_err() {
                            return;
                        }
                        n += 1;
                        if count.is_some_and(|c| n >= c) {
                            return;
                        }
                        tokio::time::sleep_until(started + PING_INTERVAL).await;
                    }
                })
            },
            move |this: &mut Self, msg, cx| {
                match msg {
                    Some(PingMsg::Resolved(ip)) => {
                        this.ping.target = Some(if icmp {
                            ip.to_string()
                        } else {
                            SocketAddr::new(ip, port).to_string()
                        });
                    }
                    Some(PingMsg::Reply(r)) => {
                        this.ping.stats.add(r.rtt());
                        let seq = this.ping.stats.sent;
                        let line = match r {
                            Reply::Ok(d) => t!("tools.ping.reply", seq = seq, ms = fmt_ms(d)),
                            Reply::Lost(LostReason::Timeout) => t!("tools.ping.timeout", seq = seq),
                            Reply::Lost(LostReason::Refused) => t!("tools.ping.refused", seq = seq),
                            Reply::Lost(LostReason::Unreachable) => {
                                t!("tools.ping.unreachable", seq = seq)
                            }
                        };
                        this.ping.lines.push_back(line.to_string());
                        if this.ping.lines.len() > PING_LINES {
                            this.ping.lines.pop_front();
                        }
                    }
                    Some(PingMsg::Failed(e)) => this.ping.error = Some(e),
                    None => this.ping.job = None,
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn ping_summary(&self) -> String {
        let s = &self.ping.stats;
        let ms = |d: Option<Duration>| d.map_or("-".to_string(), fmt_ms);
        t!(
            "tools.ping.stats",
            sent = s.sent,
            received = s.received,
            loss = format!("{:.0}", s.loss_percent()),
            min = ms(s.min),
            avg = ms(s.avg()),
            max = ms(s.max)
        )
        .to_string()
    }

    // ---- DNS ----

    fn start_dns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.dns_query.read(cx).value().trim().to_string();
        self.dns = DnsRun::default();
        if query.is_empty() {
            self.dns.error = Some(t!("tools.error.no_host").to_string());
            return cx.notify();
        }
        self.dns.job = Some(start_job(
            window,
            cx,
            move |tx: mpsc::UnboundedSender<Result<dns::Lookup, String>>| {
                Box::pin(async move {
                    let r = dns::lookup(&query)
                        .await
                        .map_err(|e| t!("tools.dns.failed", error = e.to_string()).to_string());
                    tx.send(r).ok();
                })
            },
            |this: &mut Self, msg, cx| {
                match msg {
                    Some(Ok(r)) => this.dns.result = Some(r),
                    Some(Err(e)) => this.dns.error = Some(e),
                    None => this.dns.job = None,
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn dns_lines(&self) -> Vec<(&'static str, String)> {
        let Some(r) = &self.dns.result else {
            return Vec::new();
        };
        let mut out: Vec<(&'static str, String)> = Vec::new();
        out.extend(r.v4.iter().map(|ip| ("A", ip.to_string())));
        out.extend(r.v6.iter().map(|ip| ("AAAA", ip.to_string())));
        out.extend(r.ptr.iter().map(|n| ("PTR", n.clone())));
        out
    }

    // ---- password ----

    fn generate(&mut self, cx: &mut Context<Self>) {
        self.password = passgen::generate(&self.pass_opts).ok();
        cx.notify();
    }

    fn copy_password(&mut self, cx: &mut Context<Self>) {
        let Some(pw) = &self.password else { return };
        let secs = self.settings(cx).clipboard_clear_secs;
        copy_secret(pw, secs, cx);
    }

    // ---- rendering ----

    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h_flex()
            .flex_wrap()
            .gap_1()
            .pb_4()
            .children(ToolPage::ALL.into_iter().map(|page| {
                let label = page.title();
                let b = Button::new(("tools-page", page as usize))
                    .small()
                    .icon(page.icon())
                    .label(label.clone())
                    .selected(self.page == page)
                    .accessibility_label(label)
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.show_page(page, cx)),
                    );
                if self.page == page {
                    b.primary()
                } else {
                    b.ghost()
                }
            }))
    }

    fn render_ports(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, warning) = (theme.muted_foreground, theme.danger, theme.warning);
        let running = self.scan.job.is_some();
        let shown: Vec<(u16, PortState)> = self
            .scan
            .results
            .iter()
            .filter(|(_, s)| self.show_closed || **s != PortState::Closed)
            .map(|(p, s)| (*p, *s))
            .collect();
        let has_results = !self.scan.results.is_empty();
        let colors = state_colors(cx);
        let mono = cx.theme().mono_font_family.clone();
        // As tall as its rows, up to 320 px (then it scrolls), so the card
        // fits its content like the other tools.
        let list_h = px((shown.len() as f32 * 22.).min(320.));
        let list = uniform_list("tools-scan-results", shown.len(), {
            let shown = shown.clone();
            let mono = mono.clone();
            move |range, _, _| {
                range
                    .map(|ix| {
                        let (port, state) = shown[ix];
                        div()
                            .h(px(22.))
                            .h_flex()
                            .gap_4()
                            .text_sm()
                            .font_family(mono.clone())
                            .child(div().w(px(64.)).child(port.to_string()))
                            .child(
                                div()
                                    .w(px(96.))
                                    .text_color(colors(state))
                                    .child(state_label(state)),
                            )
                            .child(div().child(ports::service_name(port).unwrap_or("")))
                    })
                    .collect()
            }
        })
        .h(list_h);
        div()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .bg(warning.opacity(0.12))
                    .text_sm()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .flex_none()
                            .text_color(warning),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(t!("tools.ports.hint").to_string()),
                    ),
            )
            .child(labeled(
                t!("tools.host").to_string(),
                Input::new(&self.scan_host).aria_label(t!("tools.host").to_string()),
            ))
            .child(labeled(
                t!("tools.ports.label").to_string(),
                Input::new(&self.scan_ports).aria_label(t!("tools.ports.label").to_string()),
            ))
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(if running {
                        Button::new("scan-stop")
                            .icon(IconName::Close)
                            .label(t!("tools.stop").to_string())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.stop_scan(cx)))
                    } else {
                        Button::new("scan-start")
                            .primary()
                            .icon(IconName::Search)
                            .label(t!("tools.ports.start").to_string())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.start_scan(window, cx)
                            }))
                    })
                    .child(
                        Button::new("scan-copy")
                            .ghost()
                            .icon(IconName::Copy)
                            .label(t!("tools.copy").to_string())
                            .disabled(!has_results)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(this.scan_report()))
                            })),
                    )
                    .child(
                        Checkbox::new("scan-show-closed")
                            .checked(self.show_closed)
                            .label(t!("tools.ports.show_closed").to_string())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.show_closed = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(self.scan.error.clone(), |d, e| {
                d.child(div().text_sm().text_color(danger).child(e))
            })
            .when(self.scan.total > 0 && self.scan.error.is_none(), |d| {
                let s = &self.scan;
                let target = match s.ip {
                    Some(ip) => format!("{} ({ip})", s.host),
                    None => s.host.clone(),
                };
                d.child(div().text_sm().text_color(muted).child(format!(
                    "{target}: {}",
                    t!(
                        "tools.ports.summary",
                        open = s.count(PortState::Open),
                        closed = s.count(PortState::Closed),
                        filtered = s.count(PortState::Filtered),
                        done = s.results.len(),
                        total = s.total
                    )
                )))
            })
            .when(!shown.is_empty(), |d| d.child(list))
            .into_any_element()
    }

    fn render_ping(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let mono = theme.mono_font_family.clone();
        let running = self.ping.job.is_some();
        div()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .items_end()
                    .child(div().flex_1().child(labeled(
                        t!("tools.host").to_string(),
                        Input::new(&self.ping_host).aria_label(t!("tools.host").to_string()),
                    )))
                    .when(!self.ping_icmp, |d| {
                        d.child(
                            div().w(px(110.)).child(labeled(
                                t!("tools.ping.port").to_string(),
                                Input::new(&self.ping_port)
                                    .aria_label(t!("tools.ping.port").to_string()),
                            )),
                        )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .gap_4()
                    .child(
                        Checkbox::new("ping-icmp")
                            .checked(self.ping_icmp)
                            .disabled(running)
                            .label(t!("tools.ping.icmp").to_string())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.ping_icmp = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("ping-continuous")
                            .checked(self.ping_continuous)
                            .disabled(running)
                            .label(t!("tools.ping.continuous").to_string())
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.ping_continuous = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().text_xs().text_color(muted).child(
                    t!(if self.ping_icmp {
                        "tools.ping.icmp_hint"
                    } else {
                        "tools.ping.tcp_hint"
                    })
                    .to_string(),
                ),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(if running {
                        Button::new("ping-stop")
                            .icon(IconName::Close)
                            .label(t!("tools.stop").to_string())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.ping.job = None;
                                cx.notify();
                            }))
                    } else {
                        Button::new("ping-start")
                            .primary()
                            .icon(conn_icons::connection_icon(Some("activity")))
                            .label(t!("tools.ping.start").to_string())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.start_ping(window, cx)
                            }))
                    })
                    .child(
                        Button::new("ping-copy")
                            .ghost()
                            .icon(IconName::Copy)
                            .label(t!("tools.copy").to_string())
                            .disabled(self.ping.stats.sent == 0)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let mut text: String =
                                    this.ping.lines.iter().map(|l| format!("{l}\n")).collect();
                                text.push_str(&this.ping_summary());
                                cx.write_to_clipboard(ClipboardItem::new_string(text))
                            })),
                    ),
            )
            .when_some(self.ping.error.clone(), |d, e| {
                d.child(div().text_sm().text_color(danger).child(e))
            })
            .when_some(self.ping.target.clone(), |d, target| {
                d.child(
                    div()
                        .text_sm()
                        .child(format!("{target}: {}", self.ping_summary())),
                )
            })
            .when(!self.ping.lines.is_empty(), |d| {
                d.child(
                    div()
                        .id("ping-lines")
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .v_flex()
                        .text_sm()
                        .font_family(mono)
                        .children(self.ping.lines.iter().rev().map(|l| div().child(l.clone()))),
                )
            })
            .into_any_element()
    }

    fn render_dns(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let mono = theme.mono_font_family.clone();
        let lines = self.dns_lines();
        let empty = self.dns.result.is_some() && lines.is_empty();
        div()
            .v_flex()
            .gap_3()
            .child(labeled(
                t!("tools.dns.label").to_string(),
                Input::new(&self.dns_query).aria_label(t!("tools.dns.label").to_string()),
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(t!("tools.dns.hint").to_string()),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        Button::new("dns-start")
                            .primary()
                            .icon(IconName::Search)
                            .label(t!("tools.dns.start").to_string())
                            .loading(self.dns.job.is_some())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.start_dns(window, cx)
                            })),
                    )
                    .child(
                        Button::new("dns-copy")
                            .ghost()
                            .icon(IconName::Copy)
                            .label(t!("tools.copy").to_string())
                            .disabled(lines.is_empty())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let text: String = this
                                    .dns_lines()
                                    .into_iter()
                                    .map(|(k, v)| format!("{k}\t{v}\n"))
                                    .collect();
                                cx.write_to_clipboard(ClipboardItem::new_string(text))
                            })),
                    ),
            )
            .when_some(self.dns.error.clone(), |d, e| {
                d.child(div().text_sm().text_color(danger).child(e))
            })
            .when(empty, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(t!("tools.dns.none").to_string()),
                )
            })
            // One list with the port check's row height.
            .when(!lines.is_empty(), |d| {
                d.child(
                    div()
                        .v_flex()
                        .children(lines.into_iter().map(|(kind, value)| {
                            div()
                                .min_h(px(22.))
                                .h_flex()
                                .gap_4()
                                .text_sm()
                                .font_family(mono.clone())
                                .child(div().flex_none().w(px(56.)).text_color(muted).child(kind))
                                .child(div().min_w_0().child(value))
                        })),
                )
            })
            .into_any_element()
    }

    fn render_password(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let mono = theme.mono_font_family.clone();
        let o = self.pass_opts;
        let bits = o.entropy_bits();
        let class = |id: &'static str, key: &str, on: bool, set: fn(&mut Options, bool)| {
            Checkbox::new(id)
                .checked(on)
                .label(t!(key).to_string())
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    set(&mut this.pass_opts, *checked);
                    this.generate(cx);
                }))
        };
        div()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .id("password-value")
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .text_lg()
                    .font_family(mono)
                    .min_h(px(48.))
                    .overflow_x_scroll()
                    .whitespace_nowrap()
                    .child(match &self.password {
                        Some(p) => div().child(SharedString::from(p.to_string())),
                        None => div()
                            .text_sm()
                            .text_color(danger)
                            .child(t!("tools.password.no_class").to_string()),
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(t!("tools.password.entropy", bits = format!("{bits:.0}")).to_string()),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        Button::new("password-generate")
                            .primary()
                            .icon(IconName::Redo)
                            .label(t!("tools.password.generate").to_string())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.generate(cx))),
                    )
                    .child(
                        Button::new("password-copy")
                            .ghost()
                            .icon(IconName::Copy)
                            .label(t!("tools.copy").to_string())
                            .disabled(self.password.is_none())
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.copy_password(cx)),
                            ),
                    ),
            )
            .child(class(
                "pw-passphrase",
                "tools.password.passphrase",
                o.passphrase,
                |o, v| o.passphrase = v,
            ))
            .child(if o.passphrase {
                labeled(
                    t!("tools.password.words").to_string(),
                    div().w(px(140.)).child(
                        NumberInput::new(&self.pass_words)
                            .small()
                            .accessibility_label(t!("tools.password.words").to_string()),
                    ),
                )
                .into_any_element()
            } else {
                labeled(
                    t!("tools.password.length").to_string(),
                    div().w(px(140.)).child(
                        NumberInput::new(&self.pass_len)
                            .small()
                            .accessibility_label(t!("tools.password.length").to_string()),
                    ),
                )
                .into_any_element()
            })
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .when(!o.passphrase, |d| {
                        d.child(class(
                            "pw-lower",
                            "tools.password.lower",
                            o.lower,
                            |o, v| o.lower = v,
                        ))
                    })
                    .child(class(
                        "pw-upper",
                        if o.passphrase {
                            "tools.password.capitalize"
                        } else {
                            "tools.password.upper"
                        },
                        o.upper,
                        |o, v| o.upper = v,
                    ))
                    .child(class(
                        "pw-digits",
                        if o.passphrase {
                            "tools.password.add_digit"
                        } else {
                            "tools.password.digits"
                        },
                        o.digits,
                        |o, v| o.digits = v,
                    ))
                    .when(!o.passphrase, |d| {
                        d.child(class(
                            "pw-symbols",
                            "tools.password.symbols",
                            o.symbols,
                            |o, v| o.symbols = v,
                        ))
                        .child(class(
                            "pw-similar",
                            "tools.password.exclude_similar",
                            o.exclude_similar,
                            |o, v| o.exclude_similar = v,
                        ))
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(t!("tools.password.clipboard_hint").to_string()),
            )
            .into_any_element()
    }
}

impl Render for ToolsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surf = style::surfaces(cx);
        let body = match self.page {
            ToolPage::Ports => self.render_ports(cx),
            ToolPage::Ping => self.render_ping(cx),
            ToolPage::Dns => self.render_dns(cx),
            ToolPage::Password => self.render_password(cx),
        };
        div()
            .relative()
            .size_full()
            .child(super::menu::area())
            .child(
                div()
                    .id("tools-content")
                    .size_full()
                    .overflow_y_scroll()
                    .px_8()
                    .pt_6()
                    .pb_10()
                    .child(
                        div()
                            .v_flex()
                            .w_full()
                            .max_w(px(900.))
                            .mx_auto()
                            .child(
                                div()
                                    .pb_3()
                                    .child(style::page_title(t!("tools.title").to_string())),
                            )
                            .child(self.render_nav(cx))
                            .child(
                                div()
                                    .v_flex()
                                    .p_4()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(surf.card_border)
                                    .bg(surf.card)
                                    .child(body),
                            ),
                    ),
            )
    }
}

/// Label above a control.
fn labeled(label: String, control: impl IntoElement) -> impl IntoElement {
    div()
        .v_flex()
        .gap_1()
        .child(div().text_sm().child(label))
        .child(control)
}

fn state_label(s: PortState) -> String {
    t!(match s {
        PortState::Open => "tools.ports.open",
        PortState::Closed => "tools.ports.closed",
        PortState::Filtered => "tools.ports.filtered",
    })
    .to_string()
}

fn state_colors(cx: &App) -> impl Fn(PortState) -> gpui::Hsla + Clone + 'static {
    let t = cx.theme();
    let (ok, muted, warn) = (t.success, t.muted_foreground, t.warning);
    move |s| match s {
        PortState::Open => ok,
        PortState::Closed => muted,
        PortState::Filtered => warn,
    }
}

fn parse_error_text(r: Result<Vec<u16>, PortError>) -> Result<Vec<u16>, String> {
    r.map_err(|e| match e {
        PortError::Empty => t!("tools.ports.error_empty").to_string(),
        PortError::Invalid(p) => t!("tools.ports.error_invalid", part = p).to_string(),
        PortError::Reversed(p) => t!("tools.ports.error_reversed", part = p).to_string(),
    })
}

fn fmt_ms(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    let places = if ms < 10.0 { 1 } else { 0 };
    format!("{} ms", crate::i18n::decimal(ms, places))
}

/// First address of `host`; with `v4_first` an IPv4 address if there is one
/// (ICMP only does IPv4).
async fn first_addr(host: &str, v4_first: bool) -> Result<IpAddr, String> {
    let addrs = resolve(host)
        .await
        .map_err(|_| t!("tools.error.resolve", host = host).to_string())?;
    let pick = if v4_first {
        addrs.iter().find(|a| a.is_ipv4()).or(addrs.first())
    } else {
        addrs.first()
    };
    pick.map(|a| a.ip())
        .ok_or_else(|| t!("tools.error.resolve", host = host).to_string())
}

/// Copies a secret and, after `clear_secs` (0 = never), clears the
/// clipboard if it still holds that secret. The timer outlives the view, so
/// closing the tab does not keep the secret in the clipboard.
pub fn copy_secret(secret: &str, clear_secs: u32, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(secret.to_string()));
    if clear_secs == 0 {
        return;
    }
    let secret = Zeroizing::new(secret.to_string());
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_secs(clear_secs as u64))
            .await;
        cx.update(|cx| {
            let still = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .is_some_and(|t| Zeroizing::new(t).as_str() == secret.as_str());
            if still {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
            }
        });
    })
    .detach();
}
