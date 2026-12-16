//! Local shell tabs: PowerShell, Command Prompt, WSL distributions and the
//! user's own profiles.
//!
//! [`detect`] finds out which shells this PC has, [`profile`] has the settings,
//! [`launch`] puts both together into the command to start, and [`pty`] runs it
//! on a Windows pseudo console (ConPTY). A local shell talks to the terminal
//! view through the same `SessionHandle` and `SessionEvent` as an SSH session.

pub mod detect;
pub mod profile;
pub mod pty;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Global, Task};
use rust_i18n::t;

pub use detect::Detected;
pub use profile::{LocalProfile, LocalShellSettings, ShellId};

use crate::model::TagColor;

/// The arguments of a shell and how they are put on the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Args {
    /// Single arguments. Each is escaped, so it arrives in the program
    /// unchanged. Used for the built-in shells.
    Escaped(Vec<String>),
    /// The argument text of a user profile, appended as typed.
    Raw(String),
}

/// Everything needed to start one local shell. The tab keeps it, so it can
/// start the shell again after it has ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub id: ShellId,
    /// Tab title.
    pub title: String,
    /// Full path for a built-in shell, whatever the user typed for a profile.
    pub program: String,
    pub args: Args,
    /// Folder to start in, `None` for the user's home folder.
    pub cwd: Option<PathBuf>,
    /// Environment variables in addition to the ones Rift itself has.
    pub env: BTreeMap<String, String>,
    /// Icon id for the tab, see `ui::conn_icons`.
    pub icon: Option<String>,
    pub color: Option<TagColor>,
}

/// Name of a shell in menus and as tab title. `None` for a profile that does
/// not exist (any more).
pub fn shell_name(id: &ShellId, settings: &LocalShellSettings) -> Option<String> {
    Some(match id {
        ShellId::Pwsh => t!("local.shell.pwsh").to_string(),
        ShellId::PowerShell => t!("local.shell.powershell").to_string(),
        ShellId::Cmd => t!("local.shell.cmd").to_string(),
        ShellId::Wsl(name) => name.clone(),
        ShellId::Profile(pid) => settings
            .profiles
            .iter()
            .find(|p| p.id == *pid)
            .map(|p| p.name.clone())?,
    })
}

/// Every shell that can be opened, in menu order: the built-in ones, the WSL
/// distributions, then the user's profiles.
pub fn entries(found: &Detected, settings: &LocalShellSettings) -> Vec<(ShellId, String)> {
    let mut ids = Vec::new();
    if found.pwsh.is_some() {
        ids.push(ShellId::Pwsh);
    }
    if found.powershell.is_some() {
        ids.push(ShellId::PowerShell);
    }
    if found.cmd.is_some() {
        ids.push(ShellId::Cmd);
    }
    ids.extend(found.wsl.iter().cloned().map(ShellId::Wsl));
    ids.extend(settings.profiles.iter().map(|p| ShellId::Profile(p.id)));
    ids.into_iter()
        .filter_map(|id| shell_name(&id, settings).map(|n| (id, n)))
        .collect()
}

/// The shell a new local tab starts: the one from the settings if it still
/// exists, otherwise the first of [`entries`]. `None` if there is none at all.
pub fn default_id(found: &Detected, settings: &LocalShellSettings) -> Option<ShellId> {
    let list = entries(found, settings);
    ShellId::parse(&settings.default)
        .filter(|id| list.iter().any(|(e, _)| e == id))
        .or_else(|| list.into_iter().next().map(|(id, _)| id))
}

/// The command that starts shell `id`. `None` if the shell does not exist (any
/// more) or a profile has no program.
pub fn launch(id: &ShellId, found: &Detected, settings: &LocalShellSettings) -> Option<Launch> {
    let title = shell_name(id, settings)?;
    let builtin = |program: &Option<PathBuf>, args: &[&str]| -> Option<Launch> {
        Some(Launch {
            id: id.clone(),
            title: title.clone(),
            program: program.as_ref()?.to_string_lossy().into_owned(),
            args: Args::Escaped(args.iter().map(|a| a.to_string()).collect()),
            cwd: None,
            env: BTreeMap::new(),
            icon: None,
            color: None,
        })
    };
    match id {
        ShellId::Pwsh | ShellId::PowerShell => {
            let program = if *id == ShellId::Pwsh {
                &found.pwsh
            } else {
                &found.powershell
            };
            let mut l = builtin(program, &["-NoLogo"])?;
            // Shell integration is a fixed script that goes on the command line
            // in encoded form, so no file has to be written.
            if settings.powershell_integration
                && let Args::Escaped(args) = &mut l.args
            {
                args.extend(crate::shell_integration::powershell_args());
            }
            Some(l)
        }
        ShellId::Cmd => builtin(&found.cmd, &[]),
        ShellId::Wsl(name) => {
            if !found.wsl.contains(name) {
                return None;
            }
            // `--cd ~` starts in the Linux home folder instead of the Windows
            // one.
            let wsl = detect::system32_dir().join("wsl.exe");
            let mut l = builtin(&Some(wsl), &["-d", name, "--cd", "~"])?;
            l.icon = Some(wsl_icon(name));
            Some(l)
        }
        ShellId::Profile(pid) => {
            let p = settings.profiles.iter().find(|p| p.id == *pid)?;
            let (program, args) = p.command_line();
            if program.is_empty() {
                return None;
            }
            let dir = p.start_dir.trim();
            Some(Launch {
                id: id.clone(),
                title,
                program,
                args: Args::Raw(args),
                cwd: (!dir.is_empty()).then(|| PathBuf::from(dir)),
                env: p.env.clone(),
                icon: p.icon.clone(),
                color: p.color,
            })
        }
    }
}

