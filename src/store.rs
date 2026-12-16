//! Reads and writes Rift's TOML files: the app config and one file per
//! profile in `profiles/`. Functions take explicit paths; callers resolve
//! them via `platform::config_dir()`.
//!
//! Two rules protect the user's data. A file is replaced in one step
//! ([`save`]), so a crash leaves the old or the new version but never half of
//! one. And a file that cannot be read is moved aside or left alone, never
//! overwritten with defaults ([`LoadResult`]).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;

use uuid::Uuid;

use crate::model::Profile;

/// What [`load`] found. Every variant holds a value to go on with, but the
/// caller has to look at the variant before it saves: see
/// `QuarantineFailed` and `Unreadable`.
#[derive(Debug)]
pub enum LoadResult<T> {
    Ok(T),
    /// File does not exist; holds defaults.
    Missing(T),
    /// File content was invalid. It was moved to `backup`, `value` holds defaults.
    Corrupt {
        value: T,
        backup: PathBuf,
        error: String,
    },
    /// File content was invalid and moving it away failed. The bad file is still at the
    /// original path; callers must NOT save over it.
    QuarantineFailed {
        value: T,
        error: String,
    },
    /// File could not be read (permission, lock, IO error). Nothing was moved; `value`
    /// holds defaults. Callers must NOT save over the file.
    Unreadable {
        value: T,
        error: String,
    },
}

impl<T> LoadResult<T> {
    /// Borrows the loaded value, or the defaults if there was none.
    pub fn value(&self) -> &T {
        match self {
            Self::Ok(v)
            | Self::Missing(v)
            | Self::Corrupt { value: v, .. }
            | Self::QuarantineFailed { value: v, .. }
            | Self::Unreadable { value: v, .. } => v,
        }
    }

    /// The loaded value, or the defaults if there was none.
    pub fn into_value(self) -> T {
        match self {
            Self::Ok(v)
            | Self::Missing(v)
            | Self::Corrupt { value: v, .. }
            | Self::QuarantineFailed { value: v, .. }
            | Self::Unreadable { value: v, .. } => v,
        }
    }
}

/// UTF-8 byte order mark. Notepad can write one when a user edits a file by
/// hand; it is cut off before parsing.
const BOM: &[u8] = b"\xEF\xBB\xBF";

fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(BOM).unwrap_or(bytes)
}

/// Renames a bad file to `<file>.bad-<unix time>`, so the user can still
/// repair it. Returns the new path. A counter is added to the name if it is
/// taken: an earlier backup is never overwritten.
fn quarantine(path: &Path) -> io::Result<PathBuf> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let name = name.unwrap_or_else(|| "file".into());
    let mut n = 0u32;
    loop {
        let suffix = if n == 0 {
            format!("bad-{ts}")
        } else {
            format!("bad-{ts}-{n}")
        };
        let backup = path.with_file_name(format!("{name}.{suffix}"));
        if !backup.exists() {
            fs::rename(path, &backup)?;
            return Ok(backup);
        }
        n += 1;
    }
}

/// Reads a TOML file. Never fails: the result says what was wrong and holds
/// defaults in that case. A file with invalid content is moved away first
/// ([`quarantine`]); an empty one counts as invalid, because Rift itself
/// never writes one.
pub fn load<T: Default + DeserializeOwned>(path: &Path) -> LoadResult<T> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return LoadResult::Missing(T::default()),
        Err(e) => {
            return LoadResult::Unreadable {
                value: T::default(),
                error: e.to_string(),
            };
        }
    };
    let parsed = match std::str::from_utf8(strip_bom(&bytes)) {
        Ok(s) if s.trim().is_empty() => Err("file is empty".to_string()),
        Ok(s) => toml::from_str::<T>(s).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match parsed {
        Ok(v) => LoadResult::Ok(v),
        Err(error) => corrupt(path, error),
    }
}

/// Moves the invalid file at `path` away and builds the result for it.
/// `error` is what the parser said.
fn corrupt<T: Default>(path: &Path, error: String) -> LoadResult<T> {
    match quarantine(path) {
        Ok(backup) => LoadResult::Corrupt {
            value: T::default(),
            backup,
            error,
        },
        Err(e) => LoadResult::QuarantineFailed {
            value: T::default(),
            error: format!("{error}; backup failed: {e}"),
        },
    }
}

/// Writes `value` as TOML, atomically like [`save_bytes`].
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    save_text(path, &to_text(value)?)
}

