//! Server values for the built-in widgets: one shell snippet per poll reads
//! the parts of /proc and `df` that are due, [`parse`] turns its output
//! into a [`Sample`], and [`Tracker`] merges the samples into what the
//! widgets show ([`Stats`]), with rates where values are counters.
//!
//! The snippet is put together from constant pieces only: nothing from the
//! server or the user is ever put into it.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use super::config::WidgetKind;

/// Start of a section marker line in the snippet's output.
const MARK: &str = "@@rift:";

/// Shell piece that reads `kind`'s values. POSIX only, no single quotes.
/// `df` gets `timeout` where there is one, so a hung network mount cannot
/// stall the poll.
fn piece(kind: WidgetKind) -> &'static str {
    match kind {
        WidgetKind::Cpu => "echo @@rift:stat; read -r l < /proc/stat; echo \"$l\"; ",
        WidgetKind::Memory => "echo @@rift:meminfo; cat /proc/meminfo; ",
        WidgetKind::Load => "echo @@rift:loadavg; cat /proc/loadavg; ",
        WidgetKind::Network => "echo @@rift:netdev; cat /proc/net/dev; ",
        WidgetKind::Uptime => "echo @@rift:uptime; cat /proc/uptime; ",
        WidgetKind::Os => {
            "echo @@rift:osrelease; cat /etc/os-release 2>/dev/null || cat /usr/lib/os-release 2>/dev/null; \
             echo @@rift:kernel; uname -r; "
        }
        WidgetKind::Disks => {
            "echo @@rift:mounts; cat /proc/mounts; \
             echo @@rift:df; timeout 5 df -P 2>/dev/null || \
             case $? in 124|143) ;; *) df -P 2>/dev/null ;; esac; "
        }
    }
}

/// One command that reads the values of `kinds`. Runs under `sh` whatever
/// the login shell is (fish, csh).
pub fn snippet(kinds: &[WidgetKind]) -> String {
    let mut s = String::from(
        "sh -c 'export LC_ALL=C; \
         if [ ! -r /proc/stat ]; then echo @@rift:unsupported; exit 0; fi; ",
    );
    for k in WidgetKind::ALL.into_iter().filter(|k| kinds.contains(k)) {
        s.push_str(piece(k));
    }
    s.push_str("echo @@rift:end' 2>/dev/null");
    s
}

/// File systems that are not disks (memory, overlays, images, kernel views).
const SKIP_FS: &[&str] = &[
    "tmpfs",
    "devtmpfs",
    "ramfs",
    "overlay",
    "overlayfs",
    "squashfs",
    "proc",
    "sysfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "securityfs",
    "pstore",
    "efivarfs",
    "bpf",
    "debugfs",
    "tracefs",
    "configfs",
    "fusectl",
    "mqueue",
    "hugetlbfs",
    "autofs",
    "binfmt_misc",
    "nsfs",
    "rpc_pipefs",
    "fuse.lxcfs",
    "fuse.snapfuse",
    "shm",
    "none",
    "udev",
];

/// Cumulative CPU jiffies from the `cpu` line of /proc/stat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTimes {
    pub total: u64,
    /// idle + iowait
    pub idle: u64,
}

/// Memory in KiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl Memory {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

/// One mounted file system, sizes in KiB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub mount: String,
    pub total: u64,
    pub used: u64,
}

/// Byte counters of one network interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetCounters {
    pub name: String,
    pub rx: u64,
    pub tx: u64,
}

/// Raw values of one poll.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sample {
    pub cpu: Option<CpuTimes>,
    pub mem: Option<Memory>,
    pub load: Option<[f32; 3]>,
    pub net: Vec<NetCounters>,
    pub uptime_secs: Option<u64>,
    /// PRETTY_NAME (or NAME VERSION) from os-release.
    pub os: Option<String>,
    pub kernel: Option<String>,
    pub disks: Vec<Disk>,
}

/// What a poll's output says.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    Sample(Sample),
    /// No /proc: not Linux (BSD, macOS, Windows OpenSSH).
    Unsupported,
}

