//! What the file panel does with a listing: filter hidden entries, sort,
//! and format sizes and permissions. No I/O.

use std::cmp::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use super::perms::{SETGID, SETUID, STICKY};
use super::{Entry, EntryKind};

/// The column the file list is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
    Perms,
}

/// Dot files (`.bashrc`) count as hidden, as in `ls`.
pub fn is_hidden(e: &Entry) -> bool {
    e.name.starts_with('.')
}

/// Folders first, then by `key` (ties by name), reversed if `!ascending`.
/// The folder-first grouping stays in both directions.
pub fn sort(entries: &mut [Entry], key: SortKey, ascending: bool) {
    entries.sort_by(|a, b| {
        let dirs = (b.kind == EntryKind::Dir).cmp(&(a.kind == EntryKind::Dir));
        if dirs != Ordering::Equal {
            return dirs;
        }
        let by_name = || name_cmp(&a.name, &b.name);
        let ord = match key {
            SortKey::Name => by_name(),
            SortKey::Size => a.size.cmp(&b.size).then_with(by_name),
            SortKey::Modified => a.modified.cmp(&b.modified).then_with(by_name),
            SortKey::Perms => a.perms.cmp(&b.perms).then_with(by_name),
        };
        if ascending { ord } else { ord.reverse() }
    });
}

/// Order of two file names: case-insensitive, digits compared as numbers
/// (`file2` before `file10`). Names that are equal that way (`a1` and `A01`)
/// fall back to a plain comparison, so the order never depends on the server.
pub fn name_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let n = take_number(&mut x);
                let m = take_number(&mut y);
                // Compare by length first (no overflow for long runs), then digits.
                let ord = n
                    .trim_start_matches('0')
                    .len()
                    .cmp(&m.trim_start_matches('0').len())
                    .then_with(|| n.trim_start_matches('0').cmp(m.trim_start_matches('0')));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(c), Some(d)) => {
                let ord = c.to_lowercase().cmp(d.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Takes the run of digits at the front of `it`.
fn take_number(it: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut s = String::new();
    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
        s.push(c);
        it.next();
    }
    s
}

/// `1.5 MB` style, 1024 based like Explorer.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    let places = if v < 10.0 { 1 } else { 0 };
    format!("{} {}", crate::i18n::decimal(v, places), UNITS[unit])
}

