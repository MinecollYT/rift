//! Local shell settings: the default shell and user-made profiles, plus the
//! ids that name a shell in settings and menus.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::TagColor;

/// Local shell part of the app-wide settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalShellSettings {
    /// [`ShellId`] of the default local shell; empty = the first one found
    /// (PowerShell 7, Windows PowerShell, Command Prompt).
    pub default: String,
    pub profiles: Vec<LocalProfile>,
    /// PowerShell tabs start with Rift's shell integration (command blocks).
    /// On by default. Always written, so that turning it off is remembered.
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

/// A user-made local shell. The command line is the user's own, so it is
/// used as typed (no escaping).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalProfile {
    pub id: Uuid,
    pub name: String,
    /// Program to start (path or a name found on PATH).
    pub program: String,
    /// Arguments, appended to the program as typed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub args: String,
    /// Start folder; empty = the user's home folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub start_dir: String,
    /// Extra environment variables.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Connection icon id (`conn_icons`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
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
    /// The command line CreateProcess gets: the program (quoted when it
    /// has a space and no quotes of its own), then the arguments as typed.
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

/// Names one local shell in settings and menus.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ShellId {
    /// PowerShell 7 (`pwsh.exe`).
    Pwsh,
    /// Windows PowerShell 5.1.
    PowerShell,
    Cmd,
    /// A WSL distribution by name.
    Wsl(String),
    Profile(Uuid),
}

impl ShellId {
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

/// Environment variables typed as `KEY=VALUE`, one per line. Empty lines
/// are skipped. `Err` holds the 1-based number of the first bad line (no
/// `=`, empty key, `=` or NUL in the key, NUL in the value).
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

/// The text form of [`parse_env`]'s result, for the edit dialog.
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
