//! Demo SSH server for the README screenshots (`cargo run --example demo_server`).
//! Listens on 127.0.0.2..=127.0.0.5 port 22, any user, password `test` or any key.
//! The prompt host name depends on the loopback address dialed. The shell
//! sends shell integration marks (OSC 133) and the SFTP subsystem serves a
//! small fake web root, so the file panel has something to show.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use russh::keys::decode_secret_key;
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId, Pty};

const HOST_KEY: &str = include_str!("../testdata/keys/ed25519_plain");
const WIDGETS: &str = include_str!("../testdata/widgets/debian.txt");

struct Demo {
    host: &'static str,
    channels: HashMap<ChannelId, Channel<Msg>>,
    /// SFTP channels: their data belongs to the SFTP server, not the shell.
    sftp: Vec<ChannelId>,
    user: String,
    line: Vec<u8>,
    alt: bool,
    size: (u32, u32),
}

/// The prompt between the OSC 133 `A` (prompt start) and `B` (input start)
/// marks.
fn prompt(user: &str, host: &str) -> String {
    format!("\x1b]133;A\x07\x1b[1;32m{user}@{host}\x1b[0m:\x1b[1;34m~\x1b[0m$ \x1b]133;B\x07")
}

/// OSC 133 `D`: the command finished with `code`.
fn done(code: i32) -> String {
    format!("\x1b]133;D;{code}\x07")
}

fn bar(width: usize, frac: f32, segs: &[(&str, f32)]) -> String {
    let inner = width;
    let mut s = String::new();
    let mut used = 0usize;
    for (color, f) in segs {
        let n = ((inner as f32) * f * frac) as usize;
        s += &format!("\x1b[{color}m{}", "|".repeat(n));
        used += n;
    }
    s += "\x1b[0m";
    s += &" ".repeat(inner.saturating_sub(used));
    s
}

