//! SSH agent access: the Windows OpenSSH agent pipe, then Pageant (which
//! also covers 1Password, KeePassXC and Bitwarden in Pageant mode).
//!
//! An agent keeps private keys and signs with them on request, so Rift never
//! sees the key itself. russh's `AgentClient` speaks the protocol and already
//! implements `auth::Signer`, so this module only finds the running agents
//! and picks which of their keys to offer to a server. The login itself is in
//! `auth`, forwarding the agent to a server in `agent_forward`.

use std::time::Duration;

use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::ssh_key::{Certificate, PublicKey};

/// Default pipe of the Win32-OpenSSH `ssh-agent` service.
#[cfg(windows)]
pub const OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

/// Limit for connecting to one agent. While every instance of the pipe is
/// busy (`ERROR_PIPE_BUSY`), russh retries without a limit of its own.
#[cfg(windows)]
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// A connection to either kind of agent, with the transport type erased so
/// that callers do not care which one it is.
pub type Client = AgentClient<Box<dyn AgentStream + Send + Unpin + 'static>>;

/// Connects to an agent on the named pipe `path`. `None` when nothing listens
/// there or it does not accept within [`CONNECT_TIMEOUT`].
#[cfg(windows)]
async fn open_pipe(path: &str) -> Option<Client> {
    let connecting = AgentClient::connect_named_pipe(path);
    let client = tokio::time::timeout(CONNECT_TIMEOUT, connecting).await;
    Some(client.ok()?.ok()?.dynamic())
}

/// Connects to a running Pageant (or a program that stands in for it).
#[cfg(windows)]
async fn open_pageant() -> Option<Client> {
    let client = tokio::time::timeout(CONNECT_TIMEOUT, AgentClient::connect_pageant()).await;
    Some(client.ok()?.ok()?.dynamic())
}

/// Every reachable agent, OpenSSH pipe first. Empty if none runs. The login
/// uses all of them, since the wanted key may be in either one.
pub async fn connect_all() -> Vec<Client> {
    #[allow(unused_mut)]
    let mut found = Vec::new();
    #[cfg(windows)]
    {
        found.extend(open_pipe(OPENSSH_PIPE).await);
        found.extend(open_pageant().await);
    }
    found
}

/// One fresh agent connection for a forwarded agent channel. `pipe`:
/// only this named pipe (tests); `None`: the OpenSSH pipe, then Pageant.
pub async fn connect_one(pipe: Option<&str>) -> Option<Client> {
    #[cfg(windows)]
    {
        if let Some(client) = open_pipe(pipe.unwrap_or(OPENSSH_PIPE)).await {
            return Some(client);
        }
        // A test names its own pipe and must never reach the real agent of
        // the person running it.
        if pipe.is_none() {
            return open_pageant().await;
        }
    }
    #[cfg(not(windows))]
    let _ = pipe;
    None
}

/// Plain public keys (no certificates) of every reachable agent, deduplicated,
/// with the agent's comment. An agent that fails to answer is left out. Used
/// by the welcome page and the key manager, never on the startup path.
pub async fn list_keys() -> Vec<(PublicKey, String)> {
    let mut out: Vec<(PublicKey, String)> = Vec::new();
    for mut client in connect_all().await {
        let Ok(ids) = client.request_identities().await else {
            continue;
        };
        for id in ids {
            if let AgentIdentity::PublicKey { key, comment } = id
                && !out.iter().any(|(k, _)| k.key_data() == key.key_data())
            {
                out.push((key, comment));
            }
        }
    }
    out
}

/// One agent identity to offer to the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Candidate {
    Key(PublicKey),
    /// An OpenSSH user certificate; the agent signs with the key it was
    /// issued for. Boxed because it is far bigger than a plain key.
    Cert(Box<Certificate>),
}

impl Candidate {
    /// RSA keys need a signature hash picked for the server, see
    /// `auth::RsaHash`.
    pub fn is_rsa(&self) -> bool {
        match self {
            Self::Key(k) => k.algorithm().is_rsa(),
            Self::Cert(c) => c.public_key().algorithm().is_rsa(),
        }
    }

    /// The public key, or for a certificate the key it was issued for.
    pub fn key_data(&self) -> &russh::keys::ssh_key::public::KeyData {
        match self {
            Self::Key(k) => k.key_data(),
            Self::Cert(c) => c.public_key(),
        }
    }
}

/// Identities to try, in agent order. With `wanted` (the identity's stored
/// public key) only that key and certificates for it; otherwise all of them.
/// Compared by key material, because the comment may differ between the
/// identity and the agent.
pub fn candidates(available: Vec<AgentIdentity>, wanted: Option<&PublicKey>) -> Vec<Candidate> {
    available
        .into_iter()
        .filter_map(|id| match id {
            AgentIdentity::PublicKey { key, .. } => {
                let ok = wanted.is_none_or(|w| w.key_data() == key.key_data());
                ok.then_some(Candidate::Key(key))
            }
            AgentIdentity::Certificate { certificate, .. } => {
                let ok = wanted.is_none_or(|w| w.key_data() == certificate.public_key());
                ok.then(|| Candidate::Cert(Box::new(certificate)))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::ssh_key::{Algorithm, PrivateKey};

    fn key() -> PublicKey {
        PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone()
    }

    fn ident(k: &PublicKey, comment: &str) -> AgentIdentity {
        AgentIdentity::PublicKey {
            key: k.clone(),
            comment: comment.into(),
        }
    }

    #[test]
    fn without_wanted_key_all_are_offered_in_order() {
        let (a, b) = (key(), key());
        let got = candidates(vec![ident(&a, "a"), ident(&b, "b")], None);
        assert_eq!(got, vec![Candidate::Key(a), Candidate::Key(b)]);
    }

    #[test]
    fn wanted_key_filters_by_key_not_comment() {
        let (a, b) = (key(), key());
        // Same key under another comment still matches.
        let mut wanted = b.clone();
        wanted.set_comment("other");
        let got = candidates(vec![ident(&a, "a"), ident(&b, "b")], Some(&wanted));
        assert_eq!(got, vec![Candidate::Key(b)]);
    }

    #[test]
    fn wanted_key_not_in_agent_gives_nothing() {
        let got = candidates(vec![ident(&key(), "a")], Some(&key()));
        assert!(got.is_empty());
    }

    #[test]
    fn rsa_detection() {
        let rsa =
            russh::keys::decode_secret_key(include_str!("../../testdata/keys/rsa_pkcs1.pem"), None)
                .unwrap()
                .public_key()
                .clone();
        assert!(Candidate::Key(rsa).is_rsa());
        assert!(!Candidate::Key(key()).is_rsa());
    }
}
