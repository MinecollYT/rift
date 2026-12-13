//! Local FTP server for the screenshot tour (`cargo run --example audit_ftp
//! -- <root> [port]`). Dev-only, like the other examples: serves `<root>`
//! on 127.0.0.1 (default port 2121), any user name and any password.

use std::sync::Arc;

#[derive(Debug)]
struct AnyLogin;

#[async_trait::async_trait]
impl unftp_core::auth::Authenticator for AnyLogin {
    async fn authenticate(
        &self,
        username: &str,
        _: &unftp_core::auth::Credentials,
    ) -> Result<unftp_core::auth::Principal, unftp_core::auth::AuthenticationError> {
        Ok(unftp_core::auth::Principal {
            username: username.into(),
        })
    }
}

/// Passive data ports from the OS (see `src/transfer/tests.rs`).
#[derive(Debug)]
struct AnyFreePort;

#[async_trait::async_trait]
impl libunftp::options::Binder for AnyFreePort {
    async fn bind(
        &mut self,
        local_addr: std::net::IpAddr,
        _: std::ops::RangeInclusive<u16>,
    ) -> std::io::Result<tokio::net::TcpSocket> {
        let s = tokio::net::TcpSocket::new_v4()?;
        s.bind(std::net::SocketAddr::new(local_addr, 0))?;
        Ok(s)
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let root = std::path::PathBuf::from(args.next().expect("usage: audit_ftp <root> [port]"));
    let port: u16 = args.next().and_then(|p| p.parse().ok()).unwrap_or(2121);
    let server = libunftp::ServerBuilder::with_authenticator(
        Box::new(move || unftp_sbe_fs::Filesystem::new(root.clone()).unwrap()),
        Arc::new(AnyLogin),
    )
    .greeting("rift audit")
    .binder(AnyFreePort)
    .build()
    .unwrap();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("listening on 127.0.0.1:{port}");
    server
        .listen_with_listener(listener)
        .await
        .map_err(std::io::Error::other)
}