fn htop(size: (u32, u32)) -> String {
    let cols = size.0.max(60) as usize;
    let rows = size.1.max(20) as usize;
    let half = cols / 2 - 2;
    let bw = half - 12;
    // Autowrap off while drawing, so long rows are cut at the pane edge.
    let mut o = String::from("\x1b[?1049h\x1b[?7l\x1b[H\x1b[2J");
    let cpus = [0.42f32, 0.18, 0.77, 0.31, 0.12, 0.55, 0.23, 0.66];
    for (i, c) in cpus.iter().enumerate() {
        let col = if i % 2 == 0 { 1 } else { half + 3 };
        let row = i / 2 + 1;
        o += &format!(
            "\x1b[{row};{col}H\x1b[36m{:>3}\x1b[0m\x1b[1m[\x1b[0m{}\x1b[2m{:>5.1}%\x1b[0m\x1b[1m]\x1b[0m",
            i,
            bar(bw, *c, &[("32", 0.7), ("31", 0.3)]),
            c * 100.0
        );
    }
    o += &format!(
        "\x1b[5;1H\x1b[36mMem\x1b[0m\x1b[1m[\x1b[0m{}\x1b[2m3.1G/7.6G\x1b[0m\x1b[1m]\x1b[0m",
        bar(bw - 4, 0.41, &[("32", 0.6), ("34", 0.15), ("33", 0.25)])
    );
    o += &format!(
        "\x1b[6;1H\x1b[36mSwp\x1b[0m\x1b[1m[\x1b[0m{}\x1b[2m 12M/2.0G\x1b[0m\x1b[1m]\x1b[0m",
        bar(bw - 4, 0.02, &[("31", 1.0)])
    );
    o += &format!(
        "\x1b[5;{}H\x1b[36mTasks:\x1b[0m \x1b[1m87\x1b[0m, \x1b[32m214\x1b[0m thr; \x1b[32m2\x1b[0m running",
        half + 3
    );
    o += &format!(
        "\x1b[6;{}H\x1b[36mLoad average:\x1b[0m \x1b[1m0.84 \x1b[0m0.71 \x1b[2m0.65\x1b[0m",
        half + 3
    );
    o += &format!(
        "\x1b[7;{}H\x1b[36mUptime:\x1b[0m \x1b[1m41 days, 03:12:57\x1b[0m",
        half + 3
    );
    let header = "    PID USER       PRI  NI  VIRT   RES   SHR S  CPU% MEM%   TIME+  Command";
    o += &format!("\x1b[9;1H\x1b[30;42m{header:<cols$}\x1b[0m");
    let procs = [
        (
            "  1872",
            "www-data",
            "S",
            " 38.2",
            " 4.1",
            "12:41.07",
            "nginx: worker process",
        ),
        (
            "  2290",
            "postgres",
            "S",
            " 21.7",
            "11.8",
            "53:02.88",
            "postgres: app app 10.0.2.15(51234) idle",
        ),
        (
            "   911",
            "root    ",
            "S",
            "  6.3",
            " 1.2",
            " 3:10.44",
            "/usr/bin/containerd",
        ),
        (
            "  3104",
            "app     ",
            "R",
            "  5.9",
            " 6.6",
            " 8:27.19",
            "node /srv/app/server.js",
        ),
        (
            "  1871",
            "www-data",
            "S",
            "  3.1",
            " 4.0",
            "11:58.30",
            "nginx: worker process",
        ),
        (
            "   640",
            "root    ",
            "S",
            "  1.0",
            " 0.4",
            " 0:44.12",
            "/lib/systemd/systemd-journald",
        ),
        (
            "  2288",
            "postgres",
            "S",
            "  0.7",
            " 2.3",
            " 1:20.05",
            "postgres: walwriter",
        ),
        (
            "  4410", "admin   ", "R", "  0.6", " 0.1", " 0:00.31", "htop",
        ),
        (
            "   702",
            "root    ",
            "S",
            "  0.3",
            " 0.2",
            " 0:12.77",
            "sshd: /usr/sbin/sshd -D",
        ),
        (
            "     1",
            "root    ",
            "S",
            "  0.0",
            " 0.3",
            " 0:09.84",
            "/sbin/init",
        ),
        (
            "  1203",
            "redis   ",
            "S",
            "  0.0",
            " 0.9",
            " 2:15.61",
            "redis-server 127.0.0.1:6379",
        ),
        (
            "   803",
            "root    ",
            "S",
            "  0.0",
            " 0.1",
            " 0:01.02",
            "/usr/sbin/cron -f",
        ),
    ];
    for (i, p) in procs.iter().enumerate() {
        let r = 10 + i;
        if r >= rows {
            break;
        }
        let sel = if i == 0 { "\x1b[30;46m" } else { "" };
        let state = if p.2 == "R" { "\x1b[32mR\x1b[0m" } else { "S" };
        let line = format!(
            "{} {} 20   0  {}  {}  {} {}  {} {}  {}  {}",
            p.0,
            p.1,
            " 812M",
            " 96M",
            " 14M",
            if sel.is_empty() {
                state.to_string()
            } else {
                p.2.to_string()
            },
            p.3,
            p.4,
            p.5,
            p.6
        );
        if sel.is_empty() {
            o += &format!("\x1b[{r};1H{line}");
        } else {
            o += &format!("\x1b[{r};1H{sel}{:<w$}\x1b[0m", line, w = cols);
        }
    }
    let keys = [
        ("F1", "Help"),
        ("F2", "Setup"),
        ("F3", "Search"),
        ("F4", "Filter"),
        ("F5", "Tree"),
        ("F6", "SortBy"),
        ("F9", "Kill"),
        ("F10", "Quit"),
    ];
    o += &format!("\x1b[{rows};1H");
    let mut used = 0;
    for (k, v) in keys {
        o += &format!("\x1b[0m{k}\x1b[30;46m{v:<6}");
        used += k.len() + 6;
    }
    o += &format!("{}\x1b[0m", " ".repeat(cols.saturating_sub(used)));
    o
}

