//! Client authentication with the resolved login: password, key (file or
//! imported) or agent; after a refused key or agent, password as fallback
//! if the server allows it.
//!
//! Secrets come from `secrets` or from the user via `SessionEvent` prompts
//! and are kept in `Zeroizing` buffers. Nothing here is logged.

use std::sync::Arc;

use russh::MethodKind;
use russh::client::{AuthResult, Handle, Handler, KeyboardInteractiveAuthResponse};
use russh::keys::ssh_key::{HashAlg, PrivateKey, PublicKey};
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

/// Logs in with the resolved login. An empty user name is asked first.
/// `Err` carries the translated reason to close with.
pub(super) async fn authenticate<H: Handler>(
    h: &mut Handle<H>,
    login: &Resolved,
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
    let tried = match &login.login.auth {
        Auth::Password { save } => return password_auth(h, &user, owner, *save, events).await,
        Auth::Agent => agent_auth(h, &user, login.login.public_key.as_deref()).await?,
        Auth::Key { source, .. } => key_auth(h, &user, owner, source, opts, events).await?,
    };
    match tried {
        Some(AuthResult::Success) => return Ok(()),
        Some(AuthResult::Failure {
            remaining_methods, ..
        }) if !remaining_methods.contains(&MethodKind::Password)
            && !remaining_methods.contains(&MethodKind::KeyboardInteractive) =>
        {
            return Err(t!("ssh.closed.auth_failed").to_string());
        }
        // Key refused or agent unavailable: ask for the password.
        _ => {}
    }
    password_auth(h, &user, owner, false, events).await
}

/// `Ok(None)`: the key could not be tried.
async fn key_auth<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    owner: Uuid,
    source: &KeySource,
    opts: &ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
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
    let r = h
        .authenticate_publickey(user, PrivateKeyWithHashAlg::new(key.clone(), tried))
        .await
        .map_err(|e| lost(&e))?;
    if is_rsa
        && refused(&r)
        && let Some(hash) = rsa.retry(h, tried).await
    {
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
) -> Result<Option<AuthResult>, String> {
    let wanted = public_key.and_then(|k| PublicKey::from_openssh(k.trim()).ok());
    let mut last = None;
    let mut rsa = RsaHash::default();
    for mut client in agent::connect_all().await {
        let Ok(available) = client.request_identities().await else {
            continue;
        };
        for candidate in agent::candidates(available, wanted.as_ref()) {
            let is_rsa = candidate.is_rsa();
            let tried = rsa.first(is_rsa);
            let mut r = agent_try(h, user, candidate.clone(), tried, &mut client).await;
            if is_rsa
                && r.as_ref().is_ok_and(refused)
                && let Some(hash) = rsa.retry(h, tried).await
            {
                r = agent_try(h, user, candidate, hash, &mut client).await;
            }
            match r {
                Ok(AuthResult::Success) => return Ok(Some(AuthResult::Success)),
                Ok(failure) => last = Some(failure),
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
        let pw = ask(events, |reply| SessionEvent::NeedPassword { reply }).await?;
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
