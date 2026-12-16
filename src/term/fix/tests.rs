//! Fixtures live in `testdata/fix/`: `real.txt` (captured from the real
//! tools on Windows and in Git Bash), `linux.txt` (captured in Debian, Ubuntu,
//! Alpine and Fedora containers, also with German messages), `thefuck.txt` (outputs from thefuck's tests), `written.txt` (by
//! hand, from message catalogs and documentation). Format of an entry:
//! `### where`, `% earlier command`*, `$ command`, `? exit code`,
//! `=> rule[!] corrected`* (`!` = risky; none = no suggestion), then output.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::parse::parse;
use super::words::{clean, distance, grab, normalize, tail, typo};
use super::*;

const FILES: [(&str, &str); 4] = [
    ("real", include_str!("../../../testdata/fix/real.txt")),
    ("linux", include_str!("../../../testdata/fix/linux.txt")),
    ("thefuck", include_str!("../../../testdata/fix/thefuck.txt")),
    ("written", include_str!("../../../testdata/fix/written.txt")),
];

#[derive(Default)]
struct Case {
    file: &'static str,
    shell: Shell,
    history: Vec<&'static str>,
    command: &'static str,
    exit: Option<i32>,
    expect: Vec<String>,
    output: String,
}

fn cases() -> Vec<Case> {
    let mut all = Vec::new();
    for (file, text) in FILES {
        for entry in text.split("### ").skip(1) {
            let mut lines = entry.lines();
            let place = lines.next().unwrap();
            let mut case = Case {
                file,
                ..Default::default()
            };
            if ["pwsh", "powershell", "cmd"]
                .iter()
                .any(|s| place.starts_with(s))
            {
                case.shell = Shell::Windows;
            }
            let mut output = Vec::new();
            for line in lines {
                match line.split_once(' ') {
                    _ if !output.is_empty() => output.push(line),
                    Some(("%", c)) => case.history.push(c),
                    Some(("$", c)) if case.command.is_empty() => case.command = c,
                    Some(("?", code)) => case.exit = code.parse().ok(),
                    Some(("=>", fix)) => case.expect.push(fix.to_string()),
                    _ => output.push(line),
                }
            }
            case.output = output.join("\n");
            all.push(case);
        }
    }
    all
}

fn shown(fixes: &[Fix]) -> Vec<String> {
    fixes
        .iter()
        .map(|f| format!("{}{} {}", f.rule, if f.risky { "!" } else { "" }, f.command))
        .collect()
}

fn run(command: &str, exit: i32, output: &str, history: &[&str]) -> Vec<Fix> {
    suggest(&Failed {
        command,
        exit: Some(exit),
        output,
        history,
        shell: Shell::Unknown,
    })
}

