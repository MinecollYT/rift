//! The rules that turn a failed command and its output into corrections.
//! Ported in spirit from nvbn/thefuck (MIT, Copyright (c) 2015-2022 Vladimir
//! Iakovlev, see `THIRD_PARTY.md`).
//!
//! [`run`] is called once per simple command of the line and works in two
//! steps. If the shell could not find the command, only [`not_found`] has a
//! say. Otherwise the command ran and complained, and the rule functions are
//! tried from the most specific to the most general until one has an answer.
//! What can be expressed as data is data: [`UNKNOWN`] lists how programs name
//! a word they do not know, [`ROWS`] lists messages with one fixed remedy.
//!
//! Patterns are plain text with one `{}` for the interesting word, no regular
//! expressions, so matching stays linear in the output. Every kind of quote
//! in the output has been turned into `'` before. Many patterns leave out
//! their first letter because tools disagree about its case. German patterns
//! use the wording of the tools' own message catalogs.

use std::ops::Range;

use super::data::*;
use super::parse::{Word, parse};
use super::words::{
    best, clean, clean_flag, grab, hinted, is_branch, is_package, is_remote, offered, same_shape,
    tail, typo,
};
use super::{Cx, Fix};

/// Every rule id there is. The tests use it to check that each rule has a
/// positive and a negative example.
#[cfg(test)]
pub const RULES: &[&str] = &[
    "prompt",
    "git_clone",
    "space",
    "other_name",
    "script",
    "case",
    "typo",
    "layout",
    "install",
    "unsudo",
    "sudo",
    "executable",
    "duplicate",
    "typographic",
    "subcommand",
    "npm_run",
    "compose",
    "argument_order",
    "flag",
    "task",
    "name",
    "package",
    "path",
    "mkdir",
    "recursive",
    "directory",
    "literal",
    "option",
    "help",
    "update_index",
    "dpkg_configure",
    "login",
    "init",
    "git_message",
    "git_branch_new",
    "git_branch_exists",
    "git_upstream",
    "git_push_name",
    "git_pull_first",
    "git_stash",
    "git_rebase",
    "git_safe_directory",
    "git_remote_add",
    "git_option",
    "file_type",
    "host_only",
];

/// What a rule returns: its corrections, best first; empty if it does not
/// apply.
type Found = Vec<Fix>;

/// A correction without a warning of its own ([`raises_risk`] may still add
/// one for the resulting line).
fn fix(rule: &'static str, command: String) -> Fix {
    Fix {
        command,
        rule,
        risky: false,
    }
}

/// A correction that is always shown with a warning.
fn risky(rule: &'static str, command: String) -> Fix {
    Fix {
        risky: true,
        ..fix(rule, command)
    }
}

/// `command` run before this part, as the only correction. Empty where that is
/// not possible, see [`Cx::before`].
fn run_first(cx: &Cx, command: &str, make: fn(String) -> Fix) -> Found {
    cx.before(command).map(make).into_iter().collect()
}

/// Whether the space-separated `list` contains `word`.
fn has(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// `|`-separated alternatives; "" matches everything.
fn one_of(alternatives: &str, word: &str) -> bool {
    alternatives.is_empty() || alternatives.split('|').any(|a| a == word)
}

impl Cx<'_> {
    /// The command's name, without folder and `.exe`.
    fn name(&self) -> &str {
        self.part.name()
    }

    /// Word `i` as the program received it, without quotes.
    fn text(&self, i: usize) -> &str {
        &self.part.words[i].text
    }

    /// Word `i` as it was typed, with its quotes.
    fn raw(&self, i: usize) -> &str {
        let w = &self.part.words[i];
        &self.line[w.start..w.end]
    }

    /// Whether the output contains one of `texts`.
    fn said(&self, texts: &[&str]) -> bool {
        texts.iter().any(|t| self.out.contains(t))
    }

    /// The line with `edits` (byte range, new text) applied.
    fn edit(&self, mut edits: Vec<(Range<usize>, String)>) -> String {
        // Back to front, so the ranges still to come stay valid. Where a removal
        // begins at the place of an insertion, the removal goes first.
        edits.sort_by_key(|(r, _)| std::cmp::Reverse((r.start, r.end)));
        let mut line = self.line.to_string();
        for (range, text) in edits {
            line.replace_range(range, &text);
        }
        line
    }

    /// Word `i` replaced by `text`.
    fn put(&self, i: usize, text: &str) -> String {
        let w = &self.part.words[i];
        self.edit(vec![(w.start..w.end, text.to_string())])
    }

    /// `text` added as own words after word `i`.
    fn after(&self, i: usize, text: &str) -> String {
        let at = self.part.words[i].end;
        self.edit(vec![(at..at, format!(" {text}"))])
    }

    /// Byte range of word `i` with the space before it (after it, when it is
    /// the first).
    fn without(&self, i: usize) -> Range<usize> {
        let words = &self.part.words;
        match i.checked_sub(1) {
            Some(before) => words[before].end..words[i].end,
            None => words[0].start..words.get(1).map_or(words[0].end, |w| w.start),
        }
    }

    /// Words `i` and `j` in each other's place.
    fn swap(&self, i: usize, j: usize) -> String {
        let (a, b) = (&self.part.words[i], &self.part.words[j]);
        self.edit(vec![
            (a.start..a.end, self.raw(j).to_string()),
            (b.start..b.end, self.raw(i).to_string()),
        ])
    }

    /// `command && ` before this part, where that keeps the line's meaning:
    /// not inside a pipeline, not after `||`, and not in Windows PowerShell,
    /// which has no `&&`.
    fn before(&self, command: &str) -> Option<String> {
        if self.windows || self.part.piped || self.part.after_or {
            return None;
        }
        let at = self.part.words[0].start;
        Some(self.edit(vec![(at..at, format!("{command} && "))]))
    }

    /// Words of earlier commands of the tools `apps`.
    fn used_with(&self, apps: &str) -> Vec<&str> {
        self.history
            .iter()
            .filter(|c| {
                let mut words = c.split_whitespace().filter(|w| !matches!(*w, "sudo"));
                words.next().is_some_and(|w| one_of(apps, w))
            })
            .flat_map(|c| c.split_whitespace().skip(1))
            .filter(|w| clean_flag(w))
            .collect()
    }
}

/// The closest word to `typed`. Words the program offered itself win over
/// `known`, because the program knows its subcommands better than our lists.
/// `distance` says how far an offered word may be away: [`offered`] for
/// subcommands, the strict [`typo`] for everything else.
fn closest(
    typed: &str,
    offers: &[&str],
    known: &[&str],
    distance: fn(&str, &str) -> Option<usize>,
) -> Vec<String> {
    let offers: Vec<(usize, &str)> = offers
        .iter()
        .filter(|w| same_shape(typed, w))
        .filter_map(|w| Some((distance(typed, w)?, *w)))
        .collect();
    if !offers.is_empty() {
        return best(offers);
    }
    // A word that is right as it is has no typo.
    if known.contains(&typed) {
        return Vec::new();
    }
    best(
        known
            .iter()
            .filter_map(|w| Some((typo(typed, w)?, *w)))
            .collect(),
    )
}

/// Whether `name` is a command Rift knows for this kind of shell.
fn is_command(cx: &Cx, name: &str) -> bool {
    has(COMMANDS, name) || (cx.windows && has(CMDLETS, name))
}

/// Runs the rules on one part. `exit_known`: without an exit code the command
/// may have worked, then only a clear "not found" counts.
pub fn run(cx: &Cx, exit_known: bool) -> Found {
    // The shell never started the command, so no other rule can apply.
    if let Some(i) = missing_command(cx) {
        return not_found(cx, i);
    }
    if !exit_known {
        return Vec::new();
    }
    // Rules that know more come first; the first that finds something wins
    // over the general ones after it.
    const ALL: &[fn(&Cx) -> Found] = &[
        typographic,
        duplicate,
        git,
        argument_order,
        host_only,
        file_type,
        compose,
        unknown,
        rows,
        directories,
        paths,
        executable,
        sudo,
    ];
    ALL.iter()
        .map(|rule| rule(cx))
        .find(|found| !found.is_empty())
        .unwrap_or_default()
}

/// Whether PowerShell or cmd wrote this output. Used when the caller does not
/// know the shell, e.g. for an SSH session to a Windows host.
pub fn windows_message(out: &str) -> bool {
    [
        "FullyQualifiedErrorId",
        "is not recognized as a name of a cmdlet",
        "is not recognized as an internal or external command",
        "wird nicht als Name eines Cmdlet",
        "ist entweder falsch geschrieben",
    ]
    .iter()
    .any(|t| out.contains(t))
}

/// A correction that puts `word` into the line. Marked as risky if only the
/// output knows the word: then it is the server's choice, not the user's.
fn put_word(rule: &'static str, command: String, word: &str, known: &[&str]) -> Fix {
    Fix {
        risky: !known.contains(&word),
        ..fix(rule, command)
    }
}

/// Words that make a line worth a warning, wherever they stand.
const DANGER: &str = "sudo doas rm rmdir del dd shred fdisk parted reboot shutdown poweroff halt \
    kill killall pkill userdel deluser remove uninstall purge autoremove prune delete destroy \
    drop reset clear rmi Remove-Item Stop-Service Set-ExecutionPolicy swapoff umount";

/// Whether running `line` can destroy something or uses more rights, so that
/// the suggestion needs a warning. Looks at the whole corrected line, also at
/// parts the user had typed correctly. A line it cannot read counts as risky.
pub fn raises_risk(line: &str, windows: bool) -> bool {
    let Some(parts) = parse(line, windows) else {
        return true;
    };
    parts.iter().any(|p| {
        p.sudo.is_some()
            || p.name().starts_with("mkfs")
            // Every word counts, not only the second one: in
            // `docker --context x rm` nothing tells that `x` is a value. A file
            // called `delete` gets a needless warning, which does no harm.
            || (p.name() != "man"
                && p.words[p.cmd..].iter().any(|w| {
                    let w = w.text.trim_start_matches('-');
                    has(DANGER, w.rsplit('/').next().unwrap_or(w))
                }))
            || p.words.iter().any(|w| {
                w.text.starts_with("--force") || matches!(w.text.as_str(), "--hard" | "-rf" | "-fr")
            })
            || (p.name() == "git"
                && (p.arg("clean").is_some()
                    || p.arg("push").is_some_and(|i| pushes_over(&p.words[i + 1..]))))
    })
}