/// Icon id for a WSL distribution: the logo of its system if Rift has one
/// ("Ubuntu-24.04" gives `ubuntu`), otherwise the Linux penguin.
fn wsl_icon(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let base = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or_default();
    use crate::ui::conn_icons::{Group, find};
    if find(base).is_some_and(|i| i.group == Group::Os) {
        base.to_string()
    } else {
        "linux".to_string()
    }
}

/// The result of the detection, shared by all windows. Detection runs once per
/// start of Rift.
#[derive(Default)]
struct Shells {
    /// `None` until detection has finished.
    found: Option<Arc<Detected>>,
    /// Set while detection runs, so that it is not started twice.
    running: bool,
}

impl Global for Shells {}

/// The shells that were found, `None` if detection has not finished yet.
pub fn detected(cx: &App) -> Option<Arc<Detected>> {
    cx.try_global::<Shells>().and_then(|s| s.found.clone())
}

/// Starts detection in the background, unless it is running or has finished
/// already. All windows are drawn again at the end, because their menus show
/// the result.
pub fn detect_in_background(cx: &mut App) {
    let shells = cx.default_global::<Shells>();
    if shells.running || shells.found.is_some() {
        return;
    }
    shells.running = true;
    let task = cx.background_executor().spawn(async { detect::detect() });
    cx.spawn(async move |cx| {
        let found = Arc::new(task.await);
        cx.update(|cx| {
            let s = cx.default_global::<Shells>();
            s.found = Some(found);
            s.running = false;
            cx.refresh_windows();
        });
    })
    .detach();
}

/// How often [`when_detected`] looks whether the running detection has ended.
const DETECT_POLL: Duration = Duration::from_millis(50);

/// A task that gives the result of the detection, and starts it first if
/// needed.
pub fn when_detected(cx: &mut App) -> Task<Arc<Detected>> {
    if let Some(found) = detected(cx) {
        return Task::ready(found);
    }
    detect_in_background(cx);
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        loop {
            if let Some(found) = cx.update(|cx| detected(cx)) {
                return found;
            }
            executor.timer(DETECT_POLL).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found() -> Detected {
        Detected {
            pwsh: None,
            powershell: Some(PathBuf::from(r"C:\ps.exe")),
            cmd: Some(PathBuf::from(r"C:\cmd.exe")),
            wsl: vec!["Ubuntu".into()],
        }
    }

    #[test]
    fn entries_and_default_follow_detection() {
        let mut s = LocalShellSettings::default();
        let p = LocalProfile {
            name: "Git Bash".into(),
            program: "bash.exe".into(),
            ..LocalProfile::default()
        };
        s.profiles.push(p.clone());
        let ids: Vec<ShellId> = entries(&found(), &s).into_iter().map(|e| e.0).collect();
        assert_eq!(
            ids,
            [
                ShellId::PowerShell,
                ShellId::Cmd,
                ShellId::Wsl("Ubuntu".into()),
                ShellId::Profile(p.id)
            ]
        );
        assert_eq!(default_id(&found(), &s), Some(ShellId::PowerShell));
        s.default = "wsl:Ubuntu".into();
        assert_eq!(
            default_id(&found(), &s),
            Some(ShellId::Wsl("Ubuntu".into()))
        );
        // Configured default gone (pwsh not installed): first found.
        s.default = "pwsh".into();
        assert_eq!(default_id(&found(), &s), Some(ShellId::PowerShell));
    }

    #[test]
    fn launches_escape_builtins_and_keep_profiles_raw() {
        let mut s = LocalShellSettings::default();
        let p = LocalProfile {
            name: "Tool".into(),
            program: r"C:\Program Files\tool.exe".into(),
            args: "-a \"b c\"".into(),
            start_dir: r"D:\work".into(),
            ..LocalProfile::default()
        };
        s.profiles.push(p.clone());
        let l = launch(&ShellId::Profile(p.id), &found(), &s).unwrap();
        assert_eq!(l.program, r#""C:\Program Files\tool.exe""#);
        assert_eq!(l.args, Args::Raw("-a \"b c\"".into()));
        assert_eq!(l.cwd, Some(PathBuf::from(r"D:\work")));
        assert_eq!(l.title, "Tool");

        let l = launch(&ShellId::Wsl("Ubuntu".into()), &found(), &s).unwrap();
        assert!(l.program.ends_with("wsl.exe"));
        assert_eq!(
            l.args,
            Args::Escaped(vec![
                "-d".into(),
                "Ubuntu".into(),
                "--cd".into(),
                "~".into()
            ])
        );
        // Only distributions wsl listed can be started.
        assert!(launch(&ShellId::Wsl("Other".into()), &found(), &s).is_none());
        assert!(launch(&ShellId::Pwsh, &found(), &s).is_none());
        assert_eq!(
            launch(&ShellId::Cmd, &found(), &s).unwrap().args,
            Args::Escaped(vec![])
        );
    }
}