/// `drwxr-xr-x` style (setuid/setgid/sticky shown as `s`/`t`).
pub fn format_perms(kind: EntryKind, mode: u32) -> String {
    let mut s = String::with_capacity(10);
    s.push(match kind {
        EntryKind::Dir => 'd',
        EntryKind::Symlink => 'l',
        EntryKind::File => '-',
        EntryKind::Other => '?',
    });
    let special = [(SETUID, 's', 'S'), (SETGID, 's', 'S'), (STICKY, 't', 'T')];
    for (i, shift) in [6u32, 3, 0].into_iter().enumerate() {
        let bits = (mode >> shift) & 7;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        let x = bits & 1 != 0;
        let (flag, on, off) = special[i];
        s.push(match (mode & flag != 0, x) {
            (true, true) => on,
            (true, false) => off,
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    s
}

const SECS_PER_DAY: i64 = 86_400;

/// `YYYY-MM-DD HH:MM` (`DD.MM.YYYY HH:MM` in German) in local time, or UTC
/// where the local zone is unknown.
pub fn format_time(t: SystemTime) -> String {
    let secs = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let local = secs + local_offset_secs(secs);
    let (days, rem) = (
        local.div_euclid(SECS_PER_DAY),
        local.rem_euclid(SECS_PER_DAY),
    );
    let (y, m, d) = civil_from_days(days);
    let (h, min) = (rem / 3600, rem % 3600 / 60);
    // German: 13.12.2026 22:29; otherwise ISO (unambiguous in English).
    if crate::i18n::decimal_sep() == "," {
        format!("{d:02}.{m:02}.{y:04} {h:02}:{min:02}")
    } else {
        format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}")
    }
}

/// Date (year, month, day) of a day count since 1970-01-01, with Howard
/// Hinnant's `civil_from_days` algorithm. It counts in eras of 400 years
/// (146,097 days, after which the calendar repeats) and lets the year start in
/// March, so the leap day is the last day of the year. 719,468 is the number
/// of days from 0000-03-01 to 1970-01-01.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Seconds between 1601-01-01, where Windows `FILETIME` starts, and the
/// Unix epoch, and the number of its 100 ns ticks in a second.
#[cfg(windows)]
const FILETIME_UNIX_OFFSET: i64 = 11_644_473_600;
#[cfg(windows)]
const FILETIME_TICKS_PER_SEC: i64 = 10_000_000;

/// Offset of local time from UTC in seconds, at the moment `secs` (Unix
/// time), so daylight saving time is right for old files too. 0 if the time
/// is out of range or Windows cannot convert it.
#[cfg(windows)]
fn local_offset_secs(secs: i64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let Some(ticks) = secs
        .checked_add(FILETIME_UNIX_OFFSET)
        .and_then(|s| s.checked_mul(FILETIME_TICKS_PER_SEC))
        .and_then(|t| u64::try_from(t).ok())
    else {
        return 0;
    };
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let zero = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let (mut utc, mut local) = (zero, zero);
    // SAFETY: plain conversions on stack values; a null zone means the
    // current one.
    let ok = unsafe {
        FileTimeToSystemTime(&ft, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
    };
    if !ok {
        return 0;
    }
    // Windows gives both as calendar dates; the offset is their difference.
    let minutes = |t: &SYSTEMTIME| {
        days_from_civil(i64::from(t.wYear), u32::from(t.wMonth), u32::from(t.wDay)) * 1440
            + i64::from(t.wHour) * 60
            + i64::from(t.wMinute)
    };
    (minutes(&local) - minutes(&utc)) * 60
}

#[cfg(not(windows))]
fn local_offset_secs(_secs: i64) -> i64 {
    0
}

/// The reverse of [`civil_from_days`].
#[cfg(windows)]
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, kind: EntryKind, size: u64) -> Entry {
        Entry {
            name: name.into(),
            kind,
            size,
            modified: None,
            perms: None,
            uid: None,
            gid: None,
            owner: None,
            group: None,
        }
    }

    #[test]
    fn folders_first_natural_names() {
        let mut v = vec![
            e("file10", EntryKind::File, 1),
            e("b", EntryKind::Dir, 0),
            e("File2", EntryKind::File, 5),
            e("A", EntryKind::Dir, 0),
        ];
        sort(&mut v, SortKey::Name, true);
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["A", "b", "File2", "file10"]);
        sort(&mut v, SortKey::Name, false);
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["b", "A", "file10", "File2"]);
        sort(&mut v, SortKey::Size, false);
        assert_eq!(v[2].name, "File2");
    }

    #[test]
    fn long_digit_runs_do_not_overflow() {
        let a = format!("x{}", "9".repeat(40));
        let b = format!("x1{}", "0".repeat(40));
        assert_eq!(name_cmp(&a, &b), Ordering::Less);
        assert_eq!(name_cmp("a01", "a1"), Ordering::Less);
    }

    #[test]
    fn hidden_is_dot_prefix() {
        assert!(is_hidden(&e(".ssh", EntryKind::Dir, 0)));
        assert!(!is_hidden(&e("a.txt", EntryKind::File, 0)));
    }

    #[test]
    fn sizes() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        // The separator follows the UI language (other tests may switch it).
        assert_eq!(format_size(1536).replace(',', "."), "1.5 KB");
        assert_eq!(format_size(50 * 1024 * 1024), "50 MB");
        assert_eq!(format_size(u64::MAX), "16384 PB");
    }

    #[test]
    fn perms_round_trip() {
        assert_eq!(format_perms(EntryKind::Dir, 0o755), "drwxr-xr-x");
        assert_eq!(format_perms(EntryKind::File, 0o4755), "-rwsr-xr-x");
        assert_eq!(format_perms(EntryKind::Dir, 0o1777), "drwxrwxrwt");
        assert_eq!(format_perms(EntryKind::File, 0o1666), "-rw-rw-rwT");
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(20_819), (2027, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        #[cfg(windows)]
        for days in [-1000, 0, 11_016, 20_820, 30_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        let s = format_time(UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000));
        assert_eq!(s.len(), 16, "{s}");
        // The UI language picks the order (tests may run in either).
        assert!(
            s.starts_with("2027-01-15") || s.starts_with("15.01.2027"),
            "{s}"
        );
    }
}
