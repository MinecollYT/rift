//! Import connections from OpenSSH's `~/.ssh/config`, PuTTY saved sessions
//! and the stores of installed apps (MobaXterm, WinSCP, XPipe). Only parsing
//! and mapping live here; reading the registry and finding the apps' files
//! is in `platform`. Nothing secret is read: no passwords, no private key
//! content.
//!
//! Every source is turned into a [`Preview`]: the connections that would be
//! created ([`Candidate`]) and what was left out ([`Skipped`]). [`prepare`]
//! compares it with the open profile and links the jump hosts, the user looks
//! at the result, and [`apply`] adds the connections. `~/.ssh/config` and
//! PuTTY are handled in this file, the apps in the submodules.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use rust_i18n::t;

use uuid::Uuid;

use crate::model::{
    Auth, Connection, Credentials, Folder, Forward, ForwardKind, KeySource, Login, Profile,
    Protocol, TagColor,
};

mod mobaxterm;
mod winscp;
mod xpipe;

pub use mobaxterm::mobaxterm_file;
pub use winscp::{Value as WinscpValue, WinscpSession, winscp, winscp_ini};
pub use xpipe::xpipe;

/// Where an import comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    SshConfig,
    Putty,
    MobaXterm,
    WinScp,
    XPipe,
}

impl Source {
    /// The sources that read another app's store; their menu entries only
    /// show when [`crate::platform::import_apps_found`] finds data.
    pub const APPS: [Source; 3] = [Source::MobaXterm, Source::WinScp, Source::XPipe];

    /// Locale key of the folder the connections land in.
    fn folder_key(self) -> &'static str {
        match self {
            Source::SshConfig => "import.folder_ssh_config",
            Source::Putty => "import.folder_putty",
            Source::MobaXterm => "import.folder_mobaxterm",
            Source::WinScp => "import.folder_winscp",
            Source::XPipe => "import.folder_xpipe",
        }
    }

    /// Locale key of the "Import from ..." menu entry.
    pub fn menu_key(self) -> &'static str {
        match self {
            Source::SshConfig => "import.menu_ssh_config",
            Source::Putty => "import.menu_putty",
            Source::MobaXterm => "import.menu_mobaxterm",
            Source::WinScp => "import.menu_winscp",
            Source::XPipe => "import.menu_xpipe",
        }
    }

    /// Locale key of the preview dialog's title.
    pub fn title_key(self) -> &'static str {
        match self {
            Source::SshConfig => "import.title_ssh_config",
            Source::Putty => "import.title_putty",
            Source::MobaXterm => "import.title_mobaxterm",
            Source::WinScp => "import.title_winscp",
            Source::XPipe => "import.title_xpipe",
        }
    }

    /// Product name for messages.
    pub fn app_name(self) -> &'static str {
        match self {
            Source::SshConfig => "~/.ssh/config",
            Source::Putty => "PuTTY",
            Source::MobaXterm => "MobaXterm",
            Source::WinScp => "WinSCP",
            Source::XPipe => "XPipe",
        }
    }

    /// Name of the folder the connections land in.
    pub fn folder_name(self) -> String {
        t!(self.folder_key()).to_string()
    }

    /// The folder name in every UI language, so a re-import after a language
    /// switch reuses the existing folder instead of making a second one.
    fn folder_names(self) -> Vec<String> {
        let key = self.folder_key();
        // ponytail: matches the two shipped locales; add here when a language is added
        ["en", "de"]
            .into_iter()
            .map(|l: &str| t!(key, locale = l).to_string())
            .collect()
    }
}

/// One connection that will be created.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub host: String,
    pub port: u16,
    /// Empty: asked on connect.
    pub user: String,
    pub key_file: Option<PathBuf>,
    /// SSH unless the source says otherwise (RDP, FTP, FTPS).
    pub protocol: Protocol,
    /// Folder path below the source's folder (the app's own folders).
    pub folder: Vec<String>,
    pub color: Option<TagColor>,
    /// Unique key within the import when names may repeat (app imports);
    /// empty: the name is unique (ssh config, PuTTY).
    pub uid: String,
    /// `ProxyJump` as written; `None` = connects directly.
    pub proxy_jump: Option<String>,
    /// The hops of `proxy_jump`, outermost first. Empty while
    /// `proxy_jump` is set: it could not be parsed.
    pub hops: Vec<Hop>,
    /// Jump host the connection gets, set by [`prepare`].
    pub jump: Option<JumpRef>,
    /// Port forwards from the source (`LocalForward` and friends). Only
    /// added when the user opts in ([`apply`]), never public.
    pub forwards: Vec<Forward>,
}

impl Candidate {
    /// Unique key within the import (see `uid`).
    pub fn key(&self) -> &str {
        if self.uid.is_empty() {
            &self.name
        } else {
            &self.uid
        }
    }
}

/// One `ProxyJump` hop: `[user@]host[:port]`, a Host alias already
/// resolved to its address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hop {
    /// Host part as written (alias or address); also matched against
    /// connection names.
    pub name: String,
    /// The address, after looking up the alias.
    pub host: String,
    pub port: u16,
    /// `None`: any user.
    pub user: Option<String>,
    /// User or port written in the hop itself.
    pub explicit: bool,
}

/// What a jump host reference points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JumpRef {
    /// Another candidate of the same import, by [`Candidate::key`].
    Import(String),
    /// A connection already in the profile.
    Existing(Uuid),
}

/// Why something was skipped or imported only partly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// Host pattern with `*` or `?`.
    Pattern,
    /// `Match` blocks are not evaluated.
    MatchBlock,
    /// An included file could not be read (error text).
    Unreadable(String),
    /// Option the model has no field for; imported without it.
    Unsupported(String),
    /// PuTTY session with another protocol (telnet, serial, ...).
    Protocol(String),
    /// No host name given.
    NoHost,
    /// Port is not 1-65535.
    BadPort(String),
    /// PuTTY `.ppk` key without a converted copy next to it: imported
    /// without key. The path is offered to the key converter.
    PpkKey(PathBuf),
    /// Same host, port and user already in the profile.
    Duplicate,
    /// `ProxyJump` (as written) matches no imported or saved connection, or
    /// the chain cannot be built from them; imported without jump host.
    JumpUnresolved(String),
    /// `ForwardAgent` is on in the config. Never taken over: the user turns
    /// it on per connection after deciding to trust that server's root.
    AgentForwardOff,
    /// App session of a kind Rift has no connection type for (Telnet, VNC,
    /// S3, docker, ...). App imports only.
    Kind(String),
    /// Key file path that is not an absolute local path (network share,
    /// relative): imported without key, so nothing reaches another host.
    KeyPath(PathBuf),
    /// A port forward Rift cannot take over (Unix socket, SOCKS on the
    /// server, unreadable value), as written.
    Forward(String),
}

impl Reason {
    /// The reason in the UI language, for the list in the preview.
    pub fn text(&self) -> String {
        match self {
            Reason::Pattern => t!("import.reason.pattern").to_string(),
            Reason::MatchBlock => t!("import.reason.match").to_string(),
            Reason::Unreadable(e) => t!("import.reason.unreadable", error = e).to_string(),
            Reason::Unsupported(o) => t!("import.reason.unsupported", option = o).to_string(),
            Reason::Protocol(p) => t!("import.reason.protocol", protocol = p).to_string(),
            Reason::NoHost => t!("import.reason.no_host").to_string(),
            Reason::BadPort(p) => t!("import.reason.bad_port", port = p).to_string(),
            Reason::PpkKey(_) => t!("import.reason.ppk").to_string(),
            Reason::Duplicate => t!("import.reason.duplicate").to_string(),
            Reason::JumpUnresolved(j) => t!("import.reason.jump_unresolved", jump = j).to_string(),
            Reason::AgentForwardOff => t!("import.reason.agent_forward_off").to_string(),
            Reason::Kind(k) => t!("import.reason.kind", kind = k).to_string(),
            Reason::KeyPath(p) => {
                t!("import.reason.key_path", path = p.display().to_string()).to_string()
            }
            Reason::Forward(f) => t!("import.reason.forward", forward = f).to_string(),
        }
    }
}

/// Something that is not imported, or not completely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// Host alias, session name, pattern or file.
    pub name: String,
    pub reason: Reason,
}

/// What an import would do; shown before anything changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub source: Source,
    pub items: Vec<Candidate>,
    pub skipped: Vec<Skipped>,
}

impl Preview {
    /// An empty preview to fill.
    fn new(source: Source) -> Self {
        Self {
            source,
            items: Vec::new(),
            skipped: Vec::new(),
        }
    }

    /// Reports that `name` is left out, or imported without something.
    fn skip(&mut self, name: impl Into<String>, reason: Reason) {
        let s = Skipped {
            name: name.into(),
            reason,
        };
        // `prepare` runs again before applying; report things once.
        if !self.skipped.contains(&s) {
            self.skipped.push(s);
        }
    }
}