/// Whether arguments of `git push` overwrite or delete something on the remote.
fn pushes_over(args: &[Word]) -> bool {
    args.iter().any(|w| {
        w.text.starts_with(['+', ':']) || matches!(w.text.as_str(), "-f" | "-d" | "--mirror")
    })
}

// ---------------------------------------------------------------- not found

/// "Command not found" in every shell; the name may follow "bash: line 1: ".
const NOT_FOUND: &[&str] = &[
    "{}: command not found",
    "{}: Kommando nicht gefunden",
    "{}: Befehl nicht gefunden",
    "{}: not found",
    "{}: inaccessible or not found",
    "command not found: {}",
    "Unknown command: {}",
    "Unknown command '{}'",
    "Befehl nicht gefunden: {}",
    "Unbekannter Befehl: {}",
    "Command '{}' not found",
    "The term '{}' is not recognized",
    "Der Begriff '{}' wird nicht als Name",
    "Die Benennung '{}' wurde nicht als Name",
    "'{}' is not recognized as an internal",
    "Der Befehl '{}' ist entweder falsch",
];

/// Index of the word the shell could not find: the command, or `sudo`.
fn missing_command(cx: &Cx) -> Option<usize> {
    let part = cx.part;
    let names: Vec<&str> = NOT_FOUND
        .iter()
        .flat_map(|p| grab(cx.out, p))
        .map(|n| n.rsplit(": ").next().unwrap_or(n).trim())
        .collect();
    // A pasted address is a path to the shell.
    let word = cx.text(part.cmd);
    if word.contains("://") && cx.said(&["No such file or directory", "nicht gefunden"]) {
        return Some(part.cmd);
    }
    if word.starts_with("cd/") && missing_paths(cx).contains(&word) {
        return Some(part.cmd);
    }
    [Some(part.cmd), part.sudo]
        .into_iter()
        .flatten()
        .find(|&i| {
            let hit = names.contains(&cx.text(i));
            // The same wrong name twice: not clear which one to change.
            hit && cx
                .parts
                .iter()
                .filter(|p| p.words[p.cmd].text == cx.text(i))
                .count()
                <= 1
        })
}

/// Corrections when the shell does not know word `i`. The checks go from
/// clear cases (a copied prompt, a pasted address) to the typo search, and an
/// install command only comes last.
fn not_found(cx: &Cx, i: usize) -> Found {
    let part = cx.part;
    let word = cx.text(i);
    let (w, args) = (&part.words[i], part.words.len() - i - 1);
    if Some(i) == part.sudo {
        return unsudo(cx);
    }
    // `$ git status`, copied together with the prompt of a manual.
    if word == "$" && args > 0 {
        let next = part.words[i + 1].start;
        return vec![fix("prompt", cx.edit(vec![(w.start..next, String::new())]))];
    }
    // A pasted repository address. Other addresses are left alone.
    if looks_like_url(word) {
        let repo = word.ends_with(".git")
            || ["github.com", "gitlab.com", "codeberg.org", "bitbucket.org"]
                .iter()
                .any(|h| word.contains(h));
        return if repo && args == 0 && w.plain {
            vec![fix("git_clone", cx.put(i, &format!("git clone {word}")))]
        } else {
            Vec::new()
        };
    }
    // Quoted or with a variable in it: the typed text is not the name.
    if !w.plain {
        return Vec::new();
    }
    // `cd..`, `cd/etc`
    if let Some(rest) = word.strip_prefix("cd")
        && (rest.starts_with("..") || rest.starts_with(['/', '~', '\\']))
    {
        return vec![fix("space", cx.put(i, &format!("cd {rest}")))];
    }
    // Commands that worked on this connection, so they do exist there.
    let used: Vec<&str> = cx
        .history
        .iter()
        .filter_map(|c| c.split_whitespace().find(|w| *w != "sudo"))
        .filter(|c| clean(c) && *c != word)
        .collect();
    let known = is_command(cx, word);
    // It ran without sudo before: root's PATH lacks it.
    if part.sudo == Some(i.wrapping_sub(1))
        && !known
        && cx
            .history
            .iter()
            .any(|c| c.split_whitespace().next() == Some(word))
    {
        let env = format!("env \"PATH=$PATH\" {word}");
        return vec![risky("sudo", cx.put(i, &env))];
    }
    let mut found = other_command(cx, i, &used);
    // An unknown word with a close correction is a typo, not a missing package.
    if known || found.is_empty() {
        for (tool, package) in packages(cx.out) {
            found.extend(
                cx.before(&format!("{tool} {package}"))
                    .map(|c| risky("install", c)),
            );
        }
    }
    found
}

/// What the command at word `i` was meant to be: the same thing under another
/// name, or the same name written correctly. `used` are the commands that worked
/// here before.
fn other_command(cx: &Cx, i: usize, used: &[&str]) -> Found {
    let word = cx.text(i);
    let put = |rule, text: &str| vec![fix(rule, cx.put(i, text))];
    let names = if cx.windows {
        OTHER_NAME_WINDOWS
    } else {
        OTHER_NAME
    };
    if let Some((_, other)) = names.iter().find(|(name, _)| *name == word) {
        return put("other_name", other);
    }
    if matches!(word, "gradle" | "mvn") {
        // Only where the project's wrapper script was used before.
        let wrapper = if word == "mvn" { "./mvnw" } else { "./gradlew" };
        return if used.contains(&wrapper) {
            put("other_name", wrapper)
        } else {
            Vec::new()
        };
    }
    // Spelled correctly, just not installed, or a path.
    if is_command(cx, word) || word.contains('/') {
        return Vec::new();
    }
    if let Some(split) = missing_space(word) {
        return put("space", &split);
    }
    let alone = i + 1 == cx.part.words.len();
    if is_script(word) && alone {
        let dot = if cx.windows { ".\\" } else { "./" };
        return put("script", &format!("{dot}{word}"));
    }
    let lower = word.to_lowercase();
    if lower != word && is_command(cx, &lower) {
        return put("case", &lower);
    }
    if let Some(latin) = other_layout(cx.line).filter(|l| same_structure(cx, l)) {
        return vec![fix("layout", latin)];
    }
    // What ran here before is the better guess, so its score gets a bonus.
    let mut near: Vec<(usize, &str)> = used
        .iter()
        .filter_map(|c| Some((typo(word, c)?.saturating_sub(3), *c)))
        .collect();
    let lists = [COMMANDS, if cx.windows { CMDLETS } else { "" }];
    near.extend(
        lists
            .iter()
            .flat_map(|l| l.split_whitespace())
            .filter_map(|c| Some((typo(&lower, &c.to_lowercase())?, c))),
    );
    best(near)
        .iter()
        .map(|c| fix("typo", cx.put(i, c)))
        .collect()
}

/// Install commands a "command not found" hook offers: tool and package.
fn packages(out: &str) -> Vec<(&'static str, String)> {
    const HOOKS: &[(&str, &str)] = &[
        ("apt install {}", "sudo apt install"),
        ("apt-get install {}", "sudo apt install"),
        ("dnf install {}", "sudo dnf install"),
        ("yum install {}", "sudo yum install"),
        ("Install package '{}' to provide", "sudo dnf install"),
        ("pacman -S {}", "sudo pacman -S"),
        ("snap install {}", "sudo snap install"),
        ("pkg install {}", "pkg install"),
        ("nix-env -iA {}", "nix-env -iA"),
    ];
    for (pattern, tool) in HOOKS {
        let package = grab(out, pattern)
            .into_iter()
            .filter_map(|hit| hit.split_whitespace().next())
            .find(|p| is_package(p));
        if let Some(package) = package {
            return vec![(tool, package.to_string())];
        }
    }
    // Arch: "extra/htop 3.3.0-1".
    if out.contains("may be found in the following packages")
        && let Some(hit) = grab(out, "extra/{} ").into_iter().find(|p| is_package(p))
    {
        return vec![("sudo pacman -S", hit.to_string())];
    }
    Vec::new()
}

/// Splits `ls-la`, `git-status`, `gitstatus` or `sudoapt` into two words. The
/// second half has to be a known subcommand, command or a short option group.
fn missing_space(word: &str) -> Option<String> {
    const FLAGGY: &str = "ls df du ps free tar grep tail head uname";
    COMMANDS
        .split_whitespace()
        .filter(|c| c.len() >= 2)
        .filter_map(|c| {
            let rest = word.strip_prefix(c)?;
            let dash = rest.strip_prefix('-');
            let sub = dash.unwrap_or(rest);
            let flags = dash.is_some_and(|f| {
                has(FLAGGY, c)
                    && (1..=5).contains(&f.len())
                    && f.bytes().all(|b| b.is_ascii_alphabetic())
            });
            if flags {
                return Some((c, format!("{c} {rest}")));
            }
            let command = matches!(c, "sudo" | "man" | "which") && has(COMMANDS, sub);
            (sub.len() >= 2 && (command || list(c).is_some_and(|l| has(l, sub))))
                .then(|| (c, format!("{c} {sub}")))
        })
        .max_by_key(|(c, _)| c.len())
        .map(|(_, fixed)| fixed)
}

/// A script name typed without `./` in front (`deploy.sh`).
fn is_script(word: &str) -> bool {
    clean(word)
        && [
            ".sh",
            ".bash",
            ".py",
            ".pl",
            ".rb",
            ".run",
            ".AppImage",
            ".ps1",
            ".bat",
            ".cmd",
        ]
        .iter()
        .any(|e| word.len() > e.len() && word.ends_with(e))
}

