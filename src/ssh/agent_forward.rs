//! SSH agent forwarding (`ssh -A`): every `auth-agent@openssh.com` channel
//! the server opens is relayed byte for byte to a fresh connection to the
//! local agent (see `agent::connect_one`).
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
use tokio::io::{AsyncRead, AsyncWrite};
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
    events: mpsc::Sender<SessionEvent>,
}

impl AgentForward {
    pub fn new(pipe: Option<String>, events: mpsc::Sender<SessionEvent>) -> Arc<Self> {
        Arc::new(Self {
            pipe,
            binding: OnceLock::new(),
            noticed: AtomicBool::new(false),
            events,
        })
    }

    /// Remembers the session binding once the target's handshake is done.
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

/// Copies bytes both ways until one side ends, then closes both.
async fn relay<C, A>(mut channel: C, mut agent: A)
where
    C: AsyncRead + AsyncWrite + Unpin,
    A: AsyncRead + AsyncWrite + Unpin,
{
    let _ = tokio::io::copy_bidirectional(&mut channel, &mut agent).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// The relay passes frames through unchanged in both directions and
    /// ends when the server side closes.
    #[tokio::test]
    async fn relay_is_byte_for_byte() {
        let (mut server, channel) = tokio::io::duplex(64);
        let (agent_end, mut fake_agent) = tokio::io::duplex(64);
        let task = tokio::spawn(relay(channel, agent_end));

        // REQUEST_IDENTITIES in, IDENTITIES_ANSWER (no keys) out.
        server.write_all(&[0, 0, 0, 1, 11]).await.unwrap();
        let mut req = [0u8; 5];
        fake_agent.read_exact(&mut req).await.unwrap();
        assert_eq!(req, [0, 0, 0, 1, 11]);
        let answer = [0, 0, 0, 5, 12, 0, 0, 0, 0];
        fake_agent.write_all(&answer).await.unwrap();
        let mut got = [0u8; 9];
        server.read_exact(&mut got).await.unwrap();
        assert_eq!(got, answer);

        drop(server);
        let mut rest = Vec::new();
        fake_agent.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty());
        drop(fake_agent);
        task.await.unwrap();
    }
}