/// A port number from text: 1 to 65535.
fn parse_port(s: &str) -> Option<u16> {
    s.parse::<u16>().ok().filter(|port| *port > 0)
}

/// A port stored as a number: `None` means `default`, anything outside 1 to
/// 65535 is reported for `name` and returns `None`.
fn numeric_port(
    p: &mut Preview,
    name: &str,
    raw: Option<impl Into<i64>>,
    default: u16,
) -> Option<u16> {
    let Some(raw) = raw.map(Into::into) else {
        return Some(default);
    };
    let port = u16::try_from(raw).ok().filter(|port| *port > 0);
    if port.is_none() {
        p.skip(name, Reason::BadPort(raw.to_string()));
    }
    port
}

/// OpenSSH's limit for nested `Include`s.
const MAX_DEPTH: usize = 16;

/// Options Rift has no field for; reported when set for a host.
const UNSUPPORTED: [&str; 1] = ["ProxyCommand"];

/// Condition a line is under: a `Host` pattern list or a `Match` block
/// (never true here).
#[derive(Debug, Clone)]
enum Cond {
    Host(Vec<String>),
    Never,
}

/// One option line of the config, with the blocks it stands in.
struct Line {
    /// Lowercase.
    keyword: String,
    args: Vec<String>,
    /// All of them must hold for the line to count. More than one if the
    /// line comes from a file that was included inside a block.
    conds: Vec<Cond>,
}

/// What [`collect`] gathers from a config and its includes.
#[derive(Default)]
struct Collected {
    /// Option lines in the order OpenSSH reads them.
    lines: Vec<Line>,
    /// Host names without wildcards, as written: the future connections.
    aliases: Vec<String>,
    /// `aliases` in lowercase, to take each only once.
    seen: HashSet<String>,
}

/// Reads an OpenSSH client config (and its includes) for import. `home` is
/// the user's home folder (`~`); relative includes are taken from
/// `home/.ssh`. Errors only if `path` itself cannot be read.
///
/// A host's options can be spread over several blocks and files, and a block
/// can apply to hosts named elsewhere. So all lines are collected first, then
/// every alias is resolved against all of them, and only then are the jump
/// hosts looked up, which may be aliases themselves.
pub fn ssh_config(path: &Path, home: &Path) -> io::Result<Preview> {
    let text = std::fs::read_to_string(path)?;
    let mut p = Preview::new(Source::SshConfig);
    let mut c = Collected::default();
    collect(&text, &[], 0, home, &mut c, &mut p);
    for alias in &c.aliases {
        resolve(alias, &c.lines, home, &mut p);
    }
    let aliases: HashMap<String, Candidate> = p
        .items
        .iter()
        .map(|c| (c.name.to_lowercase(), c.clone()))
        .collect();
    for c in &mut p.items {
        if let Some(spec) = &c.proxy_jump {
            c.hops = parse_hops(spec, &aliases).unwrap_or_default();
        }
    }
    Ok(p)
}

/// The hops of a `ProxyJump` value (`a,b`), outermost first; `None` if one
/// cannot be parsed. `aliases` are the hosts of the config by lowercase name.
fn parse_hops(spec: &str, aliases: &HashMap<String, Candidate>) -> Option<Vec<Hop>> {
    spec.split(',')
        .map(|part| parse_hop(part.trim(), aliases))
        .collect()
}

/// One hop: `[user@]host[:port]` or `ssh://[user@]host[:port]`. A host that
/// is a Host alias takes the alias's address, port and user, unless the hop
/// names its own.
fn parse_hop(part: &str, aliases: &HashMap<String, Candidate>) -> Option<Hop> {
    const SCHEME: &str = "ssh://";
    let part = match part.get(..SCHEME.len()) {
        Some(s) if s.eq_ignore_ascii_case(SCHEME) => &part[SCHEME.len()..],
        _ => part,
    };
    let part = part.trim_end_matches('/');
    let (user, rest) = match part.rsplit_once('@') {
        Some((u, r)) if !u.is_empty() => (Some(u), r),
        Some(_) => return None,
        None => (None, part),
    };
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let (h, after) = inner.split_once(']')?;
        match after {
            "" => (h, None),
            a => (h, Some(a.strip_prefix(':')?)),
        }
    } else {
        match rest.split_once(':') {
            // More than one colon: a bare IPv6 address.
            Some((h, p)) if !p.contains(':') => (h, Some(p)),
            _ => (rest, None),
        }
    };
    let port = match port {
        None => None,
        Some(p) => Some(parse_port(p)?),
    };
    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return None;
    }
    let explicit = user.is_some() || port.is_some();
    let user = user.map(str::to_string);
    Some(match aliases.get(&host.to_lowercase()) {
        Some(a) => Hop {
            name: host.to_string(),
            host: a.host.clone(),
            port: port.unwrap_or(a.port),
            user: user.or_else(|| Some(a.user.clone())),
            explicit,
        },
        None => Hop {
            name: host.to_string(),
            host: host.to_string(),
            port: port.unwrap_or(22),
            user,
            explicit,
        },
    })
}

/// Walks one file's lines into `c` and reports what cannot be used to `p`.
/// `outer` are the conditions the file was included under, `depth` counts the
/// nested includes.
fn collect(
    text: &str,
    outer: &[Cond],
    depth: usize,
    home: &Path,
    c: &mut Collected,
    p: &mut Preview,
) {
    let mut conds = outer.to_vec();
    for raw in text.lines() {
        let Some((keyword, args)) = split_line(raw) else {
            continue;
        };
        match keyword.as_str() {
            // A new block ends the one before it, but not the block that the
            // whole file was included in.
            "host" => {
                conds = outer.to_vec();
                collect_aliases(&args, c, p);
                conds.push(Cond::Host(args));
            }
            "match" => {
                conds = outer.to_vec();
                conds.push(Cond::Never);
                p.skip(format!("Match {}", args.join(" ")), Reason::MatchBlock);
            }
            "include" => include(&args, &conds, depth, home, c, p),
            _ => c.lines.push(Line {
                keyword,
                args,
                conds: conds.clone(),
            }),
        }
    }
}

/// Takes the hosts a `Host` line names as future connections. `*` is the
/// usual block for defaults and not worth a note; other patterns are reported,
/// because the user may expect a connection from them.
fn collect_aliases(patterns: &[String], c: &mut Collected, p: &mut Preview) {
    for pat in patterns {
        if pat.starts_with('!') {
            continue;
        }
        if pat.contains(['*', '?']) {
            if pat != "*" {
                p.skip(pat.clone(), Reason::Pattern);
            }
        } else if c.seen.insert(pat.to_lowercase()) {
            c.aliases.push(pat.clone());
        }
    }
}

/// Reads the files of one `Include` line with [`collect`], under the
/// conditions the line stands in. The other parameters are those of
/// [`collect`].
fn include(
    args: &[String],
    conds: &[Cond],
    depth: usize,
    home: &Path,
    c: &mut Collected,
    p: &mut Preview,
) {
    // Also ends files that include each other.
    if depth + 1 >= MAX_DEPTH {
        p.skip(args.join(" "), Reason::Unreadable("Include depth".into()));
        return;
    }
    for arg in args {
        let path = include_path(arg, home);
        if include_refused(&path, home) {
            p.skip(path.display().to_string(), network_path());
            continue;
        }
        for file in include_files(&path) {
            // A link in a local folder can still lead to a share.
            if include_refused(&file, home) {
                p.skip(file.display().to_string(), network_path());
                continue;
            }
            if !file.is_file() {
                continue;
            }
            match std::fs::read_to_string(&file) {
                Ok(t) => collect(&t, conds, depth + 1, home, c, p),
                Err(e) => p.skip(
                    file.display().to_string(),
                    Reason::Unreadable(e.to_string()),
                ),
            }
        }
    }
}

