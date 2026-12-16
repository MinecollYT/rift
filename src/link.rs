//! The parser for addresses the user types into quick connect and for `ssh://`
//! links that come from outside.
//!
//! Accepted are `user@host:port` (user and port optional), `sftp://` addresses
//! for a connection without a terminal, and `ssh://[user[;params]@]host[:port]`
//! as in RFC 3986 and draft-ietf-secsh-scp-sftp-ssh-uri. Any web page can offer
//! a link, so its content is not trusted: whatever looks unusual is rejected
//! instead of guessed at, and the app asks before it connects. The host only
//! ever goes to the TCP connect, never to a shell.

use std::net::{Ipv4Addr, Ipv6Addr};

use crate::model::{Connection, Identity, Profile, Settings};
use crate::term::hex_byte;

/// Longest accepted input in bytes. The single-instance pipe uses the same
/// limit.
pub const MAX_LEN: usize = 512;
/// Longest accepted user name in characters.
const MAX_USER: usize = 64;
/// Longest host name DNS allows, in bytes.
const MAX_HOST: usize = 253;
/// Longest part of a host name between two dots, also from DNS.
const MAX_LABEL: usize = 63;
const SSH_SCHEME: &str = "ssh://";
const SFTP_SCHEME: &str = "sftp://";

/// Where to connect, as typed. Parts that were left out are `None` and take the
/// defaults from the settings when connecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSpec {
    pub user: Option<String>,
    /// Host name in lower case, or an IP address. IPv6 is without brackets.
    pub host: String,
    pub port: Option<u16>,
    /// Typed as `sftp://`: a files-only SFTP connection, no terminal.
    pub sftp: bool,
}

/// Why an input was rejected. [`Self::key`] gives the message for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    /// Longer than [`MAX_LEN`].
    TooLong,
    /// Holds a control character or white space.
    BadChar,
    /// A scheme other than `ssh://` and `sftp://`, or a link with a path, query
    /// or fragment.
    BadUrl,
    /// Written as `user:password@`. Rift never takes a secret out of an
    /// address.
    Password,
    /// See [`valid_user`].
    BadUser,
    /// Neither a host name ([`valid_host`]) nor an IP address.
    BadHost,
    /// Not a number from 1 to 65535.
    BadPort,
}

impl ParseError {
    /// Locale key of the message.
    pub fn key(self) -> &'static str {
        match self {
            Self::Empty => "quick.error.empty",
            Self::TooLong => "quick.error.too_long",
            Self::BadChar => "quick.error.bad_char",
            Self::BadUrl => "quick.error.bad_url",
            Self::Password => "quick.error.password",
            Self::BadUser => "quick.error.bad_user",
            Self::BadHost => "quick.error.bad_host",
            Self::BadPort => "quick.error.bad_port",
        }
    }
}

/// Whether `s` is meant as an `ssh://` link, in any case. Only `ssh:` is
/// compared, so a mistyped link such as `ssh:/host` gets the message about bad
/// links and is not taken for a host named `ssh`.
pub fn is_link(s: &str) -> bool {
    s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("ssh:"))
}

/// Parses what was typed into quick connect, or an `ssh://` link. White space
/// around the input is ignored.
pub fn parse(input: &str) -> Result<HostSpec, ParseError> {
    if input.len() > MAX_LEN {
        return Err(ParseError::TooLong);
    }
    let s = input.trim();
    if s.is_empty() {
        return Err(ParseError::Empty);
    }
    if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ParseError::BadChar);
    }
    if is_link(s) {
        parse_url(s, SSH_SCHEME.len())
    } else if is_sftp(s) {
        parse_url(s, SFTP_SCHEME.len()).map(|spec| HostSpec { sftp: true, ..spec })
    } else if s.contains("://") {
        Err(ParseError::BadUrl)
    } else {
        parse_plain(s)
    }
}

/// Whether `s` starts with `sftp://`, in any case. This only comes from quick
/// connect, because Rift registers no handler for `sftp://` links.
fn is_sftp(s: &str) -> bool {
    s.get(..SFTP_SCHEME.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(SFTP_SCHEME))
}

