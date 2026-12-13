//! Import connections from OpenSSH's `~/.ssh/config` and PuTTY saved
//! sessions. Only parsing and mapping live here; reading the registry is in
//! `platform`. Nothing secret is read: no passwords, no private key content.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use rust_i18n::t;

use crate::model::{Auth, Connection, Credentials, Folder, KeySource, Login, Profile};

/// Where an import comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    SshConfig,
    Putty,
}

impl Source {
    /// Name of the folder the connections land in.
    pub fn folder_name(self) -> String {
        match self {
            Source::SshConfig => t!("import.folder_ssh_config").to_string(),
            Source::Putty => t!("import.folder_putty").to_string(),
        }
    }

    /// The folder name in every UI language, so a re-import after a language
    /// switch reuses the existing folder instead of making a second one.
    fn folder_names(self) -> Vec<String> {
        let key = match self {
            Source::SshConfig => "import.folder_ssh_config",
            Source::Putty => "import.folder_putty",
        };
        // ponytail: matches the two shipped locales; add here when a language is added
        ["en", "de"]
            .into_iter()
            .map(|l: &str| t!(key, locale = l).to_string())
            .collect()
    }
}

/// One connection that will be created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub host: String,
    pub port: u16,
    /// Empty: asked on connect.
    pub user: String,
    pub key_file: Option<PathBuf>,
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
    /// PuTTY `.ppk` key: imported without key.
    PpkKey,
    /// Same host, port and user already in the profile.
    Duplicate,
}

impl Reason {
    pub fn text(&self) -> String {
        match self {
            Reason::Pattern => t!("import.reason.pattern").to_string(),
            Reason::MatchBlock => t!("import.reason.match").to_string(),
            Reason::Unreadable(e) => t!("import.reason.unreadable", error = e).to_string(),
            Reason::Unsupported(o) => t!("import.reason.unsupported", option = o).to_string(),
            Reason::Protocol(p) => t!("import.reason.protocol", protocol = p).to_string(),
            Reason::NoHost => t!("import.reason.no_host").to_string(),
            Reason::BadPort(p) => t!("import.reason.bad_port", port = p).to_string(),
            Reason::PpkKey => t!("import.reason.ppk").to_string(),
            Reason::Duplicate => t!("import.reason.duplicate").to_string(),
        }
    }
}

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
    fn new(source: Source) -> Self {
        Self {
            source,
            items: Vec::new(),
            skipped: Vec::new(),
        }
    }

    fn skip(&mut self, name: impl Into<String>, reason: Reason) {
        self.skipped.push(Skipped {
            name: name.into(),
            reason,
        });
    }
}

// ---------------------------------------------------------------- ssh config

/// OpenSSH's limit for nested `Include`s.
const MAX_DEPTH: usize = 16;

/// Options Rift has no field for yet; reported when set for a host.
const UNSUPPORTED: [&str; 5] = [
    "ProxyJump",
    "ProxyCommand",
    "LocalForward",
    "RemoteForward",
    "DynamicForward",
];

/// Condition a line is under: a `Host` pattern list or a `Match` block
/// (never true here).
#[derive(Debug, Clone)]
enum Cond {
    Host(Vec<String>),
    Never,
}

struct Line {
    /// Lowercase.
    keyword: String,
    args: Vec<String>,
    conds: Vec<Cond>,
}

#[derive(Default)]
struct Collected {
    lines: Vec<Line>,
    aliases: Vec<String>,
    seen: HashSet<String>,
}

/// Reads an OpenSSH client config (and its includes) for import. `home` is
/// the user's home folder (`~`); relative includes are taken from
/// `home/.ssh`. Errors only if `path` itself cannot be read.
pub fn ssh_config(path: &Path, home: &Path) -> io::Result<Preview> {
    let text = std::fs::read_to_string(path)?;
    let mut p = Preview::new(Source::SshConfig);
    let mut c = Collected::default();
    collect(&text, &[], 0, home, &mut c, &mut p);
    for alias in &c.aliases {
        resolve(alias, &c.lines, home, &mut p);
    }
    Ok(p)
}

/// Walks one file's lines into `c`. `outer` are the conditions the file was
/// included under.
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
            "host" => {
                conds = outer.to_vec();
                conds.push(Cond::Host(args.clone()));
                for pat in &args {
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
            "match" => {
                conds = outer.to_vec();
                conds.push(Cond::Never);
                p.skip(format!("Match {}", args.join(" ")), Reason::MatchBlock);
            }
            "include" => {
                if depth + 1 >= MAX_DEPTH {
                    p.skip(args.join(" "), Reason::Unreadable("Include depth".into()));
                    continue;
                }
                for arg in &args {
                    for file in include_files(arg, home) {
                        match std::fs::read_to_string(&file) {
                            Ok(t) => collect(&t, &conds, depth + 1, home, c, p),
                            Err(e) => p.skip(
                                file.display().to_string(),
                                Reason::Unreadable(e.to_string()),
                            ),
                        }
                    }
                }
            }
            _ => c.lines.push(Line {
                keyword,
                args,
                conds: conds.clone(),
            }),
        }
    }
}