/// Builds the candidate for one alias: first value of each keyword among
/// the lines whose conditions match, like OpenSSH. A host with an invalid
/// port is reported instead.
fn resolve(alias: &str, lines: &[Line], home: &Path, p: &mut Preview) {
    let applies = |l: &&Line| {
        l.conds.iter().all(|c| match c {
            Cond::Host(pats) => host_matches(alias, pats),
            Cond::Never => false,
        })
    };
    let matching: Vec<&Line> = lines.iter().filter(applies).collect();
    let first = |kw: &str| {
        matching
            .iter()
            .find(|l| l.keyword == kw)
            .and_then(|l| l.args.first())
            .map(String::as_str)
    };
    let host = match first("hostname") {
        Some(h) => percent_tokens(h, &[('h', alias)]),
        None => alias.to_string(),
    };
    let user = first("user").unwrap_or_default().to_string();
    let port = match first("port") {
        None => 22,
        Some(s) => match parse_port(s) {
            Some(n) => n,
            None => {
                p.skip(alias, Reason::BadPort(s.to_string()));
                return;
            }
        },
    };
    let home_s = home.to_string_lossy();
    let key_file = first("identityfile")
        .filter(|f| !f.eq_ignore_ascii_case("none"))
        .map(|f| {
            let f = percent_tokens(f, &[('d', &home_s), ('h', &host), ('r', &user)]);
            expand_tilde(&f, home)
        });
    for opt in UNSUPPORTED {
        if first(&opt.to_lowercase()).is_some_and(|v| !v.eq_ignore_ascii_case("none")) {
            p.skip(alias, Reason::Unsupported(opt.to_string()));
        }
    }
    // `yes`, a socket path or `$VAR` all turn it on in OpenSSH.
    if first("forwardagent").is_some_and(|v| !v.eq_ignore_ascii_case("no")) {
        p.skip(alias, Reason::AgentForwardOff);
    }
    let proxy_jump = first("proxyjump")
        .filter(|v| !v.eq_ignore_ascii_case("none"))
        .map(str::to_string);
    let forwards = collect_forwards(alias, &matching, p);
    p.items.push(Candidate {
        name: alias.to_string(),
        host,
        port,
        user,
        key_file,
        proxy_jump,
        forwards,
        ..Default::default()
    });
}

/// The port forwards among the lines of one host. Unlike other options every
/// line counts, not only the first, like in OpenSSH.
fn collect_forwards(alias: &str, matching: &[&Line], p: &mut Preview) -> Vec<Forward> {
    let mut forwards = Vec::new();
    for l in matching {
        let (kind, name) = match l.keyword.as_str() {
            "localforward" => (ForwardKind::Local, "LocalForward"),
            "remoteforward" => (ForwardKind::Remote, "RemoteForward"),
            "dynamicforward" => (ForwardKind::Dynamic, "DynamicForward"),
            _ => continue,
        };
        match parse_forward(kind, &l.args) {
            Some(f) if !forwards.contains(&f) => forwards.push(f),
            Some(_) => {}
            None => p.skip(
                alias,
                Reason::Forward(format!("{name} {}", l.args.join(" "))),
            ),
        }
    }
    forwards
}

/// `[address:]port` (`[v6]:port`, `*:port`); `None` for a Unix socket or
/// anything else that is not a TCP listen spec. Without an address the
/// forward listens on loopback only, OpenSSH's default.
fn parse_listen(s: &str) -> Option<(String, u16)> {
    let (addr, port) = if let Some(inner) = s.strip_prefix('[') {
        let (a, rest) = inner.split_once(']')?;
        (a, rest.strip_prefix(':')?)
    } else {
        s.rsplit_once(':').unwrap_or(("", s))
    };
    let port = parse_port(port)?;
    let addr = match addr {
        "" | "localhost" => crate::model::LOOPBACK.to_string(),
        "*" => "0.0.0.0".to_string(),
        a if a.contains('/') => return None,
        a => a.to_string(),
    };
    Some((addr, port))
}

/// `host:port` (`[v6]:port`) of a forward's destination.
fn parse_target(s: &str) -> Option<(String, u16)> {
    let (host, port) = if let Some(inner) = s.strip_prefix('[') {
        let (h, rest) = inner.split_once(']')?;
        (h, rest.strip_prefix(':')?)
    } else {
        s.rsplit_once(':')?
    };
    let port = parse_port(port)?;
    (!host.is_empty() && !host.contains('/')).then(|| (host.to_string(), port))
}

/// One `LocalForward` / `RemoteForward` / `DynamicForward` line. Never
/// public: a non-loopback listen address stays as written, but the editor
/// asks for the explicit "allow" before it starts.
fn parse_forward(kind: ForwardKind, args: &[String]) -> Option<Forward> {
    let (bind_address, bind_port) = parse_listen(args.first()?)?;
    let (host, port) = match (kind, args.len()) {
        (ForwardKind::Dynamic, 1) => (String::new(), 0),
        // A remote forward without destination is a SOCKS proxy on the
        // server, which Rift does not offer.
        (ForwardKind::Local | ForwardKind::Remote, 2) => parse_target(&args[1])?,
        _ => return None,
    };
    Some(Forward {
        kind,
        bind_address,
        bind_port,
        host,
        port,
        allow_public: false,
    })
}

/// Keyword (lowercase) and arguments of one config line; `None` for blank
/// lines, comments and lines OpenSSH would reject (unterminated quote).
fn split_line(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let keyword = line[..end].to_ascii_lowercase();
    let mut rest = line[end..].trim_start();
    if let Some(r) = rest.strip_prefix('=') {
        rest = r.trim_start();
    }
    let args = split_args(rest)?;
    Some((keyword, args))
}

/// Splits arguments like OpenSSH's `argv_split`: whitespace separated,
/// double or single quotes group, backslash escapes a quote or backslash,
/// an unquoted `#` at the start of a word ends the line. `None` if a quote
/// is never closed.
fn split_args(s: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        match chars.peek() {
            None | Some('#') => break,
            _ => {}
        }
        let mut word = String::new();
        let mut quote: Option<char> = None;
        while let Some(&c) = chars.peek() {
            match (c, quote) {
                ('\\', _) => {
                    chars.next();
                    match chars.peek() {
                        Some(&n @ ('"' | '\'' | '\\')) => {
                            word.push(n);
                            chars.next();
                        }
                        _ => word.push('\\'),
                    }
                    continue;
                }
                (c, Some(q)) if c == q => quote = None,
                ('"' | '\'', None) => quote = Some(c),
                (c, None) if c.is_whitespace() => break,
                (c, _) => word.push(c),
            }
            chars.next();
        }
        if quote.is_some() {
            return None;
        }
        out.push(word);
    }
    Some(out)
}

/// OpenSSH `match_pattern_list` for a host: some positive pattern matches
/// and no negated one does. Case-insensitive.
fn host_matches(host: &str, patterns: &[String]) -> bool {
    let host = host.to_lowercase();
    let mut any = false;
    for p in patterns {
        let p = p.to_lowercase();
        match p.strip_prefix('!') {
            Some(neg) if glob(neg, &host) => return false,
            Some(_) => {}
            None => any |= glob(&p, &host),
        }
    }
    any
}

/// `*` and `?` wildcard match over the whole `text`. On a mismatch it goes
/// back to the last `*` and lets that one swallow one character more; earlier
/// stars never need another try, so this cannot take exponential time.
fn glob(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    // Position of the last `*` and how far it has matched so far.
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// The path an `Include` argument names; a relative one starts in
/// `home/.ssh`.
fn include_path(arg: &str, home: &Path) -> PathBuf {
    let path = expand_tilde(arg, home);
    if path.is_absolute() {
        path
    } else {
        home.join(".ssh").join(path)
    }
}

/// Whether an included file must not be opened because it is on another
/// computer: Windows would send the user's NTLM credentials there, for a
/// mere preview. A home folder that is itself on a network drive stays
/// usable; Windows is logged in to that server anyway.
fn include_refused(path: &Path, home: &Path) -> bool {
    use crate::platform::netpath::reaches_network;
    reaches_network(path) && !(path.starts_with(home) && reaches_network(home))
}

/// Why files are left out that [`include_refused`] does not allow.
fn network_path() -> Reason {
    Reason::Unreadable("network path".into())
}

/// Paths an `Include` names, sorted. Wildcards are honoured in the file name
/// part. The caller checks each path before it opens it and leaves out what
/// is not a file; a missing file is no error (OpenSSH ignores it too).
fn include_files(path: &Path) -> Vec<PathBuf> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![path.to_path_buf()];
    }
    let Some(dir) = path.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let pat = name.to_lowercase();
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| glob(&pat, &e.file_name().to_string_lossy().to_lowercase()))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

/// Replaces a leading `~` or `~/` by the home folder. `~user` stays as it is.
fn expand_tilde(s: &str, home: &Path) -> PathBuf {
    match s.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with(['/', '\\']) => home.join(&rest[1..]),
        _ => PathBuf::from(s),
    }
}

/// Replaces `%x` tokens from `map` and `%%`; unknown tokens stay as written.
fn percent_tokens(s: &str, map: &[(char, &str)]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some(t) => match map.iter().find(|(k, _)| *k == t) {
                Some((_, v)) => out.push_str(v),
                None => {
                    out.push('%');
                    out.push(t);
                }
            },
            None => out.push('%'),
        }
    }
    out
}

/// The values of one PuTTY session key that the import reads. Anything else
/// in the key (e.g. `ProxyPassword`) is never read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PuttySession {
    /// Registry key name, URL-encoded by PuTTY.
    pub key: String,
    pub host: Option<String>,
    pub port: Option<u32>,
    pub user: Option<String>,
    pub protocol: Option<String>,
    pub key_file: Option<String>,
    /// `AgentFwd` (1 = agent forwarding on). Only reported, never taken over.
    pub agent_fwd: Option<u32>,
}

/// Maps PuTTY sessions to an import preview.
pub fn putty(sessions: Vec<PuttySession>) -> Preview {
    let mut p = Preview::new(Source::Putty);
    for s in sessions {
        putty_session(&mut p, s);
    }
    p
}