/// Parses `ssh://[user[;params]@]host[:port][/]`, or the same with `sftp://`.
/// `scheme` is the length of the `scheme://` the caller recognized.
fn parse_url(s: &str, scheme: usize) -> Result<HostSpec, ParseError> {
    let rest = s
        // `is_link` only looked at `ssh:`, so check that `//` really follows.
        // `get` also returns `None` inside of a multi-byte character.
        .get(..scheme)
        .filter(|p| p.ends_with("://"))
        .map(|_| &s[scheme..])
        .ok_or(ParseError::BadUrl)?;
    if rest.contains(['?', '#']) {
        return Err(ParseError::BadUrl);
    }
    // A single slash at the end is common and harmless; any other path is not.
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.contains('/') {
        return Err(ParseError::BadUrl);
    }
    let (user, hostport) = split_user(authority)?;
    let user = match user {
        // Connection parameters (`;fingerprint=...`) are ignored: a link
        // never decides which host key is trusted.
        Some(u) => {
            let name = u.split(';').next().unwrap_or_default();
            Some(percent_decode(name).ok_or(ParseError::BadUser)?)
        }
        None => None,
    };
    finish(user, hostport)
}

/// Parses input without a scheme: `[user@]host[:port]`, where an IPv6 address
/// needs brackets if a port follows.
fn parse_plain(s: &str) -> Result<HostSpec, ParseError> {
    let (user, hostport) = split_user(s)?;
    finish(user.map(str::to_string), hostport)
}

/// Splits off the part before the last `@`. Neither a user name nor a host may
/// contain one, so a second `@` is an error.
fn split_user(s: &str) -> Result<(Option<&str>, &str), ParseError> {
    match s.rsplit_once('@') {
        Some((user, host)) => {
            if user.contains('@') {
                return Err(ParseError::BadUser);
            }
            // Only before the parameters: `;fingerprint=SHA256:...` may hold a
            // colon.
            if user.split(';').next().unwrap_or_default().contains(':') {
                return Err(ParseError::Password);
            }
            Ok((Some(user), host))
        }
        None => Ok((None, s)),
    }
}

/// The last step of both forms: checks the user, splits the host from the port
/// and checks them too.
fn finish(user: Option<String>, hostport: &str) -> Result<HostSpec, ParseError> {
    if let Some(u) = &user
        && !valid_user(u)
    {
        return Err(ParseError::BadUser);
    }
    let (host, port) = split_port(hostport)?;
    Ok(HostSpec {
        user,
        host,
        port,
        sftp: false,
    })
}

/// Splits `s` into host and port. An IPv6 address needs brackets when a port
/// follows, because its own colons could not be told apart from the port's.
fn split_port(s: &str) -> Result<(String, Option<u16>), ParseError> {
    if let Some(rest) = s.strip_prefix('[') {
        let (addr, after) = rest.split_once(']').ok_or(ParseError::BadHost)?;
        let ip: Ipv6Addr = addr.parse().map_err(|_| ParseError::BadHost)?;
        let port = match after {
            "" => None,
            p => Some(parse_port(p.strip_prefix(':').ok_or(ParseError::BadHost)?)?),
        };
        return Ok((ip.to_string(), port));
    }
    if s.matches(':').count() > 1 {
        // Bare IPv6 without port (`fe80::1`).
        let ip: Ipv6Addr = s.parse().map_err(|_| ParseError::BadHost)?;
        return Ok((ip.to_string(), None));
    }
    let (host, port) = match s.split_once(':') {
        Some((h, p)) => (h, Some(parse_port(p)?)),
        None => (s, None),
    };
    if !valid_host(host) {
        return Err(ParseError::BadHost);
    }
    Ok((host.to_ascii_lowercase(), port))
}

/// Digits only: `u16::from_str` alone would also accept a leading `+`.
fn parse_port(p: &str) -> Result<u16, ParseError> {
    if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ParseError::BadPort);
    }
    match p.parse::<u16>() {
        Ok(0) | Err(_) => Err(ParseError::BadPort),
        Ok(n) => Ok(n),
    }
}

/// Whether `u` can be a user name: letters of any language, digits and `._-+$`,
/// and a backslash for Windows domain accounts (`DOMAIN\name`). It must not
/// start with `-`, so it can never be read as a command line option.
fn valid_user(u: &str) -> bool {
    !u.is_empty()
        && u.chars().count() <= MAX_USER
        && !u.starts_with('-')
        && u.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '$' | '\\'))
        && !u.chars().any(char::is_control)
}

