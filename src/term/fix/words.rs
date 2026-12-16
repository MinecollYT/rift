//! Word comparison and reading words out of program output. Output is
//! untrusted: whatever comes from here is either only compared with what the
//! user typed, or passes [`clean`] before it goes into a suggestion.

/// Longest word of the output that can go into a command, in bytes.
const MAX_WORD: usize = 128;

/// Score of one edit in [`typo`] and [`offered`]. The kind of edit adds at most
/// the same again, which puts the likelier slip first.
const PER_EDIT: usize = 10;

/// The end of `s`, at most `max` bytes.
pub fn tail(s: &str, max: usize) -> &str {
    let mut at = s.len().saturating_sub(max);
    while !s.is_char_boundary(at) {
        at += 1;
    }
    &s[at..]
}

/// The start of `s`, at most `max` bytes.
pub fn head(s: &str, max: usize) -> &str {
    let mut at = s.len().min(max);
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    &s[..at]
}

/// Output made uniform: every kind of quote becomes `'`, no carriage returns.
pub fn normalize(out: &str) -> String {
    out.chars()
        .filter(|&c| c != '\r')
        .map(|c| match c {
            '"' | '`' | '\u{2018}'..='\u{201F}' | '\u{AB}' | '\u{BB}' => '\'',
            _ => c,
        })
        .collect()
}

/// Safe to put into a command: ASCII letters, digits and a few harmless
/// signs, no option, nothing a shell treats specially.
pub fn clean(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= MAX_WORD
        && !word.starts_with(['-', '='])
        && word
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-/:@+=,".contains(&c))
}

/// [`clean`], also for options.
pub fn clean_flag(word: &str) -> bool {
    clean(word.trim_start_matches('-'))
}

/// Text in place of `{}` in `pattern`, on one line each (the first few). An empty
/// side of the pattern means the start or end of the line.
pub fn grab<'o>(out: &'o str, pattern: &str) -> Vec<&'o str> {
    /// Longest text a hole takes, which also keeps this linear.
    const HOLE: usize = 300;
    /// Places looked at, and texts returned. Bounds for hostile output.
    const MAX_PLACES: usize = 64;
    const MAX_FOUND: usize = 8;
    let Some((pre, post)) = pattern.split_once("{}") else {
        return Vec::new();
    };
    let anchor = if pre.is_empty() { post } else { pre };
    let mut found = Vec::new();
    for (at, _) in out.match_indices(anchor).take(MAX_PLACES) {
        let hit = if pre.is_empty() {
            // The hole is in front of the anchor: back to the start of the line.
            tail(&out[..at], HOLE).rsplit('\n').next()
        } else {
            let line = head(&out[at + pre.len()..], HOLE).split('\n').next();
            match post {
                "" => line,
                _ => line.and_then(|l| l.split_once(post)).map(|(hole, _)| hole),
            }
        };
        // Quotes around all of it, not the one that ends "cannot stat 'x'".
        let bare = |h: &'o str| {
            let h = h.trim();
            let inner = h
                .strip_prefix('\'')
                .map(|h| h.strip_suffix('\'').unwrap_or(h));
            inner.unwrap_or(h).trim()
        };
        if let Some(hit) = hit.map(bare).filter(|h| !h.is_empty()) {
            found.push(hit);
            if found.len() == MAX_FOUND {
                break;
            }
        }
    }
    found
}

/// Words a program offers as the right ones ("did you mean ...").
pub fn hinted(out: &str) -> Vec<&str> {
    /// Texts after which such words follow.
    const MARKS: &[&str] = &[
        "id you mean",
        "imilar",
        "aybe you meant",
        "erhaps you meant",
        "could be:",
        "andidates are",
        "hoose from",
        "lifecycle phases are",
        "ähnlichste",
        "das gemeint",
        "Meinten Sie",
        "is ambiguous:",
    ];
    /// How much text after such a mark is read, in bytes and words.
    const AREA: usize = 4096;
    const MAX_WORDS: usize = 400;
    let mut words = Vec::new();
    for mark in MARKS {
        for (at, _) in out.match_indices(mark).take(2) {
            let area = head(&out[at + mark.len()..], AREA);
            words.extend(
                area.split(|c: char| !(c.is_ascii_alphanumeric() || "._-/:@+=".contains(c)))
                    .map(|w| w.trim_end_matches(['.', ':']))
                    .filter(|w| clean_flag(w))
                    .take(MAX_WORDS),
            );
        }
    }
    words
}