/// The line typed with the wrong keyboard layout, in Latin letters.
fn other_layout(line: &str) -> Option<String> {
    LAYOUTS.iter().find_map(|layout| {
        if !line.chars().any(|c| !c.is_ascii() && layout.contains(c)) {
            return None;
        }
        let fixed: String = line
            .chars()
            .map(|c| {
                let at = layout.chars().position(|l| l == c);
                at.and_then(|i| LATIN.chars().nth(i)).unwrap_or(c)
            })
            .collect();
        let command = fixed.split_whitespace().find(|w| *w != "sudo")?;
        (fixed.is_ascii() && has(COMMANDS, command)).then_some(fixed)
    })
}

// ------------------------------------------------------------ unknown words

/// How a program names a word it does not know.
struct Unknown {
    rule: &'static str,
    /// Programs this counts for, separated by `|` ("" = any).
    apps: &'static str,
    /// Messages with `{}` where the program repeats the word.
    patterns: &'static [&'static str],
    /// Words it may have meant, besides those the program offers.
    known: &'static str,
}

/// Messages about a word the program does not know. The first row that finds a
/// correction wins, so the order matters where `apps` overlap.
const UNKNOWN: &[Unknown] = &[
    Unknown {
        rule: "subcommand",
        apps: "",
        patterns: &[
            "'{}' is not a git command",
            "'{}' ist kein Git-Befehl",
            "'{}' is not a docker command",
            "'{}' is not a task.",
            "'{}' is not a tsuru command",
            "'{}' is not an apk command",
            "'{}' is not a flatpak command",
            "'{}' is not in the ",
            "{} is not a heroku command",
            "nknown command: {}",
            "nknown command '{}'",
            "nknown command {}",
            "{}: unknown command",
            "nknown docker command: '{}'",
            "nknown subcommand: '{}'",
            "unbekannter Unterbefehl: '{}'",
            "unexpected token '{}'",
            "nrecognized subcommand '{}'",
            "nrecognized command '{}'",
            "nrecognized command: '{}'",
            "Nicht erkannter Befehl: '{}'",
            "o such command: {}",
            "o such command '{}'",
            "o such subcommand: '{}'",
            "nknown argument '{}' for command 'dnf",
            "Invalid operation {}",
            "Ungültige Operation {}",
            "nknown operation '{}'",
            "nknown command verb '{}'",
            "Command '{}' is not defined",
            "has no command named '{}'",
            "nvalid choice: '{}'",
            "nvalid choice '{}'",
            "nvalid command '{}'",
            "No command '{}'",
            "registered that meets '{}'",
            "The application '{}' does not exist",
            "dotnet-{} does not exist",
            "Object '{}' is unknown",
            "Command '{}' is unknown",
            "argument '{}' not understood",
            "ambiguous command: {},",
            "command '{}' is ambiguous",
            "ould not find command '{}'",
        ],
        known: "",
    },
    Unknown {
        rule: "task",
        apps: "npm|yarn|pnpm|bun|gradle|gradlew|make|gmake|grunt|gulp|mvn|mvnw|rake|just|task|composer",
        patterns: &[
            "issing script: {}",
            "Command '{}' not found",
            "find a script named '{}'",
            "cript not found '{}'",
            "Task '{}' not found",
            "Task '{}' is ambiguous",
            "Task '{}' is not in your gulpfile",
            "Task never defined: {}",
            "rule to make target '{}'",
            "um '{}' zu erstellen",
            "Ziel '{}' zu erstellen",
            "Unknown lifecycle phase '{}'",
            "how to build task '{}'",
            "does not contain recipe '{}'",
        ],
        known: TASKS,
    },
    Unknown {
        rule: "name",
        apps: "systemctl|service|journalctl",
        patterns: &[
            "Unit {} not found",
            "Unit {} could not be found",
            "Unit file {} does not exist",
            "Unit {} does not exist",
            "Unit {} not loaded",
            "{}: unrecognized service",
        ],
        known: SERVICES,
    },
    Unknown {
        rule: "name",
        apps: "docker|podman|docker-compose",
        patterns: &[
            "o such container: {}",
            "o such image: {}",
            "o such object: {}",
            "o such service: {}",
        ],
        known: "",
    },
    Unknown {
        rule: "name",
        apps: "git",
        patterns: &[
            "pathspec '{}' did not match",
            "Pfadspezifikation '{}' stimmt",
            "nvalid reference: {}",
            "Ungültige Referenz: {}",
            "find remote ref {}",
            "Remote-Referenz {} nicht finden",
            "src refspec {} does not match any",
            "Src-Refspec {} entspricht",
            "merge: {} - not something",
            "merge: {} - nichts was",
            "nvalid upstream '{}'",
        ],
        known: "main master develop",
    },
    Unknown {
        rule: "name",
        apps: "ip|ifconfig|ethtool|tcpdump",
        patterns: &[
            "Device '{}' does not exist",
            "find device '{}'",
            "{}: error fetching interface",
            "{}: No such device",
        ],
        known: "eth0 wlan0 docker0 wg0 ens18 enp0s3",
    },
    Unknown {
        rule: "name",
        apps: "ssh|scp|sftp|ping|nc|dig|traceroute|rsync|ssh-copy-id|telnet",
        patterns: &[
            "ould not resolve hostname {}:",
            "ping: {}: Name or service not known",
            "ping: {}: Temporary failure in name",
            "ping: {}: Der Name oder der Dienst ist nicht bekannt",
            "nknown host {}",
            "bad address '{}'",
        ],
        known: "",
    },
    Unknown {
        rule: "name",
        apps: "kubectl",
        patterns: &["have a resource type '{}'"],
        known: RESOURCES,
    },
    Unknown {
        rule: "name",
        apps: "tmux|screen|workon",
        patterns: &["find session: {}", "Environment '{}' does not exist"],
        known: "",
    },
    Unknown {
        rule: "package",
        apps: "apt|apt-get|dnf|yum|dnf5|pacman|apk|zypper|brew",
        patterns: &[
            "Unable to locate package {}",
            "Paket {} kann nicht gefunden werden",
            "No match for argument: {}",
            "No package {} available",
            "target not found: {}",
            "{} (no such package)",
            "with the name '{}'",
        ],
        known: COMMANDS,
    },
];

/// The same for options, see [`flag`].
const UNKNOWN_FLAG: &[&str] = &[
    "nexpected argument '{}'",
    "nrecognized option '{}'",
    "nrecognized argument: {}",
    "nrecognized arguments: {}",
    "nicht erkanntes Argument: {}",
    "nknown option '{}'",
    "nknown option: {}",
    "nknown option {}",
    "nknown flag: {}",
    "nknown option argument: '{}'",
    "nvalid option: {}",
    "Ungültige Option: {}",
    "o such option: {}",
    "Option '{}' ist unbekannt",
];

/// Known subcommands (or options) for `key`, e.g. "docker compose".
fn list(key: &str) -> Option<&'static str> {
    LISTS
        .iter()
        .find(|(keys, _)| keys.split('|').any(|k| k == key))
        .map(|(_, words)| *words)
}

/// The tool and its subcommands before word `i`, as a key of [`LISTS`].
fn key(cx: &Cx, i: usize) -> Option<String> {
    let mut path = vec![cx.name()];
    path.extend(
        (cx.part.cmd + 1..i)
            .map(|j| cx.text(j))
            .filter(|w| !w.starts_with('-')),
    );
    while !path.is_empty() {
        let key = path.join(" ");
        if list(&key).is_some() {
            return Some(key);
        }
        // `docker foo bar`: bar is not a docker command. But a value, as in
        // `git -C /srv stats`, can be left out.
        let last = path.pop()?;
        if list(&path.join(" ")).is_some_and(|l| has(l, last)) {
            return None;
        }
    }
    None
}

/// Where an argument holds `name`: all of it, the host in `user@host`, or a
/// service without its ".service".
fn locate(cx: &Cx, name: &str) -> Option<(usize, Range<usize>)> {
    let name = name.split(". ").next().unwrap_or(name);
    let name = name.strip_suffix('.').unwrap_or(name);
    // "docker pss", "conda lst": the program repeats the line.
    let last = name.split_whitespace().last()?;
    (cx.part.cmd + 1..cx.part.words.len()).find_map(|i| {
        let (w, text) = (&cx.part.words[i], cx.text(i));
        if text == name || text == last || last.strip_suffix(".service") == Some(text) {
            return Some((i, w.start..w.end));
        }
        if !w.plain {
            return None;
        }
        let (user, host) = text.split_once('@')?;
        let host = host.split(':').next()?;
        let from = w.start + user.len() + 1;
        (host == last).then(|| (i, from..from + host.len()))
    })
}

/// Corrects an argument the program did not know, with the help of
/// [`UNKNOWN`]: subcommands, build targets, services, branches, hosts, packages.
/// Candidates are the program's own hints, words used with the same programs
/// before, and the row's list.
fn unknown(cx: &Cx) -> Found {
    // Reading the hints scans the output, so it happens at most once and only
    // when a pattern matched.
    let offers = std::cell::OnceCell::new();
    let offers = || offers.get_or_init(|| hinted(cx.out)).as_slice();
    for row in UNKNOWN.iter().filter(|r| one_of(r.apps, cx.name())) {
        for name in row.patterns.iter().flat_map(|p| grab(cx.out, p)) {
            let Some((i, range)) = locate(cx, name) else {
                continue;
            };
            let typed = &cx.line[range.clone()];
            if typed.starts_with('-') {
                continue;
            }
            let put = |w: &str| cx.edit(vec![(range.clone(), w.to_string())]);
            if row.rule == "subcommand" {
                let found = subcommand(cx, i, offers());
                if !found.is_empty() {
                    return found;
                }
                continue;
            }
            // main and master stand in for each other.
            if cx.name() == "git"
                && let Some(other) = match typed {
                    "master" => Some("main"),
                    "main" => Some("master"),
                    _ => None,
                }
            {
                return vec![fix(row.rule, put(other))];
            }
            let host_only = cx.part.words[i].start != range.start;
            let known = known_words(cx, row, host_only);
            let found: Found = closest(typed, offers(), &known, typo)
                .iter()
                .map(|w| put_word(row.rule, put(w), w, &known))
                .collect();
            if !found.is_empty() {
                return found;
            }
            // `yarn instal` fails like a missing script, but may be a command.
            if row.rule == "task" {
                return subcommand(cx, i, offers());
            }
        }
    }
    let found = flag(cx, offers());
    if !found.is_empty() {
        return found;
    }
    usage_only(cx)
}