/// Adds one session to the preview, or the reason why it is left out.
fn putty_session(p: &mut Preview, s: PuttySession) {
    let name = url_decode(&s.key);
    // PuTTY's template for new sessions.
    if name == "Default Settings" {
        return;
    }
    let protocol = s.protocol.as_deref().unwrap_or("ssh").trim();
    if !protocol.eq_ignore_ascii_case("ssh") {
        p.skip(name, Reason::Protocol(protocol.to_string()));
        return;
    }
    let mut host = s.host.unwrap_or_default().trim().to_string();
    let mut user = s.user.unwrap_or_default().trim().to_string();
    // PuTTY accepts "user@host" in the host field.
    if let Some((u, h)) = host.rsplit_once('@') {
        if user.is_empty() {
            user = u.to_string();
        }
        host = h.to_string();
    }
    if host.is_empty() {
        p.skip(name, Reason::NoHost);
        return;
    }
    let Some(port) = numeric_port(p, &name, s.port, 22) else {
        return;
    };
    let key_file = s
        .key_file
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    let key_file = match key_file {
        Some(k) if k.to_ascii_lowercase().ends_with(".ppk") => {
            let ppk = PathBuf::from(k);
            let converted = converted_ppk(&ppk);
            if converted.is_none() {
                p.skip(name.clone(), Reason::PpkKey(ppk));
            }
            converted
        }
        k => k.map(PathBuf::from),
    };
    if s.agent_fwd == Some(1) {
        p.skip(name.clone(), Reason::AgentForwardOff);
    }
    p.items.push(Candidate {
        name,
        host,
        port,
        user,
        key_file,
        ..Default::default()
    });
}

/// The OpenSSH copy the key converter writes next to a `.ppk`
/// (`key.ppk` -> `key`), if it exists. Only local absolute paths are
/// looked at: checking a network path would already send NTLM credentials.
fn converted_ppk(ppk: &Path) -> Option<PathBuf> {
    let p = ppk.with_extension("");
    (p.is_absolute() && !crate::platform::netpath::reaches_network(&p) && p.is_file()).then_some(p)
}

/// Undoes the `%XX` escapes of PuTTY and WinSCP. A `%` without two hex digits
/// behind it stays as it is.
fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The key file an app session names, as Rift will use it. `.ppk`: the
/// converted copy next to it, else none and [`Reason::PpkKey`]. Anything
/// else must be an absolute local path, else none and [`Reason::KeyPath`].
/// The path is only classified, never opened.
fn app_key(p: &mut Preview, name: &str, path: &str) -> Option<PathBuf> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    let path = PathBuf::from(path);
    let local =
        crate::share::is_local_path(&path) && !crate::platform::netpath::is_network_path(&path);
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ppk"))
    {
        let converted = if local { converted_ppk(&path) } else { None };
        if converted.is_none() {
            p.skip(name, Reason::PpkKey(path));
        }
        return converted;
    }
    if local {
        Some(path)
    } else {
        p.skip(name, Reason::KeyPath(path));
        None
    }
}

/// A jump host as an app stores it (MobaXterm gateway, WinSCP tunnel,
/// XPipe proxy).
#[derive(Debug, Clone, Default)]
struct Gateway {
    host: String,
    port: u16,
    /// Empty: any user / asked on connect.
    user: String,
    key_file: Option<PathBuf>,
}

/// Sends the candidate at `idx` through `gws` (outermost first). A gateway
/// that no SSH candidate of the import matches (host, port, user) is added
/// as a connection of its own, in the same folder, so [`prepare`] can link
/// it (or drop it as a duplicate of a saved connection and link that).
fn set_gateways(p: &mut Preview, idx: usize, gws: Vec<Gateway>) {
    if gws.is_empty() {
        return;
    }
    let folder = p.items[idx].folder.clone();
    let mut hops = Vec::new();
    let mut spec = Vec::new();
    for g in gws {
        let user = (!g.user.is_empty()).then(|| g.user.clone());
        let fits = |c: &Candidate| {
            c.protocol.is_ssh()
                && c.host.eq_ignore_ascii_case(&g.host)
                && c.port == g.port
                && user.as_deref().is_none_or(|u| u == c.user)
        };
        if !p.items.iter().any(fits) {
            let name = if g.port == 22 {
                g.host.clone()
            } else {
                format!("{}:{}", g.host, g.port)
            };
            p.items.push(Candidate {
                uid: format!("gateway:{}@{}:{}", g.user, g.host.to_lowercase(), g.port),
                name,
                host: g.host.clone(),
                port: g.port,
                user: g.user.clone(),
                key_file: g.key_file.clone(),
                folder: folder.clone(),
                ..Default::default()
            });
        }
        spec.push(match &user {
            Some(u) => format!("{u}@{}:{}", g.host, g.port),
            None => format!("{}:{}", g.host, g.port),
        });
        hops.push(Hop {
            name: g.host.clone(),
            host: g.host,
            port: g.port,
            user,
            explicit: true,
        });
    }
    let c = &mut p.items[idx];
    c.proxy_jump = Some(spec.join(","));
    c.hops = hops;
}

/// Port of an app session: `None`/empty = `default`, else 1-65535 or the
/// session is skipped with [`Reason::BadPort`] (returns `None`).
fn app_port(p: &mut Preview, name: &str, raw: Option<&str>, default: u16) -> Option<u16> {
    let raw = raw.map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        return Some(default);
    }
    let port = parse_port(raw);
    if port.is_none() {
        p.skip(name, Reason::BadPort(raw.to_string()));
    }
    port
}

/// Whether both paths name the same file, as far as the text tells.
fn same_path(a: &Path, b: &Path) -> bool {
    // Windows paths are case-insensitive; separators may differ.
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

/// What makes two connections the same for an import. Host names ignore case,
/// user names do not.
fn conn_key(host: &str, port: u16, user: &str) -> (String, u16, String) {
    (host.to_lowercase(), port, user.to_string())
}

/// Checks a preview against `profile`: drops duplicates, then maps the
/// `ProxyJump` hops to jump hosts. Safe to run again (the profile may have
/// changed while the preview was open).
pub fn prepare(p: &mut Preview, profile: &Profile) {
    drop_duplicates(p, profile);
    resolve_jumps(p, profile);
}

/// Moves candidates that already exist in `profile` (same host, port and
/// user), or twice in the import, to the skipped list.
fn drop_duplicates(p: &mut Preview, profile: &Profile) {
    let mut seen: HashSet<_> = profile
        .connections
        .iter()
        .map(|c| {
            let user = crate::credentials::username(c, &profile.identities);
            conn_key(&c.host, c.port, user)
        })
        .collect();
    let items = std::mem::take(&mut p.items);
    for c in items {
        if seen.insert(conn_key(&c.host, c.port, &c.user)) {
            p.items.push(c);
        } else {
            p.skip(c.name, Reason::Duplicate);
        }
    }
}

/// Adds the preview's candidates to `profile` in the source's folder
/// (created at the top level if missing) and returns how many connections
/// were added. Duplicates are checked again, because the profile may have
/// changed since the preview was made.
///
/// `forwards`: the user opted in to the candidates' port forwards (they
/// start with every connect); otherwise they are left out.
pub fn apply(
    profile: &mut Profile,
    preview: &Preview,
    keepalive_secs: u32,
    forwards: bool,
) -> usize {
    let mut p = preview.clone();
    prepare(&mut p, profile);
    if p.items.is_empty() {
        return 0;
    }
    let folder = source_folder(profile, p.source);
    let n = p.items.len();
    // The new ids first: a connection can name a jump host that comes later.
    let ids: HashMap<String, Uuid> = p
        .items
        .iter()
        .map(|c| (c.key().to_string(), Uuid::new_v4()))
        .collect();
    for c in p.items {
        let credentials = credentials_for(&c, profile);
        let jump_host = c.jump.as_ref().map(|j| match j {
            JumpRef::Import(key) => ids[key],
            JumpRef::Existing(id) => *id,
        });
        let folder = subfolder(profile, folder, &c.folder);
        profile.connections.push(Connection {
            id: ids[c.key()],
            name: c.name,
            host: c.host,
            port: c.port,
            protocol: c.protocol,
            credentials,
            folder: Some(folder),
            color: c.color,
            keepalive_secs,
            jump_host,
            forwards: if forwards && c.protocol == Protocol::Ssh {
                c.forwards
            } else {
                Vec::new()
            },
            ..Default::default()
        });
    }
    n
}

/// Adds a folder and returns its id.
fn add_folder(profile: &mut Profile, name: String, parent: Option<Uuid>) -> Uuid {
    let f = Folder {
        name,
        parent,
        ..Default::default()
    };
    let id = f.id;
    profile.folders.push(f);
    id
}

/// The top-level folder for imports from `source`, reused or created.
fn source_folder(profile: &mut Profile, source: Source) -> Uuid {
    let known = source.folder_names();
    let existing = profile
        .folders
        .iter()
        .find(|f| f.parent.is_none() && known.contains(&f.name))
        .map(|f| f.id);
    existing.unwrap_or_else(|| add_folder(profile, source.folder_name(), None))
}

/// The folder `path` below `parent`, each level reused by name or created.
fn subfolder(profile: &mut Profile, parent: Uuid, path: &[String]) -> Uuid {
    let mut at = parent;
    for name in path {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let existing = profile
            .folders
            .iter()
            .find(|f| f.parent == Some(at) && f.name == name)
            .map(|f| f.id);
        at = existing.unwrap_or_else(|| add_folder(profile, name.to_string(), Some(at)));
    }
    at
}

/// An SSH connection that a hop may mean: a candidate of this import or a
/// saved connection. `name` and `host` are in lowercase.
struct Known<'a> {
    name: String,
    host: String,
    port: u16,
    user: &'a str,
    r: JumpRef,
}