/// Number of edits between two words, where an edit inserts, deletes or
/// replaces a letter or swaps two neighbours (optimal string alignment).
/// `usize::MAX` for words of more than 40 letters, which are no command names
/// and would cost time.
pub fn distance(a: &str, b: &str) -> usize {
    const MAX: usize = 40;
    let a: Vec<char> = a.chars().take(MAX + 1).collect();
    let b: Vec<char> = b.chars().take(MAX + 1).collect();
    if a.len() > MAX || b.len() > MAX {
        return usize::MAX;
    }
    // Only the last three rows of the usual table are needed.
    let mut rows = [[0usize; MAX + 1]; 3];
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        let (now, last, before) = (i % 3, (i + 2) % 3, (i + 1) % 3);
        rows[now][0] = i;
        for j in 1..=b.len() {
            let replace = usize::from(a[i - 1] != b[j - 1]);
            let mut d = (rows[last][j] + 1)
                .min(rows[now][j - 1] + 1)
                .min(rows[last][j - 1] + replace);
            // Two neighbours swapped.
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(rows[before][j - 2] + 1);
            }
            rows[now][j] = d;
        }
    }
    rows[a.len() % 3][b.len()]
}

/// How far `right` is from `typed` (smaller is closer), `None` if it is too
/// far to be a typo. Strict for short words, where everything is close.
pub fn typo(typed: &str, right: &str) -> Option<usize> {
    let (n, m) = (typed.chars().count(), right.chars().count());
    let max = match n {
        0 | 1 => return None,
        2..=5 => 1,
        6..=9 => 2,
        _ => 3,
    };
    if typed == right || n.abs_diff(m) > max {
        return None;
    }
    // The y and z keys change places between keyboard layouts.
    let swapped: String = typed
        .chars()
        .map(|c| match c {
            'y' => 'z',
            'z' => 'y',
            c => c,
        })
        .collect();
    if n > 2 && swapped == right {
        return Some(5);
    }
    let d = distance(typed, right);
    if d > max {
        return None;
    }
    let other_start = typed.chars().next() != right.chars().next();
    // Same letters in another order means that letters changed places.
    let mut sorted: (Vec<char>, Vec<char>) = (typed.chars().collect(), right.chars().collect());
    sorted.0.sort_unstable();
    sorted.1.sort_unstable();
    let swap = sorted.0 == sorted.1;
    let replaced = n == m && !swap;
    // With two or three letters almost any command is one edit away.
    if (n == 2 && !swap) || (n == 3 && replaced && other_start) {
        return None;
    }
    // Swapped letters are the likeliest slip, then one too few or too many.
    let kind = match (swap, replaced) {
        (true, _) => 0,
        (_, false) => 4,
        _ => 6,
    };
    // The first letter is rarely the wrong one.
    Some(d * PER_EDIT + kind + if other_start && !swap { 4 } else { 0 })
}

/// Like [`typo`], but for subcommands the program itself offered. Those may be
/// a little further away, and an abbreviation counts (`heroku log` for `logs`).
/// Only a few letters may be added that way, so output cannot lead from a short
/// word to one of its own choice. Never use this for names of hosts, images,
/// packages or branches: there the longer name is somebody else's.
pub fn offered(typed: &str, right: &str) -> Option<usize> {
    if typed == right {
        return None;
    }
    if let Some(score) = typo(typed, right) {
        return Some(score);
    }
    let n = typed.chars().count();
    // Any real typo is closer than an abbreviation.
    if n >= 2
        && let Some(rest) = right.strip_prefix(typed)
        && rest.len() <= 4
        && rest.bytes().all(|c| c.is_ascii_alphabetic())
    {
        return Some(20);
    }
    let d = distance(typed, right);
    (n >= 3 && d <= 1 + n / 4).then(|| d * PER_EDIT + 5)
}

/// Whether `word` from the output can stand in for `typed` without getting
/// another meaning. A sign that programs interpret has to be in the typed word
/// already: `:main` and `+main` are refspecs, `nginx-` removes a package for
/// apt, and `host:path`, `a=b` or `user@host` are more than a name.
pub fn same_shape(typed: &str, word: &str) -> bool {
    // A sign at the start, if there is one.
    let first = |w: &str| w.chars().next().filter(|c| !c.is_ascii_alphanumeric());
    clean_flag(word)
        && first(word) == first(typed)
        && word.ends_with('-') == typed.ends_with('-')
        && word.contains("..") == typed.contains("..")
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c) || typed.contains(c))
}

/// A plain name for a git remote: never an address or a path.
pub fn is_remote(word: &str) -> bool {
    same_shape("a", word)
}

/// A plain branch name: no refspec (`a:b`, `+a`), no revision (`a..b`, `a@{1}`).
pub fn is_branch(word: &str) -> bool {
    same_shape("a/b", word) && !word.ends_with('/') && !word.contains("//")
}

/// A plain package name, without version, architecture or address.
pub fn is_package(word: &str) -> bool {
    same_shape("a+", word)
}

/// The closest of `candidates` (score, word): one, or two that are equally
/// close. With more than that it would be a guess, so none.
pub fn best(mut candidates: Vec<(usize, &str)>) -> Vec<String> {
    candidates.sort_by_key(|c| c.0);
    let top = candidates.first().map_or(0, |c| c.0);
    let mut out: Vec<String> = Vec::new();
    for (score, word) in candidates {
        if score <= top + 1 && !out.iter().any(|w| w == word) {
            out.push(word.to_string());
        }
    }
    if out.len() > 2 {
        out.clear();
    }
    out
}