/// Output and exit code of a demo command.
fn run(cmd: &str, user: &str, host: &str) -> (String, i32) {
    let out: String = match cmd {
        "" => String::new(),
        "ls -la" | "ll" => "total 48\r\n\
drwxr-x--- 6 admin admin 4096 Dec 11 09:14 \x1b[1;34m.\x1b[0m\r\n\
drwxr-xr-x 4 root  root  4096 Oct  2 17:40 \x1b[1;34m..\x1b[0m\r\n\
-rw------- 1 admin admin 2210 Dec 12 08:02 .bash_history\r\n\
-rw-r--r-- 1 admin admin 3771 Oct  2 17:40 .bashrc\r\n\
drwx------ 2 admin admin 4096 Oct  2 17:41 \x1b[1;34m.ssh\x1b[0m\r\n\
-rwxr-xr-x 1 admin admin  812 Nov 28 14:22 \x1b[1;32mbackup.sh\x1b[0m\r\n\
drwxr-xr-x 3 admin admin 4096 Dec  1 10:05 \x1b[1;34mdeploy\x1b[0m\r\n\
-rw-r--r-- 1 admin admin  97K Dec 11 23:59 \x1b[1;31mlogs-2026-12-11.tar.gz\x1b[0m\r\n\
lrwxrwxrwx 1 admin admin   15 Nov 03 12:00 \x1b[1;36mcurrent\x1b[0m -> \x1b[1;34mdeploy/v2.14.0\x1b[0m\r\n".into(),
        "uptime" => " 09:41:07 up 41 days,  3:12,  1 user,  load average: 0.84, 0.71, 0.65\r\n".into(),
        "df -h" => "Filesystem      Size  Used Avail Use% Mounted on\r\n\
/dev/sda1        78G   31G   44G  42% /\r\n\
/dev/sdb1       492G  301G  166G  65% /var/lib/postgresql\r\n\
tmpfs           3.8G     0  3.8G   0% /dev/shm\r\n".into(),
        "systemctl status nginx" => "\x1b[1;32m●\x1b[0m nginx.service - A high performance web server and a reverse proxy server\r\n\
     Loaded: loaded (/lib/systemd/system/nginx.service; \x1b[1;32menabled\x1b[0m; preset: \x1b[1;32menabled\x1b[0m)\r\n\
     Active: \x1b[1;32mactive (running)\x1b[0m since Fri 2026-10-31 06:28:10 UTC; 1 month 11 days ago\r\n\
       Docs: man:nginx(8)\r\n\
   Main PID: 1870 (nginx)\r\n\
      Tasks: 3 (limit: 9387)\r\n\
     Memory: 18.4M (peak: 22.1M)\r\n\
        CPU: 24min 39.512s\r\n\
     CGroup: /system.slice/nginx.service\r\n\
             ├─1870 \"nginx: master process /usr/sbin/nginx -g daemon on; master_process on;\"\r\n\
             ├─1871 \"nginx: worker process\"\r\n\
             └─1872 \"nginx: worker process\"\r\n".into(),
        "tail -n 6 /var/log/nginx/access.log" => {
            let mut s = String::new();
            for (ip, path, code, ms) in [
                ("203.0.113.24", "/api/v1/orders", "200", "12"),
                ("198.51.100.7", "/api/v1/login", "200", "48"),
                ("203.0.113.24", "/static/app.3f9c.js", "304", "1"),
                ("192.0.2.180", "/api/v1/orders/1182", "404", "4"),
                ("198.51.100.7", "/api/v1/cart", "200", "19"),
                ("192.0.2.33", "/healthz", "200", "0"),
            ] {
                let c = if code == "404" { "33" } else { "32" };
                s += &format!("{ip} - - [12/Dec/2026:09:41:0{ms:.1}] \"GET {path} HTTP/2.0\" \x1b[{c}m{code}\x1b[0m {ms}ms\r\n");
            }
            s
        }
        "fastfetch" => format!(
            "\x1b[1;35m        _,met$$$$$gg.   \x1b[0m  \x1b[1;35m{user}\x1b[0m@\x1b[1;35m{host}\x1b[0m\r\n\
\x1b[1;35m     ,g$$$$$$$$$$$$$$$P. \x1b[0m  ----------------\r\n\
\x1b[1;35m   ,g$$P\"\"       \"\"\"Y$$. \x1b[0m  \x1b[1;35mOS\x1b[0m: Debian GNU/Linux 13 (trixie) x86_64\r\n\
\x1b[1;35m  ,$$P'              `$$$.\x1b[0m  \x1b[1;35mKernel\x1b[0m: 6.12.48-amd64\r\n\
\x1b[1;35m ',$$P       ,ggs.     `$$b:\x1b[0m \x1b[1;35mUptime\x1b[0m: 41 days, 3 hours\r\n\
\x1b[1;35m `d$$'     ,$P\"'   .    $$$\x1b[0m  \x1b[1;35mPackages\x1b[0m: 612 (dpkg)\r\n\
\x1b[1;35m  $$P      d$'     ,    $$P\x1b[0m  \x1b[1;35mShell\x1b[0m: bash 5.2.37\r\n\
\x1b[1;35m  $$:      $$.   -    ,d$$' \x1b[0m  \x1b[1;35mCPU\x1b[0m: AMD EPYC 7763 (8) @ 2.45 GHz\r\n\
\x1b[1;35m  $$;      Y$b._   _,d$P'  \x1b[0m  \x1b[1;35mMemory\x1b[0m: 3.10 GiB / 7.60 GiB (41%)\r\n\
\x1b[1;35m  Y$$.    `.`\"Y$$$$P\"'     \x1b[0m  \x1b[1;35mDisk (/)\x1b[0m: 31 GiB / 78 GiB (42%)\r\n\
\x1b[1;35m  `$$b      \"-.__           \x1b[0m\r\n\
\x1b[1;35m   `Y$$b                   \x1b[0m  \x1b[40m   \x1b[41m   \x1b[42m   \x1b[43m   \x1b[44m   \x1b[45m   \x1b[46m   \x1b[47m   \x1b[0m\r\n\
\x1b[1;35m    `Y$$.                  \x1b[0m  \x1b[100m   \x1b[101m   \x1b[102m   \x1b[103m   \x1b[104m   \x1b[105m   \x1b[106m   \x1b[107m   \x1b[0m\r\n\
\x1b[1;35m      `$$b.                \x1b[0m\r\n\
\x1b[1;35m        `Y$$b.             \x1b[0m\r\n\
\x1b[1;35m           `\"Y$b._        \x1b[0m\r\n"
        ),
        "cat /etc/shadow" => return ("cat: /etc/shadow: Permission denied\r\n".into(), 1),
        "journalctl -u nginx -n 80" => {
            let mut s = String::new();
            for i in 0..80 {
                let (path, code) = match i % 7 {
                    0 => ("/api/v1/orders", 200),
                    1 => ("/api/v1/cart", 200),
                    2 => ("/static/app.3f9c.js", 304),
                    3 => ("/api/v1/login", 200),
                    4 => ("/api/v1/orders/1182", 404),
                    5 => ("/healthz", 200),
                    _ => ("/api/v1/search?q=lamp", 200),
                };
                s += &format!(
                    "Dec 13 09:{:02}:{:02} {host} nginx[1871]: GET {path} {code}\r\n",
                    i / 6,
                    (i * 7) % 60
                );
            }
            s
        }
        "git pull" => "remote: Enumerating objects: 14, done.\r\n\
Unpacking objects: 100% (9/9), 2.31 KiB | 790.00 KiB/s, done.\r\n\
From git.example.com:shop/web\r\n\
   8c41d2e..a37f90b  main       -> origin/main\r\n\
Updating 8c41d2e..a37f90b\r\n\
Fast-forward\r\n\
 app/Http/Controllers/CartController.php | 12 \x1b[32m+++++++\x1b[31m-----\x1b[0m\r\n\
 1 file changed, 7 insertions(+), 5 deletions(-)\r\n".into(),
        other => {
            let name = other.split(' ').next().unwrap_or("");
            return (format!("-bash: {name}: command not found\r\n"), 127);
        }
    };
    (out, 0)
}

