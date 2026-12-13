//! Local SSH echo server for manual terminal tests.
//!
//! `cargo run --example echo_server [port]` listens on 127.0.0.1 (default
//! port 2222). Any user, password `test`. Opens a PTY shell that echoes every
//! byte back (Enter becomes CR LF). The host key is the fixed test key from
//! `testdata/keys/ed25519_plain`, so known_hosts stays valid across runs.
//! To connect, add a connection to host 127.0.0.1, port 2222 in a profile and
//! open it from the sidebar.
//!
//! Commands (type them and press Enter) for checking the terminal view:
//! - `colors`: 16/256 color table, truecolor gradient, text attributes, wide text
//! - `fullscreen`: alternate screen like htop/vim; shows the bytes of every
//!   key pressed, `q` leaves
//! - `flood`: 50 MB of colored lines as fast as the connection allows
//! - `bell`: rings the bell

use std::sync::Arc;
use std::time::Duration;

use russh::keys::decode_secret_key;
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Server as _, Session};
use russh::{Channel, ChannelId, Pty};

const HOST_KEY: &str = include_str!("../testdata/keys/ed25519_plain");

/// Where the input is inside an escape sequence.
#[derive(Clone, Copy, Default)]
enum Esc {
    #[default]
    None,
    /// After ESC.
    Start,
    /// In a CSI sequence (`ESC [` up to its final byte).
    Csi,
    /// After `ESC O`: one more byte.
    Ss3,
}

#[derive(Clone, Default)]
struct Echo {
    /// Bytes typed since the last Enter.
    line: Vec<u8>,
    esc: Esc,
    /// In the `fullscreen` demo.
    alt: bool,
    size: (u32, u32),
}

impl server::Server for Echo {
    type Handler = Self;
    fn new_client(&mut self, peer: Option<std::net::SocketAddr>) -> Self {
        println!("client connected: {peer:?}");
        Self::default()
    }
}

fn colors() -> Vec<u8> {
    let mut o = String::from("16 colors:\r\n");
    for i in 0..16 {
        o += &format!("\x1b[48;5;{i}m {i:>3} ");
    }
    o += "\x1b[0m\r\n256 colors:\r\n";
    for i in 16..256 {
        o += &format!("\x1b[48;5;{i}m  ");
        if (i - 15) % 36 == 0 {
            o += "\x1b[0m\r\n";
        }
    }
    o += "\x1b[0m\r\ntruecolor:\r\n";
    for x in 0..72u32 {
        let r = 255 - x * 255 / 71;
        let g = x * 510 / 71;
        let g = if g > 255 { 510 - g } else { g };
        let b = x * 255 / 71;
        o += &format!("\x1b[48;2;{r};{g};{b}m ");
    }
    o += "\x1b[0m\r\n";
    o += "\x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munderline\x1b[0m \x1b[9mstrike\x1b[0m \x1b[2mdim\x1b[0m \x1b[7minverse\x1b[0m \x1b[31mred \x1b[32mgreen \x1b[34mblue\x1b[0m\r\n";
    o += "wide: äöü ß 漢字テスト 😀👍 |end\r\n";
    o.into_bytes()
}

fn fullscreen(size: (u32, u32), last: &[u8]) -> Vec<u8> {
    let (cols, rows) = (size.0.max(20) as usize, size.1.max(6) as usize);
    let mut o = String::from("\x1b[?1049h\x1b[H\x1b[2J");
    o += &format!("\x1b[7m{:<cols$}\x1b[0m", " rift fullscreen demo (q quits)");
    for r in 2..rows {
        o += &format!("\x1b[{r};1H\x1b[36m|\x1b[{r};{cols}H|\x1b[0m");
    }
    for (i, name) in ["cpu", "mem", "swp"].iter().enumerate() {
        let fill = (i + 1) * (cols - 20) / 4;
        o += &format!(
            "\x1b[{};3H{name} [\x1b[32m{}\x1b[0m{}]",
            i + 3,
            "|".repeat(fill),
            " ".repeat(cols - 12 - fill)
        );
    }
    let hex: Vec<String> = last.iter().map(|b| format!("{b:02x}")).collect();
    o += &format!("\x1b[8;3Hlast key bytes: {}", hex.join(" "));
    o += &format!(
        "\x1b[{rows};1H\x1b[44m{:<cols$}\x1b[0m",
        " F1 Help  F10 Quit"
    );
    o += "\x1b[8;3H";
    o.into_bytes()
}

