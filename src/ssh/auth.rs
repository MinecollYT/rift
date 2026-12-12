//! Client authentication: identity (agent, key file, imported key), then
//! password as fallback if the server allows it.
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

use super::agent;
use super::session::{SessionEvent, lost};
use crate::model::{Connection, Identity, IdentityKind};
use crate::secrets::{self, SecretKind};

/// How often the user may retype a password or passphrase.
const PROMPT_ATTEMPTS: usize = 3;

/// Logs in as `conn.user`. `Err` carries the translated reason to close with.
pub(super) async fn authenticate<H: Handler>(
    h: &mut Handle<H>,
    conn: &Connection,
    identity: Option<&Identity>,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<(), String> {
    let user = conn.user.as_str();
    if let Some(id) = identity {
        match identity_auth(h, user, id, events).await? {
            Some(AuthResult::Success) => return Ok(()),
            Some(AuthResult::Failure {
                remaining_methods, ..
            }) if !remaining_methods.contains(&MethodKind::Password)
                && !remaining_methods.contains(&MethodKind::KeyboardInteractive) =>
            {
                return Err(t!("ssh.closed.auth_failed").to_string());
            }
            // Key refused or agent unavailable: try the password.
            _ => {}
        }
    }
    password_auth(h, conn, events).await
}

/// `Ok(None)`: the identity could not be tried (agent missing or empty).
async fn identity_auth<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    id: &Identity,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<Option<AuthResult>, String> {
    let text = match &id.kind {
        IdentityKind::Agent => return agent_auth(h, user, id).await,
        IdentityKind::File { path } => Zeroizing::new(
            std::fs::read_to_string(path)
                .map_err(|e| t!("ssh.closed.key_error", error = e).to_string())?,
        ),
        IdentityKind::Imported => secrets::get(id.id, SecretKind::PrivateKey)
            .map_err(|e| t!("ssh.closed.key_error", error = e).to_string())?
            .ok_or_else(|| t!("ssh.closed.key_missing").to_string())?,
    };
    let key = load_key(&text, id, events).await?;
    let hash = rsa_hash(h, key.algorithm().is_rsa()).await;
    h.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
        .await
        .map(Some)
        .map_err(|e| lost(&e))
}

/// Parses the key, asking for the passphrase if it is encrypted. A stored
/// passphrase (Credential Manager) is tried before asking.
async fn load_key(
    text: &str,
    id: &Identity,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<PrivateKey, String> {
    let text = Zeroizing::new(text.trim().replace("\r\n", "\n"));
    match decode_secret_key(&text, None) {
        Ok(k) => return Ok(k),
        Err(KeyError::KeyIsEncrypted) => {}
        Err(e) => return Err(t!("ssh.closed.key_error", error = e).to_string()),
    }
    if let Ok(Some(stored)) = secrets::get(id.id, SecretKind::Passphrase)
        && let Ok(k) = decode_secret_key(&text, Some(&stored))
    {
        return Ok(k);
    }
    for _ in 0..PROMPT_ATTEMPTS {
        let pass = ask(events, |reply| SessionEvent::NeedPassphrase { reply }).await?;
        if let Ok(k) = decode_secret_key(&text, Some(&pass)) {
            return Ok(k);
        }
    }
    Err(t!("ssh.closed.wrong_passphrase").to_string())
}

async fn agent_auth<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    id: &Identity,
) -> Result<Option<AuthResult>, String> {
    let wanted = id
        .public_key
        .as_deref()
        .and_then(|k| PublicKey::from_openssh(k.trim()).ok());
    let mut last = None;
    for mut client in agent::connect_all().await {
        let Ok(available) = client.request_identities().await else {
            continue;
        };
        for candidate in agent::candidates(available, wanted.as_ref()) {
            let hash = rsa_hash(h, candidate.is_rsa()).await;
            let r = match candidate {
                agent::Candidate::Key(key) => {
                    h.authenticate_publickey_with(user, key, hash, &mut client)
                        .await
                }
                agent::Candidate::Cert(cert) => {
                    h.authenticate_certificate_with(user, *cert, hash, &mut client)
                        .await
                }
            };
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

async fn password_auth<H: Handler>(
    h: &mut Handle<H>,
    conn: &Connection,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<(), String> {
    let user = conn.user.as_str();
    let mut kbd = false;
    if conn.save_password
        && let Ok(Some(stored)) = secrets::get(conn.id, SecretKind::Password)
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

/// SHA-2 signature hash for RSA keys as negotiated with the server.
async fn rsa_hash<H: Handler>(h: &Handle<H>, is_rsa: bool) -> Option<HashAlg> {
    if !is_rsa {
        return None;
    }
    h.best_supported_rsa_hash().await.ok().flatten().flatten()
}