/// Words an argument may have meant, besides the program's own hints: those used
/// with the same programs before, and the list of `row`. With `host_only` the
/// argument was `user@host`, and only hosts of such arguments count.
fn known_words<'c>(cx: &'c Cx, row: &Unknown, host_only: bool) -> Vec<&'c str> {
    let apps = match row.rule {
        "name" | "task" => row.apps,
        _ => cx.name(),
    };
    let mut known = cx.used_with(apps);
    if host_only {
        known = known
            .iter()
            .filter_map(|w| w.split_once('@'))
            .map(|(_, host)| host)
            .collect();
    }
    known.extend(row.known.split_whitespace());
    // Many packages are called like the service in them.
    if row.rule == "package" {
        known.extend(SERVICES.split_whitespace());
    }
    known
}

/// Corrects the subcommand at word `i`, e.g. `stats` in `git stats`. `offers`
/// are the words the program suggested.
fn subcommand(cx: &Cx, i: usize, offers: &[&str]) -> Found {
    let typed = cx.text(i);
    // npm: "Did you mean this?  npm run dev".
    if matches!(cx.name(), "npm" | "pnpm" | "yarn")
        && grab(cx.out, "npm run {}")
            .iter()
            .any(|s| s.split_whitespace().next() == Some(typed))
    {
        return vec![fix("npm_run", cx.put(i, &format!("run {typed}")))];
    }
    let key = key(cx, i);
    if let Some(key) = &key {
        let synonym = SYNONYMS
            .iter()
            .find(|(tool, wrong, _)| tool == key && *wrong == typed);
        if let Some((_, _, right)) = synonym {
            return vec![fix("subcommand", cx.put(i, right))];
        }
        // `systemctl nginx restart`: the next word is the subcommand.
        if key == "systemctl"
            && let Some(next) = (i + 1 < cx.part.words.len()).then(|| cx.text(i + 1))
            && list(key).is_some_and(|l| has(l, next))
        {
            return vec![fix("argument_order", cx.swap(i, i + 1))];
        }
    }
    // Only in apt-cache and apt, not in apt-get.
    if cx.name() == "apt-get" && matches!(typed, "search" | "show" | "list") {
        return vec![fix("subcommand", cx.put(cx.part.cmd, "apt"))];
    }
    let known: Vec<&str> = key
        .and_then(|k| list(&k))
        .map(|l| l.split_whitespace().collect())
        .unwrap_or_default();
    let mut words = closest(typed, offers, &known, offered);
    // `git remote ad`: the start of exactly one.
    let mut starts = known.iter().filter(|w| w.starts_with(typed));
    if words.is_empty()
        && typed.len() >= 2
        && let (Some(only), None) = (starts.next(), starts.next())
        && *only != typed
    {
        words.push(only.to_string());
    }
    // `npm buidl`: scripts need `run`.
    if words.is_empty() && matches!(cx.name(), "npm" | "pnpm") {
        let tasks: Vec<&str> = TASKS.split_whitespace().collect();
        return closest(typed, &[], &tasks, typo)
            .iter()
            .map(|w| fix("npm_run", cx.put(i, &format!("run {w}"))))
            .collect();
    }
    words
        .iter()
        .map(|w| put_word("subcommand", cx.put(i, w), w, &known))
        .collect()
}

/// Some programs answer a wrong subcommand only with their usage text
/// (`git submodule udpate`, `docker compose pu`), without naming the word.
fn usage_only(cx: &Cx) -> Found {
    let Some(sub) = cx.part.sub() else {
        return Vec::new();
    };
    let group = format!("{} {}", cx.name(), cx.text(sub));
    let (Some(words), Some(i)) = (list(&group), cx.part.operands(sub).first().copied()) else {
        return Vec::new();
    };
    let shown = cx.out.trim_start();
    let usage = shown
        .get(..6)
        .is_some_and(|u| u.eq_ignore_ascii_case("usage:"))
        && shown[6..].trim_start().starts_with(&group);
    if !usage || has(words, cx.text(i)) {
        return Vec::new();
    }
    subcommand(cx, i, &[])
}

/// Corrects a misspelled option. The value after `=` stays as typed.
fn flag(cx: &Cx, offers: &[&str]) -> Found {
    // git: "did you mean `--amend` (with two dashes)?"
    for meant in ["id you mean '{}' (with two", "Meinten Sie '{}' (mit zwei"]
        .iter()
        .flat_map(|p| grab(cx.out, p))
    {
        if let Some(i) = meant.strip_prefix('-').and_then(|m| cx.part.arg(m))
            && clean_flag(meant)
        {
            return vec![fix("flag", cx.put(i, meant))];
        }
    }
    // hdfs: "ls: Unknown command / Did you mean -ls?"
    for word in grab(cx.out, "{}: Unknown command") {
        let dashed = format!("-{word}");
        if let Some(i) = cx.part.arg(word)
            && offers.contains(&dashed.as_str())
        {
            return vec![fix("flag", cx.put(i, &dashed))];
        }
    }
    for hit in UNKNOWN_FLAG.iter().flat_map(|p| grab(cx.out, p)) {
        let Some(name) = hit.split([' ', '=']).next().filter(|n| n.starts_with('-')) else {
            continue;
        };
        let found = (cx.part.cmd + 1..cx.part.words.len()).find(|&i| {
            let w = &cx.part.words[i];
            w.plain && w.text.split('=').next() == Some(name)
        });
        let Some(i) = found else {
            continue;
        };
        let mut known = cx.used_with(cx.name());
        let path = format!("{} --", cx.name());
        known.extend(list(&path).unwrap_or("").split_whitespace());
        known.retain(|w| w.starts_with('-'));
        let offers: Vec<&str> = offers
            .iter()
            .copied()
            .filter(|w| w.starts_with('-'))
            .collect();
        let start = cx.part.words[i].start;
        return closest(name, &offers, &known, typo)
            .iter()
            .map(|w| {
                let range = start..start + name.len();
                put_word("flag", cx.edit(vec![(range, w.clone())]), w, &known)
            })
            .collect();
    }
    Vec::new()
}

// ------------------------------------------------------------- simple rules