/// Parses the snippet's output. `None` if it does not look like the
/// snippet's output at all (shell refused, rc file noise only).
pub fn parse(out: &str) -> Option<Parsed> {
    let sections = sections(out);
    if sections.contains_key("unsupported") {
        return Some(Parsed::Unsupported);
    }
    // The end marker shows the snippet ran through.
    sections.get("end")?;
    let get = |k: &str| sections.get(k).map(String::as_str).unwrap_or("");
    let mounts = mount_types(get("mounts"));
    Some(Parsed::Sample(Sample {
        cpu: parse_cpu(get("stat")),
        mem: parse_meminfo(get("meminfo")),
        load: parse_loadavg(get("loadavg")),
        net: parse_netdev(get("netdev")),
        uptime_secs: get("uptime")
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .map(|s| s as u64),
        os: parse_os_release(get("osrelease")),
        kernel: get("kernel")
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_string),
        disks: parse_df(get("df"), &mounts),
    }))
}

/// Section name -> its lines (joined), split at the marker lines.
fn sections(out: &str) -> HashMap<&str, String> {
    let mut map: HashMap<&str, String> = HashMap::new();
    let mut current: Option<&str> = None;
    for line in out.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(name) = line.trim().strip_prefix(MARK) {
            current = Some(name);
            map.entry(name).or_default();
        } else if let Some(name) = current {
            let text = map.entry(name).or_default();
            text.push_str(line);
            text.push('\n');
        }
    }
    map
}

fn parse_cpu(text: &str) -> Option<CpuTimes> {
    let line = text.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map_while(|x| x.parse().ok())
        .collect();
    if v.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal; guest time is
    // already part of user.
    let total = v.iter().take(8).sum();
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some(CpuTimes { total, idle })
}

fn parse_meminfo(text: &str) -> Option<Memory> {
    let mut m: HashMap<&str, u64> = HashMap::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        if let Some(n) = v.split_whitespace().next().and_then(|n| n.parse().ok()) {
            m.insert(k.trim(), n);
        }
    }
    let total = *m.get("MemTotal")?;
    // Kernels before 3.14 have no MemAvailable.
    let available = m.get("MemAvailable").copied().unwrap_or_else(|| {
        ["MemFree", "Buffers", "Cached"]
            .iter()
            .filter_map(|k| m.get(k))
            .sum()
    });
    Some(Memory {
        total,
        available: available.min(total),
        swap_total: m.get("SwapTotal").copied().unwrap_or(0),
        swap_free: m.get("SwapFree").copied().unwrap_or(0),
    })
}

fn parse_loadavg(text: &str) -> Option<[f32; 3]> {
    let v: Vec<f32> = text
        .split_whitespace()
        .take(3)
        .filter_map(|x| x.parse().ok())
        .collect();
    (v.len() == 3).then(|| [v[0], v[1], v[2]])
}

fn parse_netdev(text: &str) -> Vec<NetCounters> {
    text.lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once(':')?;
            let v: Vec<u64> = rest
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            Some(NetCounters {
                name: name.trim().to_string(),
                rx: *v.first()?,
                tx: *v.get(8)?,
            })
        })
        .collect()
}

fn parse_os_release(text: &str) -> Option<String> {
    let mut m: HashMap<&str, String> = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let v = v.trim().trim_matches('"').trim_matches('\'');
            m.insert(k.trim(), v.to_string());
        }
    }
    if let Some(p) = m.get("PRETTY_NAME").filter(|p| !p.is_empty()) {
        return Some(p.clone());
    }
    let name = m.get("NAME")?;
    Some(match m.get("VERSION").or(m.get("VERSION_ID")) {
        Some(v) => format!("{name} {v}"),
        None => name.clone(),
    })
}

/// Mount point -> file system type from /proc/mounts (later lines win,
/// like stacked mounts). Spaces are escaped as `\040` there.
fn mount_types(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let _dev = f.next()?;
            let mount = f.next()?.replace("\\040", " ");
            Some((mount, f.next()?.to_string()))
        })
        .collect()
}

/// `df -P` (GNU or BusyBox). Sizes come in the header's block unit.
fn parse_df(text: &str, types: &HashMap<String, String>) -> Vec<Disk> {
    let mut lines = text.lines();
    let Some(header) = lines.by_ref().find(|l| l.starts_with("Filesystem")) else {
        return Vec::new();
    };
    let unit = header
        .split_whitespace()
        .nth(1)
        .and_then(|h| h.split('-').next())
        .and_then(|n| match n {
            "1K" | "1k" => Some(1024),
            n => n.parse::<u64>().ok(),
        })
        .unwrap_or(1024);
    let mut disks: Vec<Disk> = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 6 || f[0] == "Filesystem" {
            continue;
        }
        let (Ok(blocks), Ok(used)) = (f[1].parse::<u64>(), f[2].parse::<u64>()) else {
            continue;
        };
        // The mount point may contain spaces.
        let mount = f[5..].join(" ");
        let fs_type = types.get(&mount).map(String::as_str).unwrap_or("");
        if blocks == 0
            || SKIP_FS.contains(&fs_type)
            || SKIP_FS.contains(&f[0])
            || mount.starts_with("/proc")
            || mount.starts_with("/sys")
            || mount.starts_with("/snap/")
            || disks.iter().any(|d| d.mount == mount)
        {
            continue;
        }
        disks.push(Disk {
            mount,
            total: blocks * unit / 1024,
            used: used * unit / 1024,
        });
    }
    disks
}

