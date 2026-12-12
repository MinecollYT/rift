//! Local SSH echo server for manual terminal tests.
//!
//! `cargo run --example echo_server [port]` listens on 127.0.0.1 (default
//! port 2222). Any user, password `test`. Opens a PTY shell that echoes every
//! byte back (Enter becomes CR LF). The host key is the fixed test key from
//! `testdata/keys/ed25519_plain`, so known_hosts stays valid across runs.

use std::sync::Arc;
use std::time::Duration;

use russh::keys::decode_secret_key;
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Server as _, Session};
use russh::{Channel, ChannelId, Pty};

const HOST_KEY: &str = include_str!("../testdata/keys/ed25519_plain");

#[derive(Clone)]
struct Echo;

impl server::Server for Echo {
    type Handler = Self;
    fn new_client(&mut self, peer: Option<std::net::SocketAddr>) -> Self {
        println!("client connected: {peer:?}");
        Self
    }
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
        session.channel_success(channel)?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        _: ChannelId,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        println!("resize {cols}x{rows}");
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
        let mut out = Vec::with_capacity(data.len());
        for &b in data {
            out.push(b);
            if b == b'\r' {
                out.push(b'\n');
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
    Echo.run_on_socket(config, &listener).await
}