/// What a [`Row`] changes.
enum Do {
    /// Adds words after the subcommand `Row::sub`, or the command without one.
    Add(&'static str),
    /// Replaces one argument.
    Put(&'static str, &'static str),
    /// Replaces the command.
    Command(&'static str),
    /// Runs something first.
    First(&'static str),
    /// Adds words at the end.
    End(&'static str),
}

/// One line of [`ROWS`]: when one of `apps` printed one of `said`, do `change`.
struct Row {
    rule: &'static str,
    /// Programs, separated by `|` ("" = any).
    apps: &'static str,
    /// First argument ("" = any).
    sub: &'static str,
    /// Texts of which the output must contain one.
    said: &'static [&'static str],
    change: Do,
    /// Always show a warning.
    risky: bool,
}

/// Builds a [`Row`] without a warning.
const fn row(
    rule: &'static str,
    apps: &'static str,
    sub: &'static str,
    said: &'static [&'static str],
    change: Do,
) -> Row {
    Row {
        rule,
        apps,
        sub,
        said,
        change,
        risky: false,
    }
}

/// The same row with a warning.
const fn warn(row: Row) -> Row {
    Row { risky: true, ..row }
}

/// Messages that have one fixed remedy. All matching rows are offered, in this
/// order.
const ROWS: &[Row] = &[
    row(
        "recursive",
        "cp",
        "",
        &["omitting directory", "ausgelassen"],
        Do::Add("-r"),
    ),
    row(
        "recursive",
        "scp",
        "",
        &["not a regular file"],
        Do::Add("-r"),
    ),
    row(
        "recursive",
        "grep|egrep|fgrep|zgrep",
        "",
        &["s a directory", "st ein Verzeichnis"],
        Do::Add("-r"),
    ),
    row(
        "recursive",
        "prove",
        "",
        &["Result: NOTESTS"],
        Do::Add("-r"),
    ),
    row(
        "option",
        "ln",
        "",
        &[
            "hard link not allowed for directory",
            "für Verzeichnisse ist nicht erlaubt",
        ],
        Do::Add("-s"),
    ),
    row(
        "mkdir",
        "mkdir",
        "",
        &[
            "No such file or directory",
            "Datei oder Verzeichnis nicht gefunden",
        ],
        Do::Add("-p"),
    ),
    row("literal", "ag", "", &["run ag with -Q"], Do::Add("-Q")),
    row("literal", "rg", "", &["regex parse error"], Do::Add("-F")),
    row(
        "literal",
        "grep",
        "",
        &[
            "Unmatched ",
            "Kein Gegenstück für",
            "Invalid regular expression",
        ],
        Do::Add("-F"),
    ),
    row(
        "option",
        "pip|pip3",
        "install",
        &["ermission denied", "Keine Berechtigung"],
        Do::Add("--user"),
    ),
    row(
        "option",
        "php",
        "",
        &["Could not open input file"],
        Do::Put("-s", "-S"),
    ),
    row(
        "option",
        "ls|Get-ChildItem",
        "",
        &["arameter name 'la'", "arameternamen 'la'"],
        Do::Put("-la", "-Force"),
    ),
    warn(row(
        "option",
        "rm|Remove-Item",
        "",
        &["arameter name 'rf'", "arameternamen 'rf'"],
        Do::Put("-rf", "-Recurse -Force"),
    )),
    row(
        "update_index",
        "apt|apt-get",
        "install",
        &["Unable to locate package", "kann nicht gefunden werden"],
        Do::First("sudo apt update"),
    ),
    row(
        "dpkg_configure",
        "apt|apt-get|dpkg",
        "",
        &["dpkg --configure -a"],
        Do::First("sudo dpkg --configure -a"),
    ),
    row(
        "login",
        "docker",
        "",
        &["may require 'docker login'"],
        Do::First("docker login"),
    ),
    row(
        "login",
        "tsuru",
        "",
        &["session has expired"],
        Do::First("tsuru login"),
    ),
    row(
        "init",
        "terraform",
        "",
        &[
            "nitialization required",
            "odule not installed",
            "odule is not yet installed",
            "terraform init",
        ],
        Do::First("terraform init"),
    ),
    row(
        "init",
        "tofu",
        "",
        &["nitialization required", "odule not installed", "tofu init"],
        Do::First("tofu init"),
    ),
    row(
        "init",
        "vagrant",
        "",
        &["un 'vagrant up'"],
        Do::First("vagrant up"),
    ),
    warn(row(
        "init",
        "",
        "",
        &["Migrations are pending. To resolve this issue, run"],
        Do::First("bin/rails db:migrate"),
    )),
    row(
        "task",
        "mvn|mvnw",
        "",
        &["No goals have been specified"],
        Do::End("clean package"),
    ),
    row(
        "task",
        "mvn|mvnw",
        "",
        &["No goals have been specified"],
        Do::End("clean install"),
    ),
    row(
        "subcommand",
        "brew",
        "update",
        &["Use 'brew upgrade"],
        Do::Put("update", "upgrade"),
    ),
    row(
        "option",
        "brew",
        "link",
        &["brew link --overwrite --dry-run"],
        Do::Add("--overwrite --dry-run"),
    ),
    row(
        "subcommand",
        "composer",
        "install",
        &["composer require"],
        Do::Put("install", "require"),
    ),
    row(
        "subcommand",
        "yarn",
        "install",
        &["has been replaced with 'add'"],
        Do::Put("install", "add"),
    ),
    row(
        "name",
        "workon",
        "",
        &["mkvirtualenv"],
        Do::Command("mkvirtualenv"),
    ),
    // git
    warn(row(
        "git_option",
        "git",
        "add",
        &["Use -f if you really want", "Verwenden Sie -f, wenn"],
        Do::Add("-f"),
    )),
    row(
        "git_option",
        "git",
        "commit",
        &[
            "no changes added to commit",
            "keine Änderungen zum Commit vorgemerkt",
        ],
        Do::Add("-a"),
    ),
    warn(row(
        "git_option",
        "git",
        "merge",
        &[
            "refusing to merge unrelated",
            "nicht zusammenhängenden Historien",
        ],
        Do::Add("--allow-unrelated-histories"),
    )),
    warn(row(
        "git_option",
        "git",
        "pull",
        &[
            "refusing to merge unrelated",
            "nicht zusammenhängenden Historien",
        ],
        Do::Add("--allow-unrelated-histories"),
    )),
    row(
        "git_option",
        "git",
        "rm",
        &[
            "use --cached to keep the file",
            "benutzen Sie --cached, um die Datei",
        ],
        Do::Add("--cached"),
    ),
    warn(row(
        "recursive",
        "git",
        "rm",
        &["recursively without -r", "ohne -r rekursiv entfernt"],
        Do::Add("-r"),
    )),
    row("git_option", "git", "pull", DIVERGENT, Do::Add("--rebase")),
    row(
        "git_option",
        "git",
        "pull",
        DIVERGENT,
        Do::Add("--no-rebase"),
    ),
    row(
        "git_remote_add",
        "git",
        "remote",
        &["No such remote", "Remote-Repository '"],
        Do::Put("set-url", "add"),
    ),
    row(
        "git_rebase",
        "git",
        "rebase",
        &[
            "No changes - did you forget",
            "Keine Änderungen - haben Sie vergessen",
        ],
        Do::Put("--continue", "--skip"),
    ),
];

/// `git pull` on branches that went apart, without a configured strategy. Both
/// strategies are offered, because only the user knows which one the project uses.
const DIVERGENT: &[&str] = &[
    "Need to specify how to reconcile",
    "wie mit abweichenden Branches",
];

/// Applies [`ROWS`], and turns a rejected `-h` into `--help`.
fn rows(cx: &Cx) -> Found {
    let part = cx.part;
    let sub = part.sub();
    let mut found = Vec::new();
    for row in ROWS {
        if !one_of(row.apps, cx.name())
            || !(row.sub.is_empty() || row.sub == part.sub_text())
            || !cx.said(row.said)
        {
            continue;
        }
        let at = if row.sub.is_empty() {
            part.cmd
        } else {
            sub.unwrap_or(part.cmd)
        };
        let line = match row.change {
            // grep refuses `-F` together with another pattern type.
            Do::Add("-F") if part.arg("-E").or(part.arg("-P")).is_some() => None,
            // The option is there already, so it did not help.
            Do::Add(text) if part.arg(text).is_some() => None,
            Do::Add(text) => Some(cx.after(at, text)),
            Do::Put(from, to) => part.arg(from).map(|i| cx.put(i, to)),
            Do::Command(name) => Some(cx.put(part.cmd, name)),
            Do::First(command) => cx.before(command),
            Do::End(text) => Some(cx.after(part.words.len() - 1, text)),
        };
        found.extend(line.map(|command| Fix {
            risky: row.risky,
            ..fix(row.rule, command)
        }));
    }
    let last = part.words.len() - 1;
    if found.is_empty() && last > part.cmd && cx.text(last) == "-h" && cx.out.contains("--help") {
        found.push(fix("help", cx.put(last, "--help")));
    }
    found
}

// ------------------------------------------------------------------- others

/// Whether two lines have the same commands, operators and redirections. A
/// rewrite of quotes or of the whole line must not turn text into operators or
/// the other way round.
fn same_structure(cx: &Cx, line: &str) -> bool {
    parse(line, cx.windows).is_some_and(|parts| {
        parts.len() == cx.parts.len()
            && parts.iter().zip(cx.parts).all(|(a, b)| {
                (a.piped, a.after_or, a.redirects) == (b.piped, b.after_or, b.redirects)
            })
    })
}

/// Characters a web page or word processor put into a copied command: long
/// dashes, curly quotes and no-break spaces. Inside quotes they are text and
/// stay, otherwise a curly quote could end an ASCII one early.
fn typographic(cx: &Cx) -> Found {
    let mut fixed = String::with_capacity(cx.line.len());
    let mut rest = cx.line.char_indices();
    let mut start = true;
    // The quote that is open in the new line.
    let mut quote: Option<char> = None;
    // It was a curly one, so a curly one ends it.
    let mut curly = false;
    while let Some((at, c)) = rest.next() {
        // A pair of curly quotes becomes a pair of ASCII quotes.
        let plain = match c {
            '\u{201C}'..='\u{201E}' => '"',
            '\u{2018}'..='\u{201A}' => '\'',
            c => c,
        };
        if let Some(open) = quote {
            // An apostrophe in a double-quoted text can be a straight one.
            let shown = if plain == '"' { c } else { plain };
            let ends = if curly { plain == open } else { c == open };
            if ends {
                quote = None;
                fixed.push(open);
            } else {
                fixed.push(if curly { shown } else { c });
            }
            start = false;
            continue;
        }
        match c {
            // An escaped character means itself.
            '\\' if !cx.windows => {
                fixed.push(c);
                fixed.extend(rest.next().map(|(_, c)| c));
            }
            '\u{A0}' | '\u{202F}' => fixed.push(' '),
            _ if matches!(plain, '"' | '\'') => {
                quote = Some(plain);
                curly = c != plain;
                fixed.push(plain);
            }
            // A dash at the start of a word was `-` or `--`. One letter group
            // such as `–la` had one dash, a longer word two.
            '\u{2013}' | '\u{2014}' if start => {
                let word = cx.line[at + c.len_utf8()..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("");
                let long = c == '\u{2014}' || word.chars().count() > 3;
                fixed.push_str(if long { "--" } else { "-" });
            }
            _ => fixed.push(c),
        }
        start = c.is_whitespace();
    }
    if fixed == cx.line || cx.out.trim().is_empty() || !same_structure(cx, &fixed) {
        return Vec::new();
    }
    vec![fix("typographic", fixed)]
}

/// A command typed twice: `git git status`, `git clone git clone <url>`.
fn duplicate(cx: &Cx) -> Found {
    let part = cx.part;
    let words = &part.words;
    let c = part.cmd;
    let pair =
        words.len() > c + 4 && cx.text(c) == cx.text(c + 2) && cx.text(c + 1) == cx.text(c + 3);
    if pair && cx.name() == "git" {
        let range = words[c].start..words[c + 2].start;
        return vec![fix("duplicate", cx.edit(vec![(range, String::new())]))];
    }
    let twice = words.len() > c + 1 && cx.text(c) == cx.text(c + 1) && has(COMMANDS, cx.name());
    if twice && cx.said(&[&format!("'{}'", cx.text(c)), &format!(" {}:", cx.text(c))]) {
        return vec![fix(
            "duplicate",
            cx.edit(vec![(cx.without(c + 1), String::new())]),
        )];
    }
    Vec::new()
}

/// Whether a word is a repository address.
fn looks_like_url(word: &str) -> bool {
    word.contains("://") || word.starts_with("git@")
}

/// Rules for git that need more than one word or message. Where git prints the
/// command to run, remote and branch are taken from there, but only if they are
/// plain words. Suggestions that would overwrite or drop work on the remote
/// side (`--force`, `branch -D`, `--no-verify`) are left out on purpose.
fn git(cx: &Cx) -> Found {
    let Some(sub) = cx.part.sub().filter(|_| cx.name() == "git") else {
        return Vec::new();
    };
    // `Some` decides, even when it is empty: the message was understood, but
    // there is nothing good to offer.
    let decided = match cx.text(sub) {
        "push" => git_push(cx, sub),
        "pull" => git_pull(cx, sub),
        "commit" => git_commit(cx),
        "checkout" | "switch" => git_checkout(cx, sub),
        "rebase" => git_rebase(cx, sub),
        _ => None,
    };
    decided.unwrap_or_else(|| git_any(cx, sub))
}

/// A single correction as a decided answer, see [`git`].
fn one(fix: Fix) -> Option<Found> {
    Some(vec![fix])
}

/// `git push`: without an upstream, with a differently named one, or behind the
/// remote.
fn git_push(cx: &Cx, sub: usize) -> Option<Found> {
    let part = cx.part;
    let operands = part.operands(sub);
    let advice = grab(cx.out, "git push --set-upstream {}");
    if let Some((remote, branch)) = advice.first().and_then(|a| a.split_once(' '))
        && is_remote(remote)
        && is_branch(branch)
        // What the user typed stays: the advice may only add to it.
        && operands.iter().zip([remote, branch]).all(|(&i, w)| cx.text(i) == w)
        && operands.len() <= 2
    {
        // Replace remote and branch, keep the other options.
        let mut edits: Vec<_> = operands
            .iter()
            .copied()
            .chain(part.arg("-u"))
            .chain(part.arg("--set-upstream"))
            .map(|i| (cx.without(i), String::new()))
            .collect();
        let end = part.words[sub].end;
        edits.push((end..end, format!(" --set-upstream {remote} {branch}")));
        // Where the code goes is what the output says, so show that.
        return one(risky("git_upstream", cx.edit(edits)));
    }
    if let Some(remote) = grab(cx.out, "git push {} HEAD:").first()
        && is_remote(remote)
        && operands.is_empty()
    {
        return one(risky(
            "git_push_name",
            cx.after(sub, &format!("{remote} HEAD")),
        ));
    }
    let behind = [
        "Updates were rejected because the tip of your",
        "Updates were rejected because the remote contains",
        "Updates were rejected because a pushed branch",
        "weil die Spitze",
        "weil das Remote-Repository Commits",
    ];
    // The same arguments must also make sense for `git pull`; a refspec
    // such as `a:b` does not.
    let simple = operands
        .iter()
        .all(|&i| clean(cx.text(i)) && !cx.text(i).contains([':', '+']));
    if cx.said(&behind) && simple {
        let mut pull = "git pull".to_string();
        for &i in &operands {
            pull.push(' ');
            pull.push_str(cx.text(i));
        }
        return Some(run_first(cx, &pull, |c| fix("git_pull_first", c)));
    }
    None
}

/// `git pull`: without an upstream, with an address instead of a remote outside
/// of a repository, or with uncommitted changes.
fn git_pull(cx: &Cx, sub: usize) -> Option<Found> {
    let part = cx.part;
    let operands = part.operands(sub);
    let advice = [
        "--set-upstream-to={}/<branch>",
        "--set-upstream-to={}/<Branch>",
    ]
    .iter()
    .find_map(|p| grab(cx.out, p).first().copied());
    let branch = ["/<branch> {}", "/<Branch> {}"]
        .iter()
        .find_map(|p| grab(cx.out, p).first().copied());
    if let (Some(remote), Some(branch)) = (advice, branch)
        && is_remote(remote)
        && is_branch(branch)
    {
        let track = format!("git branch --set-upstream-to={remote}/{branch} {branch}");
        return Some(run_first(cx, &track, |c| risky("git_upstream", c)));
    }
    if cx.said(&["ot a git repository", "Kein Git-Repository"])
        && operands
            .first()
            .is_some_and(|&i| looks_like_url(cx.text(i)))
    {
        return one(fix("git_clone", cx.put(sub, "clone")));
    }
    if cx.said(&["ou have unstaged changes", "contains uncommitted changes"])
        || (cx.said(STASH) && operands.is_empty())
    {
        // The line gets a command on both sides, so it must stand alone.
        if part.redirects > 0 || cx.before("").is_none() {
            return Some(Vec::new());
        }
        let (start, end) = (part.words[0].start, part.words[part.words.len() - 1].end);
        let edits = vec![
            (start..start, "git stash && ".to_string()),
            (end..end, " && git stash pop".to_string()),
        ];
        return one(fix("git_stash", cx.edit(edits)));
    }
    None
}

/// `git commit -m fix the bug`: the message lost its quotes.
fn git_commit(cx: &Cx) -> Option<Found> {
    let part = cx.part;
    let m = ["-m", "-am"].iter().find_map(|f| part.arg(f))?;
    let words = &part.words[m + 1..];
    let lost = grab(cx.out, "pathspec '{}' did not match")
        .into_iter()
        .chain(grab(cx.out, "Pfadspezifikation '{}' stimmt"))
        // git complained about a later word of the message.
        .any(|p| words.iter().skip(1).any(|w| w.text == p));
    let bare = words.iter().all(|w| w.plain && !w.text.starts_with('-'));
    // A redirection in between would end up inside the quotes.
    if lost && bare && part.redirects == 0 {
        let (from, to) = (words[0].start, words[words.len() - 1].end);
        let edits = vec![(from..from, "\"".to_string()), (to..to, "\"".to_string())];
        return one(fix("git_message", cx.edit(edits)));
    }
    None
}

/// `git checkout` and `git switch`: the branch to create exists already, or the
/// one to switch to does not.
fn git_checkout(cx: &Cx, sub: usize) -> Option<Found> {
    let part = cx.part;
    let operands = part.operands(sub);
    let new = if cx.text(sub) == "checkout" {
        "-b"
    } else {
        "-c"
    };
    if cx.said(&["already exists", "existiert bereits"])
        && let Some(i) = part.arg(new)
    {
        return one(fix(
            "git_branch_exists",
            cx.edit(vec![(cx.without(i), String::new())]),
        ));
    }
    let missing = cx.said(&[
        "did not match any file",
        "nvalid reference",
        "stimmt mit keinen",
        "Ungültige Referenz",
    ]);
    if missing && operands.len() == 1 && part.words.len() == sub + 2 {
        let mut found = unknown(cx);
        let branch = cx.text(operands[0]);
        // A dot smells like a file name.
        if clean(branch) && !branch.contains('.') && !matches!(branch, "main" | "master") {
            found.push(fix("git_branch_new", cx.after(sub, new)));
        }
        return Some(found);
    }
    None
}

/// `git rebase` while one is under way.
fn git_rebase(cx: &Cx, sub: usize) -> Option<Found> {
    let part = cx.part;
    let running = cx.said(&[
        "already a rebase-",
        "das Verzeichnis rebase-",
        "'rebase-merge' bereits",
    ]);
    if !running {
        return None;
    }
    let range = part.words[sub].end..part.words[part.words.len() - 1].end;
    let put = |f: &str| cx.edit(vec![(range.clone(), format!(" {f}"))]);
    Some(vec![
        fix("git_rebase", put("--continue")),
        risky("git_rebase", put("--abort")),
    ])
}

/// Messages that any git command can print.
fn git_any(cx: &Cx, sub: usize) -> Found {
    let part = cx.part;
    if cx.said(STASH) {
        return run_first(cx, "git stash", |c| fix("git_stash", c));
    }
    if let Some(path) = grab(cx.out, "safe.directory {}").first() {
        let path = path.trim_matches('\'');
        if path.starts_with('/') && same_shape("/", path) {
            let allow = format!("git config --global --add safe.directory {path}");
            return run_first(cx, &allow, |c| risky("git_safe_directory", c));
        }
    }
    // `git log README.md -p`
    let late = [
        "option '{}' must come before non-option",
        "bad flag '{}' used after filename",
        "Option '{}' muss vor den Argumenten",
    ];
    if let Some(i) = late
        .iter()
        .flat_map(|p| grab(cx.out, p))
        .find_map(|f| part.arg(f))
        && i > sub + 1
    {
        let end = part.words[sub].end;
        let edits = vec![
            (cx.without(i), String::new()),
            (end..end, format!(" {}", cx.raw(i))),
        ];
        return vec![fix("argument_order", cx.edit(edits))];
    }
    Vec::new()
}

/// Please commit or stash, as git says it.
const STASH: &[&str] = &[
    "commit your changes or stash them",
    "committen oder stashen Sie",
];

/// Arguments in the wrong order, for the few programs where the right order is
/// clear from the message. Also `pacman -syu` and `man 2 crontab`, which fail in a
/// similar way.
fn argument_order(cx: &Cx) -> Found {
    let part = cx.part;
    let operands = part.operands(part.cmd);
    match cx.name() {
        // `service restart nginx`
        "service" if operands.len() == 2 => {
            const VERBS: &str = "start stop restart reload status force-reload";
            let (a, b) = (operands[0], operands[1]);
            if has(VERBS, cx.text(a))
                && !has(VERBS, cx.text(b))
                && cx.said(&["unrecognized service", ".service not found", "not be found"])
            {
                return vec![fix("argument_order", cx.swap(a, b))];
            }
        }
        // `grep file.txt pattern`
        "grep" | "egrep" if operands.len() == 2 => {
            let (a, b) = (operands[0], operands[1]);
            let file = |w: &str| w.contains(['.', '/']);
            if file(cx.text(a))
                && !file(cx.text(b))
                && cx
                    .out
                    .contains(&format!("grep: {}: No such file", cx.text(b)))
            {
                return vec![fix("argument_order", cx.swap(a, b))];
            }
        }
        // `pacman -syu`
        "pacman" | "yay" | "paru" => {
            let i = part.cmd + 1;
            if i < part.words.len()
                && cx.text(i).starts_with('-')
                && cx.text(i)[1..].starts_with(['s', 'q', 'u'])
                && cx.said(&["nvalid option", "no operation specified"])
            {
                let flag = cx.text(i);
                // `-u` alone belongs to `-S`, the others are operations.
                let upper = match &flag[1..2] {
                    "u" => format!("-S{}", &flag[1..]),
                    c => format!("-{}{}", c.to_uppercase(), &flag[2..]),
                };
                return vec![fix("option", cx.put(i, &upper))];
            }
        }
        "man" => return manual(cx, &operands),
        _ => {}
    }
    Vec::new()
}

/// `man` without an entry: looks in all sections (`man 2 crontab`), or asks the
/// program itself with `--help`.
fn manual(cx: &Cx, operands: &[usize]) -> Found {
    let part = cx.part;
    let name = ["No manual entry for {}", "Kein Handbucheintrag für {}"]
        .iter()
        .flat_map(|p| grab(cx.out, p))
        .next();
    let Some(name) = name.and_then(|n| n.split_whitespace().next()) else {
        return Vec::new();
    };
    match *operands {
        [section, _] if cx.text(section).len() == 1 && is_number(cx.text(section)) => {
            let edits = vec![(cx.without(section), String::new())];
            vec![fix("option", cx.edit(edits))]
        }
        [page] if cx.text(page) == name && has(COMMANDS, name) => {
            let range = part.words[part.cmd].start..part.words[page].end;
            let help = format!("{name} --help");
            vec![fix("help", cx.edit(vec![(range, help)]))]
        }
        _ => Vec::new(),
    }
}

/// Whether `word` has only digits.
fn is_number(word: &str) -> bool {
    word.bytes().all(|c| c.is_ascii_digit())
}

/// `ping https://example.com/`: these want a host name.
fn host_only(cx: &Cx) -> Found {
    const APPS: &str = "ping|ping6|whois|dig|nslookup|host|traceroute|tracepath|mtr|nmap|ssh";
    if !one_of(APPS, cx.name()) {
        return Vec::new();
    }
    let Some(i) = cx.part.sub() else {
        return Vec::new();
    };
    let Some((_, rest)) = cx.text(i).split_once("://") else {
        return Vec::new();
    };
    let host = rest.split(['/', ':', '?']).next().unwrap_or("");
    if clean(host) {
        vec![fix("host_only", cx.put(i, host))]
    } else {
        Vec::new()
    }
}

/// A file ending too much or too little, or the wrong unpack option.
fn file_type(cx: &Cx) -> Found {
    let part = cx.part;
    let last = part.words.len() - 1;
    if last == part.cmd {
        return Vec::new();
    }
    let word = cx.text(last);
    let plain = part.words[last].plain;
    let bare = plain && !word.starts_with('-') && !word.contains(['.', '\\']);
    let put = |line: String| vec![fix("file_type", line)];
    match cx.name() {
        "python" | "python3" | "py"
            if bare && last == part.cmd + 1 && cx.said(&["can't open file"]) =>
        {
            return put(cx.put(last, &format!("{word}.py")));
        }
        "go" if bare && part.sub_text() == "run" && cx.said(&["is not in std"]) => {
            return put(cx.put(last, &format!("{word}.go")));
        }
        "javac"
            if bare && cx.said(&["are only accepted if annotation", "nur akzeptiert, wenn"]) =>
        {
            return put(cx.put(last, &format!("{word}.java")));
        }
        "java" if plain && cx.said(&["find or load main class", "Hauptklasse"]) => {
            let class = word.strip_suffix(".java").or(word.strip_suffix(".class"));
            if let Some(class) = class.filter(|c| !c.is_empty()) {
                return put(cx.put(last, class));
            }
        }
        "tar"
            if cx.said(&[
                "not in gzip format",
                "not a bzip2 file",
                "File format not recognized",
            ]) =>
        {
            return unpack(cx);
        }
        "sed" if cx.said(&["unterminated 's' command"]) => return close_sed(cx),
        _ => {}
    }
    Vec::new()
}

/// `tar xzf a.tar.xz`: without `z` tar finds out by itself.
fn unpack(cx: &Cx) -> Found {
    /// Endings of archives. tar says the same about a file that is none at all,
    /// so the name has to tell.
    const ARCHIVES: &[&str] = &[
        ".tar.xz", ".txz", ".tar.bz2", ".tbz", ".tbz2", ".tar.zst", ".tar.gz", ".tgz", ".tar",
    ];
    let part = cx.part;
    let i = part.cmd + 1;
    let flags = cx.text(i);
    let fixed: String = flags.chars().filter(|c| !"zjJ".contains(*c)).collect();
    let short = !flags.starts_with("--") && flags.len() <= 8;
    let archive = part
        .words
        .iter()
        .any(|w| ARCHIVES.iter().any(|e| w.text.ends_with(e)));
    if short && archive && fixed != flags && fixed.contains('x') {
        return vec![fix("file_type", cx.put(i, &fixed))];
    }
    Vec::new()
}

/// `sed s/a/b`: adds the last delimiter.
fn close_sed(cx: &Cx) -> Found {
    for (i, w) in cx.part.words.iter().enumerate().skip(cx.part.cmd + 1) {
        let mut chars = w.text.chars();
        let (Some('s'), Some(d)) = (chars.next(), chars.next()) else {
            continue;
        };
        let open = !d.is_alphanumeric() && w.text.matches(d).count() == 2;
        if open && !w.text.contains('\\') && "/|#,:@".contains(d) {
            let quoted = cx.raw(i).ends_with(['\'', '"']);
            // An unquoted `|` or `#` would mean something else.
            if !quoted && !matches!(d, '/' | ',' | ':' | '@') {
                continue;
            }
            let at = w.end - usize::from(quoted);
            return vec![fix("file_type", cx.edit(vec![(at..at, d.to_string())]))];
        }
    }
    Vec::new()
}

/// A server with only the old `docker-compose`.
fn compose(cx: &Cx) -> Found {
    let part = cx.part;
    let Some(i) = part.sub().filter(|&i| i == part.cmd + 1) else {
        return Vec::new();
    };
    let old = cx.said(&[
        "'compose' is not a docker command",
        "unknown command: docker compose",
        "unknown shorthand flag: '",
    ]);
    if cx.name() != "docker"
        || cx.text(i) != "compose"
        || !old
        || cx.out.contains("docker compose ")
    {
        return Vec::new();
    }
    let range = part.words[part.cmd].start..part.words[i].end;
    vec![fix(
        "compose",
        cx.edit(vec![(range, "docker-compose".to_string())]),
    )]
}

/// "No such file" in the wording of shells and common tools.
const NO_FILE: &[&str] = &[
    "{}: No such file or directory",
    "{}: Datei oder Verzeichnis nicht gefunden",
    "{}: Not a directory",
    "can't cd to {}",
    "no such file or directory: {}",
    "datei oder Verzeichnis nicht gefunden: {}",
    "can't cd to {}:",
    "The directory '{}' does not exist",
    "Das Verzeichnis '{}' existiert nicht",
    "cannot create {}: Directory nonexistent",
    "ath '{}' because it does not exist",
    "Pfad '{}' wurde nicht gefunden",
    "Pfad '{}' kann nicht",
];

/// Paths the output calls missing (without what stands before them).
fn missing_paths<'o>(cx: &Cx<'o>) -> Vec<&'o str> {
    NO_FILE
        .iter()
        .flat_map(|p| grab(cx.out, p))
        .map(|hit| {
            // "cp: cannot stat 'x'", "bash: line 1: cd: x", German endings.
            let mut quoted = hit.rsplit('\'');
            match (quoted.next(), quoted.next()) {
                (Some(_), Some(name)) if hit.matches('\'').count() >= 2 => name,
                _ => hit.rsplit(": ").next().unwrap_or(hit),
            }
        })
        .collect()
}

/// Problems with folders: creates the one a file should go into, lists a folder
/// instead of printing it, removes a folder with `-r`.
fn directories(cx: &Cx) -> Found {
    let part = cx.part;
    let target = missing_target(cx).filter(|w| w.plain && w.text.contains('/'));
    if let Some(w) = target {
        return folder_for(cx, w);
    }
    let operands = part.operands(part.cmd);
    let no_options = operands.len() == part.words.len() - part.cmd - 1;
    let all_dirs = !operands.is_empty() && no_options && operands.iter().all(|&i| is_folder(cx, i));
    if !all_dirs {
        return Vec::new();
    }
    if cx.name() == "cat" {
        return vec![fix("directory", cx.put(part.cmd, "ls"))];
    }
    // Only folders named in full, never near the top of the file system.
    let harmless = operands.iter().all(|&i| {
        let w = &part.words[i];
        let path = w.text.trim_matches('/');
        w.plain
            && !path.is_empty()
            && !path.starts_with(['.', '~'])
            && !path.contains("..")
            && (!w.text.starts_with('/') || path.matches('/').count() >= 2)
    });
    if cx.name() == "rm" && harmless {
        return vec![risky("recursive", cx.after(part.cmd, "-r"))];
    }
    Vec::new()
}

/// The file or folder the command wanted to write to, if the output calls it
/// missing: the target of `>`, a file for `touch` or `tee`, or the last argument
/// of `cp` and `mv`.
fn missing_target<'c>(cx: &'c Cx) -> Option<&'c Word> {
    let part = cx.part;
    let missing = missing_paths(cx);
    let is_missing = |w: &&Word| missing.contains(&w.text.as_str());
    let redirect = part.redirect.as_ref().map(|(_, w, _)| w);
    redirect.filter(is_missing).or_else(|| match cx.name() {
        "touch" | "tee" => part.words[part.cmd + 1..].iter().find(is_missing),
        "cp" | "mv" if part.operands(part.cmd).len() >= 2 => part
            .operands(part.cmd)
            .last()
            .map(|&i| &part.words[i])
            .filter(is_missing)
            // Any other message is about a source with the same name.
            .filter(|_| {
                cx.said(&[
                    "cannot create",
                    "cannot move",
                    "angelegt werden",
                    "Verschieben von",
                    "can't create",
                    "can't rename",
                ])
            }),
        _ => None,
    })
}

