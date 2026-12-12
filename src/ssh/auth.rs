//! Client authentication with the resolved login: password, key (file or
//! imported) or agent; after a refused key or agent, password as fallback
//! if the server allows it.
//!
//! Secrets come from `secrets` or from the user via `SessionEvent` prompts
//! and are kept in `Zeroizing` buffers. Nothing here is logged.

use std::path::PathBuf;
use std::sync::Arc;

use russh::MethodKind;
use russh::client::{AuthResult, Handle, Handler, KeyboardInteractiveAuthResponse};
use russh::keys::ssh_key::public::KeyData;
use russh::keys::ssh_key::{Algorithm, HashAlg, PrivateKey, PublicKey};
use russh::keys::{Error as KeyError, PrivateKeyWithHashAlg, decode_secret_key};
use rust_i18n::t;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use super::session::{ConnectOptions, SessionEvent, lost};
use super::{agent, key_cache};
use uuid::Uuid;

use crate::credentials::Resolved;
use crate::model::{Auth, KeySource};
use crate::secrets::{self, SecretKind};

/// How often the user may retype a password or passphrase.
const PROMPT_ATTEMPTS: usize = 3;

/// What a key or agent login tried before falling back to the password.
/// Plain data for the user (prompt and close message): never a private key
/// or passphrase, only the public key's type and fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthFallback {
    pub user: String,
    /// `host:port`.
    pub host: String,
    pub tried: Tried,
    /// Key type and SHA256 fingerprint of the last key offered.
    pub key: Option<String>,
    /// Signature algorithm of the last RSA attempt (`rsa-sha2-512`, `ssh-rsa`).
    pub rsa_hash: Option<String>,
    /// Methods the server still accepts, as it named them.
    pub remaining: Vec<String>,
    pub partial_success: bool,
}

/// The login method that did not get through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tried {
    KeyFile(PathBuf),
    ImportedKey,
    Agent(AgentOutcome),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentOutcome {
    /// Neither the OpenSSH agent nor Pageant answered.
    NotRunning,
    /// The agent runs but holds no (matching) key.
    NoMatchingKey,
    /// The agent declined to sign every key (locked, user said no).
    Declined,
    /// The server refused the agent's keys.
    Refused,
}

impl AuthFallback {
    fn new(user: &str, host: &str, tried: Tried) -> Self {
        Self {
            user: user.to_string(),
            host: host.to_string(),
            tried,
            key: None,
            rsa_hash: None,
            remaining: Vec::new(),
            partial_success: false,
        }
    }

    /// The server refused a key that was actually offered.
    fn key_refused(&self) -> bool {
        !self.partial_success
            && matches!(
                self.tried,
                Tried::KeyFile(_) | Tried::ImportedKey | Tried::Agent(AgentOutcome::Refused)
            )
    }

    /// One translated sentence: why the password is asked.
    pub fn headline(&self) -> String {
        if self.partial_success {
            return t!("ssh.fallback.partial").to_string();
        }
        match self.tried {
            Tried::Agent(AgentOutcome::NotRunning) => t!("ssh.fallback.agent_not_running"),
            Tried::Agent(AgentOutcome::NoMatchingKey) => t!("ssh.fallback.agent_no_key"),
            Tried::Agent(AgentOutcome::Declined) => t!("ssh.fallback.agent_declined"),
            _ => t!("ssh.fallback.key_refused"),
        }
        .to_string()
    }

    /// Translated technical details, one `label: value` per line.
    pub fn details(&self) -> String {
        let method = match &self.tried {
            Tried::KeyFile(p) => t!("ssh.fallback.method_file", path = p.display()),
            Tried::ImportedKey => t!("ssh.fallback.method_imported"),
            Tried::Agent(_) => t!("ssh.fallback.method_agent"),
        };
        let none = || t!("ssh.fallback.none").to_string();
        let mut lines = vec![
            format!("{}: {method}", t!("ssh.fallback.label_method")),
            format!("{}: {}", t!("ssh.fallback.label_user"), self.user),
            format!("{}: {}", t!("ssh.fallback.label_host"), self.host),
        ];
        if let Some(k) = &self.key {
            lines.push(format!("{}: {k}", t!("ssh.fallback.label_key")));
        }
        if let Some(r) = &self.rsa_hash {
            lines.push(format!("{}: {r}", t!("ssh.fallback.label_rsa_hash")));
        }
        if let Tried::Agent(outcome) = self.tried {
            let o = match outcome {
                AgentOutcome::NotRunning => t!("ssh.fallback.agent_not_running"),
                AgentOutcome::NoMatchingKey => t!("ssh.fallback.agent_no_key"),
                AgentOutcome::Declined => t!("ssh.fallback.agent_declined"),
                AgentOutcome::Refused => t!("ssh.fallback.key_refused"),
            };
            lines.push(format!("{}: {o}", t!("ssh.fallback.label_agent")));
        }
        let remaining = if self.remaining.is_empty() {
            none()
        } else {
            self.remaining.join(", ")
        };
        lines.push(format!(
            "{}: {remaining}",
            t!("ssh.fallback.label_remaining")
        ));
        let partial = if self.partial_success {
            t!("ssh.fallback.yes")
        } else {
            t!("ssh.fallback.no")
        };
        lines.push(format!("{}: {partial}", t!("ssh.fallback.label_partial")));
        if self.key_refused() {
            lines.push(t!("ssh.fallback.hint", user = self.user).to_string());
        }
        lines.join("\n")
    }

