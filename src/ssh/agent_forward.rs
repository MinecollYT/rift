//! SSH agent forwarding (`ssh -A`): every `auth-agent@openssh.com` channel
//! the server opens is relayed to a fresh connection to the local agent
//! (see `agent::connect_one`), filtered to listing keys and signing.
//!
//! Only the target session of a connection with `forward_agent` on gets an
//! [`AgentForward`]; jump hosts and everything else refuse agent channels.
//! While forwarded, root on the server can ask the agent to sign with every
//! key it holds; the editor says so.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use russh::client;
use russh::keys::agent::AgentSessionBinding;
use rust_i18n::t;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use super::agent;
use super::error::{ConnectError, ErrorKind};
use super::session::SessionEvent;

/// Agent forwarding state of one session.
pub(super) struct AgentForward {
    /// `ConnectOptions::agent_pipe`.
    pipe: Option<String>,
    /// Key exchange context of the target session, for `session-bind`.
    binding: OnceLock<AgentSessionBinding>,
    /// The "no agent" notice was sent (once per session).
    noticed: AtomicBool,
    /// The session's event channel, for that notice.
    events: mpsc::Sender<SessionEvent>,
}

impl AgentForward {
    /// State for a new session, created before it connects. `pipe`: see
    /// [`agent::connect_one`].
    pub fn new(pipe: Option<String>, events: mpsc::Sender<SessionEvent>) -> Arc<Self> {
        Arc::new(Self {
            pipe,
            binding: OnceLock::new(),
            noticed: AtomicBool::new(false),
            events,
        })
    }

    /// Remembers the session binding once the target's handshake is done.
    /// Without one (`None`) the relay works, but the agent cannot tell which
    /// host it signs for.
    pub fn bind(&self, binding: Option<&AgentSessionBinding>) {
        if let Some(b) = binding {
            let _ = self.binding.set(b.clone());
        }
    }

    /// Shows the "no local agent" notice in the tab, at most once.
    async fn notice(&self) {
        if self.noticed.swap(true, Ordering::SeqCst) {
            return;
        }
        let reason = ConnectError::new(ErrorKind::Forward, t!("agent_forward.no_agent"))
            .hint(t!("agent_forward.no_agent_hint"));
        let _ = self
            .events
            .send(SessionEvent::ForwardFailed { reason })
            .await;
    }

    /// Right after connect: tells the user early when no agent runs, not
    /// only when the server first asks for it.
    pub async fn probe(self: Arc<Self>) {
        if agent::connect_one(self.pipe.as_deref()).await.is_none() {
            self.notice().await;
        }
    }

    /// Serves one agent channel from the server: a new agent connection,
    /// then relay until either side closes. No agent: the channel is
    /// refused and the session goes on.
    pub fn serve(
        self: Arc<Self>,
        channel: russh::Channel<client::Msg>,
        reply: client::ChannelOpenHandle,
    ) {
        tokio::spawn(async move {
            let Some(mut client) = agent::connect_one(self.pipe.as_deref()).await else {
                reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
                self.notice().await;
                return;
            };
            // Like OpenSSH: lets the agent enforce destination constraints.
            // Agents without the extension (Pageant, older OpenSSH) refuse it;
            // the relay works the same without.
            if let Some(b) = self.binding.get() {
                let _ = client.bind_session(b, true).await;
            }
            reply.accept().await;
            relay(channel.into_stream(), client.into_inner()).await;
        });
    }
}

/// Longest agent message accepted in either direction (as OpenSSH's agent).
const MAX_MESSAGE: usize = 256 * 1024;
/// SSH_AGENTC_REQUEST_IDENTITIES.
const REQUEST_IDENTITIES: u8 = 11;
/// SSH_AGENTC_SIGN_REQUEST.
const SIGN_REQUEST: u8 = 13;
/// SSH_AGENT_FAILURE as a whole frame.
const FAILURE: [u8; 5] = [0, 0, 0, 1, 5];

/// Reads one agent message: a big-endian `u32` length, then that many bytes,
/// the first being the message type. Returns the bytes without the length,
/// never empty. `None` at EOF, on a read error, an empty or an oversized
/// message; the length is checked before the buffer is allocated.
async fn read_message<R: AsyncRead + Unpin>(r: &mut R) -> Option<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await.ok()?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 || len > MAX_MESSAGE {
        return None;
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).await.ok()?;
    Some(body)
}

/// Writes one agent message with its length prefix and flushes it.
async fn write_message<W: AsyncWrite + Unpin>(w: &mut W, body: &[u8]) -> std::io::Result<()> {
    w.write_all(&(body.len() as u32).to_be_bytes()).await?;
    w.write_all(body).await?;
    w.flush().await
}