/// Everything a hop is looked up in.
struct JumpTargets<'a> {
    imported: Vec<Known<'a>>,
    saved: Vec<Known<'a>>,
}

impl<'a> JumpTargets<'a> {
    fn new(items: &'a [Candidate], profile: &'a Profile) -> Self {
        let imported = items
            .iter()
            .filter(|c| c.protocol.is_ssh())
            .map(|c| Known {
                name: c.name.to_lowercase(),
                host: c.host.to_lowercase(),
                port: c.port,
                user: &c.user,
                r: JumpRef::Import(c.key().to_string()),
            })
            .collect();
        let saved = profile
            .connections
            .iter()
            .filter(|c| c.protocol.is_ssh())
            .map(|c| Known {
                name: if c.name.trim().is_empty() {
                    &c.host
                } else {
                    &c.name
                }
                .to_lowercase(),
                host: c.host.trim().to_lowercase(),
                port: c.port,
                user: crate::credentials::username(c, &profile.identities),
                r: JumpRef::Existing(c.id),
            })
            .collect();
        Self { imported, saved }
    }

    /// What `hop` means, in this order: a candidate of this import by alias,
    /// a saved connection by name (unless the hop names a user or port of its
    /// own), then either by host, port and user.
    fn find(&self, hop: &Hop) -> Option<JumpRef> {
        let name = hop.name.to_lowercase();
        let host = hop.host.to_lowercase();
        let fits = |k: &Known| {
            k.host == host && k.port == hop.port && hop.user.as_deref().is_none_or(|u| u == k.user)
        };
        self.imported
            .iter()
            .find(|k| k.name == name && fits(k))
            .or_else(|| self.saved.iter().find(|k| !hop.explicit && k.name == name))
            .or_else(|| self.imported.iter().chain(&self.saved).find(|k| fits(k)))
            .map(|k| k.r.clone())
    }

    /// The whole route of `c`, outermost hop first. Empty without a
    /// `ProxyJump`; `None` if a hop matches nothing, `c` cannot use a jump
    /// host or the route goes through `c` itself.
    fn chain(&self, c: &Candidate) -> Option<Vec<JumpRef>> {
        if c.proxy_jump.is_none() {
            return Some(Vec::new());
        }
        let refs: Vec<JumpRef> = c.hops.iter().map(|h| self.find(h)).collect::<Option<_>>()?;
        let usable = !refs.is_empty()
            && c.protocol.can_jump()
            && !refs.contains(&JumpRef::Import(c.key().to_string()));
        usable.then_some(refs)
    }
}

/// Sets `jump` of every candidate with a `ProxyJump`. What cannot be mapped,
/// or would form a loop, is reported and imported without jump host.
///
/// OpenSSH writes the whole route at the host (`ProxyJump a,b`), while in Rift
/// each connection knows only its own jump host. The target therefore gets the
/// last hop, and the hops before it have to be linked among themselves
/// ([`link_chains`]).
fn resolve_jumps(p: &mut Preview, profile: &Profile) {
    let targets = JumpTargets::new(&p.items, profile);
    let chains: Vec<_> = p.items.iter().map(|c| targets.chain(c)).collect();
    let index: HashMap<&str, usize> = p
        .items
        .iter()
        .enumerate()
        .map(|(i, c)| (c.key(), i))
        .collect();
    let (mut jumps, mut failed) = link_chains(&p.items, &chains, &index, profile);
    let broken = broken_routes(&p.items, &jumps, &index, profile);
    for (failed, broken) in failed.iter_mut().zip(broken) {
        *failed |= broken;
    }

    let mut report = Vec::new();
    for (i, c) in p.items.iter_mut().enumerate() {
        c.jump = if failed[i] { None } else { jumps[i].take() };
        if failed[i]
            && let Some(spec) = &c.proxy_jump
        {
            report.push((c.name.clone(), spec.clone()));
        }
    }
    for (name, spec) in report {
        p.skip(name, Reason::JumpUnresolved(spec));
    }
}

/// Jump host of each candidate, and whether its chain failed. `index` finds a
/// candidate by its key.
///
/// In a chain `a,b` the hop `b` must itself jump through `a`. A candidate
/// without its own `ProxyJump` is given that link; a candidate with one and a
/// saved connection must have it already.
fn link_chains(
    items: &[Candidate],
    chains: &[Option<Vec<JumpRef>>],
    index: &HashMap<&str, usize>,
    profile: &Profile,
) -> (Vec<Option<JumpRef>>, Vec<bool>) {
    let mut jumps: Vec<Option<JumpRef>> = chains
        .iter()
        .map(|c| c.as_ref().and_then(|c| c.last().cloned()))
        .collect();
    let mut failed: Vec<bool> = chains.iter().map(Option::is_none).collect();
    for (i, chain) in chains.iter().enumerate() {
        let Some(chain) = chain else { continue };
        let Some(links) = missing_links(chain, items, &jumps, index, profile) else {
            failed[i] = true;
            continue;
        };
        for (j, r) in links {
            // A chain can name the same hop twice, behind different hops.
            if jumps[j].as_ref().is_none_or(|set| *set == r) {
                jumps[j] = Some(r);
            } else {
                failed[i] = true;
            }
        }
    }
    for (jump, failed) in jumps.iter_mut().zip(&failed) {
        if *failed {
            *jump = None;
        }
    }
    (jumps, failed)
}

/// The links between the hops of `chain` that still have to be made, as
/// (index of the hop, its jump host). `None` if a hop already goes another way
/// or is not ours to change.
fn missing_links(
    chain: &[JumpRef],
    items: &[Candidate],
    jumps: &[Option<JumpRef>],
    index: &HashMap<&str, usize>,
    profile: &Profile,
) -> Option<Vec<(usize, JumpRef)>> {
    let mut missing = Vec::new();
    for pair in chain.windows(2) {
        let (outer, hop) = (&pair[0], &pair[1]);
        match hop {
            JumpRef::Existing(id) => {
                let saved = profile.connections.iter().find(|c| c.id == *id);
                let via = saved.and_then(|c| c.jump_host).map(JumpRef::Existing);
                if via.as_ref() != Some(outer) {
                    return None;
                }
            }
            JumpRef::Import(key) => {
                let j = index[key.as_str()];
                match &jumps[j] {
                    Some(set) if set == outer => {}
                    None if items[j].proxy_jump.is_none() => missing.push((j, outer.clone())),
                    _ => return None,
                }
            }
        }
    }
    Some(missing)
}

/// For each candidate, whether its route cannot be used: a loop (`a` via `b`,
/// `b` via `a`) or a chain broken further up. Runs the check of the model on
/// the connections as they would be after the import.
fn broken_routes(
    items: &[Candidate],
    jumps: &[Option<JumpRef>],
    index: &HashMap<&str, usize>,
    profile: &Profile,
) -> Vec<bool> {
    let ids: Vec<Uuid> = items.iter().map(|_| Uuid::new_v4()).collect();
    let mut all: Vec<Connection> = profile.connections.clone();
    all.extend(
        items
            .iter()
            .zip(jumps)
            .zip(&ids)
            .map(|((c, j), id)| Connection {
                id: *id,
                name: c.name.clone(),
                host: c.host.clone(),
                protocol: c.protocol,
                jump_host: j.as_ref().map(|j| match j {
                    JumpRef::Import(n) => ids[index[n.as_str()]],
                    JumpRef::Existing(e) => *e,
                }),
                ..Default::default()
            }),
    );
    let problems = crate::model::jump_problems(&all);
    ids.iter().map(|id| problems.contains_key(id)).collect()
}