    /// Takes the server's answer to the last attempt.
    fn record(&mut self, r: &AuthResult) {
        if let AuthResult::Failure {
            remaining_methods,
            partial_success,
        } = r
        {
            self.remaining = remaining_methods
                .iter()
                .map(|m| <&str>::from(m).to_string())
                .collect();
            self.partial_success = *partial_success;
        }
    }

    /// Notes the key (and for RSA the signature hash) about to be offered.
    fn offering(&mut self, key: &KeyData, hash: Option<HashAlg>) {
        let algorithm = key.algorithm();
        self.rsa_hash = algorithm
            .clone()
            .is_rsa()
            .then(|| Algorithm::Rsa { hash }.as_str().to_string());
        self.key = Some(format!(
            "{} {}",
            algorithm.as_str(),
            key.fingerprint(HashAlg::Sha256)
        ));
    }
}

/// Logs in with the resolved login. An empty user name is asked first.
/// `host` (`host:port`) only goes into the fallback details.
/// `Err` carries the translated reason to close with.
pub(super) async fn authenticate<H: Handler>(
    h: &mut Handle<H>,
    login: &Resolved,
    host: &str,
    opts: &ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<(), String> {
    let user = match login.login.username.trim() {
        "" => ask(events, |reply| SessionEvent::NeedUsername { reply })
            .await?
            .trim()
            .to_string(),
        u => u.to_string(),
    };
    let owner = login.owner;
    let (tried, mut why) = match &login.login.auth {
        Auth::Password { save } => {
            return password_auth(h, &user, owner, *save, None, events).await;
        }
        Auth::Agent => {
            let mut why = AuthFallback::new(&user, host, Tried::Agent(AgentOutcome::NotRunning));
            let r = agent_auth(h, &user, login.login.public_key.as_deref(), &mut why).await?;
            (r, why)
        }
        Auth::Key { source, .. } => {
            let tried = match source {
                KeySource::File { path } => Tried::KeyFile(path.clone()),
                KeySource::Imported => Tried::ImportedKey,
            };
            let mut why = AuthFallback::new(&user, host, tried);
            let r = key_auth(h, &user, owner, source, opts, events, &mut why).await?;
            (r, why)
        }
    };
    if let Some(r) = &tried {
        why.record(r);
    }
    match tried {
        Some(AuthResult::Success) => return Ok(()),
        Some(AuthResult::Failure {
            remaining_methods, ..
        }) if !remaining_methods.contains(&MethodKind::Password)
            && !remaining_methods.contains(&MethodKind::KeyboardInteractive) =>
        {
            return Err(format!(
                "{}: {}\n{}",
                t!("ssh.closed.auth_failed"),
                why.headline(),
                why.details()
            ));
        }
        // Key refused or agent unavailable: ask for the password.
        _ => {}
    }
    password_auth(h, &user, owner, false, Some(why), events).await
}

/// `Ok(None)`: the key could not be tried.
async fn key_auth<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    owner: Uuid,
    source: &KeySource,
    opts: &ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
    why: &mut AuthFallback,
) -> Result<Option<AuthResult>, String> {
    let text = match source {
        KeySource::File { path } => Zeroizing::new(
            std::fs::read_to_string(path)
                .map_err(|e| t!("ssh.closed.key_error", error = e).to_string())?,
        ),
        KeySource::Imported => secrets::get(owner, SecretKind::PrivateKey)
            .map_err(|e| t!("ssh.closed.key_error", error = e).to_string())?
            .ok_or_else(|| t!("ssh.closed.key_missing").to_string())?,
    };
    let key = load_key(&text, owner, opts.remember_unlocked_keys, events).await?;
    let is_rsa = key.algorithm().is_rsa();
    let mut rsa = RsaHash::default();
    let tried = rsa.first(is_rsa);
    why.offering(key.public_key().key_data(), tried);
    let r = h
        .authenticate_publickey(user, PrivateKeyWithHashAlg::new(key.clone(), tried))
        .await
        .map_err(|e| lost(&e))?;
    if is_rsa
        && refused(&r)
        && let Some(hash) = rsa.retry(h, tried).await
    {
        why.offering(key.public_key().key_data(), hash);
        return h
            .authenticate_publickey(user, PrivateKeyWithHashAlg::new(key, hash))
            .await
            .map(Some)
            .map_err(|e| lost(&e));
    }
    Ok(Some(r))
}