/// Rate of one interface in bytes per second (`None` on the first poll).
#[derive(Debug, Clone, PartialEq)]
pub struct NetRate {
    pub name: String,
    pub rate: Option<(f64, f64)>,
}

/// What the widgets show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    /// Busy share 0 to 100 since the last poll.
    pub cpu: Option<f32>,
    /// Earlier `cpu` values, oldest first, up to [`HISTORY`].
    pub cpu_history: Vec<f32>,
    pub mem: Option<Memory>,
    pub load: Option<[f32; 3]>,
    pub disks: Vec<Disk>,
    pub net: Vec<NetRate>,
    pub uptime_secs: Option<u64>,
    pub os: Option<String>,
    pub kernel: Option<String>,
}

/// Points in the CPU sparkline.
pub const HISTORY: usize = 30;

/// Merges samples that each carry only some kinds' values, and turns
/// counters into rates between two reads of the same kind.
#[derive(Default)]
pub struct Tracker {
    stats: Stats,
    last_cpu: Option<CpuTimes>,
    last_net: Option<(Instant, Vec<NetCounters>)>,
    history: VecDeque<f32>,
}

impl Tracker {
    /// Takes a sample that read `fetched`; values of other kinds stay.
    pub fn push(&mut self, sample: Sample, fetched: &[WidgetKind], at: Instant) -> Stats {
        for kind in fetched {
            let s = &mut self.stats;
            match kind {
                WidgetKind::Cpu => self.push_cpu(sample.cpu),
                WidgetKind::Memory => s.mem = sample.mem,
                WidgetKind::Load => s.load = sample.load,
                WidgetKind::Disks => s.disks.clone_from(&sample.disks),
                WidgetKind::Uptime => s.uptime_secs = sample.uptime_secs,
                WidgetKind::Os => {
                    s.os.clone_from(&sample.os);
                    s.kernel.clone_from(&sample.kernel);
                }
                WidgetKind::Network => {
                    s.net = net_rates(&sample.net, self.last_net.as_ref(), at);
                    self.last_net = Some((at, sample.net.clone()));
                }
            }
        }
        self.stats.clone()
    }

    /// Turns the CPU counters into the busy share since the last read and adds
    /// it to the sparkline. The shown share stays as it is when there is
    /// nothing to compare with, or when the counters went back or stood still.
    fn push_cpu(&mut self, read: Option<CpuTimes>) {
        let Some(b) = read else { return };
        let Some(a) = self.last_cpu.replace(b) else {
            return;
        };
        if b.total <= a.total || b.idle < a.idle {
            return;
        }
        let busy = (b.total - a.total).saturating_sub(b.idle - a.idle);
        let share = (busy as f64 * 100.0 / (b.total - a.total) as f64) as f32;
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(share);
        self.stats.cpu = Some(share);
        self.stats.cpu_history = self.history.iter().copied().collect();
    }
}