/// An identity with the same key file and user if there is one, else own
/// credentials (key file, or password asked on connect).
fn credentials_for(c: &Candidate, profile: &Profile) -> Credentials {
    let Some(key) = &c.key_file else {
        return Credentials::Own(Login {
            username: c.user.clone(),
            ..Default::default()
        });
    };
    let shared = profile.identities.iter().find(|i| {
        i.login.username == c.user
            && matches!(&i.login.auth, Auth::Key { source: KeySource::File { path }, .. } if same_path(path, key))
    });
    match shared {
        Some(i) => Credentials::Identity { id: i.id },
        None => Credentials::Own(Login {
            username: c.user.clone(),
            auth: Auth::Key {
                source: KeySource::File { path: key.clone() },
                save_passphrase: false,
            },
            public_key: None,
        }),
    }
}

/// Manual check against the apps installed on this PC: detection and
/// parsing only (nothing is written), prints counts and reason kinds, never
/// names, hosts or paths. `cargo test real_app_counts -- --ignored --nocapture`
#[cfg(all(test, windows))]
mod real {
    use super::*;

    fn kind(r: &Reason) -> String {
        match r {
            Reason::Kind(k) => format!("type {k}"),
            Reason::Unsupported(o) => format!("partly: {o}"),
            Reason::Protocol(p) => format!("protocol {p}"),
            r => format!("{r:?}")
                .split(['(', ' '])
                .next()
                .unwrap_or_default()
                .to_string(),
        }
    }