impl server::Handler for Echo {
    type Error = russh::Error;

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if password == "test" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        println!("pty {term} {cols}x{rows}");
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
        if self.alt {
            session.data(channel, fullscreen((cols, rows), &[]))?;
        }
        println!("resize {cols}x{rows}");
        self.size = (cols, rows);
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        session.data(channel, b"rift echo server\r\n".to_vec())?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.alt {
            if data == b"q" {
                self.alt = false;
                session.data(channel, b"\x1b[?1049l".to_vec())?;
            } else {
                session.data(channel, fullscreen(self.size, data))?;
            }
            return Ok(());
        }
        let mut out = Vec::with_capacity(data.len());
        for &b in data {
            // Key sequences (arrows, Ctrl+End, ...) are not echoed: like a
            // shell's line editor, and echoed back they would move the
            // cursor. Other escapes (OSC marks the tour sends) pass.
            match (self.esc, b) {
                (Esc::None, 0x1b) => {
                    self.esc = Esc::Start;
                    continue;
                }
                (Esc::Start, b'[') => {
                    self.esc = Esc::Csi;
                    continue;
                }
                (Esc::Start, b'O') => {
                    self.esc = Esc::Ss3;
                    continue;
                }
                (Esc::Start, _) => {
                    self.esc = Esc::None;
                    out.push(0x1b);
                }
                (Esc::Csi, 0x40..=0x7e) | (Esc::Ss3, _) => {
                    self.esc = Esc::None;
                    continue;
                }
                (Esc::Csi, _) => continue,
                (Esc::None, _) => {}
            }
            out.push(b);
            if b == b'\r' {
                out.push(b'\n');
                let line = std::mem::take(&mut self.line);
                match line.trim_ascii() {
                    b"colors" => out.extend(colors()),
                    b"bell" => out.push(7),
                    b"fullscreen" => {
                        self.alt = true;
                        out.extend(fullscreen(self.size, &[]));
                    }
                    b"tick" => {
                        let handle = session.handle();
                        tokio::spawn(async move {
                            for i in 0..200 {
                                tokio::time::sleep(std::time::Duration::from_millis(16)).await;
                                let line = format!("tick {i}\r\n").into_bytes();
                                if handle.data(channel, line).await.is_err() {
                                    return;
                                }
                            }
                        });
                    }
                    b"flood" => {
                        let handle = session.handle();
                        tokio::spawn(async move {
                            let start = std::time::Instant::now();
                            let mut sent = 0usize;
                            let mut n = 0u64;
                            while sent < 50 << 20 {
                                let mut chunk = String::with_capacity(64 << 10);
                                while chunk.len() < 60 << 10 {
                                    n += 1;
                                    let color = 31 + n % 6;
                                    chunk += &format!(
                                        "{n:08} \x1b[{color}mflood\x1b[0m the quick brown fox jumps over the lazy dog 0123456789 äöü 漢字\r\n"
                                    );
                                }
                                sent += chunk.len();
                                if handle.data(channel, chunk.into_bytes()).await.is_err() {
                                    return;
                                }
                            }
                            println!("flood: {sent} bytes in {:?}", start.elapsed());
                        });
                    }
                    _ => {}
                }
            } else if b == 0x7f {
                self.line.pop();
            } else {
                self.line.push(b);
            }
        }
        session.data(channel, out)?;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(2222);
    let key = decode_secret_key(HOST_KEY, None).expect("test host key parses");
    println!(
        "host key {}",
        key.public_key()
            .fingerprint(russh::keys::ssh_key::HashAlg::Sha256)
    );
    let config = Arc::new(server::Config {
        keys: vec![key],
        auth_rejection_time: Duration::from_millis(100),
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("listening on 127.0.0.1:{port}, password: test");
    Echo::default().run_on_socket(config, &listener).await
}
