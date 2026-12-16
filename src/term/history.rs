//! Commands seen through shell integration, for the history picker. In
//! memory only, per connection (all its tabs), gone when Rift exits. Command
//! lines may hold secrets: they are never logged or written anywhere here
//! (a session log, when the user turned it on, has the raw output anyway).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// Commands kept per connection.
const MAX_PER_KEY: usize = 1000;
/// Longest command that is kept or typed back, in bytes.
const MAX_COMMAND: usize = 4096;

/// One command and the tab it ran in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub command: String,
    pub session: u64,
    /// It ended without an error. False as well if the shell did not say.
    pub worked: bool,
}

// ponytail: one global lock and a linear filter over at most 1000 entries per key;
// fine for a picker, index it if the history ever grows large.
type Store = HashMap<String, VecDeque<Entry>>;

/// The history of all connections, locked. Newest entry last in each.
fn store() -> MutexGuard<'static, Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// History key of a saved connection's tabs.
pub fn connection_key(id: uuid::Uuid) -> String {
    format!("conn:{id}")
}

/// History key of local shell tabs with this title (never shared with a
/// remote connection).
pub fn local_key(title: &str) -> String {
    format!("local:{title}")
}

/// A new id for a terminal tab.
pub fn new_session() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A command that may be typed back from the picker: one line, at most 4 KiB,
/// no control characters (C0, DEL, C1: no line breaks, no escapes) and no
/// invisible format or bidi characters (that could hide what it does).
pub fn is_safe(command: &str) -> bool {
    command.len() <= MAX_COMMAND
        && !command.chars().any(|c| {
            c.is_control()
                || matches!(c,
                    '\u{00AD}' | '\u{061C}' | '\u{180E}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202E}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{FEFF}'
                    | '\u{FFF9}'..='\u{FFFB}'
                    | '\u{E0000}'..='\u{E007F}')
        })
}

/// Remembers `command` for connection `key` (newest last). Multi-line or
/// otherwise odd commands are not kept (see [`is_safe`]).
pub fn add(key: &str, session: u64, command: &str, worked: bool) {
    let command = command.trim();
    if command.is_empty() || !is_safe(command) {
        return;
    }
    let mut map = store();
    let list = map.entry(key.to_string()).or_default();
    // The same command again in the same tab: only its result is new.
    if let Some(last) = list.back_mut()
        && last.command == command
        && last.session == session
    {
        last.worked = worked;
        return;
    }
    list.push_back(Entry {
        command: command.to_string(),
        session,
        worked,
    });
    while list.len() > MAX_PER_KEY {
        list.pop_front();
    }
}

/// Everything remembered for `key`, oldest first.
pub fn entries(key: &str) -> Vec<Entry> {
    store()
        .get(key)
        .map(|l| l.iter().cloned().collect())
        .unwrap_or_default()
}

/// The commands of `key` that worked, oldest first. Corrections of failed ones
/// are partly taken from them.
pub fn worked(key: &str) -> Vec<String> {
    store()
        .get(key)
        .into_iter()
        .flatten()
        .filter(|e| e.worked)
        .map(|e| e.command.clone())
        .collect()
}

/// What the picker lists for `query`: each command once (its newest run),
/// this tab's commands first, newest first within each group. Every word of
/// the query must appear (case-insensitive).
pub fn filter(entries: &[Entry], query: &str, session: u64) -> Vec<Entry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut seen = std::collections::HashSet::new();
    let mut mine = Vec::new();
    let mut other = Vec::new();
    for e in entries.iter().rev() {
        if !seen.insert(e.command.as_str()) {
            continue;
        }
        let lower = e.command.to_lowercase();
        if !words.iter().all(|w| lower.contains(w.as_str())) {
            continue;
        }
        if e.session == session {
            mine.push(e.clone());
        } else {
            other.push(e.clone());
        }
    }
    mine.extend(other);
    mine
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(command: &str, session: u64) -> Entry {
        Entry {
            command: command.into(),
            session,
            worked: true,
        }
    }

    #[test]
    fn filter_dedups_and_puts_this_tab_first() {
        let list = vec![
            e("ls -la", 1),
            e("git status", 2),
            e("ls -la", 1),
            e("docker ps", 1),
            e("git status", 1),
        ];
        let all = filter(&list, "", 1);
        let names: Vec<&str> = all.iter().map(|e| e.command.as_str()).collect();
        assert_eq!(names, vec!["git status", "docker ps", "ls -la"]);
        let other = filter(&list, "", 2);
        assert_eq!(other[0].command, "git status");
        assert_eq!(other[0].session, 1, "newest run of the command");
    }

    #[test]
    fn filter_matches_every_word_case_insensitively() {
        let list = vec![e("git commit -m Fix", 1), e("git push", 1), e("ls", 2)];
        let got: Vec<String> = filter(&list, "GIT fix", 1)
            .into_iter()
            .map(|e| e.command)
            .collect();
        assert_eq!(got, vec!["git commit -m Fix"]);
        assert!(filter(&list, "nothing", 1).is_empty());
        assert_eq!(filter(&list, "  ", 1).len(), 3);
    }

    #[test]
    fn store_keeps_connections_apart_and_skips_repeats() {
        let key = format!("test-{}", new_session());
        add(&key, 7, "make", true);
        add(&key, 7, "make", true);
        add(&key, 7, "  ", true);
        add(&key, 8, "make", true);
        assert_eq!(entries(&key), vec![e("make", 7), e("make", 8)]);
        assert!(entries("test-other-key").is_empty());
        for i in 0..MAX_PER_KEY + 5 {
            add(&key, 7, &format!("c{i}"), true);
        }
        assert_eq!(entries(&key).len(), MAX_PER_KEY);
    }

    #[test]
    fn odd_commands_are_never_kept() {
        let key = format!("test-{}", new_session());
        for bad in [
            "ls\nrm -rf ~",
            "ls\rrm -rf ~",
            "echo \x1b[2J",
            "echo \u{9b}31m",
            "ls \u{202E}txt.exe",
            "rm\u{200B} -rf",
            "a\u{2028}b",
            "x\u{E0041}",
        ] {
            assert!(!is_safe(bad), "{bad:?}");
            add(&key, 1, bad, true);
        }
        assert!(entries(&key).is_empty());
        assert!(is_safe("grep -r 'äöü 日本' /srv | wc -l"));
        assert!(!is_safe(&"x".repeat(5000)));
    }

    #[test]
    fn local_and_remote_keys_never_meet() {
        let id = uuid::Uuid::new_v4();
        assert_ne!(connection_key(id), local_key(&id.to_string()));
        assert_ne!(local_key("conn:x"), connection_key(id));
        assert!(local_key("pwsh").starts_with("local:"));
    }

    #[test]
    fn failed_commands_are_listed_but_do_not_count_as_worked() {
        let key = local_key("worked-test");
        add(&key, 1, "git status", true);
        add(&key, 1, "gti status", false);
        add(&key, 1, "make", false);
        // The second try counts.
        add(&key, 1, "make", true);
        assert_eq!(worked(&key), ["git status", "make"]);
        assert_eq!(entries(&key).len(), 3);
    }
}