impl server::Handler for Demo {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.user = user.to_string();
        Ok(if password == "test" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey_offered(
        &mut self,
        _: &str,
        _: server::PublicKeyOffer<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }

    /// Any key is accepted, so key logins show no prompt in recordings.
    async fn auth_publickey(
        &mut self,
        user: &str,
        _: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.user = user.to_string();
        Ok(Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    /// SFTP: the fake web root in [`sftp`].
    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match (name, self.channels.remove(&channel)) {
            ("sftp", Some(ch)) => {
                self.sftp.push(channel);
                session.channel_success(channel)?;
                tokio::spawn(russh_sftp::server::run(
                    ch.into_stream(),
                    sftp::Fake::default(),
                ));
            }
            _ => session.channel_failure(channel)?,
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.size = (cols, rows);
        session.channel_success(channel)?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.size = (cols, rows);
        if self.alt {
            session.data(channel, htop(self.size).into_bytes())?;
        }
        Ok(())
    }

    /// Server widgets: Rift's /proc snippet gets the sample in
    /// `testdata/widgets` with moving CPU and network counters; any other
    /// command (command widgets) echoes itself.
    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        let cmd = String::from_utf8_lossy(data);
        let out = if cmd.contains("@@rift:stat") {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64
                / 10;
            // Busy share wanders between 5 and 45 %; both counters only grow.
            let phase = t % 2000;
            let wave = if phase < 1000 { phase } else { 2000 - phase };
            let busy = t / 4 + wave / 5;
            WIDGETS
                .replace("10132153 290696", &format!("{} 290696", busy))
                .replace("46828483", &(t - busy).to_string())
                .replace("987654321", &(t * 3000).to_string())
                .replace("123456789", &(t * 400).to_string())
        } else {
            format!("{}\nok\n", cmd.trim())
        };
        session.data(channel, out.into_bytes())?;
        session.exit_status_request(channel, 0)?;
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        let motd = format!(
            "Linux {} 6.12.48-amd64 #1 SMP PREEMPT_DYNAMIC Debian 6.12.48-1 x86_64\r\n\r\nLast login: Fri Dec 11 17:52:03 2026 from 192.0.2.10\r\n{}",
            self.host,
            prompt(&self.user, self.host)
        );
        session.data(channel, motd.into_bytes())?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.sftp.contains(&channel) {
            return Ok(());
        }
        if self.alt {
            if data == b"q" || data == b"\x1b[21~" {
                self.alt = false;
                let s = format!(
                    "\x1b[?7h\x1b[?1049l{}{}",
                    done(0),
                    prompt(&self.user, self.host)
                );
                session.data(channel, s.into_bytes())?;
            }
            return Ok(());
        }
        let mut out = Vec::new();
        for &b in data {
            if b == b'\r' {
                out.extend(b"\r\n");
                let line = String::from_utf8_lossy(&std::mem::take(&mut self.line))
                    .trim()
                    .to_string();
                if !line.is_empty() {
                    out.extend(b"\x1b]133;C\x07");
                }
                if line == "htop" {
                    self.alt = true;
                    out.extend(htop(self.size).into_bytes());
                    continue;
                }
                if line == "clear" {
                    out.extend(b"\x1b[H\x1b[2J");
                    out.extend(done(0).into_bytes());
                } else if !line.is_empty() {
                    let (text, code) = run(&line, &self.user, self.host);
                    out.extend(text.into_bytes());
                    out.extend(done(code).into_bytes());
                }
                out.extend(prompt(&self.user, self.host).into_bytes());
            } else if b == 0x7f || b == 8 {
                if self.line.pop().is_some() {
                    out.extend(b"\x08 \x08");
                }
            } else if b >= 0x20 {
                self.line.push(b);
                out.push(b);
            }
        }
        session.data(channel, out)?;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let key = decode_secret_key(HOST_KEY, None).expect("key");
    let config = Arc::new(server::Config {
        keys: vec![key],
        auth_rejection_time: Duration::from_millis(100),
        ..Default::default()
    });
    let hosts: [(&str, &'static str); 4] = [
        ("127.0.0.2", "web-01"),
        ("127.0.0.3", "db-01"),
        ("127.0.0.4", "build-01"),
        ("127.0.0.5", "nas"),
    ];
    let mut tasks = Vec::new();
    for (ip, host) in hosts {
        let listener = tokio::net::TcpListener::bind((ip, 22)).await?;
        println!("listening on {ip}:22 as {host}");
        let config = config.clone();
        tasks.push(tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let handler = Demo {
                    host,
                    user: String::new(),
                    channels: HashMap::new(),
                    sftp: Vec::new(),
                    line: Vec::new(),
                    alt: false,
                    size: (80, 24),
                };
                let config = config.clone();
                tokio::spawn(async move {
                    if let Ok(s) = server::run_stream(config, stream, handler).await {
                        let _ = s.await;
                    }
                });
            }
        }));
    }
    for t in tasks {
        let _ = t.await;
    }
    Ok(())
}

/// A read-only fake file system for the SFTP subsystem: a PHP shop under
/// `/var/www/shop` (the login folder) plus `/etc/passwd` and `/etc/group`,
/// so the file panel shows owner and group names.
mod sftp {
    use std::collections::HashMap;

