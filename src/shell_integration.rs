//! Shell integration ("warpify"): fixed shell snippets that make bash, zsh,
//! fish and PowerShell send OSC 133 marks (command blocks) and OSC 7 (the
//! current folder), and the small handshake that installs them into a live
//! SSH session.
//!
//! Design decisions (see `docs/design.md`):
//! - Every snippet is a constant. Nothing from the server, the connection or
//!   the user is ever put into what Rift types.
//! - Nothing is written on the server: the snippet lives in the running
//!   shell only and is gone with it.
//! - Automatic mode types only into an SSH terminal whose login shell
//!   (`$SHELL`, read on a separate exec channel) is bash, zsh or fish, and
//!   only when the connection has no startup command and the shell did not
//!   send marks of its own (starship, VS Code, fish 4). What the user types
//!   meanwhile waits, so neither side gets into the other's line; timing and
//!   waiting are in `crate::term::setup`. The same goes for the shell of another
//!   user opened there (`sudo su -`), which gets a nonce of its own.
//! - Handshake: a short first line (leading space: kept out of the history
//!   where `HIST_IGNORE_SPACE` is set, in bash always) turns echo off, reports
//!   the running shell through `OSC 633;P;RiftReady=<token>,<bash>,<zsh>,<fish>`
//!   and reads one more line; Rift answers with the snippet for that shell
//!   (not echoed) or an empty line. The token is fresh per probe and counts
//!   once, so the same sequence in server output (`cat` of a file) gets
//!   nothing; without a report in time Rift sends one empty line and forgets
//!   the probe. Rift wipes the echoed first line on its own
//!   screen, so the session looks untouched.
//! - Each snippet guards itself (`__rift_si`), so a second run does nothing,
//!   and wraps existing hooks instead of replacing them.

/// Property the probe line reports (`633;P;RiftReady=...`).
pub const READY: &str = "RiftReady";

/// Shells Rift has a snippet for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    /// In the order the probe reports their versions.
    pub const ALL: [Shell; 3] = [Shell::Bash, Shell::Zsh, Shell::Fish];

    /// The shell of a login shell path (`/bin/bash`, `/usr/bin/zsh`).
    pub fn from_login(path: &str) -> Option<Shell> {
        let name = path.trim().rsplit('/').next()?.trim_start_matches('-');
        match name {
            "bash" => Some(Shell::Bash),
            "zsh" => Some(Shell::Zsh),
            "fish" => Some(Shell::Fish),
            _ => None,
        }
    }

    /// The running shell from the probe's report (`<bash>,<zsh>,<fish>`
    /// versions, empty where it is not that shell).
    pub fn from_ready(payload: &str) -> Option<Shell> {
        Shell::ALL
            .into_iter()
            .zip(payload.splitn(3, ','))
            .find(|(_, v)| !v.trim().is_empty())
            .map(|(shell, _)| shell)
    }

    /// File the lines go into for manual setup.
    pub fn rc_file(self) -> &'static str {
        match self {
            Shell::Bash => "~/.bashrc",
            Shell::Zsh => "~/.zshrc",
            Shell::Fish => "~/.config/fish/config.fish",
        }
    }

    /// The shell's own name, as its program is called.
    pub fn name(self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
        }
    }

    /// The snippet as lines for an rc file.
    pub fn snippet(self) -> &'static str {
        match self {
            Shell::Bash => BASH,
            Shell::Zsh => ZSH,
            Shell::Fish => FISH,
        }
    }

    /// The snippet as the one line Rift types after the probe (newline at
    /// the end). bash and zsh lines end in `;` where needed; fish lines
    /// are joined with `; `.
    pub fn inject_line(self) -> String {
        let sep = match self {
            Shell::Fish => "; ",
            Shell::Bash | Shell::Zsh => " ",
        };
        let mut line = self
            .snippet()
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(sep);
        line.push('\n');
        line
    }

    /// The first line Rift types, chosen by the login shell. It goes to the
    /// line editor, so it ends in CR (the Enter key), as raw keys, never as
    /// a bracketed paste (readline would wait for a real Enter). The answer
    /// ([`answer`]) ends in LF instead: `head` reads it from the cooked tty,
    /// where LF ends a line whatever `icrnl` says. The POSIX probe also works
    /// when bash or zsh start another shell.
    fn probe_line(self, token: &str) -> String {
        probe_line(
            match self {
                Shell::Bash | Shell::Zsh => PROBE_POSIX,
                Shell::Fish => PROBE_FISH,
            },
            token,
        )
    }
}