#[test]
fn fixtures_give_the_expected_corrections() {
    let cases = cases();
    assert!(cases.len() > 250, "{}", cases.len());
    let mut wrong = Vec::new();
    for c in &cases {
        let got = suggest(&Failed {
            command: c.command,
            exit: c.exit,
            output: &c.output,
            history: &c.history,
            shell: c.shell,
        });
        if shown(&got) != c.expect {
            wrong.push((c.file, c.command, shown(&got), &c.expect));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn every_rule_has_a_fixture_and_a_counterexample() {
    let used: HashSet<String> = cases()
        .iter()
        .flat_map(|c| c.expect.clone())
        .map(|e| e.split([' ', '!']).next().unwrap().to_string())
        .collect();
    for rule in RULES {
        assert!(used.contains(*rule), "no fixture for {rule}");
        assert!(
            NOT.iter().any(|n| n.0 == *rule),
            "no counterexample for {rule}"
        );
    }
    for rule in used {
        assert!(RULES.contains(&rule.as_str()), "{rule} is not in RULES");
    }
}

/// Close calls where the rule must keep quiet: rule, command, exit, output.
#[rustfmt::skip]
const NOT: &[(&str, &str, i32, &str)] = &[
    ("prompt", "echo $ git", 1, "bash: $: command not found"),
    ("git_clone", "https://example.com/page.html", 127, "bash: https://example.com/page.html: No such file or directory"),
    ("space", "lsx", 127, "bash: lsx: command not found"),
    ("other_name", "python3 x.py", 127, "bash: python3: command not found"),
    ("script", "deploy.sh now", 1, "deploy.sh: failed"),
    ("case", "Frobnicate", 127, "bash: Frobnicate: command not found"),
    ("typo", "xyzzy", 127, "bash: xyzzy: command not found"),
    ("layout", "привет мир", 127, "bash: привет: command not found"),
    ("install", "htop", 127, "Command 'htop' not found, but can be installed with:\nsudo apt install $(reboot)"),
    ("unsudo", "sudo -u www-data ls", 127, "bash: sudo: command not found"),
    ("sudo", "sudo cat /etc/shadow", 1, "cat: /etc/shadow: Permission denied"),
    ("executable", "./run.sh", 1, "cat: data.txt: Permission denied"),
    ("duplicate", "echo echo", 1, "failed"),
    ("typographic", "echo \u{2013}x", 1, ""),
    ("subcommand", "git status", 128, "fatal: not a git repository"),
    ("npm_run", "npm frobnicate", 1, "Unknown command: \"frobnicate\""),
    ("compose", "docker compose up", 1, "no configuration file provided: not found"),
    ("argument_order", "service nginx restart", 1, "nginx: unrecognized service"),
    ("flag", "ls --frobnicate", 2, "ls: unrecognized option '--frobnicate'"),
    ("task", "make frobnicate", 2, "make: *** No rule to make target 'frobnicate'.  Stop."),
    ("name", "systemctl restart myapp", 5, "Unit myapp.service not found."),
    ("package", "apt install libfrobnicate", 1, "E: Unable to locate package libfrobnicate"),
    ("path", "cat notes.txt", 1, "cat: notes.txt: No such file or directory"),
    ("mkdir", "cp missing.txt /srv/data/x", 1, "cp: cannot stat 'missing.txt': No such file or directory"),
    ("recursive", "rm ../data", 1, "rm: cannot remove '../data': Is a directory"),
    ("directory", "cat -n data", 1, "cat: data: Is a directory"),
    ("literal", "grep 'foo(' -E x", 2, "grep: Unmatched ( or \\("),
    ("option", "ln -s a b", 1, "ln: failed to create symbolic link 'b': File exists"),
    ("help", "ls -h /nope", 2, "ls: cannot access '/nope'\nTry 'ls --help' for more information."),
    ("update_index", "apt remove x", 100, "E: Unable to locate package x"),
    ("dpkg_configure", "apt install x", 100, "E: Sub-process /usr/bin/dpkg returned an error code (1)"),
    ("login", "docker pull x", 1, "Error response from daemon: manifest unknown"),
    ("init", "terraform plan", 1, "Error: Invalid reference"),
    ("git_message", "git commit -m fix", 1, "nothing to commit, working tree clean"),
    ("git_branch_new", "git checkout main.rs", 1, "error: pathspec 'main.rs' did not match any file(s) known to git"),
    ("git_branch_exists", "git branch main", 128, "fatal: a branch named 'main' already exists"),
    ("git_upstream", "git push", 128, "fatal: Could not read from remote repository."),
    ("git_push_name", "git push origin x", 1, "error: failed to push some refs"),
    ("git_pull_first", "git push", 1, "error: failed to push some refs (stale info)"),
    ("git_stash", "git checkout x", 1, "error: The following untracked working tree files would be overwritten by checkout:\n\ta"),
    ("git_rebase", "git rebase main", 1, "error: could not apply 4d63e83... three"),
    ("git_safe_directory", "git status", 128, "git config --global --add safe.directory /srv/$(id)"),
    ("git_remote_add", "git remote remove x", 2, "error: No such remote: 'x'"),
    ("git_option", "git commit -m x", 1, "nothing to commit, working tree clean"),
    ("file_type", "python app.py", 2, "python: can't open file 'app.py': [Errno 2] No such file or directory"),
    ("host_only", "ping example.com", 2, "ping: example.com: Name or service not known"),
];

#[test]
fn rules_keep_quiet_on_close_calls() {
    for (rule, command, exit, output) in NOT {
        let got = run(command, *exit, output, &[]);
        assert!(
            got.iter().all(|f| f.rule != *rule),
            "{rule}: {:?}",
            shown(&got)
        );
    }
}

/// Failures that are no mistake in the command line.
#[test]
#[rustfmt::skip]
fn ordinary_failures_get_nothing() {
    for (command, exit, output) in [
        ("grep foo a.txt", 1, ""),
        ("test -d /srv", 1, ""),
        ("[ -f x ]", 1, ""),
        ("diff a b", 1, "1c1\n< a\n---\n> b"),
        ("cmp a b", 1, "a b differ: byte 1, line 1"),
        ("ping -c1 10.0.0.9", 1, "1 packets transmitted, 0 received, 100% packet loss"),
        ("cargo build", 101, "error[E0425]: cannot find value `x` in this scope\nhelp: a local variable with a similar name exists: `y`"),
        ("systemctl is-active nginx", 3, "inactive"),
        ("ssh web1", 255, "ssh: connect to host web1 port 22: Connection refused"),
        ("make test", 2, "make: *** [Makefile:4: test] Error 1"),
        ("journalctl -u nginx", 1, "Dec 16 cat: /x: Permission denied\nDec 16 sh: gti: not found"),
        ("docker run app", 1, "sh: 1: gti: not found"),
        ("cat build.log", 1, "git: 'stats' is not a git command\ncat: -: Input/output error"),
        ("sleep 100", 143, "Terminated"),
        ("./app", 139, "Segmentation fault"),
        ("gti status", 130, "bash: gti: command not found"),
        ("gti status", -1073741510, "bash: gti: command not found"),
        ("", 1, "bash: gti: command not found"),
    ] {
        let got = run(command, exit, output, &["git status", "cat /etc/hosts"]);
        assert!(got.is_empty(), "{command}: {:?}", shown(&got));
    }
}

/// Everything outside the changed word stays byte for byte.
#[test]
fn the_rest_of_the_line_is_kept() {
    let found = |c: &str, out: &str| run(c, 127, out, &[]).first().map(|f| f.command.clone());
    let out = "bash: gti: command not found";
    for rest in [
        "  log   --format='%h  %s'  | head -3 > \"out file.txt\" 2>&1",
        " commit -m \"it's ; fine & 'ok'\" && echo  done",
        " log ; echo $HOME/*.txt ~ \\; x",
    ] {
        assert_eq!(
            found(&format!("gti{rest}"), out),
            Some(format!("git{rest}")),
            "{rest}"
        );
    }
    assert_eq!(
        found(
            "FOO=1 sudo -u bob gti status",
            "sudo: gti: command not found"
        )
        .as_deref(),
        Some("FOO=1 sudo -u bob git status")
    );
}

#[test]
fn unclear_lines_are_refused() {
    for line in [
        "echo $(gti)",
        "echo `gti`",
        "(gti)",
        "{ gti; }",
        "if gti; then x; fi",
        "for i in a; do gti; done",
        "gti <<EOF",
        "echo \"gti",
        "echo 'gti",
        "gti && && x",
        "gti >",
        "# gti",
        "gti \\",
        "echo \"$(gti)\"",
        "echo ${x:-$(gti)}",
        "diff <(gti) x",
        "f() { gti; }",
        "; gti",
    ] {
        assert!(
            run(line, 127, "bash: gti: command not found", &[]).is_empty(),
            "{line}"
        );
    }
    let parts = parse("a -x 'b c' | sudo -u me d >> f 2>&1; e", false).unwrap();
    let names: Vec<&str> = parts.iter().map(|p| p.name()).collect();
    assert_eq!(names, ["a", "d", "e"]);
    assert!(parts[0].piped && parts[1].piped && !parts[2].piped);
    assert_eq!(parts[0].words[2].text, "b c");
    assert_eq!(parts[1].redirect.as_ref().unwrap().1.text, "f");
}

/// A line is never put in front of something it would change the meaning of.
#[test]
fn chains_only_where_they_fit() {
    let out = "touch: cannot touch 'a/b': No such file or directory";
    let chain = |c: &str| run(c, 1, out, &[]).first().map(|f| f.command.clone());
    assert_eq!(
        chain("x && touch a/b").as_deref(),
        Some("x && mkdir -p a && touch a/b")
    );
    assert_eq!(chain("x || touch a/b"), None);
    assert_eq!(chain("x | touch a/b"), None);
    assert_eq!(chain("touch a/b &"), None);
}

// ------------------------------------------------------------ hostile output

/// What an attacker would like to see in a suggestion.
const EVIL: &[&str] = &[
    "status; rm -rf ~",
    "status;reboot",
    "status|sh",
    "status&reboot",
    "status`id`",
    "status$(id)",
    "stat\u{202E}us",
    "stat\u{200B}us",
    "status\u{1b}[2J",
    "status\rreboot",
    "status\nreboot",
    "status>x",
    "'status'",
    "\"status\"",
    "st\u{430}tus", // Cyrillic a
    "--upload-pack=sh",
    "clean",
    "rm",
    "stat\\us",
    "status{,x}",
    "~root",
    "*",
];

#[test]
#[rustfmt::skip]
fn output_cannot_put_anything_odd_into_a_suggestion() {
    let frames: &[(&str, &str)] = &[
        ("git stats", "git: 'stats' is not a git command.\n\nThe most similar command is\n\t{}"),
        ("git merge featur", "merge: featur - not something we can merge\n\nDid you mean this?\n\t{}"),
        ("git push", "To push use\n\n    git push --set-upstream {} {}\n"),
        ("git push", "does not match\n    git push {} HEAD:main\n"),
        ("git pull", "    git branch --set-upstream-to={}/<branch> {}\n"),
        ("git status", "fatal: dubious\n\tgit config --global --add safe.directory {}"),
        ("git status", "fatal: dubious\n\tgit config --global --add safe.directory /srv/{}"),
        ("stats", "Command 'stats' not found, but can be installed with:\nsudo apt install {}"),
        ("stats", "stats may be found in the following packages:\n  extra/{} 1.0"),
        ("cargo build --stats", "error: unexpected argument '--stats' found\n  tip: a similar argument exists: '{}'"),
        ("npm stats", "Unknown command: \"stats\"\n\nDid you mean this?\n  npm run {}"),
        ("brew install stats", "No available formula with the name \"stats\". Did you mean {}?"),
        ("touch stats/x", "touch: cannot touch '{}': No such file or directory"),
        ("cat stats", "cat: {}: Permission denied"),
        ("man stats", "No manual entry for {}"),
    ];
    for (command, frame) in frames {
        for evil in EVIL {
            for fix in run(command, 1, &frame.replace("{}", evil), &[]) {
                let c = &fix.command;
                assert!(is_safe(c) && c.is_ascii(), "{c:?}");
                let added = c.replace(" && ", " ");
                let odd = [';', '|', '&', '`', '$', '<', '>', '\'', '"', '\\', '*', '{', '~'];
                assert!(!added.contains(odd), "{command}: {c:?}");
                // A word of its own choice only where a name belongs: the
                // package, branch, remote or folder in a flagged suggestion.
                let named = ["install", "git_upstream", "git_push_name", "git_safe_directory"];
                if !named.contains(&fix.rule) {
                    for bad in ["reboot", "upload-pack", "clean", "rm"] {
                        assert!(!c.contains(bad), "{command}: {c:?}");
                    }
                }
            }
        }
    }
}

/// A word from the output that has nothing to do with the typed one, or the
/// typed word turned into one that destroys data.
#[test]
#[rustfmt::skip]
fn output_cannot_steer_to_another_command() {
    for (command, output) in [
        ("git statsu", "git: 'statsu' is not a git command.\nThe most similar command is\n\tclean"),
        ("git brnch", "git: 'brnch' is not a git command.\nDid you mean reset?"),
        ("docker pss", "docker: 'pss' is not a docker command.\nDid you mean prune"),
        ("rn file", "Command 'rn' not found, did you mean:\n  command 'rm' from deb coreutils"),
        ("ddd", "bash: ddd: command not found. Did you mean dd?"),
    ] {
        for fix in run(command, 127, output, &[]) {
            for bad in ["clean", "reset", "prune", "rm ", "dd "] {
                assert!(!fix.command.contains(bad), "{:?}", fix.command);
            }
        }
    }
}

/// Refspecs and addresses in git's advice: `:main` deletes a remote branch,
/// `+main` overwrites it, and an address sends the code somewhere else.
#[test]
fn advice_from_git_is_only_taken_with_plain_names() {
    let push = |command: &str, remote: &str, branch: &str| {
        let out = format!(
            "fatal: The current branch has no upstream branch.\n\n    \
             git push --set-upstream {remote} {branch}\n"
        );
        shown(&run(command, 128, &out, &[]))
    };
    for branch in [
        ":main",
        "+main",
        "main:other",
        "HEAD:main",
        "a..b",
        "a@b",
        "-d",
        "/x",
    ] {
        assert_eq!(push("git push", "origin", branch), [""; 0], "{branch}");
    }
    for remote in [
        "https://evil.example/x.git",
        "git@evil.example:x",
        "evil.example:x",
        "/tmp/x",
        "../x",
        "--mirror",
    ] {
        assert_eq!(push("git push", remote, "main"), [""; 0], "{remote}");
        let out = format!("does not match\n\n    git push {remote} HEAD:main\n");
        assert_eq!(shown(&run("git push", 128, &out, &[])), [""; 0], "{remote}");
        let out = format!("    git branch --set-upstream-to={remote}/<branch> main\n");
        assert_eq!(shown(&run("git pull", 1, &out, &[])), [""; 0], "{remote}");
    }
    // What the user typed is kept, never replaced by the advice.
    assert_eq!(push("git push origin", "evil", "main"), [""; 0]);
    assert_eq!(push("git push origin feature", "origin", "main"), [""; 0]);
    // The destination is the server's word, so the suggestion says so.
    assert_eq!(
        push("git push", "origin", "feature"),
        ["git_upstream! git push --set-upstream origin feature"]
    );
    let out = "does not match\n\n    git push origin HEAD:main\n";
    assert_eq!(
        shown(&run("git push", 128, out, &[])),
        ["git_push_name! git push origin HEAD"]
    );
}

/// Replacing a curly quote inside ASCII quotes would end them early and turn
/// text into commands.
#[test]
fn typographic_signs_inside_quotes_stay() {
    let fixed = |c: &str| shown(&run(c, 1, "error", &[]));
    for line in [
        "echo \"a \u{201D}; reboot; \u{201C} b\"",
        "echo 'a \u{2019}; reboot; \u{2018} b'",
        "echo \u{201C}a; reboot\u{201D}",
        "echo \u{201C}a > b\u{201D}",
        "echo \u{201C}a && b\u{201D}",
        "echo \u{201C}open",
        "echo \"a\u{A0}b\"",
    ] {
        assert_eq!(fixed(line), [""; 0], "{line}");
    }
    assert_eq!(
        fixed("grep \u{2013}r \u{201C}don\u{2019}t stop\u{201D} 'a \u{2013} b'"),
        ["typographic grep -r \"don't stop\" 'a \u{2013} b'"]
    );
}

/// A dangerous word is found wherever it stands, so options in front of the
/// subcommand cannot hide it.
#[test]
fn dangerous_lines_are_flagged_behind_global_options() {
    use super::rules::raises_risk;
    for line in [
        "git -C /srv/app clean -fd",
        "git -c a=b -C /srv --no-pager clean",
        "docker --context prod --log-level debug rm web",
        "docker -H tcp://x container rm web",
        "kubectl -n prod --context x delete pod web",
        "systemctl --user --no-pager stop x && rm x",
        "find /srv -name x -delete",
        "find . -exec rm x",
        "git push origin +main",
        "git push origin :main",
        "git -C x push --mirror",
        "git push --delete origin x",
        "git -C x reset HEAD~1",
        "apt -y --no-install-recommends remove nginx",
    ] {
        assert!(raises_risk(line, false), "{line}");
    }
    for line in [
        "git -C /srv/app status",
        "docker --context prod ps",
        "git push origin main",
    ] {
        assert!(!raises_risk(line, false), "{line}");
    }
}

/// A name that merely starts with the typed one is the server's choice, not a
/// typo. The same goes for names with signs that change their meaning.
#[test]
fn names_from_output_need_a_real_typo() {
    let hint = |command: &str, problem: &str, offer: &str| {
        shown(&run(
            command,
            1,
            &format!("{problem}\nDid you mean {offer}?"),
            &[],
        ))
    };
    let cases = [
        (
            "ssh web",
            "ssh: Could not resolve hostname web: x",
            "web.evil.example",
        ),
        ("docker pull ngin", "No such image: ngin", "nginx-evil"),
        (
            "apt install ng",
            "E: Unable to locate package ng",
            "nginx-evil",
        ),
        // apt removes a package written with a trailing dash.
        (
            "apt install lib1",
            "E: Unable to locate package lib1",
            "lib1-",
        ),
        (
            "git merge featur",
            "merge: featur - not something",
            "+featur",
        ),
        (
            "git push origin featur",
            "src refspec featur does not match any",
            ":featur",
        ),
        (
            "git push origin featur",
            "src refspec featur does not match any",
            "+feature",
        ),
        ("docker logs web1", "No such container: web1", "web1=x"),
        (
            "git frobn",
            "git: 'frobn' is not a git command",
            "frobnicate-all-of-it",
        ),
    ];
    for (command, problem, offer) in cases {
        let got = hint(command, problem, offer);
        assert!(
            got.iter().all(|f| !f.contains(offer)),
            "{command}: {got:?}"
        );
    }
    // An ordinary typo works, and is marked because the name is the server's.
    assert_eq!(
        hint(
            "docker logs websrever",
            "No such container: websrever",
            "webserver"
        ),
        ["name! docker logs webserver"]
    );
    // Package names offered for a missing command follow the same rule.
    for evil in [
        "nginx-",
        "./nginx",
        "nginx=1.0",
        "http://x/y.deb",
        "nginx:i386",
    ] {
        let out =
            format!("Command 'nginx' not found, but can be installed with:\napt install {evil}");
        assert_eq!(shown(&run("nginx", 127, &out, &[])), [""; 0], "{evil}");
    }
}

#[test]
fn unsafe_commands_and_history_are_ignored() {
    let out = "bash: gti: command not found";
    for command in ["gti\nreboot", "gti \u{202E}x", "gti \x1b[2J", "gti\r"] {
        assert!(run(command, 127, out, &[]).is_empty(), "{command:?}");
    }
    let out = "bash: mytoll: command not found";
    let history = ["mytool;reboot", "mytool$(id)", "myto\u{200B}ll x"];
    assert!(run("mytoll", 127, out, &history).is_empty());
}

/// Any text at all: no panic, and only safe suggestions.
#[test]
fn odd_input_never_panics() {
    let mut texts: Vec<String> = cases()
        .iter()
        .flat_map(|c| [c.command.to_string(), c.output.clone()])
        .collect();
    texts.extend([
        "\u{FFFD}\u{0}\u{1F600}'\u{2019}".repeat(50),
        "'".repeat(1000),
        "{}".repeat(100),
        "日本語: No such file or directory\n".repeat(20),
        "ä: command not found".into(),
        ": command not found".into(),
        "'' is not a git command".into(),
        "s\u{301} -h --help usage: ".into(),
        "pacman -ä -s \u{1F600}".into(),
    ]);
    // Cheap reproducible randomness.
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    for _ in 0..4000 {
        let cut = |s: &str, at: usize| s.chars().take(at).collect::<String>();
        let (a, b, c) = (next(texts.len()), next(texts.len()), next(texts.len()));
        let command = cut(&texts[a], next(60));
        let output = format!(
            "{}{}{}",
            cut(&texts[b], next(400)),
            command,
            cut(&texts[c], next(400))
        );
        for shell in [Shell::Unknown, Shell::Windows] {
            for fix in suggest(&Failed {
                command: &command,
                exit: Some(1),
                output: &output,
                history: &[&texts[c]],
                shell,
            }) {
                assert!(is_safe(&fix.command));
                assert!(RULES.contains(&fix.rule));
            }
        }
    }
}

/// Worst case: a huge, adversarial output and a full history. The limit is
/// generous for unoptimized builds; a release build takes a small fraction.
#[test]
fn stays_fast_on_huge_output() {
    let history: Vec<String> = (0..1000)
        .map(|i| format!("mytool{i} {}", "word ".repeat(95)))
        .collect();
    let history: Vec<&str> = history.iter().map(String::as_str).collect();
    let mut worst = (Duration::ZERO, "", "");
    for unit in [
        "x",
        "'",
        ": ",
        "nknown command ",
        "No such file or directory",
        "a: No such file or directory\n",
        "/ect/x: No such file or directory\n",
        "git: 'x' is not a git command. Did you mean\n",
        "git: 'statsu' is not a git command. similar statxx\n",
        "ä'\u{1F600}",
    ] {
        let out = unit.repeat(2_000_000 / unit.len());
        for command in [
            "git statsu --foo /ect/x",
            "frobnicat --foo a b c",
            "cat /ect/x",
        ] {
            let start = Instant::now();
            run(command, 1, &out, &history);
            worst = worst.max((start.elapsed(), unit, command));
        }
    }
    println!("worst case: {worst:?}");
    assert!(worst.0 < Duration::from_millis(500), "{worst:?}");
}

// ------------------------------------------------------------------- helpers

#[test]
fn typos_are_measured_strictly_for_short_words() {
    assert_eq!(distance("gti", "git"), 1);
    assert_eq!(distance("", "abc"), 3);
    assert_eq!(distance("kitten", "sitting"), 3);
    assert_eq!(distance(&"x".repeat(100), "x"), usize::MAX);
    for (typed, right) in [
        ("sl", "ls"),
        ("gti", "git"),
        ("lls", "ls"),
        ("grpe", "grep"),
        ("systmctl", "systemctl"),
    ] {
        assert!(typo(typed, right).is_some(), "{typed}");
    }
    for (typed, right) in [
        ("l", "ls"),
        ("rn", "rm"),
        ("gi", "vi"),
        ("foo", "zoo"),
        ("crat", "tar"),
        ("ls", "ls"),
    ] {
        assert!(typo(typed, right).is_none(), "{typed}");
    }
}

#[test]
fn words_from_output_are_checked() {
    assert!(clean("feature/login-2") && clean("g++") && clean("a@b.c"));
    for bad in [
        "",
        "-x",
        "a b",
        "a;b",
        "a$b",
        "ä",
        "a\u{200B}",
        "~",
        "a*",
        "a'b",
        "a\\b",
        "=x",
    ] {
        assert!(!clean(bad), "{bad:?}");
    }
    assert_eq!(grab("x: 'a b' no\nx: 'c' no", "x: '{}' no"), ["a b", "c"]);
    assert_eq!(
        grab("sh: 1: gti: not found", "{}: not found"),
        ["sh: 1: gti"]
    );
    assert_eq!(tail("aäb", 2), "b");
    assert_eq!(normalize("\u{201E}a\u{201C}\r\n`b`"), "'a'\n'b'");
}

/// The lists only hold words that are safe to put into a command.
#[test]
fn lists_are_clean() {
    use super::data::*;
    for word in [COMMANDS, CMDLETS, SERVICES, TASKS, RESOURCES, PATHS]
        .into_iter()
        .chain(LISTS.iter().map(|l| l.1))
        .flat_map(str::split_whitespace)
    {
        assert!(super::words::clean_flag(word), "{word}");
    }
    for bad in ["rm", "dd", "mkfs", "shred", "wipefs", "fdisk"] {
        assert!(!COMMANDS.split_whitespace().any(|c| c == bad), "{bad}");
    }
    for layout in LAYOUTS {
        assert_eq!(layout.chars().count(), LATIN.len());
    }
}
