//! Recognises commands that only open a shell of another user (`sudo su -`,
//! `sudo -i`, `su - bob`), for the shell integration in that shell (see
//! `super::setup`). Strict on purpose: whatever is not understood in full is no
//! switch, and then Rift types nothing.

/// A command that opens a shell of another user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switch {
    /// That user is root.
    pub root: bool,
}

/// Characters of a plain word. Everything else (quotes, variables, `;`, `|`,
/// `>`) makes the line more than one simple command.
fn is_plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_./@+=".contains(c)
}

/// The switch `command` makes, `None` for every other command.
pub fn parse(command: &str) -> Option<Switch> {
    if !command.chars().all(|c| c == ' ' || is_plain(c)) {
        return None;
    }
    let words: Vec<&str> = command.split(' ').filter(|w| !w.is_empty()).collect();
    let (&first, args) = words.split_first()?;
    match program(first) {
        "su" => su(args.iter().copied()),
        "sudo" => elevate(
            args,
            "isEHkn",
            &[("login", 'i'), ("shell", 's'), ("user", 'u')],
        ),
        "doas" => elevate(args, "sn", &[]),
        _ => None,
    }
}

/// The name of a program given with or without its folder.
fn program(word: &str) -> &str {
    match word.rsplit_once('/') {
        Some((folder, name)) if folder.is_empty() || folder.starts_with('/') => name,
        _ => word,
    }
}

fn to(user: Option<&str>) -> Option<Switch> {
    let user = user.unwrap_or("root");
    (!user.is_empty() && !user.starts_with('-')).then_some(Switch {
        root: user == "root",
    })
}

/// `su [options] [-] [user]`. A second name would be an argument for the shell.
fn su<'a>(mut args: impl Iterator<Item = &'a str>) -> Option<Switch> {
    let mut user = None;
    while let Some(arg) = args.next() {
        match arg {
            "-" if user.is_none() => {}
            "-l" | "--login" | "-m" | "-p" | "--preserve-environment" | "-P" | "--pty" => {}
            "-s" | "--shell" => {
                args.next()?;
            }
            _ if arg.starts_with("--shell=") => {}
            _ if arg.starts_with('-') || user.is_some() => return None,
            _ => user = Some(arg),
        }
    }
    to(user)
}

/// `sudo` and `doas`: a shell (`-i`, `-s`) or `su`, as `-u user`. `flags` are the
/// letters without a value that are fine, `long` the long names of letters.
fn elevate(args: &[&str], flags: &str, long: &[(&str, char)]) -> Option<Switch> {
    let mut user = None;
    let mut shell = false;
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        // `--user=bob` is `-ubob`, `--login` is `-i`.
        let letters = if let Some(name) = arg.strip_prefix("--") {
            let (name, value) = name.split_once('=').unwrap_or((name, ""));
            let letter = long.iter().find(|(l, _)| *l == name)?.1;
            format!("{letter}{value}")
        } else if let Some(letters) = arg.strip_prefix('-').filter(|l| !l.is_empty()) {
            letters.to_string()
        } else {
            // The command. Together with `-i` or `-s` the shell only runs it.
            return if !shell && program(arg) == "su" {
                su(args)
            } else {
                None
            };
        };
        for (at, letter) in letters.char_indices() {
            match letter {
                'u' => {
                    let rest = &letters[at + 1..];
                    user = Some(if rest.is_empty() {
                        args.next()?.to_string()
                    } else {
                        rest.to_string()
                    });
                    break;
                }
                'i' | 's' if flags.contains(letter) => shell = true,
                _ if flags.contains(letter) => {}
                _ => return None,
            }
        }
    }
    if shell { to(user.as_deref()) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_that_open_a_shell() {
        for root in [
            "su",
            "su -",
            "su -l",
            "su - root",
            "su root",
            "/bin/su -",
            "sudo su",
            "sudo su -",
            "sudo  su - root ",
            "sudo -i",
            "sudo -s",
            "sudo -Es",
            "sudo --login",
            "sudo -u root -i",
            "/usr/bin/sudo -i",
            "sudo -u bob su -",
            "doas -s",
            "doas su",
            "doas su -",
        ] {
            assert_eq!(parse(root), Some(Switch { root: true }), "{root}");
        }
        for other in [
            "su bob",
            "su - bob",
            "su bob -l",
            "su - bob -s /bin/bash",
            "su -s /bin/sh www-data",
            "sudo su - bob",
            "sudo -u bob -i",
            "sudo -i -u bob",
            "sudo -iu postgres",
            "sudo -upostgres -s",
            "sudo --user=bob --shell",
            "sudo --user bob -i",
            "doas -su bob",
            "doas -u bob -s",
        ] {
            assert_eq!(parse(other), Some(Switch { root: false }), "{other}");
        }
    }

    #[test]
    fn every_other_command_is_left_alone() {
        for command in [
            "",
            " ",
            "sudo",
            "sudo -u bob",
            "su -c id",
            "su - bob -c id",
            "su -c 'id' bob",
            "su - bob id",
            "su --command=id",
            "su --help",
            "su -s",
            "sudo -i id",
            "sudo -s id",
            "sudo -iu bob id",
            "sudo -i su -",
            "sudo -iu",
            "sudo -l",
            "sudo -v",
            "sudo -p x -i",
            "sudo --user= -i",
            "sudo apt update",
            "sudo bash",
            "sudo su - bob -c id",
            "sudo FOO=1 -i",
            "doas id",
            "doas -i",
            "doas --login",
            "sudo -i; id",
            "sudo -i && id",
            "sudo su - | cat",
            "sudo su - > x",
            "su $USER",
            "su - \"bob\"",
            "sudo su -\nid",
            "echo su",
            "bash",
            "ssh host",
            "sudoedit -i",
            "./su",
            "x/sudo -i",
        ] {
            assert_eq!(parse(command), None, "{command:?}");
        }
    }
}
