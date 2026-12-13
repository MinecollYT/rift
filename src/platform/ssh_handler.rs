//! `ssh://` link handler registration under `HKCU\Software\Classes\ssh`
//! (per user, no admin rights). Off by default: it takes the links away
//! from whatever handled them before. A handler another program had
//! registered for this user is kept aside and put back on unregister.

use std::io;
use std::path::Path;

use windows_registry::CURRENT_USER;

/// The URL scheme's class key.
const CLASS_KEY: &str = r"Software\Classes\ssh";
/// Where the previous handler's command is kept (under Rift's own key).
const BACKUP_KEY: &str = r"Software\Rift";
const BACKUP_VALUE: &str = "SshHandlerBackup";
const COMMAND: &str = r"shell\open\command";

/// Makes `exe` the `ssh://` handler of the current user.
pub fn register(exe: &Path) -> io::Result<()> {
    register_at(CLASS_KEY, BACKUP_KEY, exe)
}

/// Removes Rift as the handler, only if the registration still points to a
/// `rift.exe`; a kept previous handler is restored.
pub fn unregister() -> io::Result<()> {
    unregister_at(CLASS_KEY, BACKUP_KEY)
}

/// The command a link starts: the URL is one quoted argument, so it can
/// never add options of its own.
fn command_for(exe: &Path) -> io::Result<String> {
    let exe = exe
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path is not valid Unicode"))?;
    if exe.contains('"') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "quote in path"));
    }
    Ok(format!("\"{exe}\" \"%1\""))
}

/// Whether a handler command starts a `rift.exe`.
fn points_to_rift(command: &str) -> bool {
    let command = command.trim();
    let exe = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or_default(),
        None => command.split_whitespace().next().unwrap_or_default(),
    };
    Path::new(exe)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("rift.exe"))
}

fn current_command(class: &str) -> Option<String> {
    CURRENT_USER
        .open(format!(r"{class}\{COMMAND}"))
        .ok()?
        .get_string("")
        .ok()
}

fn register_at(class: &str, backup: &str, exe: &Path) -> io::Result<()> {
    let command = command_for(exe)?;
    if let Some(old) = current_command(class).filter(|c| !points_to_rift(c)) {
        CURRENT_USER.create(backup)?.set_string(BACKUP_VALUE, old)?;
    }
    let key = CURRENT_USER.create(class)?;
    key.set_string("", "URL:SSH Protocol")?;
    key.set_string("URL Protocol", "")?;
    key.create("DefaultIcon")?
        .set_string("", format!("\"{}\",0", exe.display()))?;
    key.create(COMMAND)?.set_string("", command)?;
    Ok(())
}

fn unregister_at(class: &str, backup: &str) -> io::Result<()> {
    let Some(command) = current_command(class) else {
        return Ok(());
    };
    if !points_to_rift(&command) {
        // Another program took it over since: not ours to remove.
        return Ok(());
    }
    let previous = CURRENT_USER
        .open(backup)
        .ok()
        .and_then(|k| k.get_string(BACKUP_VALUE).ok());
    match previous {
        Some(old) => {
            // create() opens for writing (open() is read-only).
            let key = CURRENT_USER.create(class)?;
            key.create(COMMAND)?.set_string("", old)?;
            // The old icon is unknown; Windows falls back to the program's.
            let _ = key.remove_tree("DefaultIcon");
            CURRENT_USER.create(backup)?.remove_value(BACKUP_VALUE)?;
        }
        None => CURRENT_USER.remove_tree(class)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn keys(tag: &str) -> (String, String) {
        let base = format!(r"Software\Rift-test-sshlink-{tag}-{}", std::process::id());
        (format!(r"{base}\Classes\ssh"), format!(r"{base}\Rift"))
    }

    fn cleanup(class: &str) {
        let base = class.trim_end_matches(r"\Classes\ssh");
        let _ = CURRENT_USER.remove_tree(base);
    }

    #[test]
    fn command_quotes_the_url() {
        let exe = PathBuf::from(r"C:\Program Files\Rift\rift.exe");
        assert_eq!(
            command_for(&exe).unwrap(),
            r#""C:\Program Files\Rift\rift.exe" "%1""#
        );
        assert!(command_for(Path::new(r#"C:\a"b\rift.exe"#)).is_err());
        assert!(points_to_rift(r#""C:\Program Files\Rift\RIFT.EXE" "%1""#));
        assert!(points_to_rift(r"C:\Rift\rift.exe %1"));
        assert!(!points_to_rift(r#""C:\PuTTY\putty.exe" "%1""#));
        assert!(!points_to_rift(r#""C:\x\not-rift.exe" "%1""#));
        assert!(!points_to_rift(""));
    }

    #[test]
    fn register_and_unregister_without_previous_handler() {
        let (class, backup) = keys("plain");
        let exe = PathBuf::from(r"C:\Rift\rift.exe");
        register_at(&class, &backup, &exe).unwrap();
        let cmd = current_command(&class);
        let proto = CURRENT_USER
            .open(&class)
            .and_then(|k| k.get_string("URL Protocol"));
        unregister_at(&class, &backup).unwrap();
        let gone = CURRENT_USER.open(&class).is_err();
        cleanup(&class);
        assert_eq!(cmd.as_deref(), Some(r#""C:\Rift\rift.exe" "%1""#));
        assert_eq!(proto.unwrap(), "");
        assert!(gone);
    }

    #[test]
    fn previous_handler_is_restored_and_foreign_one_kept() {
        let (class, backup) = keys("prev");
        let putty = r#""C:\PuTTY\putty.exe" "%1""#;
        CURRENT_USER
            .create(format!(r"{class}\{COMMAND}"))
            .unwrap()
            .set_string("", putty)
            .unwrap();
        register_at(&class, &backup, Path::new(r"C:\Rift\rift.exe")).unwrap();
        // Registering twice must not overwrite the backup with Rift's own.
        register_at(&class, &backup, Path::new(r"C:\Rift\rift.exe")).unwrap();
        unregister_at(&class, &backup).unwrap();
        let restored = current_command(&class);
        // Not ours any more: unregister leaves it alone.
        unregister_at(&class, &backup).unwrap();
        let still = current_command(&class);
        cleanup(&class);
        assert_eq!(restored.as_deref(), Some(putty));
        assert_eq!(still.as_deref(), Some(putty));
    }
}