    use russh_sftp::protocol::{
        Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode, Version,
    };

    const HOME: &str = "/var/www/shop";
    const PASSWD: &str = "root:x:0:0:root:/root:/bin/bash\n\
www-data:x:33:33:www-data:/var/www:/usr/sbin/nologin\n\
deploy:x:1000:1000:Deploy:/home/deploy:/bin/bash\n";
    const GROUP: &str = "root:x:0:\nwww-data:x:33:deploy\ndeploy:x:1000:\n";

    /// (path, is dir, mode, uid, gid, size, mtime)
    type Entry = (&'static str, bool, u32, u32, u32, u64, u32);
    const TREE: &[Entry] = &[
        ("/", true, 0o755, 0, 0, 4096, 1_760_000_000),
        ("/etc", true, 0o755, 0, 0, 4096, 1_760_000_000),
        (
            "/etc/passwd",
            false,
            0o644,
            0,
            0,
            PASSWD.len() as u64,
            1_760_000_000,
        ),
        (
            "/etc/group",
            false,
            0o644,
            0,
            0,
            GROUP.len() as u64,
            1_760_000_000,
        ),
        ("/var", true, 0o755, 0, 0, 4096, 1_760_000_000),
        ("/var/www", true, 0o755, 0, 0, 4096, 1_760_000_000),
        ("/var/www/shop", true, 0o775, 1000, 33, 4096, 1_765_600_000),
        (
            "/var/www/shop/app",
            true,
            0o755,
            1000,
            33,
            4096,
            1_765_540_000,
        ),
        (
            "/var/www/shop/config",
            true,
            0o755,
            1000,
            33,
            4096,
            1_764_800_000,
        ),
        (
            "/var/www/shop/public",
            true,
            0o755,
            1000,
            33,
            4096,
            1_765_590_000,
        ),
        (
            "/var/www/shop/storage",
            true,
            0o775,
            33,
            33,
            4096,
            1_765_610_000,
        ),
        (
            "/var/www/shop/vendor",
            true,
            0o755,
            1000,
            33,
            4096,
            1_763_900_000,
        ),
        (
            "/var/www/shop/.env",
            false,
            0o640,
            1000,
            33,
            1_184,
            1_765_000_000,
        ),
        (
            "/var/www/shop/artisan",
            false,
            0o755,
            1000,
            33,
            1_686,
            1_758_000_000,
        ),
        (
            "/var/www/shop/composer.json",
            false,
            0o644,
            1000,
            33,
            2_312,
            1_764_700_000,
        ),
        (
            "/var/www/shop/composer.lock",
            false,
            0o644,
            1000,
            33,
            418_204,
            1_764_700_000,
        ),
        (
            "/var/www/shop/deploy.sh",
            false,
            0o750,
            1000,
            1000,
            1_024,
            1_765_300_000,
        ),
        (
            "/var/www/shop/nginx.conf",
            false,
            0o644,
            0,
            0,
            2_871,
            1_762_000_000,
        ),
        (
            "/var/www/shop/README.md",
            false,
            0o644,
            1000,
            33,
            4_406,
            1_761_000_000,
        ),
    ];

    fn attrs(e: &Entry) -> FileAttributes {
        let mut a = FileAttributes::empty();
        let kind = if e.1 { 0o040000 } else { 0o100000 };
        a.permissions = Some(kind | e.2);
        a.uid = Some(e.3);
        a.gid = Some(e.4);
        a.size = Some(e.5);
        // The table's times are from late 2025; moved a year on.
        let t = e.6 + 31_536_000;
        a.mtime = Some(t);
        a.atime = Some(t);
        a
    }

    fn find(path: &str) -> Result<&'static Entry, StatusCode> {
        TREE.iter()
            .find(|e| e.0 == path)
            .ok_or(StatusCode::NoSuchFile)
    }

