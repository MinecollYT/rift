//! The settings for local shells: which one is the default, the profiles the
//! user made, and [`ShellId`], the name of a shell in settings and menus.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::TagColor;

/// The local shell part of `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalShellSettings {
    /// The shell a new local tab starts, as the text form of a [`ShellId`]. If
    /// it is empty or that shell is gone, the first one found is used (see
    /// [`super::default_id`]).
    pub default: String,
    /// The user's own shells, in menu order.
    pub profiles: Vec<LocalProfile>,
    /// Whether PowerShell tabs start with Rift's shell integration, which marks
    /// where commands begin and end. On by default. Always written, so that
    /// turning it off is remembered.
    pub powershell_integration: bool,
}

impl Default for LocalShellSettings {
    fn default() -> Self {
        Self {
            default: String::new(),
            profiles: Vec::new(),
            powershell_integration: true,
        }
    }
}

/// A local shell the user set up. Program and arguments are the user's own
/// command line, so they are passed on as typed, without escaping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalProfile {
    /// Stays the same when the profile is renamed, so the default shell still
    /// points to it.
    pub id: Uuid,
    pub name: String,
    /// The program to start: a path, or a name that Windows finds on PATH.
    pub program: String,
    /// Arguments, appended to the program as typed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub args: String,
    /// Start folder; empty = the user's home folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub start_dir: String,
    /// Environment variables in addition to the ones Rift itself has.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Id of the icon for tab and menu, see `ui::conn_icons`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Color tag of the tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<TagColor>,
}

impl Default for LocalProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            program: String::new(),
            args: String::new(),
            start_dir: String::new(),
            env: BTreeMap::new(),
            icon: None,
            color: None,
        }
    }
}

impl LocalProfile {
    /// Program and arguments in the form `CreateProcess` gets them. The program
    /// is put in quotes if it contains a space and the user wrote no quotes.
    pub fn command_line(&self) -> (String, String) {
        let program = self.program.trim();
        let program = if program.contains(' ') && !program.contains('"') {
            format!("\"{program}\"")
        } else {
            program.to_string()
        };
        (program, self.args.trim().to_string())
    }
}

/// Names one local shell. `config.toml` stores it as text: `pwsh`,
/// `powershell`, `cmd`, `wsl:<name>` or `profile:<uuid>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ShellId {
    /// PowerShell 7 (`pwsh.exe`).
    Pwsh,
    /// Windows PowerShell 5.1.
    PowerShell,
    /// The Command Prompt (`cmd.exe`).
    Cmd,
    /// A WSL distribution by name.
    Wsl(String),
    /// A profile from the settings, by its id.
    Profile(Uuid),
}

impl ShellId {
    /// Reads the text form. `None` for anything unknown, including a WSL name
    /// that could not be one, because the name ends up on a command line.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        match s {
            "pwsh" => Some(Self::Pwsh),
            "powershell" => Some(Self::PowerShell),
            "cmd" => Some(Self::Cmd),
            _ => {
                if let Some(name) = s.strip_prefix("wsl:") {
                    super::detect::valid_distro(name).then(|| Self::Wsl(name.to_string()))
                } else if let Some(id) = s.strip_prefix("profile:") {
                    Uuid::parse_str(id).ok().map(Self::Profile)
                } else {
                    None
                }
            }
        }
    }
}

impl fmt::Display for ShellId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pwsh => f.write_str("pwsh"),
            Self::PowerShell => f.write_str("powershell"),
            Self::Cmd => f.write_str("cmd"),
            Self::Wsl(name) => write!(f, "wsl:{name}"),
            Self::Profile(id) => write!(f, "profile:{id}"),
        }
    }
}

/// Parses environment variables typed as `KEY=VALUE`, one per line. Empty lines
/// are skipped. `Err` holds the number of the first bad line, counted from 1:
/// it has no `=`, no name before it, or contains a NUL character.
pub fn parse_env(text: &str) -> Result<BTreeMap<String, String>, usize> {
    let mut out = BTreeMap::new();
    for (ix, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(ix + 1);
        };
        let key = key.trim();
        if key.is_empty() || key.contains('\0') || value.contains('\0') {
            return Err(ix + 1);
        }
        out.insert(key.to_string(), value.to_string());
    }
    Ok(out)
}

/// The opposite of [`parse_env`], to fill the edit dialog.
pub fn env_text(env: &BTreeMap<String, String>) -> String {
    env.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_ids_round_trip() {
        let id = Uuid::new_v4();
        for s in [
            ShellId::Pwsh,
            ShellId::PowerShell,
            ShellId::Cmd,
            ShellId::Wsl("Ubuntu-24.04".into()),
            ShellId::Profile(id),
        ] {
            assert_eq!(ShellId::parse(&s.to_string()), Some(s));
        }
    }

    #[test]
    fn bad_shell_ids_are_rejected() {
        for s in [
            "",
            "bash",
            "wsl:",
            "wsl:Ubuntu & calc",
            "wsl:a b",
            "profile:nope",
        ] {
            assert_eq!(ShellId::parse(s), None, "{s}");
        }
    }

    #[test]
    fn env_lines_parse() {
        let env = parse_env("A=1\n\n  B = two=2 \r\nPATH=C:\\x;%PATH%").unwrap();
        assert_eq!(env["A"], "1");
        assert_eq!(env["B"], " two=2");
        assert_eq!(env["PATH"], "C:\\x;%PATH%");
        assert_eq!(parse_env("A=1\nnovalue"), Err(2));
        assert_eq!(parse_env("=x"), Err(1));
        assert_eq!(parse_env("A=\0"), Err(1));
        assert_eq!(parse_env("").unwrap().len(), 0);
        let text = env_text(&env);
        assert_eq!(parse_env(&text).unwrap(), env);
    }

    #[test]
    fn program_with_spaces_is_quoted_once() {
        let mut p = LocalProfile {
            program: r"C:\Program Files\Git\bin\bash.exe".into(),
            args: " --login -i ".into(),
            ..LocalProfile::default()
        };
        assert_eq!(
            p.command_line(),
            (
                r#""C:\Program Files\Git\bin\bash.exe""#.to_string(),
                "--login -i".to_string()
            )
        );
        p.program = r#""C:\Program Files\x.exe""#.into();
        assert_eq!(p.command_line().0, r#""C:\Program Files\x.exe""#);
        p.program = "nu".into();
        assert_eq!(p.command_line().0, "nu");
    }

    #[test]
    fn settings_load_from_old_and_new_toml() {
        let old: LocalShellSettings = toml::from_str("").unwrap();
        assert_eq!(old, LocalShellSettings::default());
        let s = LocalShellSettings {
            default: "wsl:Debian".into(),
            profiles: vec![LocalProfile {
                name: "Git Bash".into(),
                program: "bash".into(),
                env: BTreeMap::from([("LANG".into(), "C.UTF-8".into())]),
                color: Some(TagColor::Green),
                ..LocalProfile::default()
            }],
            powershell_integration: false,
        };
        assert!(old.powershell_integration);
        let text = toml::to_string(&s).unwrap();
        assert_eq!(toml::from_str::<LocalShellSettings>(&text).unwrap(), s);
    }
}
