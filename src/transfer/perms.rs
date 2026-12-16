//! Permission and ownership editing: the state of the permissions dialog
//! (one or many entries, mixed bits), how a change applies to each entry
//! and to the contents of folders, and the server's user and group lists.
//!
//! Pure logic only; `transfer::remote` runs it against a server and
//! `ui::files` draws it. Account files come from the server: untrusted,
//! capped and parsed line by line.

use super::EntryKind;

/// Every bit the dialog edits: setuid, setgid, sticky and `rwxrwxrwx`.
pub const ALL: u32 = 0o7777;
/// The execute bits (owner, group, others).
pub const EXEC: u32 = 0o111;
pub const SETUID: u32 = 0o4000;
pub const SETGID: u32 = 0o2000;
pub const STICKY: u32 = 0o1000;

/// Largest account file (`/etc/passwd`, `/etc/group`, `getent` output)
/// that is read; the rest is ignored.
pub const ACCOUNTS_CAP: usize = 1 << 20;
/// Longest user or group name taken from the server.
const MAX_NAME: usize = 64;

/// Octal mode typed into the dialog: 3 or 4 digits 0-7 (`755`, `0644`,
/// `4755`). Anything else is refused.
pub fn parse_octal(text: &str) -> Option<u32> {
    let t = text.trim();
    if !(3..=4).contains(&t.len()) || !t.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return None;
    }
    u32::from_str_radix(t, 8).ok()
}

/// `755`, or `4755` when a special bit is set.
pub fn octal(mode: u32) -> String {
    let mode = mode & ALL;
    if mode & 0o7000 != 0 {
        format!("{mode:04o}")
    } else {
        format!("{mode:03o}")
    }
}

/// State of one checkbox of the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tri {
    Off,
    On,
    /// Differs between the selected entries; left as it is.
    Mixed,
}

/// The dialog's bits: `on` are set, `mixed` differ between the entries
/// and are left untouched; every other bit is cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PermState {
    pub on: u32,
    pub mixed: u32,
}

impl PermState {
    /// State of the selection: a bit set in every mode is on, a bit set in
    /// some is mixed. Entries without known permissions are left out; when
    /// none is known every bit is mixed, so nothing changes by accident.
    pub fn merge(modes: impl IntoIterator<Item = u32>) -> Self {
        let mut all = ALL;
        let mut any = 0;
        let mut seen = false;
        for m in modes {
            all &= m;
            any |= m;
            seen = true;
        }
        if !seen {
            return Self { on: 0, mixed: ALL };
        }
        Self {
            on: all & ALL,
            mixed: (any & !all) & ALL,
        }
    }

    /// Every bit decided: exactly `mode`.
    pub fn exact(mode: u32) -> Self {
        Self {
            on: mode & ALL,
            mixed: 0,
        }
    }

    /// How the checkbox for `bit` (a single bit) is drawn.
    pub fn tri(&self, bit: u32) -> Tri {
        if self.mixed & bit != 0 {
            Tri::Mixed
        } else if self.on & bit != 0 {
            Tri::On
        } else {
            Tri::Off
        }
    }

    /// A checkbox was clicked: the bit is now set or cleared for all.
    pub fn set(&mut self, bit: u32, on: bool) {
        self.mixed &= !bit;
        if on {
            self.on |= bit;
        } else {
            self.on &= !bit;
        }
    }

    /// The octal field, when no bit is mixed.
    pub fn octal(&self) -> Option<String> {
        (self.mixed == 0).then(|| octal(self.on))
    }

    /// `rwxr-xr-x` (with `s`/`S`/`t`/`T`); a mixed bit shows as `?`.
    pub fn symbolic(&self) -> String {
        let mut s = String::with_capacity(9);
        // As in `ls -l`, a special bit shares the place of `x`: lower case
        // when the execute bit is set too, upper case when it is not.
        let special = [(SETUID, 's', 'S'), (SETGID, 's', 'S'), (STICKY, 't', 'T')];
        for (i, shift) in [6u32, 3, 0].into_iter().enumerate() {
            for (j, c) in ['r', 'w'].into_iter().enumerate() {
                let bit = 1 << (shift + 2 - j as u32);
                s.push(match self.tri(bit) {
                    Tri::On => c,
                    Tri::Off => '-',
                    Tri::Mixed => '?',
                });
            }
            let x = 1 << shift;
            let (flag, on, off) = special[i];
            s.push(match (self.tri(flag), self.tri(x)) {
                (Tri::Mixed, _) | (_, Tri::Mixed) => '?',
                (Tri::On, Tri::On) => on,
                (Tri::On, _) => off,
                (_, Tri::On) => 'x',
                _ => '-',
            });
        }
        s
    }