/// Builds the candidate for one alias: first value of each keyword among
/// the lines whose conditions match, like OpenSSH.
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
        Some(s) => match s.parse::<u16>() {
            Ok(n) if n > 0 => n,
            _ => {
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
    p.items.push(Candidate {
        name: alias.to_string(),
        host,
        port,
        user,
        key_file,
    });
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
/// an unquoted `#` at the start of a word ends the line.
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

/// `*` and `?` wildcard match.
fn glob(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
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

/// Files an `Include` argument names, sorted. Wildcards are honoured in the
/// file name part; a missing file is no error (OpenSSH ignores it too).
fn include_files(arg: &str, home: &Path) -> Vec<PathBuf> {
    let path = expand_tilde(arg, home);
    let path = if path.is_absolute() {
        path
    } else {
        home.join(".ssh").join(path)
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !name.contains(['*', '?']) {
        return if path.is_file() {
            vec![path]
        } else {
            Vec::new()
        };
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
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files
}

/// `~` or `~/...` -> home.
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

// --------------------------------------------------------------------- PuTTY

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
}

/// Maps PuTTY sessions to an import preview.
pub fn putty(sessions: Vec<PuttySession>) -> Preview {
    let mut p = Preview::new(Source::Putty);
    for s in sessions {
        let name = url_decode(&s.key);
        if name == "Default Settings" {
            continue;
        }
        let protocol = s.protocol.as_deref().unwrap_or("ssh").trim();
        if !protocol.eq_ignore_ascii_case("ssh") {
            p.skip(name, Reason::Protocol(protocol.to_string()));
            continue;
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
            continue;
        }
        let port = match s.port {
            None => 22,
            Some(n) => match u16::try_from(n) {
                Ok(n) if n > 0 => n,
                _ => {
                    p.skip(name, Reason::BadPort(n.to_string()));
                    continue;
                }
            },
        };
        let key_file = s
            .key_file
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty());
        let key_file = match key_file {
            Some(k) if k.to_ascii_lowercase().ends_with(".ppk") => {
                p.skip(name.clone(), Reason::PpkKey);
                None
            }
            k => k.map(PathBuf::from),
        };
        p.items.push(Candidate {
            name,
            host,
            port,
            user,
            key_file,
        });
    }
    p
}

/// PuTTY stores session names with `%XX` escapes.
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

// -------------------------------------------------------------------- apply

fn same_path(a: &Path, b: &Path) -> bool {
    // Windows paths are case-insensitive; separators may differ.
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

fn conn_key(host: &str, port: u16, user: &str) -> (String, u16, String) {
    (host.to_lowercase(), port, user.to_string())
}

/// Moves candidates that already exist in `profile` (same host, port and
/// user), or twice in the import, to the skipped list.
pub fn drop_duplicates(p: &mut Preview, profile: &Profile) {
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
/// (created at the top level if missing). Duplicates are checked again.
/// Returns how many connections were added.
pub fn apply(profile: &mut Profile, preview: &Preview, keepalive_secs: u32) -> usize {
    let mut p = preview.clone();
    drop_duplicates(&mut p, profile);
    if p.items.is_empty() {
        return 0;
    }
    let folder_name = p.source.folder_name();
    let known = p.source.folder_names();
    let folder = match profile
        .folders
        .iter()
        .find(|f| f.parent.is_none() && known.contains(&f.name))
    {
        Some(f) => f.id,
        None => {
            let f = Folder {
                name: folder_name,
                ..Default::default()
            };
            let id = f.id;
            profile.folders.push(f);
            id
        }
    };
    let n = p.items.len();
    for c in p.items {
        let credentials = credentials_for(&c, profile);
        profile.connections.push(Connection {
            name: c.name,
            host: c.host,
            port: c.port,
            credentials,
            folder: Some(folder),
            keepalive_secs,
            ..Default::default()
        });
    }
    n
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
    fn proxyjump_reported_but_imported() {
        let (p, _h) = parse(
            "Host inner\n ProxyJump bastion\n LocalForward 8080 localhost:80\nHost free\n ProxyCommand none\n",
        );
        assert_eq!(p.items.len(), 2);
        assert_eq!(
            reasons(&p),
            vec![
                ("inner".into(), Reason::Unsupported("ProxyJump".into())),
                ("inner".into(), Reason::Unsupported("LocalForward".into())),
            ]
        );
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
        ]);
        let names: Vec<_> = p.items.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["My Server ä", "at", "ppk", "noproto"]);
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
                ("ppk".into(), Reason::PpkKey),
                ("bigport".into(), Reason::BadPort("70000".into())),
            ]
        );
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
        assert_eq!(apply(&mut profile, &p, 15), 3);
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
        assert_eq!(apply(&mut profile, &p, 15), 0);
        p.items.push(cand("d", "d.lan", "", None));
        assert_eq!(apply(&mut profile, &p, 15), 1);
        assert_eq!(profile.folders.len(), 1);
        assert_eq!(profile.connections.len(), 4);
    }
}