/// A plain refusal (not a partial success that wants a second factor).
fn refused(r: &AuthResult) -> bool {
    matches!(
        r,
        AuthResult::Failure {
            partial_success: false,
            ..
        }
    )
}

/// Parses the key, asking for the passphrase if it is encrypted. A stored
/// passphrase (Credential Manager) is tried before asking. With `remember`,
/// an unlocked encrypted key is kept in `key_cache` for later connects;
/// without it, any cached copy of this identity is dropped.
async fn load_key(
    text: &str,
    owner: Uuid,
    remember: bool,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<Arc<PrivateKey>, String> {
    let text = Arc::new(Zeroizing::new(text.trim().replace("\r\n", "\n")));
    match decode(text.clone(), None).await {
        Ok(k) => return Ok(Arc::new(k)),
        Err(KeyError::KeyIsEncrypted) => {}
        Err(e) => return Err(t!("ssh.closed.key_error", error = e).to_string()),
    }
    if remember {
        if let Some(k) = key_cache::get(owner, &text) {
            return Ok(k);
        }
    } else {
        key_cache::forget(owner);
    }
    let unlocked = |k: PrivateKey| {
        let k = Arc::new(k);
        if remember {
            key_cache::put(owner, &text, k.clone());
        }
        k
    };
    if let Ok(Some(stored)) = secrets::get(owner, SecretKind::Passphrase)
        && let Ok(k) = decode(text.clone(), Some(stored)).await
    {
        return Ok(unlocked(k));
    }
    for _ in 0..PROMPT_ATTEMPTS {
        let pass = ask(events, |reply| SessionEvent::NeedPassphrase { reply }).await?;
        if let Ok(k) = decode(text.clone(), Some(pass)).await {
            return Ok(unlocked(k));
        }
    }
    Err(t!("ssh.closed.wrong_passphrase").to_string())
}

/// `decode_secret_key` on the blocking pool: with a passphrase it runs the
/// bcrypt KDF (137 ms at the default 16 rounds, 580 ms at 100), which would
/// otherwise stall one of the two SSH workers and with it the output of
/// other tabs. The passphrase is zeroized when the closure drops it.
async fn decode(
    text: Arc<Zeroizing<String>>,
    pass: Option<Zeroizing<String>>,
) -> Result<PrivateKey, KeyError> {
    tokio::task::spawn_blocking(move || {
        decode_secret_key(&text, pass.as_deref().map(String::as_str))
    })
    .await
    .unwrap_or(Err(KeyError::CouldNotReadKey))
}

async fn agent_auth<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    public_key: Option<&str>,
    why: &mut AuthFallback,
) -> Result<Option<AuthResult>, String> {
    let wanted = public_key.and_then(|k| PublicKey::from_openssh(k.trim()).ok());
    let mut last = None;
    let mut rsa = RsaHash::default();
    let clients = agent::connect_all().await;
    if !clients.is_empty() {
        why.tried = Tried::Agent(AgentOutcome::NoMatchingKey);
    }
    for mut client in clients {
        let Ok(available) = client.request_identities().await else {
            continue;
        };
        for candidate in agent::candidates(available, wanted.as_ref()) {
            let is_rsa = candidate.is_rsa();
            let tried = rsa.first(is_rsa);
            if last.is_none() {
                why.tried = Tried::Agent(AgentOutcome::Declined);
            }
            why.offering(candidate.key_data(), tried);
            let mut r = agent_try(h, user, candidate.clone(), tried, &mut client).await;
            if is_rsa
                && r.as_ref().is_ok_and(refused)
                && let Some(hash) = rsa.retry(h, tried).await
            {
                why.offering(candidate.key_data(), hash);
                r = agent_try(h, user, candidate, hash, &mut client).await;
            }
            match r {
                Ok(AuthResult::Success) => return Ok(Some(AuthResult::Success)),
                Ok(failure) => {
                    why.tried = Tried::Agent(AgentOutcome::Refused);
                    last = Some(failure)
                }
                // The agent declined to sign (locked, user said no): next key.
                Err(_) => {}
            }
        }
    }
    Ok(last)
}

