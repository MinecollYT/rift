//! Effective login of a connection (its identity or its own credentials)
//! and which secrets a login keeps in Credential Manager.
//!
//! The profile file holds only what is *not* secret: user name, kind of
//! login and whether a secret is saved. The secrets themselves are in
//! `secrets`, under the id that [`resolve`] returns as the owner. When a
//! login changes, [`clean_up`] deletes the secrets it does not need any more.

use uuid::Uuid;

use crate::model::{Auth, Connection, Credentials, Identity, KeySource, Login};
use crate::secrets::{self, SecretKind};

/// What a connect uses: the login and the id its secrets are stored under
/// (the identity's id, or the connection's id for own credentials).
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub owner: Uuid,
    pub login: Login,
}

/// The login of `conn`. A missing identity (hand-edited file) acts as own
/// credentials without user name: both are asked on connect.
pub fn resolve(conn: &Connection, identities: &[Identity]) -> Resolved {
    match &conn.credentials {
        Credentials::Identity { id } => match identities.iter().find(|i| i.id == *id) {
            Some(ident) => Resolved {
                owner: ident.id,
                login: ident.login.clone(),
            },
            None => Resolved {
                owner: conn.id,
                login: Login::default(),
            },
        },
        Credentials::Own(login) => Resolved {
            owner: conn.id,
            login: login.clone(),
        },
    }
}

/// Whether `login` can log in to FTP, which knows only user name and
/// password: password logins (saved or asked), not keys or the agent.
pub fn ftp_usable(login: &Login) -> bool {
    matches!(login.auth, Auth::Password { .. })
}

/// The login of an FTP connection. Like [`resolve`], but an identity
/// without a password (switched to a key after it was picked) is not used:
/// its user name stays and the password is asked on connect. Its secrets
/// are never read for FTP.
pub fn resolve_ftp(conn: &Connection, identities: &[Identity]) -> Resolved {
    let r = resolve(conn, identities);
    if ftp_usable(&r.login) {
        return r;
    }
    Resolved {
        owner: conn.id,
        login: Login {
            username: r.login.username,
            auth: Auth::Password { save: false },
            public_key: None,
        },
    }
}

/// User name of `conn` for display ("user@host"); empty if none is set.
pub fn username<'a>(conn: &'a Connection, identities: &'a [Identity]) -> &'a str {
    match &conn.credentials {
        Credentials::Identity { id } => identities
            .iter()
            .find(|i| i.id == *id)
            .map_or("", |i| i.login.username.as_str()),
        Credentials::Own(login) => &login.username,
    }
}

/// Secret kinds that `auth` may have stored under its owner. A key file
/// stays where it is, so only an imported key counts as a stored secret.
pub fn secret_kinds(auth: &Auth) -> Vec<SecretKind> {
    match auth {
        Auth::Password { save: true } => vec![SecretKind::Password],
        Auth::Password { save: false } | Auth::Agent => Vec::new(),
        Auth::Key {
            source,
            save_passphrase,
        } => {
            let mut v = Vec::new();
            if *source == KeySource::Imported {
                v.push(SecretKind::PrivateKey);
            }
            if *save_passphrase {
                v.push(SecretKind::Passphrase);
            }
            v
        }
    }
}

/// Secrets `old` kept that `new` does not use any more (auth kind changed,
/// saving turned off). `None` for `new`: the login goes away entirely.
pub fn stale_secrets(old: &Auth, new: Option<&Auth>) -> Vec<SecretKind> {
    let keep = new.map(secret_kinds).unwrap_or_default();
    secret_kinds(old)
        .into_iter()
        .filter(|k| !keep.contains(k))
        .collect()
}