/// A probe with its token, which comes back first in the report. Only an
/// alphanumeric one is put into the line.
fn probe_line((head, tail): (&str, &str), token: &str) -> String {
    assert!(is_plain(token), "probe token must be alphanumeric");
    format!("{head}{token}{tail}")
}

/// Whether `value` may go into a line Rift types: alphanumeric, so every shell
/// reads it as one word. All the rest of such a line is constant.
fn is_plain(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Probe for bash and zsh (and any POSIX shell they hand over to), split
/// where the token goes.
const PROBE_POSIX: (&str, &str) = (
    " stty -echo; printf '\\033]633;P;RiftReady=",
    ",%s,%s,%s\\007' \"$BASH_VERSION\" \"$ZSH_VERSION\" \"$FISH_VERSION\"; eval \"$(head -n1)\"; stty echo\r",
);

/// Probe for fish (every 3.x; `$(...)` needs 3.4), split like [`PROBE_POSIX`].
const PROBE_FISH: (&str, &str) = (
    " stty -echo; printf '\\e]633;P;RiftReady=",
    ",,,%s\\a' $FISH_VERSION; head -n1 | source; stty echo\r",
);

/// Probe for a shell nobody named yet (the one behind `sudo su -`), split like
/// [`PROBE_POSIX`]. Every shell reads a whole line before it runs any of it, and
/// each rejects the syntax of the other, so both ways to read the answer are in
/// quotes and only the right one is looked at.
const PROBE_ANY: (&str, &str) = (
    " stty -echo; printf '\\033]633;P;RiftReady=",
    ",%s,%s,%s\\007' \"$BASH_VERSION\" \"$ZSH_VERSION\" \"$FISH_VERSION\"; test -z \"$FISH_VERSION\" || eval 'head -n1 | source'; test -n \"$FISH_VERSION\" || eval 'eval \"$(head -n1)\"'; stty echo\r",
);

/// A probe line Rift typed whose report is due. Its token is never logged
/// and counts for one report only.
pub struct Probe {
    token: String,
}

impl Probe {
    /// A probe with a fresh random token.
    pub fn fresh() -> Self {
        Self { token: new_nonce() }
    }

    /// The line to type for `shell`, `None`: whichever runs.
    pub fn line(&self, shell: Option<Shell>) -> String {
        match shell {
            Some(shell) => shell.probe_line(&self.token),
            None => probe_line(PROBE_ANY, &self.token),
        }
    }

    /// The token its report must carry (for the terminal's echo wipe).
    pub fn token(&self) -> &str {
        &self.token
    }
}

/// The token of a `RiftReady` report (`<token>,<bash>,<zsh>,<fish>`), `None`
/// when it has none.
pub fn ready_token(payload: &str) -> Option<&str> {
    payload
        .split_once(',')
        .map(|(t, _)| t)
        .filter(|t| !t.is_empty())
}

/// What to type for a `RiftReady` report (`<token>,<bash>,<zsh>,<fish>`):
/// [`answer`] only when it carries the pending probe's token, and then the
/// probe is used up. Anything else (no probe, wrong or missing token, a
/// second report) gets nothing and leaves `pending` as it is.
pub fn reply_to_ready(pending: &mut Option<Probe>, payload: &str, nonce: &str) -> Option<String> {
    let token = ready_token(payload)?;
    if pending.as_ref()?.token != token {
        return None;
    }
    *pending = None;
    let (_, report) = payload.split_once(',')?;
    Some(answer(report, nonce))
}

/// Whether the shell of a `RiftReady` report says when a command starts. bash can
/// since 4.4 (`PS0`). Without that, output of a command looks like its prompt and
/// the next command. A bash whose version cannot be read counts as too old.
pub fn reports_start(payload: &str) -> bool {
    let Some((_, report)) = payload.split_once(',') else {
        return false;
    };
    match Shell::from_ready(report) {
        None => false,
        Some(Shell::Zsh | Shell::Fish) => true,
        Some(Shell::Bash) => {
            let number = |s: Option<&str>| -> Option<u32> {
                s.filter(|s| s.bytes().all(|b| b.is_ascii_digit()))?
                    .parse()
                    .ok()
            };
            let mut parts = report.split(',').next().unwrap_or_default().split('.');
            match (number(parts.next()), number(parts.next())) {
                (Some(major), Some(minor)) => (major, minor) >= (4, 4),
                _ => false,
            }
        }
    }
}

/// The probe's deadline passed: one empty line, only while it is still
/// pending, so its `head` returns; the probe is forgotten.
pub fn reply_to_timeout(pending: &mut Option<Probe>) -> Option<&'static str> {
    pending.take().map(|_| "\n")
}