/// Whether `h` is an IPv4 address or a host name in ASCII. International names
/// have to be typed in their `xn--` form. Underscores are not valid in DNS host
/// names but do occur in local networks.
fn valid_host(h: &str) -> bool {
    if h.is_empty() || h.len() > MAX_HOST || h.starts_with(['-', '.']) {
        return false;
    }
    if h.parse::<Ipv4Addr>().is_ok() {
        return true;
    }
    h.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= MAX_LABEL
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

/// Decodes `%XX` in the user name of a link. `None` if an escape is broken or
/// the result is not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(hex_byte(b.get(i + 1..i + 3)?)?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

impl HostSpec {
    /// The host as it is shown and written in addresses: IPv6 in brackets.
    fn host_display(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        }
    }

    /// The address with only the parts that were typed, for the quick connect
    /// history. [`parse`] gives the same value for it again. A scheme is only
    /// written where that needs it: for SFTP, and for a host named `ssh` with a
    /// port, because [`is_link`] would take a plain `ssh:22` for a broken link.
    pub fn canonical(&self) -> String {
        let mut s = String::new();
        if self.sftp {
            s.push_str(SFTP_SCHEME);
        }
        if let Some(u) = &self.user {
            s.push_str(u);
            s.push('@');
        }
        s.push_str(&self.host_display());
        if let Some(p) = self.port {
            s.push_str(&format!(":{p}"));
        }
        if is_link(&s) {
            s.insert_str(0, SSH_SCHEME);
        }
        s
    }

    /// The user, or the default user from the settings. May be empty; then Rift
    /// asks for the name when it connects.
    pub fn user_or(&self, settings: &Settings) -> String {
        self.user
            .clone()
            .unwrap_or_else(|| settings.default_user.trim().to_string())
    }

    /// The port, or the default port from the settings.
    pub fn port_or(&self, settings: &Settings) -> u16 {
        self.port.unwrap_or(settings.default_port.max(1))
    }

    /// `user@host:port` with the defaults filled in. The dialog that asks
    /// before opening a link shows this, so the user sees where it really goes.
    pub fn effective(&self, settings: &Settings) -> String {
        let user = self.user_or(settings);
        let host = self.host_display();
        let port = self.port_or(settings);
        let scheme = if self.sftp { SFTP_SCHEME } else { "" };
        if user.is_empty() {
            format!("{scheme}{host}:{port}")
        } else {
            format!("{scheme}{user}@{host}:{port}")
        }
    }

    /// The saved connections that lead to the same place, so they can be
    /// offered instead of a new one. The host (in any case) and the port must
    /// be equal. If the address or the settings name a user, that must be equal
    /// too, otherwise any user fits. `sftp://` only finds SFTP connections,
    /// everything else only SSH connections.
    pub fn matches<'a>(&self, profile: &'a Profile, settings: &Settings) -> Vec<&'a Connection> {
        let port = self.port_or(settings);
        let user = self.user_or(settings);
        profile
            .connections
            .iter()
            .filter(|c| {
                if self.sftp {
                    c.protocol.is_sftp()
                } else {
                    c.protocol.is_ssh()
                }
            })
            .filter(|c| c.port == port && c.host.trim().eq_ignore_ascii_case(&self.host))
            .filter(|c| user.is_empty() || saved_user(c, &profile.identities) == user)
            .collect()
    }
}

/// The user name of a saved connection, which may come from its identity.
fn saved_user<'a>(c: &'a Connection, identities: &'a [Identity]) -> &'a str {
    crate::credentials::username(c, identities).trim()
}