/// Rates of the interfaces worth showing, from the counters `now` read at `at`
/// and the read before. Left out are the loopback, the `veth` ends of container
/// networks and interfaces that never carried a byte.
fn net_rates(
    now: &[NetCounters],
    before: Option<&(Instant, Vec<NetCounters>)>,
    at: Instant,
) -> Vec<NetRate> {
    let secs = before
        .map(|(t, _)| at.saturating_duration_since(*t).as_secs_f64())
        .filter(|s| *s > 0.0);
    now.iter()
        .filter(|n| n.name != "lo" && !n.name.starts_with("veth") && n.rx + n.tx > 0)
        .map(|n| {
            let old = before.and_then(|(_, list)| list.iter().find(|o| o.name == n.name));
            let rate = match (old, secs) {
                // A counter that went back (reset, wrap) has no rate.
                (Some(o), Some(s)) if n.rx >= o.rx && n.tx >= o.tx => {
                    Some(((n.rx - o.rx) as f64 / s, (n.tx - o.tx) as f64 / s))
                }
                _ => None,
            };
            NetRate {
                name: n.name.clone(),
                rate,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const DEBIAN: &str = include_str!("../../testdata/widgets/debian.txt");
    const BUSYBOX: &str = include_str!("../../testdata/widgets/busybox.txt");

    fn sample(text: &str) -> Sample {
        match parse(text) {
            Some(Parsed::Sample(s)) => s,
            other => panic!("not a sample: {other:?}"),
        }
    }

    #[test]
    fn snippet_has_no_inner_single_quotes() {
        let all = snippet(&WidgetKind::ALL);
        let inner = all
            .strip_prefix("sh -c '")
            .and_then(|s| s.strip_suffix("' 2>/dev/null"))
            .unwrap();
        assert!(!inner.contains('\''));
        for section in [
            "stat",
            "meminfo",
            "loadavg",
            "netdev",
            "uptime",
            "osrelease",
            "kernel",
            "mounts",
            "df",
        ] {
            assert!(inner.contains(&format!("{MARK}{section};")), "{section}");
        }
    }

    #[test]
    fn snippet_reads_only_what_is_due() {
        let s = snippet(&[WidgetKind::Network, WidgetKind::Cpu]);
        assert!(s.contains("@@rift:stat;") && s.contains("@@rift:netdev;"));
        assert!(!s.contains("df -P") && !s.contains("meminfo"));
        // The /proc check and the end marker are always there.
        assert!(s.contains("@@rift:unsupported") && s.contains("@@rift:end"));
        assert!(snippet(&[]).contains("@@rift:end"));
    }

    /// A `df` that hangs on a dead network mount must not be started a second
    /// time without the limit. 124 is the exit code of GNU `timeout`, 143 that
    /// of BusyBox versions that pass on the SIGTERM.
    #[test]
    fn hung_df_is_not_run_again() {
        let s = snippet(&[WidgetKind::Disks]);
        let (limited, fallback) = s.split_once("timeout 5 df -P").unwrap();
        assert!(!limited.contains("df -P"));
        let (guard, _) = fallback.split_once("df -P").unwrap();
        assert!(guard.contains("case $? in 124|143) ;; *)"), "{s}");
    }

    #[test]
    fn partial_samples_merge() {
        let mut t = Tracker::default();
        let t0 = Instant::now();
        let full = sample(DEBIAN);
        let first = t.push(full.clone(), &WidgetKind::ALL, t0);
        assert!(first.mem.is_some() && !first.disks.is_empty());
        // A CPU-only read keeps memory and disks from before.
        let cpu_only = Sample {
            cpu: full.cpu,
            ..Sample::default()
        };
        let second = t.push(cpu_only, &[WidgetKind::Cpu], t0 + Duration::from_secs(1));
        assert_eq!(second.mem, first.mem);
        assert_eq!(second.disks, first.disks);
        assert_eq!(second.os, first.os);
        // A fetched kind with no value clears it.
        let third = t.push(Sample::default(), &[WidgetKind::Memory], t0);
        assert_eq!(third.mem, None);
    }

    #[test]
    fn debian_sample() {
        let s = sample(DEBIAN);
        assert_eq!(
            s.cpu,
            Some(CpuTimes {
                total: 10132153 + 290696 + 3084719 + 46828483 + 16271 + 25195,
                idle: 46828483 + 16271,
            })
        );
        let m = s.mem.unwrap();
        assert_eq!(m.total, 4026120);
        assert_eq!(m.available, 2794452);
        assert_eq!(m.swap_used(), 1048572 - 1046268);
        assert_eq!(s.load, Some([0.42, 0.31, 0.25]));
        assert_eq!(s.uptime_secs, Some(352_861));
        assert_eq!(s.os.as_deref(), Some("Debian GNU/Linux 12 (bookworm)"));
        assert_eq!(s.kernel.as_deref(), Some("6.1.0-18-amd64"));
        let mounts: Vec<&str> = s.disks.iter().map(|d| d.mount.as_str()).collect();
        // tmpfs, overlay and snap squashfs mounts are left out.
        assert_eq!(mounts, ["/", "/boot/efi", "/srv/my data"]);
        assert_eq!(s.disks[0].total, 40_970_464);
        assert_eq!(s.disks[0].used, 12_345_678);
        let names: Vec<&str> = s.net.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["lo", "eth0", "docker0", "veth1a2b"]);
        assert_eq!(s.net[1].rx, 987654321);
        assert_eq!(s.net[1].tx, 123456789);
    }

    #[test]
    fn busybox_sample_without_memavailable() {
        let s = sample(BUSYBOX);
        let m = s.mem.unwrap();
        // MemFree + Buffers + Cached
        assert_eq!(m.available, 100_000 + 10_000 + 50_000);
        assert_eq!(m.swap_total, 0);
        assert_eq!(s.os.as_deref(), Some("Alpine Linux v3.20"));
        let mounts: Vec<&str> = s.disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/data"]);
        assert_eq!(s.disks[1].total, 1_000_000);
        // `eth0:` without a space before the numbers
        assert_eq!(s.net.iter().find(|n| n.name == "eth0").unwrap().rx, 5000);
    }

    #[test]
    fn rc_noise_before_the_markers_is_ignored() {
        let text = format!("Welcome!\nlast login\n{DEBIAN}");
        assert_eq!(sample(&text), sample(DEBIAN));
    }

    #[test]
    fn non_linux_and_garbage() {
        assert_eq!(parse("@@rift:unsupported\n"), Some(Parsed::Unsupported));
        assert_eq!(parse(""), None);
        assert_eq!(parse("sh: not found\n"), None);
    }

    #[test]
    fn os_release_fallback_without_pretty_name() {
        assert_eq!(
            parse_os_release("NAME=\"Foo\"\nVERSION=\"1.2\"\n").as_deref(),
            Some("Foo 1.2")
        );
    }

    #[test]
    fn df_512_byte_blocks() {
        let df = "Filesystem 512-blocks Used Available Capacity Mounted on\n/dev/sda1 2000 1000 1000 50% /\n";
        let d = parse_df(df, &HashMap::new());
        assert_eq!(d[0].total, 1000);
        assert_eq!(d[0].used, 500);
    }

    #[test]
    fn tracker_rates() {
        let mut t = Tracker::default();
        let t0 = Instant::now();
        let mut a = sample(DEBIAN);
        let first = t.push(a.clone(), &WidgetKind::ALL, t0);
        assert_eq!(first.cpu, None);
        assert!(first.net.iter().all(|n| n.rate.is_none()));
        // lo is left out
        assert!(first.net.iter().all(|n| n.name != "lo"));

        let cpu = a.cpu.unwrap();
        a.cpu = Some(CpuTimes {
            total: cpu.total + 200,
            idle: cpu.idle + 150,
        });
        let eth = a.net.iter_mut().find(|n| n.name == "eth0").unwrap();
        eth.rx += 2000;
        eth.tx += 500;
        let second = t.push(a.clone(), &WidgetKind::ALL, t0 + Duration::from_secs(2));
        assert_eq!(second.cpu, Some(25.0));
        assert_eq!(second.cpu_history, [25.0]);
        let eth = second.net.iter().find(|n| n.name == "eth0").unwrap();
        assert_eq!(eth.rate, Some((1000.0, 250.0)));

        // A counter reset gives no rate instead of a huge one.
        let eth = a.net.iter_mut().find(|n| n.name == "eth0").unwrap();
        eth.rx = 0;
        let third = t.push(a, &WidgetKind::ALL, t0 + Duration::from_secs(4));
        // The CPU share stays.
        assert_eq!(third.cpu, Some(25.0));
        let eth = third.net.iter().find(|n| n.name == "eth0").unwrap();
        assert_eq!(eth.rate, None);
        // No CPU change: no new history point.
        assert_eq!(third.cpu_history.len(), 1);
    }

    #[test]
    fn history_is_capped() {
        let mut t = Tracker::default();
        let t0 = Instant::now();
        for i in 0..(HISTORY as u64 + 5) {
            let s = Sample {
                cpu: Some(CpuTimes {
                    total: i * 100,
                    idle: i * 50,
                }),
                ..Sample::default()
            };
            t.push(s, &WidgetKind::ALL, t0 + Duration::from_secs(i));
        }
        let last = t.push(
            Sample {
                cpu: Some(CpuTimes {
                    total: 10_000,
                    idle: 5_000,
                }),
                ..Sample::default()
            },
            &WidgetKind::ALL,
            t0 + Duration::from_secs(100),
        );
        assert_eq!(last.cpu_history.len(), HISTORY);
    }
}