/// What Rift answers a probe with: the session nonce (an unexported shell
/// variable; the snippet sends it with each prompt and command line, so
/// marks from anything else, e.g. server output or a nested shell, are not
/// trusted) and the matching snippet, or an empty line so the waiting
/// `head` returns. The nonce is the only value put into the line and must
/// be alphanumeric.
pub fn answer(payload: &str, nonce: &str) -> String {
    let Some(shell) = Shell::from_ready(payload) else {
        return "\n".to_string();
    };
    if !is_plain(nonce) {
        return shell.inject_line();
    }
    let set = match shell {
        Shell::Fish => format!("set -g __rift_nonce {nonce}; "),
        Shell::Zsh => format!("__rift_nonce={nonce}; "),
        Shell::Bash => format!("__rift_nonce={nonce}; {BASH_FORGET}"),
    };
    set + &shell.inject_line()
}

/// Takes the probe out of bash's history again. Without `ignorespace`, as for
/// root on Debian, bash keeps it in spite of its leading space and would write
/// it to the history file at the end.
// ponytail: zsh without HIST_IGNORE_SPACE keeps it, it has no way to delete one
// entry.
const BASH_FORGET: &str = r#"if [[ "$(HISTTIMEFORMAT= history 1)" =~ ^\ *([0-9]+)[^0-9].*RiftReady= ]]; then history -d "${BASH_REMATCH[1]}"; fi; "#;

/// A fresh nonce for [`answer`].
pub fn new_nonce() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

// The snippets. What bash, zsh and fish have in common:
//
// - A and B go around the prompt, C is sent when a command was entered and D
//   with the exit code when it ended. OSC 7 reports the folder, and
//   `633;P;RiftNonce` in front of D and A shows that they come from this snippet.
// - The folder goes into a URI, so its `%` is sent as `%25`. ESC, BEL, CAN and
//   SUB are encoded too: in a folder name they would end the sequence early and
//   the rest of the name would act on the terminal. bash and zsh replace just
//   these (other bytes are fine as they are), fish has a URL escape built in.
//   No program is started for it, this runs at every prompt.
// - The exit code is saved first and handed on, so the user's own prompt still
//   shows the code of the command.
// - They are typed as one line (`Shell::inject_line`), and a terminal in line
//   mode takes 4095 bytes at most.