    /// The new mode of an entry that had `old`: every bit the dialog
    /// decided, the mixed ones as they were.
    pub fn apply(&self, old: u32) -> u32 {
        ((old & self.mixed) | (self.on & !self.mixed)) & ALL
    }
}

/// What a recursive change touches inside the selected folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recurse {
    pub files: bool,
    pub dirs: bool,
    /// Execute bits only on folders (`chmod X`): files keep theirs.
    pub x_dirs_only: bool,
}

impl Default for Recurse {
    fn default() -> Self {
        Self {
            files: true,
            dirs: true,
            x_dirs_only: true,
        }
    }
}

impl Recurse {
    /// Whether an entry of `kind` inside a selected folder is changed.
    /// Links are never changed (a change would reach their target).
    pub fn touches(&self, kind: EntryKind) -> bool {
        match kind {
            EntryKind::Dir => self.dirs,
            EntryKind::File => self.files,
            EntryKind::Symlink | EntryKind::Other => false,
        }
    }

    /// The new mode of an entry inside a selected folder, `None` when it is
    /// left alone.
    pub fn apply(&self, state: &PermState, kind: EntryKind, old: u32) -> Option<u32> {
        if !self.touches(kind) {
            return None;
        }
        // "Mixed" means "leave it", which is what files need here.
        let mut state = *state;
        if kind == EntryKind::File && self.x_dirs_only {
            state.mixed |= EXEC;
        }
        Some(state.apply(old))
    }
}

/// Whether `now` (an `lstat` or `fstat` just before a change) is still
/// the entry `listed` described: same kind and owner, and for anything
/// but a folder the same size and modification time. A link swapped in
/// for a file or folder, or a path that now resolves somewhere else,
/// fails this.
pub fn same_object(listed: &super::Entry, now: &super::Entry) -> bool {
    listed.kind == now.kind
        && listed.uid == now.uid
        && listed.gid == now.gid
        && (listed.kind == EntryKind::Dir
            || (listed.size == now.size && listed.modified == now.modified))
}

/// A user or group of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub id: u32,
}

/// Users and groups of the server, to choose from and to show names for
/// numbers. Empty when the server does not tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Accounts {
    pub users: Vec<Account>,
    pub groups: Vec<Account>,
}

impl Accounts {
    pub fn user_name(&self, uid: u32) -> Option<&str> {
        name_of(&self.users, uid)
    }

    pub fn group_name(&self, gid: u32) -> Option<&str> {
        name_of(&self.groups, gid)
    }
}

/// The name for `id`. Several accounts can share one; the first is used.
fn name_of(list: &[Account], id: u32) -> Option<&str> {
    list.iter().find(|a| a.id == id).map(|a| a.name.as_str())
}

/// Users of a `passwd` file (`name:x:uid:gid:...`).
pub fn parse_passwd(text: &[u8]) -> Vec<Account> {
    parse_accounts(text, 7)
}

/// Groups of a `group` file (`name:x:gid:members`).
pub fn parse_group(text: &[u8]) -> Vec<Account> {
    parse_accounts(text, 4)
}

