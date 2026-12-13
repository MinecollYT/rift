//! Commands seen through shell integration, for the history picker. In
//! memory only, per connection (all its tabs), gone when Rift exits. Command
//! lines may hold secrets: they are never logged or written anywhere here
//! (a session log, when the user turned it on, has the raw output anyway).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Commands kept per connection.
const MAX_PER_KEY: usize = 1000;

/// One command and the tab it ran in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub command: String,
    pub session: u64,
}

// ponytail: one global lock and a linear filter over at most 1000 entries per key;
// fine for a picker, index it if the history ever grows large.
type Store = Mutex<HashMap<String, VecDeque<Entry>>>;

fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(Store::default)
}

/// A new id for a terminal tab.
pub fn new_session() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Remembers `command` for connection `key` (newest last).
pub fn add(key: &str, session: u64, command: &str) {
    let command = command.trim();
    if command.is_empty() {
        return;
    }
    let mut map = store().lock().unwrap_or_else(|e| e.into_inner());
    let list = map.entry(key.to_string()).or_default();
    if list
        .back()
        .is_some_and(|e| e.command == command && e.session == session)
    {
        return;
    }
    list.push_back(Entry {
        command: command.to_string(),
        session,
    });
    while list.len() > MAX_PER_KEY {
        list.pop_front();
    }
}

/// Everything remembered for `key`, oldest first.
pub fn entries(key: &str) -> Vec<Entry> {
    let map = store().lock().unwrap_or_else(|e| e.into_inner());
    map.get(key)
        .map(|l| l.iter().cloned().collect())
        .unwrap_or_default()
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
        add(&key, 7, "make");
        add(&key, 7, "make");
        add(&key, 7, "  ");
        add(&key, 8, "make");
        assert_eq!(entries(&key), vec![e("make", 7), e("make", 8)]);
        assert!(entries("test-other-key").is_empty());
        for i in 0..MAX_PER_KEY + 5 {
            add(&key, 7, &format!("c{i}"));
        }
        assert_eq!(entries(&key).len(), MAX_PER_KEY);
    }
}