/// bash: `PROMPT_COMMAND` (a string, or an array since 5.1) for D and the prompt,
/// `PS0` (since 4.4) for C. `PS1` is checked at every prompt, because themes set
/// it anew. The command line is not reported, Rift reads it from the screen.
const BASH: &str = r#"if [ -z "${__rift_si-}" ]; then
__rift_si=1;
__rift_prompt() { local s=$? d; d=${PWD//\%/%25}; d=${d//$'\e'/%1B}; d=${d//$'\a'/%07}; d=${d//$'\030'/%18}; d=${d//$'\032'/%1A}; printf '\033]633;P;RiftNonce=%s\007\033]133;D;%s\007\033]7;file://%s%s\033\\' "${__rift_nonce-}" "$s" "${HOSTNAME-}" "$d"; return $s; };
__rift_ps1() { local s=$?; case "$PS1" in *'133;B'*) ;; *) PS1='\[\033]133;A\007\]'"$PS1"'\[\033]133;B\007\]';; esac; return $s; };
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then PROMPT_COMMAND=(__rift_prompt "${PROMPT_COMMAND[@]}" __rift_ps1); else PROMPT_COMMAND=$'__rift_prompt\n'"${PROMPT_COMMAND-}"$'\n__rift_ps1'; fi;
PS0="${PS0-}"'\033]133;C\007';
fi"#;