/// `name:password:id:...` lines with exactly `fields` fields. Comments, NIS
/// markers (`+`, `-`), names with odd characters and lines that do not
/// fit are skipped; at most [`ACCOUNTS_CAP`] bytes are read. Sorted by
/// name, the first entry of a name wins.
fn parse_accounts(text: &[u8], fields: usize) -> Vec<Account> {
    let text = &text[..text.len().min(ACCOUNTS_CAP)];
    let text = String::from_utf8_lossy(text);
    let mut out: Vec<Account> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() != fields {
            continue;
        }
        let name = parts[0];
        let ok_name = is_plain_name(name) && !name.starts_with(['#', '+', '-']);
        let Ok(id) = parts[2].parse::<u32>() else {
            continue;
        };
        if ok_name && !out.iter().any(|a| a.name == name) {
            out.push(Account {
                name: name.to_string(),
                id,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Whether a user or group name sent by the server is short and made only
/// of characters that real account names use. Others are dropped: the name
/// is shown to the user, and odd text there could only confuse.
pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '$' | '@'))
}

/// Owner or group as the listing shows it: the name, else the number.
pub fn owner_text(name: Option<&str>, id: Option<u32>) -> String {
    match (name, id) {
        (Some(n), _) if !n.is_empty() => n.to_string(),
        (_, Some(id)) => id.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn octal_text_round_trips() {
        assert_eq!(parse_octal("755"), Some(0o755));
        assert_eq!(parse_octal(" 0644 "), Some(0o644));
        assert_eq!(parse_octal("4755"), Some(0o4755));
        for bad in ["", "75", "77777", "789", "rwx", "-755", "0x755", "7 5"] {
            assert_eq!(parse_octal(bad), None, "{bad:?}");
        }
        assert_eq!(octal(0o755), "755");
        assert_eq!(octal(0o644), "644");
        assert_eq!(octal(0o4755), "4755");
        assert_eq!(octal(0o1777), "1777");
        assert_eq!(octal(0o100644), "644");
    }

    #[test]
    fn bits_and_symbolic_stay_in_sync() {
        let mut s = PermState::exact(parse_octal("755").unwrap());
        assert_eq!(s.symbolic(), "rwxr-xr-x");
        s.set(0o020, true);
        assert_eq!(s.octal().as_deref(), Some("775"));
        assert_eq!(s.symbolic(), "rwxrwxr-x");
        s.set(SETUID, true);
        assert_eq!(s.octal().as_deref(), Some("4775"));
        assert_eq!(s.symbolic(), "rwsrwxr-x");
        s.set(0o100, false);
        assert_eq!(s.symbolic(), "rwSrwxr-x");
        assert_eq!(PermState::exact(0o1777).symbolic(), "rwxrwxrwt");
        assert_eq!(PermState::exact(0o1776).symbolic(), "rwxrwxrwT");
        assert_eq!(PermState::exact(0o2750).symbolic(), "rwxr-s---");
        assert_eq!(PermState::exact(0).symbolic(), "---------");
        // The listing's own formatter agrees.
        for m in [0o755, 0o4755, 0o2711, 0o1777, 0o640] {
            assert_eq!(
                PermState::exact(m).symbolic(),
                &super::super::listing::format_perms(EntryKind::File, m)[1..]
            );
        }
    }

    #[test]
    fn mixed_selection_changes_only_decided_bits() {
        let s = PermState::merge([0o644, 0o755]);
        assert_eq!(s.tri(0o400), Tri::On);
        assert_eq!(s.tri(0o100), Tri::Mixed);
        assert_eq!(s.tri(0o002), Tri::Off);
        assert_eq!(s.octal(), None);
        assert_eq!(s.symbolic(), "rw?r-?r-?");
        // Unchanged dialog: nothing changes.
        assert_eq!(s.apply(0o644), 0o644);
        assert_eq!(s.apply(0o755), 0o755);
        // Group write ticked: added to both, execute bits stay as they were.
        let mut w = s;
        w.set(0o020, true);
        assert_eq!(w.apply(0o644), 0o664);
        assert_eq!(w.apply(0o755), 0o775);
        // Owner execute decided: now the same for both.
        w.set(0o100, true);
        assert_eq!(w.apply(0o644), 0o764);
        // Typing an octal decides everything.
        let typed = PermState::exact(0o600);
        assert_eq!(typed.apply(0o4755), 0o600);
        let unknown = PermState::merge([]);
        assert_eq!((unknown.octal(), unknown.apply(0o640)), (None, 0o640));
        assert_eq!(PermState::merge([0o640]), PermState::exact(0o640));
    }

    #[test]
    fn recursive_x_only_on_folders() {
        let s = PermState::exact(0o755);
        let r = Recurse::default();
        assert_eq!(r.apply(&s, EntryKind::Dir, 0o700), Some(0o755));
        // Files get r/w from the dialog but keep their own execute bits.
        assert_eq!(r.apply(&s, EntryKind::File, 0o600), Some(0o644));
        assert_eq!(r.apply(&s, EntryKind::File, 0o700), Some(0o744));
        assert_eq!(r.apply(&s, EntryKind::Symlink, 0o777), None);
        assert_eq!(r.apply(&s, EntryKind::Other, 0o600), None);
        let plain = Recurse {
            x_dirs_only: false,
            ..r
        };
        assert_eq!(plain.apply(&s, EntryKind::File, 0o600), Some(0o755));
        let dirs_only = Recurse { files: false, ..r };
        assert_eq!(dirs_only.apply(&s, EntryKind::File, 0o600), None);
        assert_eq!(dirs_only.apply(&s, EntryKind::Dir, 0o700), Some(0o755));
        let files_only = Recurse { dirs: false, ..r };
        assert_eq!(files_only.apply(&s, EntryKind::Dir, 0o700), None);
    }

    #[test]
    fn swapped_entries_are_not_the_same_object() {
        let file = super::super::Entry {
            name: "a".into(),
            kind: EntryKind::File,
            size: 10,
            modified: None,
            perms: Some(0o644),
            uid: Some(1000),
            gid: Some(1000),
            owner: None,
            group: None,
        };
        assert!(same_object(&file, &file.clone()));
        // Permissions may differ (that is what changes).
        let chmodded = super::super::Entry {
            perms: Some(0o600),
            ..file.clone()
        };
        assert!(same_object(&file, &chmodded));
        for other in [
            super::super::Entry {
                kind: EntryKind::Symlink,
                ..file.clone()
            },
            super::super::Entry {
                uid: Some(0),
                ..file.clone()
            },
            super::super::Entry {
                gid: Some(0),
                ..file.clone()
            },
            super::super::Entry {
                size: 11,
                ..file.clone()
            },
            super::super::Entry {
                modified: Some(std::time::SystemTime::UNIX_EPOCH),
                ..file.clone()
            },
        ] {
            assert!(!same_object(&file, &other), "{other:?}");
        }
        // A folder's size and time change with its contents: not compared.
        let dir = super::super::Entry {
            kind: EntryKind::Dir,
            ..file.clone()
        };
        let grown = super::super::Entry {
            size: 4096,
            ..dir.clone()
        };
        assert!(same_object(&dir, &grown));
        let link = super::super::Entry {
            kind: EntryKind::Symlink,
            ..dir.clone()
        };
        assert!(!same_object(&dir, &link));
    }

    #[test]
    fn passwd_and_group_parsing() {
        let passwd = b"# comment\n\
            root:x:0:0:root:/root:/bin/bash\n\
            daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\r\n\
            \n\
            +::::::\n\
            -baduser:x:5:5::/:/bin/false\n\
            broken line without colons\n\
            short:x:7\n\
            nonum:x:abc:1::/:/bin/sh\n\
            evil\x1b[31m:x:9:9::/:/bin/sh\n\
            root:x:99:99:dup:/:/bin/sh\n\
            www-data:x:33:33:www:/var/www:/usr/sbin/nologin\n";
        let users = parse_passwd(passwd);
        let names: Vec<(&str, u32)> = users.iter().map(|a| (a.name.as_str(), a.id)).collect();
        assert_eq!(names, [("daemon", 1), ("root", 0), ("www-data", 33)]);
        let groups = parse_group(b"root:x:0:\nwheel:x:10:alice,bob\nbad:x:\nstaff:*:50:\n");
        let names: Vec<(&str, u32)> = groups.iter().map(|a| (a.name.as_str(), a.id)).collect();
        assert_eq!(names, [("root", 0), ("staff", 50), ("wheel", 10)]);
        let acc = Accounts { users, groups };
        assert_eq!(acc.user_name(33), Some("www-data"));
        assert_eq!(acc.group_name(10), Some("wheel"));
        assert_eq!(acc.user_name(1234), None);
        assert!(parse_passwd(b"").is_empty() && parse_group(b"\xff\xfe").is_empty());
    }

    #[test]
    fn huge_account_files_are_capped() {
        let mut big = Vec::new();
        let mut n = 0u32;
        while big.len() < ACCOUNTS_CAP + 4096 {
            big.extend_from_slice(format!("u{n}:x:{n}:{n}::/:/bin/sh\n").as_bytes());
            n += 1;
        }
        let users = parse_passwd(&big);
        assert!(!users.is_empty());
        assert!(users.len() < n as usize, "lines past the cap are ignored");
        // A line cut by the cap is never half taken.
        assert!(users.iter().all(|a| a.name == format!("u{}", a.id)));
    }

    #[test]
    fn owner_text_falls_back_to_the_number() {
        assert_eq!(owner_text(Some("www"), Some(33)), "www");
        assert_eq!(owner_text(None, Some(33)), "33");
        assert_eq!(owner_text(Some(""), Some(0)), "0");
        assert_eq!(owner_text(None, None), "");
    }
}