    #[test]
    #[ignore = "reads the real apps of this PC"]
    fn real_app_counts() {
        let found = crate::platform::import_sources_found();
        let home = crate::platform::home_dir();
        for source in Source::APPS {
            if !found.contains(&source) {
                println!("{}: not found", source.app_name());
                continue;
            }
            let read = match source {
                Source::MobaXterm => crate::platform::mobaxterm_ini()
                    .ok_or(io::ErrorKind::NotFound.into())
                    .and_then(|p| mobaxterm_file(&p, &home)),
                Source::WinScp => crate::platform::winscp_sessions().map(winscp),
                _ => crate::platform::xpipe_storage()
                    .ok_or(io::ErrorKind::NotFound.into())
                    .and_then(|d| xpipe(&d)),
            };
            let mut p = match read {
                Ok(p) => p,
                Err(e) => {
                    println!("{}: read error {:?}", source.app_name(), e.kind());
                    continue;
                }
            };
            prepare(&mut p, &Profile::default());
            let gateways = p
                .items
                .iter()
                .filter(|c| c.uid.starts_with("gateway:"))
                .count();
            let mut protos: HashMap<&str, usize> = HashMap::new();
            for c in &p.items {
                *protos.entry(c.protocol.scheme()).or_default() += 1;
            }
            let jumps = p.items.iter().filter(|c| c.jump.is_some()).count();
            let keys = p.items.iter().filter(|c| c.key_file.is_some()).count();
            let folders: HashSet<_> = p.items.iter().map(|c| c.folder.clone()).collect();
            let skipped_names: HashSet<_> = p
                .skipped
                .iter()
                .filter(|s| !matches!(s.reason, Reason::Kind(_)))
                .map(|s| s.name.clone())
                .collect();
            let mut reasons: HashMap<String, usize> = HashMap::new();
            for s in &p.skipped {
                *reasons.entry(kind(&s.reason)).or_default() += 1;
            }
            if source == Source::XPipe {
                // These names are "<type> (<count>)", never an entry name.
                let other: Vec<_> = p
                    .skipped
                    .iter()
                    .filter(|s| matches!(s.reason, Reason::Kind(_)))
                    .map(|s| s.name.as_str())
                    .collect();
                println!("XPipe other types: {other:?}");
            }
            println!(
                "{}: {} importable ({} added gateways), by protocol {:?}, {} with jump host, {} with key file, {} folder paths; {} skip/partial notes on {} sessions: {:?}",
                source.app_name(),
                p.items.len(),
                gateways,
                protos,
                jumps,
                keys,
                folders.len(),
                p.skipped.len(),
                skipped_names.len(),
                reasons
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Identity;

    fn home() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join(".ssh")).unwrap();
        d
    }

    fn write(home: &Path, rel: &str, text: &str) -> PathBuf {
        let p = home.join(".ssh").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
    }

    fn parse(text: &str) -> (Preview, tempfile::TempDir) {
        let h = home();
        let p = write(h.path(), "config", text);
        (ssh_config(&p, h.path()).unwrap(), h)
    }

    fn item<'a>(p: &'a Preview, name: &str) -> &'a Candidate {
        p.items.iter().find(|c| c.name == name).unwrap()
    }

    fn reasons(p: &Preview) -> Vec<(String, Reason)> {
        p.skipped
            .iter()
            .map(|s| (s.name.clone(), s.reason.clone()))
            .collect()
    }

    #[test]
    fn basic_host_block() {
        let (p, _h) = parse("Host web\n  HostName web.example.com\n  User alice\n  Port 2222\n");
        assert_eq!(
            p.items,
            vec![Candidate {
                name: "web".into(),
                host: "web.example.com".into(),
                port: 2222,
                user: "alice".into(),
                key_file: None,
                ..Default::default()
            }]
        );
        assert!(p.skipped.is_empty());
    }

    #[test]
    fn wildcards_skipped_and_star_defaults_apply_first_wins() {
        let cfg = "\
Host *.internal db?
  User ops
Host *
  User root
  Port 2200
Host app
  User alice
  Port 22
";
        let (p, _h) = parse(cfg);
        assert_eq!(p.items.len(), 1);
        let app = item(&p, "app");
        // `Host *` comes first, so its values win (OpenSSH semantics).
        assert_eq!(app.user, "root");
        assert_eq!(app.port, 2200);
        assert_eq!(
            reasons(&p),
            vec![
                ("*.internal".into(), Reason::Pattern),
                ("db?".into(), Reason::Pattern)
            ]
        );
    }

    #[test]
    fn specific_block_before_star_wins() {
        let (p, _h) = parse("Host app\n User alice\nHost *\n User root\n Port 2200\n");
        let app = item(&p, "app");
        assert_eq!((app.user.as_str(), app.port), ("alice", 2200));
    }

    #[test]
    fn equals_quotes_case_and_comments() {
        let cfg = "\
# leading comment
   # indented comment
HOST=\"my host\" plain
  hostname = srv.example.com # trailing comment
  USER=\"bob smith\"
  identityFILE \"~/keys/id with space\"
  Port=2022
";
        let (p, h) = parse(cfg);
        let a = item(&p, "my host");
        assert_eq!(a.host, "srv.example.com");
        assert_eq!(a.user, "bob smith");
        assert_eq!(a.port, 2022);
        assert_eq!(
            a.key_file.as_deref(),
            Some(h.path().join("keys/id with space").as_path())
        );
        assert_eq!(item(&p, "plain").host, "srv.example.com");
    }

    #[test]
    fn hostname_and_identity_tokens() {
        let (p, h) = parse("Host box\n HostName %h.lan\n User u\n IdentityFile %d/.ssh/%r@%h_%%\n");
        let b = item(&p, "box");
        assert_eq!(b.host, "box.lan");
        let want = format!("{}/.ssh/u@box.lan_%", h.path().to_string_lossy());
        assert_eq!(b.key_file, Some(PathBuf::from(want)));
    }

    #[test]
    fn first_identity_file_and_none() {
        let (p, _h) =
            parse("Host a\n IdentityFile /k1\n IdentityFile /k2\nHost b\n IdentityFile none\n");
        assert_eq!(item(&p, "a").key_file, Some(PathBuf::from("/k1")));
        assert_eq!(item(&p, "b").key_file, None);
    }

    #[test]
    fn negation_excludes_alias_from_block() {
        let cfg = "Host jump\nHost * !jump\n User deploy\n";
        let (p, _h) = parse(cfg);
        assert_eq!(item(&p, "jump").user, "");
    }

    #[test]
    fn match_block_ignored_and_reported() {
        let cfg = "Host a\nMatch host a exec \"true\"\n User evil\nHost b\n User bob\n";
        let (p, _h) = parse(cfg);
        assert_eq!(item(&p, "a").user, "");
        assert_eq!(item(&p, "b").user, "bob");
        assert_eq!(p.skipped[0].reason, Reason::MatchBlock);
    }

    #[test]
    fn unsupported_options_reported_but_imported() {
        let (p, _h) = parse(
            "Host inner\n ProxyCommand nc %h %p\n LocalForward 8080 localhost:80\nHost free\n ProxyCommand none\n",
        );
        assert_eq!(p.items.len(), 2);
        assert_eq!(
            reasons(&p),
            vec![("inner".into(), Reason::Unsupported("ProxyCommand".into()))]
        );
        assert_eq!(item(&p, "inner").forwards.len(), 1);
    }

    #[test]
    fn forwards_parsed_and_only_added_on_opt_in() {
        let cfg = "Host a\n HostName a.example\n LocalForward 8080 localhost:80\n \
                   LocalForward 0.0.0.0:5432 [::1]:5432\n RemoteForward 9000 127.0.0.1:3000\n \
                   DynamicForward 1080\n LocalForward 8080 localhost:80\n \
                   LocalForward /tmp/s.sock /run/x.sock\n RemoteForward 1081\n";
        let (p, _h) = parse(cfg);
        let f = &item(&p, "a").forwards;
        let lo = crate::model::LOOPBACK.to_string();
        let fw = |kind, bind: &str, bind_port, host: &str, port| Forward {
            kind,
            bind_address: bind.into(),
            bind_port,
            host: host.into(),
            port,
            allow_public: false,
        };
        assert_eq!(
            f,
            &vec![
                fw(ForwardKind::Local, &lo, 8080, "localhost", 80),
                fw(ForwardKind::Local, "0.0.0.0", 5432, "::1", 5432),
                fw(ForwardKind::Remote, &lo, 9000, "127.0.0.1", 3000),
                fw(ForwardKind::Dynamic, &lo, 1080, "", 0),
            ]
        );
        assert_eq!(
            reasons(&p),
            vec![
                (
                    "a".into(),
                    Reason::Forward("LocalForward /tmp/s.sock /run/x.sock".into())
                ),
                ("a".into(), Reason::Forward("RemoteForward 1081".into())),
            ]
        );
        let mut off = Profile::default();
        apply(&mut off, &p, 0, false);
        assert!(off.connections[0].forwards.is_empty());
        let mut on = Profile::default();
        apply(&mut on, &p, 0, true);
        assert_eq!(&on.connections[0].forwards, f);
        assert!(on.connections[0].forwards.iter().all(|f| !f.allow_public));
    }

    #[test]
    fn forward_agent_is_reported_and_stays_off() {
        let cfg = "Host a\n ForwardAgent yes\nHost b\n ForwardAgent no\nHost c\n ForwardAgent ~/agent.sock\n";
        let mut profile = Profile::default();
        let p = import_into(cfg, &mut profile);
        assert_eq!(
            reasons(&p),
            vec![
                ("a".into(), Reason::AgentForwardOff),
                ("c".into(), Reason::AgentForwardOff),
            ]
        );
        assert_eq!(profile.connections.len(), 3);
        assert!(profile.connections.iter().all(|c| !c.forward_agent));
    }

    /// Parses `cfg`, prepares it against `profile` and applies it.
    fn import_into(cfg: &str, profile: &mut Profile) -> Preview {
        let (mut p, _h) = parse(cfg);
        prepare(&mut p, profile);
        apply(profile, &p, 0, false);
        p
    }

    fn by_name<'a>(profile: &'a Profile, name: &str) -> &'a Connection {
        profile
            .connections
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("{name} not imported"))
    }

    fn jump_of<'a>(profile: &'a Profile, name: &str) -> Option<&'a str> {
        by_name(profile, name)
            .jump_host
            .map(|id| profile.connections.iter().find(|c| c.id == id).unwrap())
            .map(|c| c.name.as_str())
    }

    #[test]
    fn proxyjump_alias_in_same_import() {
        let mut profile = Profile::default();
        let p = import_into(
            "Host inner\n HostName 10.0.0.5\n ProxyJump bastion\nHost bastion\n HostName b.example\n User admin\nHost direct\n ProxyJump none\n",
            &mut profile,
        );
        assert!(p.skipped.is_empty(), "{:?}", p.skipped);
        assert_eq!(jump_of(&profile, "inner"), Some("bastion"));
        assert_eq!(jump_of(&profile, "bastion"), None);
        assert_eq!(jump_of(&profile, "direct"), None);
    }

    #[test]
    fn proxyjump_chain_nests_references() {
        let mut profile = Profile::default();
        let p = import_into(
            "Host target\n ProxyJump a,b\nHost a\n HostName a.example\nHost b\n HostName b.example\n",
            &mut profile,
        );
        assert!(p.skipped.is_empty(), "{:?}", p.skipped);
        assert_eq!(jump_of(&profile, "target"), Some("b"));
        assert_eq!(jump_of(&profile, "b"), Some("a"));
        assert_eq!(jump_of(&profile, "a"), None);
        let chain = crate::model::jump_chain(by_name(&profile, "target"), &profile.connections)
            .unwrap()
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>();
        assert_eq!(chain, ["a", "b"]);
    }

    #[test]
    fn proxyjump_user_host_port_and_uri_forms() {
        let mut profile = Profile::default();
        let saved = Connection {
            name: "Office gateway".into(),
            host: "gw.example".into(),
            port: 2222,
            credentials: Credentials::Own(Login {
                username: "ops".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let gw = saved.id;
        profile.connections.push(saved);
        let p = import_into(
            "Host a\n ProxyJump ops@gw.example:2222\n\
             Host b\n ProxyJump ssh://ops@GW.example:2222\n\
             Host c\n ProxyJump gw.example:2222\n\
             Host d\n ProxyJump root@gw.example:2222\n\
             Host e\n ProxyJump [::1]:2200\n\
             Host six\n HostName ::1\n Port 2200\n",
            &mut profile,
        );
        for name in ["a", "b", "c"] {
            assert_eq!(by_name(&profile, name).jump_host, Some(gw), "{name}");
        }
        // Wrong user: no match.
        assert_eq!(by_name(&profile, "d").jump_host, None);
        assert_eq!(jump_of(&profile, "e"), Some("six"));
        assert_eq!(
            reasons(&p),
            vec![(
                "d".into(),
                Reason::JumpUnresolved("root@gw.example:2222".into())
            )]
        );
    }

    #[test]
    fn proxyjump_matches_saved_connection_by_name_and_duplicate_alias() {
        let mut profile = Profile::default();
        let bastion = Connection {
            name: "Bastion".into(),
            host: "bastion.example".into(),
            credentials: Credentials::Own(Login {
                username: "admin".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let id = bastion.id;
        profile.connections.push(bastion);
        // `jump` is a duplicate of the saved connection and is dropped; the
        // alias still leads there. `named` uses the saved name.
        let p = import_into(
            "Host jump\n HostName bastion.example\n User admin\nHost x\n ProxyJump jump\nHost y\n ProxyJump bastion\n",
            &mut profile,
        );
        assert_eq!(
            reasons(&p),
            vec![("jump".into(), Reason::Duplicate)],
            "{:?}",
            p.skipped
        );
        assert_eq!(by_name(&profile, "x").jump_host, Some(id));
        assert_eq!(by_name(&profile, "y").jump_host, Some(id));
    }

    #[test]
    fn proxyjump_unresolved_loops_and_bad_chains_are_reported() {
        let mut profile = Profile::default();
        let p = import_into(
            "Host lost\n ProxyJump nowhere.example\n\
             Host bad\n ProxyJump user@host:notaport\n\
             Host self\n ProxyJump self\n\
             Host l1\n ProxyJump l2\nHost l2\n ProxyJump l1\n\
             Host t\n ProxyJump p,q\nHost p\nHost q\n ProxyJump other\nHost other\n",
            &mut profile,
        );
        for name in ["lost", "bad", "self", "l1", "l2", "t"] {
            assert_eq!(by_name(&profile, name).jump_host, None, "{name}");
        }
        // `q` keeps its own jump host; the chain p,q would need q via p.
        assert_eq!(jump_of(&profile, "q"), Some("other"));
        let mut got = reasons(&p);
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            vec![
                (
                    "bad".into(),
                    Reason::JumpUnresolved("user@host:notaport".into())
                ),
                ("l1".into(), Reason::JumpUnresolved("l2".into())),
                ("l2".into(), Reason::JumpUnresolved("l1".into())),
                (
                    "lost".into(),
                    Reason::JumpUnresolved("nowhere.example".into())
                ),
                ("self".into(), Reason::JumpUnresolved("self".into())),
                ("t".into(), Reason::JumpUnresolved("p,q".into())),
            ]
        );
        assert!(crate::model::jump_problems(&profile.connections).is_empty());
    }

    #[test]
    fn prepare_twice_reports_once() {
        let profile = Profile::default();
        let (mut p, _h) = parse("Host a\n ProxyJump nowhere\n");
        prepare(&mut p, &profile);
        prepare(&mut p, &profile);
        assert_eq!(p.skipped.len(), 1);
    }

    #[test]
    fn bad_port_skipped() {
        let (p, _h) = parse("Host a\n Port 70000\nHost b\n Port 0\nHost c\n");
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.skipped.len(), 2);
        assert!(matches!(p.skipped[0].reason, Reason::BadPort(_)));
    }

    #[test]
    fn include_relative_glob_and_conditional() {
        let h = home();
        write(
            h.path(),
            "conf.d/10-a.conf",
            "Host a\n HostName a.example\n",
        );
        write(h.path(), "conf.d/20-b.conf", "Host b\n User bob\n");
        write(h.path(), "conf.d/readme.txt", "Host nope\n");
        write(h.path(), "only-x", "User xuser\n");
        let cfg = write(
            h.path(),
            "config",
            "Include conf.d/*.conf missing.conf\nHost x\n Include only-x\nHost y\n",
        );
        let p = ssh_config(&cfg, h.path()).unwrap();
        let names: Vec<_> = p.items.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "x", "y"]);
        assert_eq!(item(&p, "a").host, "a.example");
        assert_eq!(item(&p, "x").user, "xuser");
        // Included under `Host x`: does not leak to y.
        assert_eq!(item(&p, "y").user, "");
        assert!(p.skipped.is_empty());
    }

    #[test]
    fn include_absolute_and_tilde() {
        let h = home();
        write(h.path(), "extra", "Host t\n");
        let cfg = write(h.path(), "config", "Include ~/.ssh/extra\n");
        let p = ssh_config(&cfg, h.path()).unwrap();
        assert_eq!(p.items.len(), 1);
    }

    /// Opening a share would send the user's NTLM credentials to it.
    #[cfg(windows)]
    #[test]
    fn include_on_a_network_share_is_not_opened() {
        // `\\` is an escaped backslash in this file format.
        for path in [
            r"\\\\rift-test.invalid\share\extra",
            r"\\\\rift-test.invalid\share\*.conf",
            "//rift-test.invalid/share/extra",
        ] {
            let (p, _h) = parse(&format!("Include '{path}'\nHost a\n"));
            assert_eq!(p.items.len(), 1, "{path}");
            assert_eq!(p.skipped.len(), 1, "{path}");
            assert_eq!(p.skipped[0].reason, network_path(), "{path}");
        }
    }

    #[test]
    fn include_loop_stops() {
        let h = home();
        let cfg = write(h.path(), "config", "Host a\nInclude config\n");
        let p = ssh_config(&cfg, h.path()).unwrap();
        assert_eq!(p.items.len(), 1);
        assert!(
            p.skipped
                .iter()
                .any(|s| matches!(s.reason, Reason::Unreadable(_)))
        );
    }

    #[test]
    fn duplicate_alias_once_and_unterminated_quote_ignored() {
        let (p, _h) = parse("Host a A\nHost a\n User \"broken\n");
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].user, "");
    }

    #[test]
    fn missing_config_is_error() {
        let h = home();
        assert!(ssh_config(&h.path().join(".ssh/config"), h.path()).is_err());
    }

    #[test]
    fn glob_basics() {
        assert!(glob("*.example.com", "a.example.com"));
        assert!(glob("db?", "db1"));
        assert!(!glob("db?", "db12"));
        assert!(glob("*", ""));
        assert!(glob("a*b*c", "aXXbYYc"));
        assert!(!glob("a*b", "aXXc"));
    }

    fn sess(key: &str, host: &str) -> PuttySession {
        PuttySession {
            key: key.into(),
            host: Some(host.into()),
            protocol: Some("ssh".into()),
            ..Default::default()
        }
    }

    #[test]
    fn putty_ppk_uses_the_converted_copy_next_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let ppk = dir.path().join("work.ppk");
        std::fs::write(&ppk, "PuTTY-User-Key-File-3: ssh-ed25519\n").unwrap();
        let session = PuttySession {
            key_file: Some(ppk.display().to_string()),
            ..sess("w", "w.lan")
        };
        let p = putty(vec![session.clone()]);
        assert_eq!(reasons(&p), vec![("w".into(), Reason::PpkKey(ppk.clone()))]);
        assert_eq!(p.items[0].key_file, None);
        std::fs::write(dir.path().join("work"), "converted").unwrap();
        let p = putty(vec![session]);
        assert!(p.skipped.is_empty());
        assert_eq!(p.items[0].key_file, Some(dir.path().join("work")));
    }

    #[test]
    fn putty_sessions_map() {
        let p = putty(vec![
            PuttySession {
                port: Some(2222),
                user: Some("alice".into()),
                key_file: Some(r"C:\keys\id_ed25519".into()),
                ..sess("My%20Server%20%C3%A4", "srv.example.com")
            },
            sess("Default%20Settings", ""),
            PuttySession {
                protocol: Some("telnet".into()),
                ..sess("old", "router")
            },
            sess("nohost", ""),
            sess("at", "bob@host.lan"),
            PuttySession {
                key_file: Some(r"C:\keys\me.PPK".into()),
                ..sess("ppk", "p.lan")
            },
            PuttySession {
                port: Some(70000),
                ..sess("bigport", "b.lan")
            },
            PuttySession {
                protocol: None,
                ..sess("noproto", "n.lan")
            },
            PuttySession {
                agent_fwd: Some(1),
                ..sess("fwd", "f.lan")
            },
            PuttySession {
                agent_fwd: Some(0),
                ..sess("nofwd", "g.lan")
            },
        ]);
        let names: Vec<_> = p.items.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            ["My Server ä", "at", "ppk", "noproto", "fwd", "nofwd"]
        );
        let s = &p.items[0];
        assert_eq!(
            (s.host.as_str(), s.port, s.user.as_str()),
            ("srv.example.com", 2222, "alice")
        );
        assert_eq!(s.key_file, Some(PathBuf::from(r"C:\keys\id_ed25519")));
        assert_eq!(
            (p.items[1].user.as_str(), p.items[1].host.as_str()),
            ("bob", "host.lan")
        );
        assert_eq!(p.items[2].key_file, None);
        assert_eq!(
            reasons(&p),
            vec![
                ("old".into(), Reason::Protocol("telnet".into())),
                ("nohost".into(), Reason::NoHost),
                ("ppk".into(), Reason::PpkKey(r"C:\keys\me.PPK".into())),
                ("bigport".into(), Reason::BadPort("70000".into())),
                ("fwd".into(), Reason::AgentForwardOff),
            ]
        );
        // Imported, but forwarding stays off (Candidate has no such field).
        let mut profile = Profile::default();
        apply(&mut profile, &p, 0, false);
        assert!(profile.connections.iter().all(|c| !c.forward_agent));
    }

    #[test]
    fn url_decode_edge_cases() {
        assert_eq!(url_decode("a%2"), "a%2");
        assert_eq!(url_decode("100%"), "100%");
        assert_eq!(url_decode("x%zzy"), "x%zzy");
        assert_eq!(url_decode("%2A%3F"), "*?");
    }

    fn cand(name: &str, host: &str, user: &str, key: Option<&str>) -> Candidate {
        Candidate {
            name: name.into(),
            host: host.into(),
            port: 22,
            user: user.into(),
            key_file: key.map(PathBuf::from),
            ..Default::default()
        }
    }

    #[test]
    fn duplicates_against_profile_and_within_import() {
        let mut profile = Profile::default();
        profile.connections.push(Connection {
            host: "Web.Example".into(),
            credentials: Credentials::Own(Login {
                username: "alice".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        let mut p = Preview::new(Source::SshConfig);
        p.items = vec![
            cand("w", "web.example", "alice", None),
            cand("w2", "web.example", "bob", None),
            cand("w3", "web.example", "bob", None),
        ];
        drop_duplicates(&mut p, &profile);
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].name, "w2");
        assert_eq!(p.skipped.len(), 2);
        assert!(p.skipped.iter().all(|s| s.reason == Reason::Duplicate));
    }

    #[test]
    fn apply_creates_folder_once_and_reuses_identity() {
        let mut profile = Profile::default();
        let ident = Identity {
            name: "key".into(),
            login: Login {
                username: "alice".into(),
                auth: Auth::Key {
                    source: KeySource::File {
                        path: PathBuf::from(r"C:\Users\x\.ssh\id_ed25519"),
                    },
                    save_passphrase: false,
                },
                public_key: None,
            },
            ..Default::default()
        };
        let ident_id = ident.id;
        profile.identities.push(ident);
        let mut p = Preview::new(Source::SshConfig);
        p.items = vec![
            cand("a", "a.lan", "alice", Some("c:/users/x/.ssh/ID_ED25519")),
            cand("b", "b.lan", "bob", Some(r"C:\Users\x\.ssh\id_ed25519")),
            cand("c", "c.lan", "", None),
        ];
        assert_eq!(apply(&mut profile, &p, 15, false), 3);
        assert_eq!(profile.folders.len(), 1);
        let folder = profile.folders[0].id;
        assert!(
            profile
                .connections
                .iter()
                .all(|c| c.folder == Some(folder) && c.keepalive_secs == 15)
        );
        assert_eq!(
            profile.connections[0].credentials,
            Credentials::Identity { id: ident_id }
        );
        assert!(matches!(
            &profile.connections[1].credentials,
            Credentials::Own(Login { username, auth: Auth::Key { .. }, .. }) if username == "bob"
        ));
        assert_eq!(
            profile.connections[2].credentials,
            Credentials::Own(Login::default())
        );
        // Second run: everything is a duplicate, no second folder.
        assert_eq!(apply(&mut profile, &p, 15, false), 0);
        p.items.push(cand("d", "d.lan", "", None));
        assert_eq!(apply(&mut profile, &p, 15, false), 1);
        assert_eq!(profile.folders.len(), 1);
        assert_eq!(profile.connections.len(), 4);
    }
}