/// Corrects the path `w` the command could not write to, or creates its folder.
fn folder_for(cx: &Cx, w: &Word) -> Found {
    // A wrong folder name is more likely than a missing one.
    if let Some(right) = known_path(cx, &w.text) {
        return vec![fix("path", cx.edit(vec![(w.start..w.end, right)]))];
    }
    // With a slash at the end the path itself is the folder.
    let dir = w.text.trim_end_matches('/');
    let dir = if dir == w.text {
        &w.text[..w.text.rfind('/').unwrap_or(0)]
    } else {
        dir
    };
    if dir.is_empty() || dir.starts_with('-') {
        return Vec::new();
    }
    run_first(cx, &format!("mkdir -p {dir}"), |c| fix("mkdir", c))
}

/// Whether the output says that word `i` is a folder.
fn is_folder(cx: &Cx, i: usize) -> bool {
    let t = cx.text(i);
    ["Is a directory", "Ist ein Verzeichnis"]
        .iter()
        .any(|s| cx.out.contains(&format!("{t}: {s}")) || cx.out.contains(&format!("{t}': {s}")))
        || cx.out.contains(&format!(
            "Entfernen von '{t}' ist nicht möglich: Ist ein Verz"
        ))
}

/// The path that `typed` most likely means, judged by paths of earlier commands
/// and the usual system folders. Each folder name may hold a small typo; what
/// comes after the known part stays as typed. `None` if nothing is close, or if
/// the known part is right already.
fn known_path(cx: &Cx, typed: &str) -> Option<String> {
    let absolute = typed.starts_with(['/', '~']);
    let used: Vec<&str> = cx
        .history
        .iter()
        .flat_map(|c| c.split_whitespace().skip(1))
        .filter(|w| w.starts_with(['/', '~']) && clean(w.trim_start_matches('~')))
        .map(|w| w.trim_end_matches('/'))
        .filter(|w| w.len() > 1)
        .collect();
    if !absolute {
        // `cd etc/nginx`: the slash in front is missing.
        let rooted = format!("/{typed}");
        let first = typed.split('/').next().unwrap_or("");
        if typed.contains('/') && has(PATHS, &format!("/{first}")) {
            return Some(rooted);
        }
        // `cd nginx`, after `ls /etc/nginx`.
        if typed.len() > 2 && !typed.starts_with('.') {
            return used
                .iter()
                .find(|p| p.ends_with(&rooted))
                .map(|p| p.to_string());
        }
        return None;
    }
    let names: Vec<&str> = typed.split('/').collect();
    // Best match so far: total typo score, number of names left unchecked, path.
    let mut top: Option<(usize, usize, String)> = None;
    for path in used.into_iter().chain(PATHS.split_whitespace()) {
        let known: Vec<&str> = path.split('/').collect();
        if known.len() > names.len() {
            continue;
        }
        let mut score = 0;
        let close = known
            .iter()
            .zip(&names)
            .all(|(k, n)| k == n || typo(n, k).map(|s| score += s).is_some());
        if !close || score == 0 {
            continue;
        }
        let depth = names.len() - known.len();
        if top.as_ref().is_none_or(|t| (score, depth) < (t.0, t.1)) {
            let mut fixed = path.to_string();
            for rest in &names[known.len()..] {
                fixed.push('/');
                fixed.push_str(rest);
            }
            top = Some((score, depth, fixed));
        }
    }
    top.map(|t| t.2)
}