/// Puts `entry` at the top of the quick connect history. An older entry for the
/// same address (in any case) goes away, and at most `max` entries stay.
pub fn push_history(history: &mut Vec<String>, entry: String, max: usize) {
    history.retain(|e| !e.eq_ignore_ascii_case(&entry));
    history.insert(0, entry);
    history.truncate(max);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Credentials, Login};

    fn spec(user: Option<&str>, host: &str, port: Option<u16>) -> HostSpec {
        HostSpec {
            user: user.map(str::to_string),
            host: host.into(),
            port,
            sftp: false,
        }
    }

    #[test]
    fn plain_forms() {
        assert_eq!(parse("host"), Ok(spec(None, "host", None)));
        assert_eq!(
            parse("  root@Box.LAN:2222 "),
            Ok(spec(Some("root"), "box.lan", Some(2222)))
        );
        assert_eq!(parse("10.0.0.1:22"), Ok(spec(None, "10.0.0.1", Some(22))));
        assert_eq!(parse("a@[::1]:22"), Ok(spec(Some("a"), "::1", Some(22))));
        assert_eq!(parse("[fe80::1]"), Ok(spec(None, "fe80::1", None)));
        assert_eq!(parse("fe80::1"), Ok(spec(None, "fe80::1", None)));
        assert_eq!(parse("dom\\user@h"), Ok(spec(Some("dom\\user"), "h", None)));
        assert_eq!(
            parse("my_host-1.example.com"),
            Ok(spec(None, "my_host-1.example.com", None))
        );
    }

    #[test]
    fn url_forms() {
        assert_eq!(parse("ssh://host"), Ok(spec(None, "host", None)));
        assert_eq!(
            parse("SSH://u@h:2200/"),
            Ok(spec(Some("u"), "h", Some(2200)))
        );
        assert_eq!(
            parse(
                "ssh://user;fingerprint=ssh-dss-c1-b1-30-29-d7-b8-de-6c-97-77-10-d7-46-41-63-87@host.example.com"
            ),
            Ok(spec(Some("user"), "host.example.com", None))
        );
        assert_eq!(
            parse("ssh://[2001:db8::1]:22"),
            Ok(spec(None, "2001:db8::1", Some(22)))
        );
        assert_eq!(parse("ssh://j%2Edoe@h"), Ok(spec(Some("j.doe"), "h", None)));
    }

    #[test]
    fn sftp_forms() {
        let sftp = |user: Option<&str>, host: &str, port: Option<u16>| HostSpec {
            sftp: true,
            ..spec(user, host, port)
        };
        assert_eq!(
            parse("sftp://deploy@Files.LAN:2222"),
            Ok(sftp(Some("deploy"), "files.lan", Some(2222)))
        );
        assert_eq!(parse("SFTP://h/"), Ok(sftp(None, "h", None)));
        assert_eq!(parse("sftp://[::1]"), Ok(sftp(None, "::1", None)));
        // ssh:// stays a terminal.
        assert!(!parse("ssh://h").unwrap().sftp);
        assert_eq!(parse("sftp://u:pw@h"), Err(ParseError::Password));
        assert_eq!(parse("sftp://h/etc"), Err(ParseError::BadUrl));
        assert_eq!(parse("sftp://h?x"), Err(ParseError::BadUrl));
        assert_eq!(
            parse("sftp://-oProxyCommand=calc"),
            Err(ParseError::BadHost)
        );
        assert!(parse("sftp:/h").is_err());
        assert_eq!(parse("ftp://h"), Err(ParseError::BadUrl));
        // No handler is registered for it: never a start argument.
        assert!(!is_link("sftp://h"));
        let s = sftp(Some("u"), "h", Some(2200));
        assert_eq!(s.canonical(), "sftp://u@h:2200");
        assert_eq!(parse(&s.canonical()), Ok(s));
    }

    #[test]
    fn sftp_matches_only_sftp_connections() {
        use crate::model::Protocol;
        let mk = |p: Protocol| Connection {
            host: "h".into(),
            port: 22,
            protocol: p,
            ..Connection::default()
        };
        let profile = Profile {
            connections: vec![mk(Protocol::Ssh), mk(Protocol::Sftp)],
            ..Profile::default()
        };
        let settings = Settings::default();
        let ssh = parse("h").unwrap().matches(&profile, &settings);
        assert_eq!(ssh.len(), 1);
        assert_eq!(ssh[0].protocol, Protocol::Ssh);
        let sftp = parse("sftp://h").unwrap().matches(&profile, &settings);
        assert_eq!(sftp.len(), 1);
        assert_eq!(sftp[0].protocol, Protocol::Sftp);
    }

    #[test]
    fn evil_inputs_are_rejected() {
        use ParseError::*;
        let cases: &[(&str, ParseError)] = &[
            ("", Empty),
            ("   ", Empty),
            ("-oProxyCommand=calc", BadHost),
            ("ssh://-oProxyCommand=calc", BadHost),
            ("ssh://-oProxyCommand=calc@host", BadUser),
            ("-l@host", BadUser),
            ("host -p 22", BadChar),
            ("ho\nst", BadChar),
            ("host\0", BadChar),
            ("ho\u{1b}[31mst", BadChar),
            ("ho\u{85}st", BadChar),
            ("ho\u{7f}st", BadChar),
            ("ssh://h%0Aost", BadHost),
            ("ssh://u%0A@h", BadUser),
            ("ssh://u%00@h", BadUser),
            ("ssh://u%ZZ@h", BadUser),
            ("ssh://u%+1@h", BadUser),
            ("ssh://u%-0@h", BadUser),
            ("ssh://u%4@h", BadUser),
            ("ssh://u%C3@h", BadUser),
            ("user:pass@host", Password),
            ("ssh://user:pass@host", Password),
            ("ssh://host/path", BadUrl),
            ("ssh://host?x=1", BadUrl),
            ("ssh://host#frag", BadUrl),
            ("scp://host", BadUrl),
            ("ssh:host", BadUrl),
            ("http://host", BadUrl),
            ("a@b@host", BadUser),
            ("host:0", BadPort),
            ("host:65536", BadPort),
            ("host:+22", BadPort),
            ("host:-1", BadPort),
            ("host:022222", BadPort),
            ("host:", BadPort),
            ("host:22:22", BadHost),
            ("[::1", BadHost),
            ("[::1]x", BadHost),
            ("[::1%eth0]", BadHost),
            ("[evil.com]:22", BadHost),
            ("h\u{0435}st.com", BadHost), // Cyrillic e
            ("host;rm -rf", BadChar),
            ("host;id", BadHost),
            ("$(calc)", BadHost),
            ("`calc`", BadHost),
            ("host|calc", BadHost),
            ("host&calc", BadHost),
            (".host", BadHost),
            ("host..com", BadHost),
            ("@host", BadUser),
            ("u\u{202e}@host", BadUser),
        ];
        for (input, want) in cases {
            assert_eq!(parse(input), Err(*want), "{input:?}");
        }
        // Surrounding whitespace (a trailing newline from a paste) is trimmed.
        assert_eq!(parse("host\r\n"), Ok(spec(None, "host", None)));
        let long = format!("{}.com", "a".repeat(MAX_LEN));
        assert_eq!(parse(&long), Err(TooLong));
        let label = format!("{}.com", "a".repeat(64));
        assert_eq!(parse(&label), Err(BadHost));
        let user = format!("{}@h", "u".repeat(65));
        assert_eq!(parse(&user), Err(BadUser));
    }

    #[test]
    fn canonical_and_effective() {
        let s = Settings {
            default_user: "me".into(),
            default_port: 2200,
            ..Default::default()
        };
        let a = parse("[::1]").unwrap();
        assert_eq!(a.canonical(), "[::1]");
        assert_eq!(a.effective(&s), "me@[::1]:2200");
        let b = parse("ssh://root@h:22/").unwrap();
        assert_eq!(b.canonical(), "root@h:22");
        assert_eq!(parse(&b.canonical()), Ok(b.clone()));
        let none = Settings::default();
        assert_eq!(parse("h").unwrap().effective(&none), "h:22");
    }

    /// Hosts named like a scheme: the history entry must lead back to them.
    #[test]
    fn canonical_round_trips_for_hosts_named_like_a_scheme() {
        assert_eq!(parse("ssh://SSH:22").unwrap().canonical(), "ssh://ssh:22");
        for host in ["ssh", "sftp", "ssh.lan", "scp", "http"] {
            for user in ["", "u@", "ssh@"] {
                for port in ["", ":22"] {
                    for scheme in ["ssh://", "sftp://"] {
                        let spec = parse(&format!("{scheme}{user}{host}{port}")).unwrap();
                        let text = spec.canonical();
                        assert_eq!(parse(&text), Ok(spec), "{text}");
                    }
                }
            }
        }
    }

    #[test]
    fn history_is_deduplicated_and_capped() {
        let mut h = Vec::new();
        for i in 0..12 {
            push_history(&mut h, format!("h{i}"), 10);
        }
        push_history(&mut h, "H5".into(), 10);
        assert_eq!(h.len(), 10);
        assert_eq!(h[0], "H5");
        assert_eq!(h.iter().filter(|e| e.eq_ignore_ascii_case("h5")).count(), 1);
    }

    #[test]
    fn saved_connection_match() {
        let conn = |name: &str, host: &str, port: u16, user: &str| Connection {
            name: name.into(),
            host: host.into(),
            port,
            credentials: Credentials::Own(Login {
                username: user.into(),
                ..Login::default()
            }),
            ..Connection::default()
        };
        let p = Profile {
            connections: vec![
                conn("a", "Box.lan", 22, "root"),
                conn("b", "box.lan", 22, "alice"),
                conn("c", "box.lan", 2222, "root"),
            ],
            ..Profile::default()
        };
        let s = Settings::default();
        let names = |spec: &str| -> Vec<String> {
            parse(spec)
                .unwrap()
                .matches(&p, &s)
                .iter()
                .map(|c| c.name.clone())
                .collect()
        };
        assert_eq!(names("ssh://root@box.lan"), ["a"]);
        assert_eq!(names("ssh://box.lan"), ["a", "b"]);
        assert_eq!(names("ssh://root@box.lan:2222"), ["c"]);
        assert!(names("ssh://bob@box.lan").is_empty());
    }
}