/// zsh: `precmd` and `preexec` hooks. `__rift_esc` escapes the command line for
/// `633;E` the way VS Code does (`osc133::decode_command` is the other side).
/// `__rift_run` keeps an empty line from reporting an end.
const ZSH: &str = r#"if [[ -z "${__rift_si-}" ]]; then
__rift_si=1;
__rift_esc() { local s="${1//\\/\\\\}"; s="${s//;/\\x3b}"; s="${s//$'\n'/\\x0a}"; s="${s//$'\e'/\\x1b}"; s="${s//$'\a'/\\x07}"; print -rn -- "$s"; };
__rift_precmd() { local s=$? d; d=${PWD//\%/%25}; d=${d//$'\e'/%1B}; d=${d//$'\a'/%07}; d=${d//$'\030'/%18}; d=${d//$'\032'/%1A}; printf '\033]633;P;RiftNonce=%s\007' "${__rift_nonce-}"; if [[ -n "${__rift_run-}" ]]; then printf '\033]133;D;%s\007' "$s"; unset __rift_run; fi; printf '\033]7;file://%s%s\033\\' "$HOST" "$d"; return $s; };
__rift_ps1() { [[ "$PS1" == *'133;B'* ]] || PS1=$'%{\e]133;A\a%}'"$PS1"$'%{\e]133;B\a%}'; };
__rift_preexec() { __rift_run=1; printf '\033]633;E;%s;%s\007\033]133;C\007' "$(__rift_esc "$1")" "${__rift_nonce-}"; };
precmd_functions=(__rift_precmd ${precmd_functions[@]} __rift_ps1);
preexec_functions+=(__rift_preexec);
fi"#;

/// fish: its events for C and D, and a wrapper around `fish_prompt`.
/// `__rift_st` gives `$status` back its value before the user's prompt runs.
const FISH: &str = r#"if not set -q __rift_si
set -g __rift_si 1
function __rift_st; return $argv[1]; end
function __rift_postexec --on-event fish_postexec; printf '\e]633;P;RiftNonce=%s\a\e]133;D;%s\a' "$__rift_nonce" $status; end
function __rift_preexec --on-event fish_preexec; set -l c (string replace -a -- '\\' '\\\\' $argv[1] | string replace -a -- ';' '\\x3b' | string replace -a -- \e '\\x1b' | string replace -a -- \a '\\x07'); printf '\e]633;E;%s;%s\a\e]133;C\a' (string join '\\x0a' $c) "$__rift_nonce"; end
functions -q fish_prompt; and functions -c fish_prompt __rift_orig_prompt
function fish_prompt; set -l s $status; printf '\e]7;file://%s%s\a\e]633;P;RiftNonce=%s\a\e]133;A\a' $hostname (string escape --style=url -- $PWD) "$__rift_nonce"; __rift_st $s; __rift_orig_prompt; printf '\e]133;B\a'; end
end"#;

/// PowerShell (5.1 and 7): wraps `prompt` (D, A, B) and PSReadLine's
/// history handler (C). For local tabs (`-EncodedCommand`) and `$PROFILE`.
pub const POWERSHELL: &str = r#"if (-not $global:__rift_si) {
  $global:__rift_si = $true
  $global:__rift_hist = -1
  $global:__rift_orig = $function:prompt
  function global:prompt {
    $ok = $global:?
    $code = $global:LASTEXITCODE
    $e = [char]27; $b = [char]7
    $out = ''
    $h = Get-History -Count 1
    if ($h -and $h.Id -ne $global:__rift_hist) {
      $global:__rift_hist = $h.Id
      $ec = if ($ok) { 0 } elseif ($code) { $code } else { 1 }
      $out += "$e]133;D;$ec$b"
    }
    $out += "$e]133;A$b"
    $p = & $global:__rift_orig
    $global:LASTEXITCODE = $code
    "$out$p$e]133;B$b"
  }
  if (Get-Command Set-PSReadLineOption -ErrorAction SilentlyContinue) {
    $global:__rift_ah = (Get-PSReadLineOption).AddToHistoryHandler
    Set-PSReadLineOption -AddToHistoryHandler {
      param($line)
      [Console]::Write("$([char]27)]133;C$([char]7)")
      if ($global:__rift_ah) { $global:__rift_ah.Invoke($line) } else { $true }
    }
  }
}"#;

/// Arguments that start PowerShell with the integration (after `-NoLogo`).
/// `-EncodedCommand` takes Base64 of UTF-16, which avoids all quoting.
pub fn powershell_args() -> Vec<String> {
    use base64::Engine as _;
    let utf16: Vec<u8> = POWERSHELL
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    vec![
        "-NoExit".into(),
        "-EncodedCommand".into(),
        base64::engine::general_purpose::STANDARD.encode(utf16),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ShellIntegration, ShellIntegrationMode};

    #[test]
    fn login_shell_detection() {
        assert_eq!(Shell::from_login("/bin/bash\n"), Some(Shell::Bash));
        assert_eq!(Shell::from_login("/usr/local/bin/zsh"), Some(Shell::Zsh));
        assert_eq!(Shell::from_login("/usr/bin/fish"), Some(Shell::Fish));
        assert_eq!(Shell::from_login("-bash"), Some(Shell::Bash));
        for other in [
            "/bin/sh",
            "/bin/tcsh",
            "$SHELL",
            "",
            "cmd.exe",
            "/bin/bash5",
        ] {
            assert_eq!(Shell::from_login(other), None, "{other}");
        }
    }

    #[test]
    fn ready_report_picks_the_running_shell() {
        assert_eq!(Shell::from_ready("5.2.15(1)-release,,"), Some(Shell::Bash));
        assert_eq!(Shell::from_ready(",5.9,"), Some(Shell::Zsh));
        assert_eq!(Shell::from_ready(",,3.7.1"), Some(Shell::Fish));
        assert_eq!(Shell::from_ready(",,"), None);
        assert_eq!(Shell::from_ready(""), None);
        // Unknown shell: an empty line releases the waiting `head`.
        assert_eq!(answer(",,", "abc"), "\n");
        assert_eq!(answer(",5.9,", ""), Shell::Zsh.inject_line());
    }

    #[test]
    fn answer_carries_only_an_alphanumeric_nonce() {
        let n = new_nonce();
        assert!(n.len() >= 32 && n.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(
            answer("5.2,,", "ab12"),
            format!(
                "__rift_nonce=ab12; {BASH_FORGET}{}",
                Shell::Bash.inject_line()
            )
        );
        assert!(answer(",,3.7", "ab12").starts_with("set -g __rift_nonce ab12; "));
        // Anything else is never typed.
        assert_eq!(answer("5.2,,", "a; rm -rf ~"), Shell::Bash.inject_line());
        // Every snippet sends the nonce with prompts; zsh/fish also with `633;E`.
        for s in [BASH, ZSH, FISH] {
            assert!(s.contains("633;P;RiftNonce=%s"), "{s}");
        }
        assert!(ZSH.contains("633;E;%s;%s"));
        assert!(FISH.contains("633;E;%s;%s"));
        assert!(!BASH.contains("export"));
    }

    #[test]
    fn snippets_are_idempotent_and_keep_existing_hooks() {
        assert!(BASH.starts_with(r#"if [ -z "${__rift_si-}" ]; then"#));
        assert!(BASH.contains("__rift_si=1;"));
        assert!(ZSH.starts_with(r#"if [[ -z "${__rift_si-}" ]]; then"#));
        assert!(FISH.starts_with("if not set -q __rift_si"));
        assert!(POWERSHELL.starts_with("if (-not $global:__rift_si) {"));
        // Existing hooks run too: prepended / appended, never replaced.
        assert!(BASH.contains(r#""${PROMPT_COMMAND[@]}""#));
        assert!(BASH.contains(r#""${PROMPT_COMMAND-}""#));
        assert!(BASH.contains(r#"PS0="${PS0-}""#));
        assert!(ZSH.contains("${precmd_functions[@]}"));
        assert!(ZSH.contains("preexec_functions+=("));
        assert!(FISH.contains("functions -c fish_prompt __rift_orig_prompt"));
        assert!(POWERSHELL.contains("$global:__rift_orig = $function:prompt"));
        assert!(POWERSHELL.contains("$global:__rift_ah.Invoke($line)"));
        // A prompt that already has marks is not wrapped again.
        assert!(BASH.contains("*'133;B'*) ;;"));
        assert!(ZSH.contains("[[ \"$PS1\" == *'133;B'* ]] ||"));
        // The folder is never sent as it is (the Docker tests run the snippets).
        for s in [BASH, ZSH] {
            assert!(s.contains(r"d=${PWD//\%/%25};") && !s.contains("\"$PWD\""));
        }
        assert!(FISH.contains("(string escape --style=url -- $PWD)"));
        // Every snippet emits all four marks and the folder.
        for s in [BASH, ZSH, FISH] {
            for m in ["133;A", "133;B", "133;C", "133;D", "]7;file://"] {
                assert!(s.contains(m), "{m} missing");
            }
        }
    }

    #[test]
    fn inject_lines_are_single_short_lines() {
        for shell in Shell::ALL {
            let line = shell.inject_line();
            assert_eq!(line.matches('\n').count(), 1, "{shell:?}");
            assert!(line.ends_with('\n'));
            // Canonical tty lines hold 4095 bytes.
            assert!(
                BASH_FORGET.len() + line.len() < 4000,
                "{shell:?}: {}",
                line.len()
            );
            assert!(!line.contains('\r'));
            let probe = shell.probe_line("ab12");
            assert!(probe.starts_with(' '), "kept out of the history");
            // Exactly one Enter key at the end, no paste brackets.
            assert!(probe.ends_with('\r') && probe.matches('\r').count() == 1);
            assert!(!probe.contains('\n') && !probe.contains('\x1b'));
            assert!(probe.contains("stty -echo") && probe.contains("stty echo"));
            assert!(probe.contains("RiftReady=ab12,"));
        }
        let any = probe_line(PROBE_ANY, "ab12");
        assert!(any.starts_with(" stty -echo; ") && any.ends_with("; stty echo\r"));
        assert!(any.contains("RiftReady=ab12,") && !any.contains(['\n', '\x1b']));
        assert!(Shell::Fish.inject_line().contains("__rift_si 1; function"));
        assert!(Shell::Bash.inject_line().contains("then __rift_si=1;"));
    }

    #[test]
    fn ready_report_needs_the_probes_token_once() {
        let probe = Probe::fresh();
        let token = probe.token.clone();
        assert!(
            probe
                .line(Some(Shell::Bash))
                .contains(&format!("RiftReady={token},%s,%s,%s"))
        );
        assert!(
            probe
                .line(Some(Shell::Fish))
                .contains(&format!("RiftReady={token},,,%s"))
        );
        let mut pending = Some(probe);
        // Wrong or missing token (e.g. `cat` of a file): nothing typed.
        assert_eq!(reply_to_ready(&mut pending, "5.2,,", "n1"), None);
        assert_eq!(reply_to_ready(&mut pending, "deadbeef,5.2,,", "n1"), None);
        assert_eq!(reply_to_ready(&mut pending, ",5.2,,", "n1"), None);
        assert_eq!(reply_to_ready(&mut pending, "", "n1"), None);
        assert!(pending.is_some());
        // The right one: the answer, once.
        let report = format!("{token},5.2,,");
        assert_eq!(
            reply_to_ready(&mut pending, &report, "n1"),
            Some(answer("5.2,,", "n1"))
        );
        assert!(pending.is_none());
        assert_eq!(reply_to_ready(&mut pending, &report, "n1"), None);
        // Nothing pending: the timeout sends nothing either.
        assert_eq!(reply_to_timeout(&mut pending), None);
        // Tokens differ per probe.
        assert_ne!(Probe::fresh().token, token);
    }

    #[test]
    fn only_a_bash_since_4_4_reports_the_start() {
        for (report, start) in [
            ("t,4.3.48(1)-release,,", false),
            ("t,4.4.0(1)-release,,", true),
            ("t,5.2.15(1)-release,,", true),
            ("t,5.0,,", true),
            ("t,,5.9,", true),
            ("t,,,3.7.1", true),
            ("t,,,", false),
            ("t,bash,,", false),
            ("t,4.,,", false),
            ("t,.5,,", false),
            ("t, 5.2.1,,", false),
            ("t,5.-2,,", false),
            ("t,\u{665}.2,,", false),
            ("5.2.15", false),
            ("", false),
        ] {
            assert_eq!(reports_start(report), start, "{report:?}");
        }
    }

    #[test]
    fn timeout_sends_one_empty_line_and_forgets_the_probe() {
        let probe = Probe::fresh();
        let report = format!("{},5.2,,", probe.token);
        let mut pending = Some(probe);
        assert_eq!(reply_to_timeout(&mut pending), Some("\n"));
        assert!(pending.is_none());
        assert_eq!(reply_to_timeout(&mut pending), None);
        // A report after the deadline gets nothing.
        assert_eq!(reply_to_ready(&mut pending, &report, "n1"), None);
    }

    #[test]
    fn powershell_runs_encoded() {
        let args = powershell_args();
        assert_eq!(
            args[..2],
            ["-NoExit".to_string(), "-EncodedCommand".to_string()]
        );
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&args[2])
            .unwrap();
        let utf16: Vec<u16> = bytes
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(String::from_utf16(&utf16).unwrap(), POWERSHELL);
    }

    #[test]
    fn setting_resolution_global_vs_connection() {
        use ShellIntegration as G;
        use ShellIntegrationMode as M;
        for g in [G::Off, G::Automatic, G::Manual] {
            assert_eq!(M::Default.resolve(g), g);
            assert_eq!(M::Off.resolve(g), G::Off);
            assert_eq!(M::Automatic.resolve(g), G::Automatic);
            assert_eq!(M::Manual.resolve(g), G::Manual);
        }
        assert_eq!(G::default(), G::Automatic);
        assert!(M::default().is_default());
    }
}
