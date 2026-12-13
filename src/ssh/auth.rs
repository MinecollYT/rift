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

use super::error::{ConnectError, ErrorKind};
use super::session::{ConnectOptions, SessionEvent};
use super::{agent, key_cache};
use uuid::Uuid;

use crate::credentials::Resolved;
use crate::hello;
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

    /// Translated technical details (`label`, `value`).
    pub fn pairs(&self) -> Vec<(String, String)> {
        let method = match &self.tried {
            Tried::KeyFile(p) => t!("ssh.fallback.method_file", path = p.display()),
            Tried::ImportedKey => t!("ssh.fallback.method_imported"),
            Tried::Agent(_) => t!("ssh.fallback.method_agent"),
        };
        let pair = |label: std::borrow::Cow<'_, str>, value: String| (label.to_string(), value);
        let mut out = vec![
            pair(t!("ssh.fallback.label_method"), method.to_string()),
            pair(t!("ssh.detail.user"), self.user.clone()),
            pair(t!("ssh.detail.host"), self.host.clone()),
        ];
        if let Some(k) = &self.key {
            out.push(pair(t!("ssh.fallback.label_key"), k.clone()));
        }
        if let Some(r) = &self.rsa_hash {
            out.push(pair(t!("ssh.fallback.label_rsa_hash"), r.clone()));
        }
        if let Tried::Agent(outcome) = self.tried {
            let o = match outcome {
                AgentOutcome::NotRunning => t!("ssh.fallback.agent_not_running"),
                AgentOutcome::NoMatchingKey => t!("ssh.fallback.agent_no_key"),
                AgentOutcome::Declined => t!("ssh.fallback.agent_declined"),
                AgentOutcome::Refused => t!("ssh.fallback.key_refused"),
            };
            out.push(pair(t!("ssh.fallback.label_agent"), o.to_string()));
        }
        out.push(pair(
            t!("ssh.detail.remaining"),
            methods_text(&self.remaining),
        ));
        let partial = if self.partial_success {
            t!("ssh.detail.yes")
        } else {
            t!("ssh.detail.no")
        };
        out.push(pair(t!("ssh.fallback.label_partial"), partial.to_string()));
        out
    }

    /// Translated advice, if there is one.
    pub fn hint(&self) -> Option<String> {
        if self.key_refused() {
            return Some(t!("ssh.fallback.hint", user = self.user).to_string());
        }
        match self.tried {
            Tried::Agent(AgentOutcome::NotRunning) => Some(t!("ssh.hint.agent").to_string()),
            _ => None,
        }
    }

    /// The fallback as a warning: headline, hint and details.
    pub fn to_error(&self) -> ConnectError {
        let kind = match self.tried {
            _ if self.partial_success => ErrorKind::AuthFailed,
            Tried::Agent(AgentOutcome::Refused) | Tried::KeyFile(_) | Tried::ImportedKey => {
                ErrorKind::KeyRefused
            }
            Tried::Agent(_) => ErrorKind::AgentUnavailable,
        };
        let mut e = ConnectError::new(kind, self.headline()).details(self.pairs());
        e.hint = self.hint();
        e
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

/// Methods as the server named them, or "nothing".
fn methods_text(methods: &[String]) -> String {
    if methods.is_empty() {
        t!("ssh.fallback.none").to_string()
    } else {
        methods.join(", ")
    }
}

fn yes_no(b: bool) -> String {
    if b {
        t!("ssh.detail.yes")
    } else {
        t!("ssh.detail.no")
    }
    .to_string()
}

/// Logs in with the resolved login. An empty user name is asked first.
/// `host` (`host:port`) only goes into the error details.
pub(super) async fn authenticate<H: Handler>(
    h: &mut Handle<H>,
    login: &Resolved,
    host: &str,
    opts: &ConnectOptions,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<(), ConnectError> {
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
            return password_auth(h, &user, host, owner, *save, None, events).await;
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
    // Nothing could be offered (no agent or no matching key): ask the
    // server what it takes, so a key-only server is not asked a password.
    let tried = match tried {
        Some(r) => Some(r),
        None => Some(
            h.authenticate_none(&user)
                .await
                .map_err(|e| ConnectError::lost(&e))?,
        ),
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
            return Err(why.to_error());
        }
        // Key refused or agent unavailable: ask for the password.
        _ => {}
    }
    password_auth(h, &user, host, owner, false, Some(why), events).await
}

/// A UNC or device path (`\\server\share`, `\\?\UNC\...`, `\\.\...`); a
/// long local path (`\\?\C:\...`) is fine. Opening a UNC path makes Windows
/// log in to that server with the user's NTLM credentials. Mapped drive
/// letters count as local: the user connected that drive on purpose.
fn is_network_path(path: &std::path::Path) -> bool {
    let s = path.to_string_lossy().replace('/', "\\");
    let Some(rest) = s.strip_prefix("\\\\") else {
        return false;
    };
    let b = rest.as_bytes();
    let long_local =
        b.len() >= 4 && b[0] == b'?' && b[1] == b'\\' && b[2].is_ascii_alphabetic() && b[3] == b':';
    !long_local
}

/// `path` or a symlink chain starting at it points to a network path.
/// `read_link` does not open the target, so the check itself sends nothing.
// ponytail: follows links of the file itself only, a junction on a parent
// folder to a share is not seen; walk the ancestors if that ever matters.
fn reaches_network(path: &std::path::Path) -> bool {
    let mut p = path.to_path_buf();
    for _ in 0..8 {
        if is_network_path(&p) {
            return true;
        }
        match std::fs::read_link(&p) {
            Ok(target) if target.is_absolute() => p = target,
            Ok(target) => p = p.parent().map_or(target.clone(), |d| d.join(&target)),
            Err(_) => return false,
        }
    }
    true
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
) -> Result<Option<AuthResult>, ConnectError> {
    let label = t!("ssh.detail.key_file").to_string();
    let (text, source_text) = match source {
        KeySource::File { path } => {
            let shown = path.display().to_string();
            if !opts.allow_network_key_paths && reaches_network(path) {
                return Err(
                    ConnectError::new(ErrorKind::KeyFile, t!("ssh.err.key_network"))
                        .hint(t!("ssh.hint.key_network"))
                        .detail(label.clone(), &shown),
                );
            }
            let text = std::fs::read_to_string(path).map_err(|e| {
                let headline = if e.kind() == std::io::ErrorKind::NotFound {
                    t!("ssh.err.key_not_found")
                } else {
                    t!("ssh.err.key_unreadable")
                };
                ConnectError::new(ErrorKind::KeyFile, headline)
                    .hint(t!("ssh.hint.key_file"))
                    .detail(label.clone(), &shown)
                    .detail(t!("ssh.detail.error"), &e)
            })?;
            (Zeroizing::new(text), shown)
        }
        KeySource::Imported => {
            let shown = t!("ssh.fallback.method_imported").to_string();
            let stored = saved_secret(owner, SecretKind::PrivateKey)
                .await
                .map_err(|e| match e.downcast_ref::<hello::Denied>() {
                    Some(denied) => hello_denied(denied),
                    None => ConnectError::new(ErrorKind::KeyFile, t!("ssh.err.key_store"))
                        .detail(label.clone(), &shown)
                        .detail(t!("ssh.detail.error"), e),
                })?;
            let text = stored.ok_or_else(|| {
                ConnectError::new(ErrorKind::KeyFile, t!("ssh.err.key_missing"))
                    .hint(t!("ssh.hint.key_missing"))
                    .detail(label.clone(), &shown)
            })?;
            (text, shown)
        }
    };
    let key = load_key(
        &text,
        &source_text,
        owner,
        opts.remember_unlocked_keys,
        events,
    )
    .await?;
    let is_rsa = key.algorithm().is_rsa();
    let mut rsa = RsaHash::default();
    let tried = rsa.first(is_rsa);
    why.offering(key.public_key().key_data(), tried);
    let r = h
        .authenticate_publickey(user, PrivateKeyWithHashAlg::new(key.clone(), tried))
        .await
        .map_err(|e| ConnectError::lost(&e))?;
    if is_rsa
        && refused(&r)
        && let Some(hash) = rsa.retry(h, tried).await
    {
        why.offering(key.public_key().key_data(), hash);
        return h
            .authenticate_publickey(user, PrivateKeyWithHashAlg::new(key, hash))
            .await
            .map(Some)
            .map_err(|e| ConnectError::lost(&e));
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
/// `source`: path or "imported key", for the error details.
async fn load_key(
    text: &str,
    source: &str,
    owner: Uuid,
    remember: bool,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<Arc<PrivateKey>, ConnectError> {
    let text = Arc::new(Zeroizing::new(text.trim().replace("\r\n", "\n")));
    match decode(text.clone(), None).await {
        Ok(k) => return Ok(Arc::new(k)),
        Err(KeyError::KeyIsEncrypted) => {}
        Err(e) => return Err(key_format_error(&text, source, &e)),
    }
    // Windows Hello cancelled for the cached key: no second prompt for the
    // saved passphrase, ask for it instead.
    let mut hello_refused = false;
    if remember {
        let t = text.clone();
        match blocking(move || key_cache::get(owner, &t)).await {
            Some(Ok(Some(k))) => return Ok(k),
            Some(Ok(None)) | None => {}
            Some(Err(_)) => hello_refused = true,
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
    let mut stored_tried = false;
    if !hello_refused && let Ok(Some(stored)) = saved_secret(owner, SecretKind::Passphrase).await {
        stored_tried = true;
        if let Ok(k) = decode(text.clone(), Some(stored)).await {
            return Ok(unlocked(k));
        }
    }
    let details = |attempts: usize| {
        vec![
            (t!("ssh.detail.key_file").to_string(), source.to_string()),
            (t!("ssh.detail.attempts").to_string(), attempts.to_string()),
            (
                t!("ssh.detail.saved_passphrase").to_string(),
                yes_no(stored_tried),
            ),
        ]
    };
    for n in 0..PROMPT_ATTEMPTS {
        let pass = ask(events, |reply| SessionEvent::NeedPassphrase { reply })
            .await
            .map_err(|e| e.details(details(n)))?;
        if let Ok(k) = decode(text.clone(), Some(pass)).await {
            return Ok(unlocked(k));
        }
    }
    Err(
        ConnectError::new(ErrorKind::WrongPassphrase, t!("ssh.err.wrong_passphrase"))
            .hint(t!("ssh.hint.wrong_passphrase"))
            .details(details(PROMPT_ATTEMPTS)),
    )
}

/// The private key text could not be parsed: which format it looks like
/// and what to do. Only the format's header goes into the details.
fn key_format_error(text: &str, source: &str, e: &KeyError) -> ConnectError {
    let (format, hint) = key_format(text);
    let format = format.map_or_else(|| t!("ssh.detail.unknown").to_string(), str::to_string);
    ConnectError::new(ErrorKind::KeyFile, t!("ssh.err.key_format"))
        .hint(hint)
        .detail(t!("ssh.detail.key_file"), source)
        .detail(t!("ssh.detail.key_format"), format)
        .detail(t!("ssh.detail.error"), e)
}

/// Format a key text looks like (`None`: unknown) and the matching advice.
fn key_format(text: &str) -> (Option<&'static str>, String) {
    let t = text.trim_start();
    let has = |marker: &str| t.contains(marker);
    let hint = |key: &str| t!(key).to_string();
    if t.starts_with("PuTTY-User-Key-File") {
        return (Some("PuTTY (.ppk)"), hint("ssh.hint.key_ppk"));
    }
    if has("BEGIN SSH2 ENCRYPTED PRIVATE KEY") {
        return (Some("SSH.com / SECSH"), hint("ssh.hint.key_convert"));
    }
    if has("BEGIN SSH2 PUBLIC KEY") || ["ssh-", "ecdsa-", "sk-"].iter().any(|p| t.starts_with(p)) {
        return (Some("public key"), hint("ssh.hint.key_public"));
    }
    let pem = [
        ("BEGIN OPENSSH PRIVATE KEY", "OpenSSH"),
        ("BEGIN RSA PRIVATE KEY", "PEM (PKCS#1, RSA)"),
        ("BEGIN EC PRIVATE KEY", "PEM (EC)"),
        ("BEGIN DSA PRIVATE KEY", "PEM (DSA)"),
        ("BEGIN ENCRYPTED PRIVATE KEY", "PKCS#8 (encrypted)"),
        ("BEGIN PRIVATE KEY", "PKCS#8"),
    ];
    match pem.iter().find(|(m, _)| has(m)) {
        Some((_, name)) => (Some(name), hint("ssh.hint.key_damaged")),
        None => (None, hint("ssh.hint.key_convert")),
    }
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
) -> Result<Option<AuthResult>, ConnectError> {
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

/// What the password attempts saw, for the error details.
#[derive(Default)]
struct PwState {
    /// The server wants keyboard-interactive instead of "password".
    kbd: bool,
    /// Methods the server still accepted after the last attempt.
    remaining: Vec<String>,
}

async fn password_auth<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    host: &str,
    owner: Uuid,
    saved: bool,
    reason: Option<AuthFallback>,
    events: &mpsc::Sender<SessionEvent>,
) -> Result<(), ConnectError> {
    let mut st = PwState::default();
    let mut saved_tried = false;
    if saved && let Ok(Some(stored)) = saved_secret(owner, SecretKind::Password).await {
        saved_tried = true;
        if try_password(h, user, &stored, &mut st).await? {
            return Ok(());
        }
    }
    let details = |attempts: usize, st: &PwState| {
        let mut e = ConnectError::new(ErrorKind::AuthFailed, "");
        if let Some(why) = &reason {
            e = e.details(why.pairs());
        }
        let method = if st.kbd {
            "keyboard-interactive"
        } else {
            "password"
        };
        e.context(t!("ssh.detail.host"), host)
            .context(t!("ssh.detail.user"), user)
            .detail(t!("ssh.detail.password_method"), method)
            .detail(t!("ssh.detail.attempts"), attempts)
            .detail(t!("ssh.detail.saved_password"), yes_no(saved_tried))
            .set(t!("ssh.detail.remaining"), methods_text(&st.remaining))
            .details
    };
    for n in 0..PROMPT_ATTEMPTS {
        let r = reason.clone();
        let pw = ask(events, |reply| SessionEvent::NeedPassword {
            reply,
            reason: r,
        })
        .await
        .map_err(|e| {
            let e = e.details(details(n, &st));
            match &reason {
                Some(why) => e.hint(why.headline()),
                None => e,
            }
        })?;
        if try_password(h, user, &pw, &mut st).await? {
            return Ok(());
        }
    }
    Err(ConnectError::new(
        ErrorKind::WrongPassword,
        t!("ssh.err.wrong_password", user = user),
    )
    .hint(t!("ssh.hint.wrong_password"))
    .details(details(PROMPT_ATTEMPTS, &st)))
}

/// One password attempt. Uses the "password" method until the server says
/// it does not take it but offers keyboard-interactive (sshd with
/// `PasswordAuthentication no`, FreeBSD's default and many PAM setups);
/// from then on (`st.kbd`) the password answers the keyboard-interactive prompt.
async fn try_password<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    pw: &str,
    st: &mut PwState,
) -> Result<bool, ConnectError> {
    if !st.kbd {
        match h
            .authenticate_password(user, pw)
            .await
            .map_err(|e| ConnectError::lost(&e))?
        {
            AuthResult::Success => return Ok(true),
            AuthResult::Failure {
                remaining_methods, ..
            } => {
                st.remaining = remaining_methods
                    .iter()
                    .map(|m| <&str>::from(m).to_string())
                    .collect();
                if remaining_methods.contains(&MethodKind::Password)
                    || !remaining_methods.contains(&MethodKind::KeyboardInteractive)
                {
                    return Ok(false);
                }
                st.kbd = true;
            }
        }
    }
    keyboard_interactive(h, user, pw, st).await
}

/// Keyboard-interactive login answering password prompts with `pw`.
/// Other prompts (echoed ones such as one-time codes) are not supported.
async fn keyboard_interactive<H: Handler>(
    h: &mut Handle<H>,
    user: &str,
    pw: &str,
    st: &mut PwState,
) -> Result<bool, ConnectError> {
    let mut r = h
        .authenticate_keyboard_interactive_start(user, None::<String>)
        .await
        .map_err(|e| ConnectError::lost(&e))?;
    // PAM may send an empty info request around the password prompt.
    for _ in 0..4 {
        r = match r {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods, ..
            } => {
                st.remaining = remaining_methods
                    .iter()
                    .map(|m| <&str>::from(m).to_string())
                    .collect();
                return Ok(false);
            }
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                if prompts.len() > 1 || prompts.iter().any(|p| p.echo) {
                    // Prompt texts come from the server: no secret in them.
                    let asked: Vec<String> = prompts
                        .iter()
                        .map(|p| p.prompt.trim().to_string())
                        .collect();
                    return Err(ConnectError::new(
                        ErrorKind::AuthFailed,
                        t!("ssh.err.kbd_unsupported"),
                    )
                    .hint(t!("ssh.hint.kbd_unsupported"))
                    .detail(t!("ssh.detail.user"), user)
                    .detail(t!("ssh.detail.prompts"), asked.join(" | ")));
                }
                let answers = prompts.iter().map(|_| pw.to_string()).collect();
                h.authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(|e| ConnectError::lost(&e))?
            }
        };
    }
    Ok(false)
}

/// Runs `f` on the blocking pool: the Windows Hello gate inside the secret
/// reads may show a prompt and wait for the user. `None`: the task died.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

/// A saved secret (`secrets::get`, Windows Hello gated), read off the
/// async workers.
async fn saved_secret(owner: Uuid, kind: SecretKind) -> anyhow::Result<Option<Zeroizing<String>>> {
    blocking(move || secrets::get(owner, kind))
        .await
        .unwrap_or_else(|| Err(anyhow::anyhow!("secret read failed")))
}

/// Windows Hello kept a saved secret back that the login cannot do without.
fn hello_denied(denied: &hello::Denied) -> ConnectError {
    let kind = match denied {
        hello::Denied::Cancelled => ErrorKind::AuthCancelled,
        hello::Denied::Failed(_) => ErrorKind::AuthFailed,
    };
    ConnectError::new(kind, denied.to_string()).hint(t!("hello.hint"))
}

/// Sends a prompt and waits for the answer. `None` or a dropped reply cancels.
async fn ask(
    events: &mpsc::Sender<SessionEvent>,
    make: impl FnOnce(oneshot::Sender<Option<Zeroizing<String>>>) -> SessionEvent,
) -> Result<Zeroizing<String>, ConnectError> {
    let (tx, rx) = oneshot::channel();
    let cancelled = || ConnectError::new(ErrorKind::AuthCancelled, t!("ssh.err.auth_cancelled"));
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

#[cfg(test)]
mod tests {
    use super::{is_network_path, reaches_network};
    use std::path::Path;

    #[test]
    fn network_paths() {
        for p in [
            r"\\server\share\id",
            r"\\?\UNC\server\share\id",
            r"\\.\pipe\x",
            "//server/share/id",
        ] {
            assert!(is_network_path(Path::new(p)), "{p}");
        }
        for p in [
            r"C:\Users\a\.ssh\id",
            r"\\?\C:\long\id",
            r"Z:\keys\id",
            "id",
        ] {
            assert!(!is_network_path(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn symlink_to_a_share_counts() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("id");
        // Creating symlinks needs developer mode or admin on Windows.
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(r"\\server\share\id", &link);
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink("//server/share/id", &link);
        if made.is_err() {
            return;
        }
        assert!(reaches_network(&link));
        let plain = dir.path().join("plain");
        std::fs::write(&plain, "x").unwrap();
        assert!(!reaches_network(&plain));
    }
}