    /// `path` made absolute against the home folder, `.` and `..` resolved.
    fn norm(path: &str) -> String {
        let full = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("{HOME}/{path}")
        };
        let mut parts: Vec<&str> = Vec::new();
        for p in full.split('/') {
            match p {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                p => parts.push(p),
            }
        }
        format!("/{}", parts.join("/"))
    }

    fn ok(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".into(),
            language_tag: "en-US".into(),
        }
    }

    #[derive(Default)]
    pub struct Fake {
        next: u32,
        dirs: HashMap<String, Vec<File>>,
        files: HashMap<String, &'static str>,
    }

    impl Fake {
        fn handle(&mut self) -> String {
            self.next += 1;
            self.next.to_string()
        }
    }

    fn key(h: &russh_sftp::protocol::SftpHandle) -> String {
        String::from_utf8_lossy(h.as_ref()).into_owned()
    }

    impl russh_sftp::server::Handler for Fake {
        type Error = StatusCode;

        fn unimplemented(&self) -> Self::Error {
            StatusCode::OpUnsupported
        }

        async fn init(
            &mut self,
            _: u32,
            _: HashMap<String, String>,
        ) -> Result<Version, Self::Error> {
            Ok(Version::new())
        }

        async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
            Ok(Name {
                id,
                files: vec![File {
                    filename: norm(&path),
                    longname: String::new(),
                    attrs: FileAttributes::empty(),
                }],
            })
        }

        async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
            Ok(Attrs {
                id,
                attrs: attrs(find(&norm(&path))?),
            })
        }

        async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
            self.stat(id, path).await
        }

        async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
            let dir = norm(&path);
            if !find(&dir)?.1 {
                return Err(StatusCode::NoSuchFile);
            }
            let prefix = if dir == "/" {
                "/".to_string()
            } else {
                format!("{dir}/")
            };
            let list = TREE
                .iter()
                .filter_map(|e| {
                    let name = e.0.strip_prefix(&prefix)?;
                    (!name.is_empty() && !name.contains('/')).then(|| File {
                        filename: name.into(),
                        longname: String::new(),
                        attrs: attrs(e),
                    })
                })
                .collect();
            let h = self.handle();
            self.dirs.insert(h.clone(), list);
            Ok(Handle {
                id,
                handle: h.into(),
            })
        }

        async fn readdir(
            &mut self,
            id: u32,
            handle: russh_sftp::protocol::SftpHandle,
        ) -> Result<Name, Self::Error> {
            let files = self
                .dirs
                .get_mut(&key(&handle))
                .ok_or(StatusCode::Failure)?;
            if files.is_empty() {
                return Err(StatusCode::Eof);
            }
            Ok(Name {
                id,
                files: std::mem::take(files),
            })
        }

        async fn open(
            &mut self,
            id: u32,
            filename: String,
            flags: OpenFlags,
            _: FileAttributes,
        ) -> Result<Handle, Self::Error> {
            if flags.contains(OpenFlags::WRITE) {
                return Err(StatusCode::PermissionDenied);
            }
            let text = match norm(&filename).as_str() {
                "/etc/passwd" => PASSWD,
                "/etc/group" => GROUP,
                _ => return Err(StatusCode::PermissionDenied),
            };
            let h = self.handle();
            self.files.insert(h.clone(), text);
            Ok(Handle {
                id,
                handle: h.into(),
            })
        }

        async fn read(
            &mut self,
            id: u32,
            handle: russh_sftp::protocol::SftpHandle,
            offset: u64,
            len: u32,
        ) -> Result<Data, Self::Error> {
            let text = self.files.get(&key(&handle)).ok_or(StatusCode::Failure)?;
            let start = (offset as usize).min(text.len());
            if start == text.len() {
                return Err(StatusCode::Eof);
            }
            let end = (start + len as usize).min(text.len());
            Ok(Data {
                id,
                data: text.as_bytes()[start..end].to_vec(),
            })
        }

        async fn close(
            &mut self,
            id: u32,
            handle: russh_sftp::protocol::SftpHandle,
        ) -> Result<Status, Self::Error> {
            let h = key(&handle);
            self.dirs.remove(&h);
            self.files.remove(&h);
            Ok(ok(id))
        }

        /// Accepted and dropped: the permissions dialog can be shown, nothing
        /// changes.
        async fn setstat(
            &mut self,
            id: u32,
            _: String,
            _: FileAttributes,
        ) -> Result<Status, Self::Error> {
            Ok(ok(id))
        }
    }
}