/// `value` as the TOML text [`save`] writes.
pub fn to_text<T: Serialize>(value: &T) -> io::Result<String> {
    toml::to_string_pretty(value).map_err(io::Error::other)
}

/// [`save`] for text that is already serialized.
pub fn save_text(path: &Path, text: &str) -> io::Result<()> {
    save_bytes(path, text.as_bytes())
}

/// Writes `<file>.tmp`, flushes it to the disk and renames it over `path`.
/// The flush comes first, so that the rename never makes a file visible whose
/// content is not on the disk yet. Creates the folder if it is missing. If
/// anything fails, `path` keeps its old content and the temp file is removed.
pub fn save_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = tmp_path(path);
    let mut f = fs::File::create(&tmp)?;
    let written = f.write_all(bytes).and_then(|()| f.sync_all());
    // Windows neither renames nor deletes a file that is still open.
    drop(f);
    written
        .and_then(|()| fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
}

/// The temp file [`save_bytes`] uses for `path`. A crash can leave it behind;
/// the next save overwrites it.
pub fn tmp_path(path: &Path) -> PathBuf {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    PathBuf::from(tmp)
}

/// File of profile `name` below the config folder `dir`. `name` becomes part
/// of the path, so check it with [`validate_profile_name`] first.
pub fn profile_path(dir: &Path, name: &str) -> PathBuf {
    dir.join("profiles").join(format!("{name}.toml"))
}

/// Names of all profiles below the config folder `dir`, sorted. Empty if the
/// folder is missing.
pub fn list_profiles(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir.join("profiles")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

/// A profile's name as shown: the built-in "default" profile in the UI
/// language ("Standard"); its folder keeps the name.
pub fn profile_label(name: &str) -> String {
    if name == "default" {
        rust_i18n::t!("sidebar.default_profile").to_string()
    } else {
        name.to_string()
    }
}

/// Whether `name` can be a profile name, that is a file name on Windows:
/// 1 to 64 characters, no path parts (`..`, slashes, drive letters), no
/// character or device name that Windows reserves, no dot or space at the
/// end (Windows drops those silently).
pub fn validate_profile_name(name: &str) -> bool {
    let len = name.chars().count();
    if !(1..=64).contains(&len) || name.contains("..") {
        return false;
    }
    if name.ends_with(['.', ' ']) || name.starts_with(' ') {
        return false;
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return false;
    }
    // Reserved device names are reserved with any extension too ("con.x").
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let up = stem.to_ascii_uppercase();
    let reserved = matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((up.starts_with("COM") || up.starts_with("LPT"))
            && up.len() == 4
            && matches!(up.as_bytes()[3], b'1'..=b'9'));
    !reserved
}

/// [`validate_profile_name`] as an `InvalidInput` error.
fn check_name(name: &str) -> io::Result<()> {
    if validate_profile_name(name) {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("invalid profile name: {name:?}"),
    ))
}

/// Puts the profile's name into an "already exists" error; other errors stay
/// as they are.
fn map_exists(e: io::Error, name: &str) -> io::Error {
    if e.kind() == io::ErrorKind::AlreadyExists {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("profile exists: {name}"),
        )
    } else {
        e
    }
}

/// Creates an empty profile. Fails if it exists.
pub fn create_profile(dir: &Path, name: &str) -> io::Result<()> {
    create_profile_with(dir, name, &Profile::default())
}

/// Creates profile `name` with `profile` as content. Fails if it exists
/// (`create_new` checks that and creates the file in one step), so nothing is
/// ever overwritten.
pub fn create_profile_with(dir: &Path, name: &str, profile: &Profile) -> io::Result<()> {
    check_name(name)?;
    let text = to_text(profile)?;
    let path = profile_path(dir, name);
    fs::create_dir_all(dir.join("profiles"))?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| map_exists(e, name))?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

/// Profile names compare case-insensitively on Windows (case-insensitive file system).
pub fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

/// Renames a profile file. Fails if `to` exists. The caller updates
/// `Config::active_profile` if needed.
pub fn rename_profile(dir: &Path, from: &str, to: &str) -> io::Result<()> {
    check_name(from)?;
    check_name(to)?;
    let dst = profile_path(dir, to);
    // `fs::rename` would replace an existing `dst`. A hard link fails then,
    // even if another Rift creates the file at this very moment.
    let src = profile_path(dir, from);
    fs::hard_link(&src, &dst).map_err(|e| map_exists(e, to))?;
    fs::remove_file(&src)
}