/// Deletes the secrets of `owner` that `old` kept and `new` does not use.
pub fn clean_up(owner: Uuid, old: &Auth, new: Option<&Auth>) -> anyhow::Result<()> {
    for kind in stale_secrets(old, new) {
        secrets::delete(owner, kind)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(source: KeySource, save_passphrase: bool) -> Auth {
        Auth::Key {
            source,
            save_passphrase,
        }
    }

    #[test]
    fn identity_credentials_resolve_to_the_identity() {
        let ident = Identity {
            login: Login {
                username: "deploy".into(),
                auth: Auth::Agent,
                public_key: None,
            },
            ..Identity::default()
        };
        let conn = Connection {
            credentials: Credentials::Identity { id: ident.id },
            ..Connection::default()
        };
        let r = resolve(&conn, std::slice::from_ref(&ident));
        assert_eq!(r.owner, ident.id);
        assert_eq!(r.login, ident.login);
        assert_eq!(username(&conn, std::slice::from_ref(&ident)), "deploy");
    }

    #[test]
    fn own_credentials_resolve_to_the_connection() {
        let login = Login {
            username: "pi".into(),
            auth: Auth::Password { save: true },
            public_key: None,
        };
        let conn = Connection {
            credentials: Credentials::Own(login.clone()),
            ..Connection::default()
        };
        let r = resolve(&conn, &[Identity::default()]);
        assert_eq!(r.owner, conn.id);
        assert_eq!(r.login, login);
        assert_eq!(username(&conn, &[]), "pi");
    }

    #[test]
    fn ftp_uses_password_identities_only() {
        let pw = Identity {
            login: Login {
                username: "web".into(),
                auth: Auth::Password { save: true },
                public_key: None,
            },
            ..Identity::default()
        };
        let keyed = Identity {
            login: Login {
                username: "deploy".into(),
                auth: key(KeySource::Imported, true),
                public_key: Some("ssh-ed25519 AAAA".into()),
            },
            ..Identity::default()
        };
        assert!(ftp_usable(&pw.login));
        assert!(!ftp_usable(&keyed.login));
        assert!(!ftp_usable(&Login {
            auth: Auth::Agent,
            ..Login::default()
        }));
        let ids = [pw.clone(), keyed.clone()];
        let conn = |id| Connection {
            protocol: crate::model::Protocol::Ftps,
            credentials: Credentials::Identity { id },
            ..Connection::default()
        };
        // A password identity: its own id, so its saved password is used.
        let c = conn(pw.id);
        assert_eq!(resolve_ftp(&c, &ids), resolve(&c, &ids));
        assert_eq!(resolve_ftp(&c, &ids).owner, pw.id);
        // A key identity: never its secrets, the password is asked.
        let c = conn(keyed.id);
        let r = resolve_ftp(&c, &ids);
        assert_eq!(r.owner, c.id);
        assert_eq!(r.login.username, "deploy");
        assert_eq!(r.login.auth, Auth::Password { save: false });
        assert!(secret_kinds(&r.login.auth).is_empty());
    }

    #[test]
    fn missing_identity_asks_for_everything() {
        let conn = Connection {
            credentials: Credentials::Identity { id: Uuid::new_v4() },
            ..Connection::default()
        };
        let r = resolve(&conn, &[]);
        assert_eq!(r.owner, conn.id);
        assert_eq!(r.login, Login::default());
        assert_eq!(username(&conn, &[]), "");
    }

    #[test]
    fn switching_auth_kind_drops_the_old_secrets() {
        let pw = Auth::Password { save: true };
        let imported = key(KeySource::Imported, true);
        let file = key(
            KeySource::File {
                path: "C:/k".into(),
            },
            false,
        );
        assert_eq!(stale_secrets(&pw, Some(&imported)), [SecretKind::Password]);
        assert_eq!(
            stale_secrets(&imported, Some(&Auth::Agent)),
            [SecretKind::PrivateKey, SecretKind::Passphrase]
        );
        // Imported to file: the stored key goes, the passphrase was not saved.
        assert_eq!(
            stale_secrets(&imported, Some(&file)),
            [SecretKind::PrivateKey, SecretKind::Passphrase]
        );
        // Same kind, saving still on: nothing to delete.
        assert!(stale_secrets(&pw, Some(&pw)).is_empty());
        assert!(stale_secrets(&imported, Some(&imported)).is_empty());
        // Saving turned off.
        assert_eq!(
            stale_secrets(&pw, Some(&Auth::Password { save: false })),
            [SecretKind::Password]
        );
        // Removed entirely.
        assert_eq!(
            stale_secrets(&imported, None),
            [SecretKind::PrivateKey, SecretKind::Passphrase]
        );
        assert!(stale_secrets(&Auth::Agent, None).is_empty());
    }

    #[test]
    fn clean_up_deletes_only_stale_secrets() {
        let owned = secrets::TestSecrets::default();
        let owner = owned.own(Uuid::new_v4());
        let v = zeroize::Zeroizing::new("s3cret".to_string());
        secrets::put(owner, SecretKind::Password, &v).unwrap();
        secrets::put(owner, SecretKind::PrivateKey, &v).unwrap();
        clean_up(
            owner,
            &Auth::Password { save: true },
            Some(&key(KeySource::Imported, false)),
        )
        .unwrap();
        assert!(secrets::get(owner, SecretKind::Password).unwrap().is_none());
        assert!(
            secrets::get(owner, SecretKind::PrivateKey)
                .unwrap()
                .is_some()
        );
    }
}