/// Relays the server's agent requests one at a time (`channel` is the server's
/// side, `agent` the local agent). Only listing keys and signing reach the
/// agent; everything else (adding or removing keys, lock/unlock, extensions
/// such as a server-sent `session-bind`) is answered with FAILURE here.
/// Returns (closing both sides) on EOF or garbage.
async fn relay<C, A>(mut channel: C, mut agent: A)
where
    C: AsyncRead + AsyncWrite + Unpin,
    A: AsyncRead + AsyncWrite + Unpin,
{
    while let Some(request) = read_message(&mut channel).await {
        let sent = if matches!(request[0], REQUEST_IDENTITIES | SIGN_REQUEST) {
            if write_message(&mut agent, &request).await.is_err() {
                break;
            }
            let Some(answer) = read_message(&mut agent).await else {
                break;
            };
            write_message(&mut channel, &answer).await
        } else {
            channel.write_all(&FAILURE).await
        };
        if sent.is_err() {
            break;
        }
    }
    let _ = channel.shutdown().await;
    let _ = agent.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IDENTITIES_ANSWER (type 12) with zero keys, as a whole frame.
    const NO_KEYS: [u8; 9] = [0, 0, 0, 5, 12, 0, 0, 0, 0];

    /// Server side, fake agent side, and the relay task between them.
    fn setup() -> (
        tokio::io::DuplexStream,
        tokio::io::DuplexStream,
        tokio::task::JoinHandle<()>,
    ) {
        let (server, channel) = tokio::io::duplex(1024);
        let (agent_end, fake_agent) = tokio::io::duplex(1024);
        (server, fake_agent, tokio::spawn(relay(channel, agent_end)))
    }

    #[tokio::test]
    async fn listing_and_signing_reach_the_agent() {
        let (mut server, mut agent, task) = setup();
        for request in [vec![0, 0, 0, 1, 11], vec![0, 0, 0, 3, 13, 1, 2]] {
            server.write_all(&request).await.unwrap();
            let mut got = vec![0u8; request.len()];
            agent.read_exact(&mut got).await.unwrap();
            assert_eq!(got, request);
            agent.write_all(&NO_KEYS).await.unwrap();
            let mut answer = [0u8; 9];
            server.read_exact(&mut answer).await.unwrap();
            assert_eq!(answer, NO_KEYS);
        }
        drop(server);
        let mut rest = Vec::new();
        agent.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty());
        task.await.unwrap();
    }

    /// Add, remove, lock, unlock and extensions (incl. session-bind) get
    /// FAILURE without the agent seeing a byte.
    #[tokio::test]
    async fn other_requests_fail_locally() {
        let (mut server, mut agent, task) = setup();
        for kind in [17u8, 18, 19, 22, 23, 25, 27] {
            server.write_all(&[0, 0, 0, 2, kind, 0]).await.unwrap();
            let mut answer = [0u8; 5];
            server.read_exact(&mut answer).await.unwrap();
            assert_eq!(answer, FAILURE, "type {kind}");
        }
        drop(server);
        let mut seen = Vec::new();
        agent.read_to_end(&mut seen).await.unwrap();
        assert!(seen.is_empty(), "agent got {seen:?}");
        task.await.unwrap();
    }

    /// Oversized or empty messages close the channel.
    #[tokio::test]
    async fn garbage_closes_the_channel() {
        for header in [((MAX_MESSAGE + 1) as u32).to_be_bytes(), [0; 4]] {
            let (mut server, mut agent, task) = setup();
            server.write_all(&header).await.unwrap();
            let mut rest = Vec::new();
            server.read_to_end(&mut rest).await.unwrap();
            assert!(rest.is_empty());
            let mut seen = Vec::new();
            agent.read_to_end(&mut seen).await.unwrap();
            assert!(seen.is_empty());
            task.await.unwrap();
        }
    }

    /// A message split over several reads is put together first.
    #[tokio::test]
    async fn split_message_is_reassembled() {
        let (mut server, mut agent, task) = setup();
        let request = [0u8, 0, 0, 4, 13, 9, 8, 7];
        for part in [&request[..2], &request[2..5], &request[5..]] {
            server.write_all(part).await.unwrap();
            server.flush().await.unwrap();
            tokio::task::yield_now().await;
        }
        let mut got = [0u8; 8];
        agent.read_exact(&mut got).await.unwrap();
        assert_eq!(got, request);
        // The answer may come back in pieces too.
        agent.write_all(&NO_KEYS[..3]).await.unwrap();
        tokio::task::yield_now().await;
        agent.write_all(&NO_KEYS[3..]).await.unwrap();
        let mut answer = [0u8; 9];
        server.read_exact(&mut answer).await.unwrap();
        assert_eq!(answer, NO_KEYS);
        drop(server);
        drop(agent);
        task.await.unwrap();
    }
}