/// Reads a profile file without moving it away on errors (unlike [`load`]).
/// For profiles that are only looked at, not opened.
pub fn read_profile(dir: &Path, name: &str) -> io::Result<Profile> {
    let bytes = fs::read(profile_path(dir, name))?;
    let text = std::str::from_utf8(strip_bom(&bytes))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    toml::from_str(text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Copies profile `from` to the new profile `to`, with new ids for every
/// folder, identity and connection (see [`Profile::renew_ids`]). Returns the
/// (old, new) ids of the secret owners so the caller can copy the secrets.
pub fn duplicate_profile(dir: &Path, from: &str, to: &str) -> io::Result<Vec<(Uuid, Uuid)>> {
    check_name(from)?;
    check_name(to)?;
    // Reading converts a version 1 file like `load` does; the split-off
    // identities have no secrets yet, so their source is the original's.
    let mut profile = read_profile(dir, from)?;
    let split = std::mem::take(&mut profile.migrated_secrets);
    let mut owners = profile.renew_ids();
    for (old, _) in &mut owners {
        if let Some((orig, _)) = split.iter().find(|(_, copy)| copy == old) {
            *old = *orig;
        }
    }
    create_profile_with(dir, to, &profile)?;
    Ok(owners)
}

/// Secret owners of profile `name` that no other profile uses: the other
/// files in `dir` and `active` (the in-memory active profile). Profiles
/// duplicated by older versions share ids, and their secrets must survive.
/// Empty if the file cannot be read or parsed.
pub fn exclusive_secret_owners(dir: &Path, name: &str, active: &Profile) -> Vec<Uuid> {
    let Ok(profile) = read_profile(dir, name) else {
        return Vec::new();
    };
    let mut used: std::collections::HashSet<Uuid> = active.secret_owners().collect();
    for other in list_profiles(dir) {
        if same_name(&other, name) {
            continue;
        }
        match read_profile(dir, &other) {
            Ok(p) => used.extend(p.secret_owners()),
            // Unknown ids: keep every secret rather than guess.
            Err(_) => return Vec::new(),
        }
    }
    profile
        .secret_owners()
        .filter(|id| !used.contains(id))
        .collect()
}

/// Deletes a profile file. Refuses the active profile and the last remaining
/// one. The secrets stay; see [`exclusive_secret_owners`] for which of them
/// the caller may delete.
pub fn delete_profile(dir: &Path, name: &str, active: &str) -> io::Result<()> {
    check_name(name)?;
    if same_name(name, active) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "cannot delete the active profile",
        ));
    }
    if list_profiles(dir).len() <= 1 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "cannot delete the last profile",
        ));
    }
    fs::remove_file(profile_path(dir, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use std::time::Instant;
    use uuid::Uuid;

    fn sample_profile() -> Profile {
        let f1 = Folder {
            name: "prod".into(),
            icon: Some("rocket".into()),
            ..Default::default()
        };
        let f2 = Folder {
            name: "db".into(),
            parent: Some(f1.id),
            ..Default::default()
        };
        let ids = vec![
            Identity {
                name: "imported".into(),
                login: Login {
                    username: "root".into(),
                    auth: Auth::Key {
                        source: KeySource::Imported,
                        save_passphrase: true,
                    },
                    public_key: Some("ssh-ed25519 AAAA".into()),
                },
                ..Default::default()
            },
            Identity {
                name: "file".into(),
                login: Login {
                    username: "deploy".into(),
                    auth: Auth::Key {
                        source: KeySource::File {
                            path: PathBuf::from("C:/Users/x/.ssh/id_ed25519"),
                        },
                        save_passphrase: false,
                    },
                    public_key: None,
                },
                ..Default::default()
            },
            Identity {
                name: "agent".into(),
                login: Login {
                    auth: Auth::Agent,
                    ..Default::default()
                },
                ..Default::default()
            },
        ];
        let conns = (0..3)
            .map(|i| Connection {
                name: format!("c{i}"),
                host: format!("h{i}.example.com"),
                // The middle one has own credentials with a saved password.
                credentials: if i == 1 {
                    Credentials::Own(Login {
                        username: "pi".into(),
                        auth: Auth::Password { save: true },
                        public_key: None,
                    })
                } else {
                    Credentials::Identity { id: ids[i].id }
                },
                folder: Some(f2.id),
                color: Some(TagColor::Teal),
                note: "multi\nline \"note\"".into(),
                startup_command: "tmux a".into(),
                port: 2200 + i as u16,
                icon: (i == 0).then(|| "debian".into()),
                ..Default::default()
            })
            .collect();
        Profile {
            folders: vec![f1, f2],
            identities: ids,
            connections: conns,
            ..Default::default()
        }
    }

    fn sample_config() -> Config {
        let mut c = Config {
            active_profile: "work".into(),
            ..Default::default()
        };
        c.settings.accent = Some(Rgba {
            r: 1,
            g: 2,
            b: 3,
            a: 255,
        });
        c.settings.keymap_preset = KeymapPreset::Tmux;
        c.settings
            .keymap_overrides
            .insert(Action::NewTab, Some("ctrl-n".into()));
        c.settings.keymap_overrides.insert(Action::GotoTab9, None);
        c
    }

    #[test]
    fn failed_save_leaves_no_temp_file() {
        let d = tempfile::tempdir().unwrap();
        // A folder in the place of the file makes the final rename fail.
        let path = d.path().join("p.toml");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("inside"), "x").unwrap();
        assert!(save_bytes(&path, b"new").is_err());
        assert!(!tmp_path(&path).exists());
        assert!(path.join("inside").exists());
    }

    #[test]
    fn roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let p = sample_profile();
        let pp = d.path().join("p.toml");
        save(&pp, &p).unwrap();
        assert!(!d.path().join("p.toml.tmp").exists());
        assert_eq!(load::<Profile>(&pp).into_value(), p);
        assert!(matches!(load::<Profile>(&pp), LoadResult::Ok(_)));

        let c = sample_config();
        let cp = d.path().join("config.toml");
        save(&cp, &c).unwrap();
        assert!(matches!(load::<Config>(&cp), LoadResult::Ok(ref v) if *v == c));
    }

    #[test]
    fn profiles_list_create_rename_delete() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        assert!(list_profiles(dir).is_empty());
        create_profile(dir, "work").unwrap();
        create_profile(dir, "home").unwrap();
        assert_eq!(list_profiles(dir), ["home", "work"]);
        assert!(create_profile(dir, "work").is_err());

        // duplicate copies content (with new ids, see duplicate_gets_new_ids)
        save(&profile_path(dir, "work"), &sample_profile()).unwrap();
        duplicate_profile(dir, "work", "work2").unwrap();
        let names = |p: Profile| {
            p.connections
                .into_iter()
                .map(|c| c.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(load::<Profile>(&profile_path(dir, "work2")).into_value()),
            names(load::<Profile>(&profile_path(dir, "work")).into_value())
        );
        assert!(duplicate_profile(dir, "work", "home").is_err());

        rename_profile(dir, "home", "casa").unwrap();
        assert_eq!(list_profiles(dir), ["casa", "work", "work2"]);
        assert!(rename_profile(dir, "casa", "work").is_err());
        assert!(rename_profile(dir, "casa", "..\\x").is_err());

        // active is refused
        assert!(delete_profile(dir, "work", "work").is_err());
        delete_profile(dir, "work2", "work").unwrap();
        delete_profile(dir, "casa", "work").unwrap();
        // last one is refused even if not active
        assert!(delete_profile(dir, "work", "other").is_err());
        assert_eq!(list_profiles(dir), ["work"]);
    }

    /// Reading a version 1 file splits an identity that two users share. The
    /// secrets are still stored under the id from the file, so both halves
    /// must name that id as their source.
    #[test]
    fn duplicate_of_v1_profile_remaps_split_identities() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let shared = Uuid::new_v4();
        let v1 = format!(
            r#"version = 1
[[identities]]
id = "{shared}"
name = "k"
[identities.kind]
type = "imported"
[[connections]]
host = "a"
user = "root"
identity = "{shared}"
[[connections]]
host = "b"
user = "admin"
identity = "{shared}"
"#
        );
        fs::create_dir_all(dir.join("profiles")).unwrap();
        fs::write(profile_path(dir, "old"), v1).unwrap();
        let owners = duplicate_profile(dir, "old", "new").unwrap();
        let copy = load::<Profile>(&profile_path(dir, "new")).into_value();
        assert_eq!(copy.identities.len(), 2);
        // Both identities copy from the original's id, which owns the secrets.
        for ident in &copy.identities {
            assert!(owners.contains(&(shared, ident.id)), "{owners:?}");
        }
    }

    /// Secrets are keyed by connection/identity id: a copy that kept the ids
    /// would share (and on delete destroy) the original's secrets.
    #[test]
    fn duplicate_gets_new_ids() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let orig = sample_profile();
        save(&profile_path(dir, "work"), &orig).unwrap();
        let owners = duplicate_profile(dir, "work", "work2").unwrap();
        let copy = load::<Profile>(&profile_path(dir, "work2")).into_value();

        let old_ids: Vec<Uuid> = orig
            .secret_owners()
            .chain(orig.folders.iter().map(|f| f.id))
            .collect();
        let new_ids: Vec<Uuid> = copy
            .secret_owners()
            .chain(copy.folders.iter().map(|f| f.id))
            .collect();
        assert!(new_ids.iter().all(|id| !old_ids.contains(id)));
        // (old, new) for every identity and connection, in step with the copy.
        assert_eq!(owners.len(), 6);
        assert!(
            owners
                .iter()
                .all(|(o, n)| old_ids.contains(o) && new_ids.contains(n))
        );
        // References point into the copy.
        for (c, o) in copy.connections.iter().zip(&orig.connections) {
            match (c.identity(), o.identity()) {
                (Some(new), Some(old)) => {
                    let ident = copy.identities.iter().find(|i| i.id == new);
                    let orig_ident = orig.identities.iter().find(|i| i.id == old);
                    assert_eq!(ident.unwrap().name, orig_ident.unwrap().name);
                    // Identity secrets are copied from the old id to the new.
                    assert!(owners.contains(&(old, new)));
                }
                (None, None) => assert_eq!(c.credentials, o.credentials),
                _ => panic!("credentials kind changed"),
            }
            assert_eq!(c.folder, Some(copy.folders[1].id));
            assert!(owners.contains(&(o.id, c.id)));
        }
        assert_eq!(copy.folders[1].parent, Some(copy.folders[0].id));
        assert_eq!(copy.connections[1].host, orig.connections[1].host);
    }

    #[test]
    fn exclusive_owners_skip_ids_used_elsewhere() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let a = sample_profile();
        // An older byte-for-byte duplicate shares connection 0.
        let mut b = Profile::default();
        b.connections.push(a.connections[0].clone());
        let mut active = Profile::default();
        active.identities.push(a.identities[2].clone());
        save(&profile_path(dir, "a"), &a).unwrap();
        save(&profile_path(dir, "b"), &b).unwrap();

        let owners = exclusive_secret_owners(dir, "a", &active);
        let expect: Vec<Uuid> = a
            .secret_owners()
            .filter(|id| *id != a.connections[0].id && *id != a.identities[2].id)
            .collect();
        assert_eq!(owners, expect);
        assert!(exclusive_secret_owners(dir, "missing", &active).is_empty());
    }

    #[test]
    fn profile_name_rejects_traversal() {
        for bad in [
            "..\\x", "../x", "a/b", "a\\b", "CON", "con", "nul.txt", "COM1", "lpt9", "",
        ] {
            assert!(!validate_profile_name(bad), "{bad:?} should be invalid");
        }
        assert!(!validate_profile_name(&"a".repeat(65)));
        assert!(!validate_profile_name("a:b"));
        assert!(!validate_profile_name("trailing."));
        for good in [
            "default",
            "work 2",
            "Büro",
            "COM10",
            "console",
            &"a".repeat(64),
        ] {
            assert!(validate_profile_name(good), "{good:?} should be valid");
        }
    }

    #[test]
    fn create_profile_with_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        let mut p = Profile::default();
        p.connections.push(Connection {
            host: "a.example".into(),
            ..Connection::default()
        });
        create_profile_with(d.path(), "work", &p).unwrap();
        let err = create_profile_with(d.path(), "work", &Profile::default()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(read_profile(d.path(), "work").unwrap().connections.len(), 1);
        assert!(create_profile_with(d.path(), "a/b", &p).is_err());
    }

    #[test]
    fn missing_file_gives_defaults() {
        let d = tempfile::tempdir().unwrap();
        match load::<Config>(&d.path().join("nope.toml")) {
            LoadResult::Missing(c) => {
                assert_eq!(c.settings.font_family, "Cascadia Mono");
                assert_eq!(c.settings.scrollback, 10_000);
                assert_eq!(c.active_profile, "default");
            }
            _ => panic!("expected Missing"),
        }
    }

    #[test]
    fn corrupt_file_is_moved_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        let bytes = b"[[connections]\nname=";
        fs::write(&p, bytes).unwrap();
        match load::<Profile>(&p) {
            LoadResult::Corrupt { backup, .. } => {
                assert_eq!(fs::read(&backup).unwrap(), bytes);
                assert!(!p.exists());
            }
            _ => panic!("expected Corrupt"),
        }
    }

    #[test]
    fn quarantine_name_and_collision() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        fs::write(&p, "x=").unwrap();
        let LoadResult::Corrupt { backup: b1, .. } = load::<Config>(&p) else {
            panic!("expected Corrupt");
        };
        assert!(
            b1.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("config.toml.bad-")
        );
        // Same second: the loop must bump the counter.
        fs::write(&p, "y=").unwrap();
        let LoadResult::Corrupt { backup: b2, .. } = load::<Config>(&p) else {
            panic!("expected Corrupt");
        };
        assert_ne!(b1, b2);
        assert_eq!(fs::read(&b1).unwrap(), b"x=");
        assert_eq!(fs::read(&b2).unwrap(), b"y=");
    }

    #[test]
    fn io_error_does_not_quarantine() {
        let d = tempfile::tempdir().unwrap();
        // A directory at the path: read fails with a non-NotFound error.
        let p = d.path().join("config.toml");
        fs::create_dir(&p).unwrap();
        assert!(matches!(load::<Config>(&p), LoadResult::Unreadable { .. }));
        assert!(p.is_dir());
    }

    #[test]
    fn bom_is_accepted() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        fs::write(&p, b"\xEF\xBB\xBF[settings]\nfont_size = 15.0\n").unwrap();
        assert!(matches!(load::<Config>(&p), LoadResult::Ok(_)));
    }

    #[cfg(windows)]
    #[test]
    fn delete_active_is_case_insensitive() {
        let d = tempfile::tempdir().unwrap();
        create_profile(d.path(), "Work").unwrap();
        create_profile(d.path(), "other").unwrap();
        assert!(delete_profile(d.path(), "Work", "work").is_err());
    }

    #[test]
    fn empty_file_is_corrupt() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        fs::write(&p, b"").unwrap();
        assert!(matches!(load::<Config>(&p), LoadResult::Corrupt { .. }));
    }

    #[test]
    fn older_files_with_missing_fields_load() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        fs::write(&p, "[settings]\nfont_size = 15.0\n").unwrap();
        let c = load::<Config>(&p).into_value();
        assert_eq!(c.settings.font_size, 15.0);
        assert_eq!(c.settings.scrollback, 10_000);
    }

    #[test]
    fn profiles_without_icons_load_and_stay_clean() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("p.toml");
        let id = Uuid::new_v4();
        fs::write(
            &p,
            format!(
                "[[folders]]\nid = \"{id}\"\nname = \"old\"\n\n\
                 [[connections]]\nname = \"a\"\nhost = \"h\"\nfolder = \"{id}\"\n"
            ),
        )
        .unwrap();
        let prof = load::<Profile>(&p).into_value();
        assert_eq!(prof.folders[0].icon, None);
        assert_eq!(prof.connections[0].icon, None);
        assert_eq!(prof.connections[0].folder, Some(id));
        // No icon: nothing written, so older Rift versions read it unchanged.
        let text = toml::to_string_pretty(&prof).unwrap();
        assert!(!text.contains("icon"), "{text}");
    }

    #[test]
    fn no_secret_fields() {
        let c = toml::to_string_pretty(&sample_config()).unwrap();
        let p = toml::to_string_pretty(&sample_profile()).unwrap();
        for s in [c, p] {
            // Flags and auth kinds, not secrets.
            let s = s
                .replace("save_passphrase", "")
                .replace("type = \"password\"", "");
            for word in ["password", "passphrase", "private"] {
                assert!(!s.contains(word), "{word} found in:\n{s}");
            }
        }
    }

    #[test]
    fn load_500_connections_fast() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("p.toml");
        let prof = Profile {
            connections: (0..500)
                .map(|i| Connection {
                    name: format!("c{i}"),
                    host: format!("h{i}"),
                    credentials: Credentials::Identity { id: Uuid::new_v4() },
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        save(&p, &prof).unwrap();
        let t = Instant::now();
        let r = load::<Profile>(&p).into_value();
        let el = t.elapsed();
        assert_eq!(r.connections.len(), 500);
        // Strict budget only in release; debug builds are ~5x slower.
        let limit = if cfg!(debug_assertions) { 100 } else { 20 };
        assert!(el.as_millis() < limit, "took {el:?}");
    }
}