/// Corrects an argument that the output calls a missing file or folder.
fn paths(cx: &Cx) -> Found {
    // Nothing that deletes: the corrected path exists.
    const NEVER: &str = "rm rmdir unlink shred dd truncate del Remove-Item";
    if has(NEVER, cx.name()) {
        return Vec::new();
    }
    for path in missing_paths(cx) {
        let found = (cx.part.cmd + 1..cx.part.words.len()).find(|&i| {
            let text = cx.text(i);
            cx.part.words[i].plain
                && !text.starts_with('-')
                && (text == path || (cx.windows && path.ends_with(&format!("\\{text}"))))
        });
        let Some(i) = found else {
            continue;
        };
        let typed = cx.text(i);
        if let Some(right) = known_path(cx, typed) {
            return vec![fix("path", cx.put(i, &right))];
        }
        // A name used with the same command before.
        let used = cx.used_with(cx.name());
        let found: Found = closest(typed, &[], &used, typo)
            .iter()
            .map(|w| fix("path", cx.put(i, w)))
            .collect();
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// Denied by file permissions.
const DENIED: &[&str] = &["ermission denied", "Keine Berechtigung"];

/// Whether `out` says that access to `path` was denied.
fn denied(out: &str, path: &str) -> bool {
    DENIED.iter().any(|d| {
        // The English text without its first letter, see the module text.
        out.contains(&format!("{path}: P{d}")) || out.contains(&format!("{path}: {d}"))
    })
}

/// `./run.sh` without the execute bit: `chmod +x` first.
fn executable(cx: &Cx) -> Found {
    let w = &cx.part.words[cx.part.cmd];
    let denied = denied(cx.out, &w.text)
        || [
            format!("permission denied: {}", w.text),
            format!("keine Berechtigung: {}", w.text),
            // fish
            format!("'{}' exists but is not an executable file", w.text),
            format!("'{}' existiert, ist aber keine ausführbare Datei", w.text),
        ]
        .iter()
        .any(|t| cx.out.contains(t));
    if !w.text.starts_with("./") || !w.plain || !denied || cx.part.sudo.is_some() {
        return Vec::new();
    }
    let file = cx.raw(cx.part.cmd).trim_start_matches("./");
    if file.starts_with('-') || file.is_empty() {
        return Vec::new();
    }
    run_first(cx, &format!("chmod +x {file}"), |c| fix("executable", c))
}

/// Drops `sudo`, because it is not installed or the program refuses root.
fn unsudo(cx: &Cx) -> Found {
    let part = cx.part;
    // Options of sudo itself (`-u www-data`) mean something: leave those.
    match part.sudo {
        Some(i) if i + 1 == part.cmd => {
            let range = part.words[i].start..part.words[i + 1].start;
            vec![fix("unsudo", cx.edit(vec![(range, String::new())]))]
        }
        _ => Vec::new(),
    }
}

/// Programs that write to whole disks. Never suggested with `sudo`.
const DISK_TOOLS: &str = "dd shred wipefs fdisk parted";

/// Programs that complain about missing rights without their name in front.
const SUDO_TOOLS: &str = "systemctl service apt apt-get aptitude dpkg dnf yum pacman zypper apk snap \
    docker docker-compose podman mount umount reboot shutdown poweroff ufw iptables nft \
    firewall-cmd useradd usermod userdel adduser hostnamectl timedatectl sysctl modprobe \
    certbot nginx fail2ban-client update-alternatives a2ensite a2enmod netplan visudo ip nmcli wg wg-quick tcpdump chsh";

/// `sudo` does not help, or hides the real problem.
const SUDO_NEVER: &str = "cd pushd export source ssh scp sftp rsync ssh-copy-id git npm yarn pnpm npx \
    ln node pip pip3 python python3 make curl wget mysql psql";

/// Ways to ask for root.
const NEEDS_ROOT: &[&str] = &[
    "peration not permitted",
    "Die Operation ist nicht erlaubt",
    "Vorgang nicht zulässig",
    "EACCES",
    "are you root",
    "sind Sie root",
    "must be root",
    "must be run as root",
    "must run as root",
    "to be run as root",
    "need to be root",
    "requires root",
    "root privilege",
    "superuser privilege",
    "be superuser",
    "nly root can",
    "under the root user",
    "unless you are root",
    "nteractive authentication required",
    "uthentication is required",
    "Legitimierung ist notwendig",
    "Access denied",
    "nsufficient privileges",
    "on-root users cannot",
    "ot super-user",
];

/// The opposite: programs that refuse to run as root.
const REFUSES_ROOT: &[&str] = &[
    "perform this operation as root",
    "as root is not allowed",
    "as root is extremely dangerous",
    "Avoid running yay as root",
    "not be run as root",
    "not run as root",
];

/// Runs the command with `sudo` when it failed for lack of rights. Only if the
/// command itself said so or is known to need root, since the same words in the
/// output of an unrelated program prove nothing. Never for recursive deletes
/// and disk tools, where more rights turn a mistake into a disaster.
fn sudo(cx: &Cx) -> Found {
    let part = cx.part;
    if cx.said(REFUSES_ROOT) {
        return unsudo(cx);
    }
    if part.sudo.is_some() || cx.windows {
        return Vec::new();
    }
    // The reason a command failed stands at the end.
    let end = tail(cx.out, 2000);
    if !DENIED.iter().chain(NEEDS_ROOT).any(|t| end.contains(t)) {
        return Vec::new();
    }
    // The shell opens the file, so `sudo` in front would not reach it.
    if let Some((start, w, append)) = &part.redirect
        && denied(end, &w.text)
    {
        if part.redirects > 1 || part.piped || !w.plain {
            return Vec::new();
        }
        let option = if *append { "-a " } else { "" };
        let tee = format!("| sudo tee {option}{} > /dev/null", w.text);
        return vec![risky("sudo", cx.edit(vec![(*start..w.end, tee)]))];
    }
    let name = cx.name();
    let says_name = end.contains(&format!("{name}: ")) || end.contains(&format!("{name} v"));
    if has(SUDO_NEVER, name) || name.starts_with('.') || !(says_name || has(SUDO_TOOLS, name)) {
        return Vec::new();
    }
    let recursive = part
        .words
        .iter()
        .any(|w| w.text.starts_with('-') && w.text.contains(['r', 'R']));
    if (name == "rm" && recursive) || has(DISK_TOOLS, name) || name.starts_with("mkfs") {
        return Vec::new();
    }
    // `FOO=1 cmd`: in front of the assignment, where sudo still passes it on.
    let first = &part.words[0];
    let assigned = first.plain && first.text.contains('=');
    let at = if assigned {
        first.start
    } else {
        part.words[part.cmd].start
    };
    vec![risky("sudo", cx.edit(vec![(at..at, "sudo ".to_string())]))]
}