/// One agent signature attempt. `Err`: the agent declined to sign.
async fn agent_try<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    candidate: agent::Candidate,
    hash: Option<HashAlg>,
    client: &mut agent::Client,
) -> Result<AuthResult, ()> {
    match candidate {
        agent::Candidate::Key(key) => h
            .authenticate_publickey_with(user, key, hash, client)
            .await
            .map_err(drop),
        agent::Candidate::Cert(cert) => h
            .authenticate_certificate_with(user, *cert, hash, client)
            .await
            .map_err(drop),
    }
}

async fn password_auth<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    owner: Uuid,
    saved: bool,
    reason: Option<AuthFallback>,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<(), String> {
    let mut kbd = false;
    if saved
        && let Ok(Some(stored)) = secrets::get(owner, SecretKind::Password)
        && try_password(h, user, &stored, &mut kbd).await?
    {
        return Ok(());
    }
    for _ in 0..PROMPT_ATTEMPTS {
        let reason = reason.clone();
        let pw = ask(events, |reply| SessionEvent::NeedPassword { reply, reason }).await?;
        if try_password(h, user, &pw, &mut kbd).await? {
            return Ok(());
        }
    }
    Err(t!("ssh.closed.auth_failed").to_string())
}

/// One password attempt. Uses the "password" method until the server says
/// it does not take it but offers keyboard-interactive (sshd with
/// `PasswordAuthentication no`, FreeBSD's default and many PAM setups);
/// from then on (`kbd`) the password answers the keyboard-interactive prompt.
async fn try_password<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    pw: &str,
    kbd: &mut bool,
) -> Result<bool, String> {
    if !*kbd {
        match h
            .authenticate_password(user, pw)
            .await
            .map_err(|e| lost(&e))?
        {
            AuthResult::Success => return Ok(true),
            AuthResult::Failure {
                remaining_methods, ..
            } => {
                if remaining_methods.contains(&MethodKind::Password)
                    || !remaining_methods.contains(&MethodKind::KeyboardInteractive)
                {
                    return Ok(false);
                }
                *kbd = true;
            }
        }
    }
    keyboard_interactive(h, user, pw).await
}

/// Keyboard-interactive login answering password prompts with `pw`.
/// Other prompts (echoed ones such as one-time codes) are not supported.
async fn keyboard_interactive<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    pw: &str,
) -> Result<bool, String> {
    let mut r = h
        .authenticate_keyboard_interactive_start(user, None::<String>)
        .await
        .map_err(|e| lost(&e))?;
    // PAM may send an empty info request around the password prompt.
    for _ in 0..4 {
        r = match r {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                if prompts.len() > 1 || prompts.iter().any(|p| p.echo) {
                    return Err(t!("ssh.closed.auth_failed").to_string());
                }
                let answers = prompts.iter().map(|_| pw.to_string()).collect();
                h.authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(|e| lost(&e))?
            }
        };
    }
    Ok(false)
}

/// Sends a prompt and waits for the answer. `None` or a dropped reply cancels.
async fn ask(
    events: &mpsc::Sender<SessionEvent>,
    make: impl FnOnce(oneshot::Sender<Option<Zeroizing<String>>>) -> SessionEvent,
) -> Result<Zeroizing<String>, String> {
    let (tx, rx) = oneshot::channel();
    let cancelled = || t!("ssh.closed.auth_cancelled").to_string();
    events.send(make(tx)).await.map_err(|_| cancelled())?;
    rx.await.ok().flatten().ok_or_else(cancelled)
}

/// RSA signature hash for one session. The first attempt uses
/// rsa-sha2-512 right away (every OpenSSH since 7.2, 2016) instead of
/// waiting for the server's EXT_INFO, which costs a round trip and up to 1 s
/// on servers that never send it. Only after a refusal is the server's
/// `server-sig-algs` asked, at most once per session; by then EXT_INFO has
/// arrived if the server sends one at all.
#[derive(Default)]
struct RsaHash {
    /// What the server supports, once asked (`None` inside: ssh-rsa/SHA-1).
    server: Option<Option<HashAlg>>,
}

impl RsaHash {
    /// Hash for the first attempt with a key.
    fn first(&self, is_rsa: bool) -> Option<HashAlg> {
        if !is_rsa {
            return None;
        }
        self.server.unwrap_or(Some(HashAlg::Sha512))
    }

    /// After `tried` was refused: the hash to retry with, if the server
    /// prefers a different one.
    async fn retry<H: Handler>(
        &mut self,
        h: &Handle<H>,
        tried: Option<HashAlg>,
    ) -> Option<Option<HashAlg>> {
        let server = match self.server {
            Some(s) => s,
            None => {
                let s = h.best_supported_rsa_hash().await.ok().flatten().flatten();
                self.server = Some(s);
                s
            }
        };
        (server != tried).then_some(server)
    }
}
