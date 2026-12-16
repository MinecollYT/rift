//! Automatic shell integration against real login shells. A [`Shell`] here is
//! what the terminal view is without its window: session, terminal and setup
//! state machine, moved on in the same order as in `term::view`.

use std::time::Instant as Clock;

use super::*;
use crate::shell_integration::READY;
use crate::term::blocks::Finished;
use crate::term::core::TermCore;
use crate::term::correction::Correction;
use crate::term::fix::{self, Failed};
use crate::term::setup::Setup;

/// Login shells with a snippet; each has a user of the same name.
const SHELLS: [&str; 3] = ["bash", "zsh", "fish"];

/// A logged-in terminal whose setup is running.
struct Shell {
    live: Live,
    term: TermCore,
    setup: Setup,
    /// The login shell question, until it is answered.
    asked: Option<tokio::sync::oneshot::Receiver<Result<String, crate::ssh::session::ExecError>>>,
    /// Commands the integration reported as finished.
    finished: Vec<Finished>,
}

impl Shell {
    /// Logs in as `user`, whose login shell has that name, and starts the setup.
    async fn login(user: &str, env: &Env) -> Self {
        let live = login(conn(SHELLS_PORT), pw_as(user), env, Script::password()).await;
        let asked = Some(live.h.exec("echo $SHELL".into()));
        // The same size as the PTY, or wrapped lines differ.
        let mut term = TermCore::new(PTY.0, PTY.1, 1000);
        // The prompt can arrive together with the login.
        term.feed(&live.seen.output);
        Self {
            live,
            term,
            setup: Setup::start(Clock::now(), 0),
            asked,
            finished: Vec::new(),
        }
    }

    /// Sends bytes to the server.
    fn write(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.live.h.write(bytes.to_vec());
        }
    }

    /// The user types.
    fn key(&mut self, bytes: &[u8]) {
        let out = self.setup.input(bytes.to_vec(), Clock::now());
        self.write(&out);
    }

    /// Handles output until `done`, at most 20 seconds.
    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}, screen:\n{}",
                self.screen()
            );
            let wait = Duration::from_millis(50);
            if let Ok(Some(SessionEvent::Output(bytes))) =
                tokio::time::timeout(wait, self.live.rx.recv()).await
            {
                self.term.feed(&bytes);
            }
            let replies = self.term.take_replies();
            self.write(&replies);
            if let Some(rx) = &mut self.asked
                && let Ok(answer) = rx.try_recv()
            {
                self.asked = None;
                let shell = answer.ok();
                let out = self.setup.login_shell(shell.as_deref().map(str::trim));
                self.write(&out);
            }
            for (key, value) in self.term.take_properties() {
                if key == READY {
                    let out = self.setup.report(&value, &mut self.term, Clock::now());
                    self.write(&out);
                }
            }
            let out = self.setup.tick(&mut self.term, Clock::now());
            self.write(&out);
            self.finished.extend(self.term.take_finished());
        }
    }

    /// The visible text.
    fn screen(&self) -> String {
        self.term.grid_text().join("\n").trim_end().to_string()
    }
}

/// A command typed the moment the login is through: the integration gets
/// active, the command runs exactly once as typed, the probe sees none of it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_shell_setup_survives_typing_at_login() {
    let env = env();
    for user in SHELLS {
        let file = unique("/tmp/typed");
        let command = format!("echo 'a  \"b\" ;ä' $SHELL >> {file}");
        let mut s = Shell::login(user, &env).await;
        // Key by key, as a fast typist would, not as one paste.
        for c in command.chars() {
            s.key(c.to_string().as_bytes());
        }
        s.key(b"\r");
        assert!(s.setup.active(), "{user}");
        s.until("the command", |s| !s.finished.is_empty()).await;
        assert!(s.term.integrated(), "{user}");
        let f = &s.finished[0];
        assert_eq!(
            (f.command.as_str(), f.exit),
            (command.as_str(), Some(0)),
            "{user}"
        );
        assert!(f.record, "{user}: marks are Rift's own");
        assert_eq!(
            s.live.run(&format!("cat {file}")).await,
            format!("a  \"b\" ;ä /usr/bin/{user}\n"),
            "{user}"
        );
        // Nothing of the handshake is left on screen.
        let screen = s.screen();
        for trace in ["stty", "RiftReady", "__rift", "head -n1"] {
            assert!(!screen.contains(trace), "{user}:\n{screen}");
        }
        // The line wraps, so only its start can be searched for.
        assert_eq!(screen.matches("echo 'a").count(), 1, "{user}:\n{screen}");
        assert_eq!(s.finished.len(), 1, "{user}");
        s.live.close().await;
    }
}

/// The snippets on their own: exit codes, command text and a clean screen.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_shell_snippets_report_commands() {
    let env = env();
    for user in SHELLS {
        let mut s = Shell::login(user, &env).await;
        s.until("the setup", |s| !s.setup.active()).await;
        assert!(s.term.integrated(), "{user}:\n{}", s.screen());
        for (i, (command, exit)) in [("true", 0), ("ls /nope", 2), ("gti status", 127)]
            .into_iter()
            .enumerate()
        {
            s.key(format!("{command}\r").as_bytes());
            s.until(command, |s| s.finished.len() > i).await;
            let f = &s.finished[i];
            assert_eq!(
                (f.command.as_str(), f.exit),
                (command, Some(exit)),
                "{user}"
            );
            assert!(f.record, "{user}");
        }
        s.live.close().await;
    }
}

/// Folder names that need encoding in OSC 7. The last one would end the
/// sequence early and set the window title.
const FOLDERS: [&str; 6] = [
    "100%",
    "a%20b",
    "%+1%zz",
    "ü x",
    "a;b&c\\d'e\"f$g",
    "x\x1b]0;title\x07\x18\x1ay",
];

/// Types `cd` to `path` in bash, zsh or fish. The name goes through the octal
/// escapes of `printf`, so no line editor or quoting rule sees it.
fn cd_line(path: &str) -> String {
    use std::fmt::Write as _;
    let octal = path.bytes().fold(String::new(), |mut out, b| {
        let _ = write!(out, "\\{b:03o}");
        out
    });
    format!("cd \"$(printf '{octal}')\"\r")
}

impl Shell {
    /// Goes to each of [`FOLDERS`] and checks that Rift hears the same name.
    async fn follows_folders(&mut self, what: &str) {
        let base = unique("/tmp/cwd");
        for folder in FOLDERS {
            let path = format!("{base}/{folder}");
            let quoted = path.replace('\'', r"'\''");
            self.live.run(&format!("mkdir -p '{quoted}'")).await;
            self.key(cd_line(&path).as_bytes());
            self.until(&format!("{what}: {folder:?}"), |s| {
                let cwd = s.term.cwd_signal();
                let cwd = cwd.lock().unwrap();
                cwd.as_ref().is_some_and(|c| c.path == path)
            })
            .await;
        }
    }
}

/// The folder arrives as it is, whatever is in its name.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_shell_snippets_report_the_folder() {
    let env = env();
    for user in ["bash", "zsh", "fish"] {
        let mut s = Shell::login(user, &env).await;
        s.until("the setup", |s| !s.setup.active()).await;
        assert!(s.term.integrated(), "{user}");
        s.follows_folders(user).await;
        s.live.close().await;
    }
}

/// The same for the lines of the help dialog, read from an rc file.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_shell_help_lines_report_the_folder() {
    let env = env();
    for (shell, _, code) in crate::ui::files::SHELL_SNIPPETS {
        let dir = unique("/tmp/rc");
        let (rc, start) = match *shell {
            "bash" => ("bashrc", format!("bash --rcfile {dir}/bashrc")),
            "zsh" => (".zshrc", format!("ZDOTDIR={dir} zsh")),
            _ => ("fish/config.fish", format!("XDG_CONFIG_HOME={dir} fish")),
        };
        // `dash` gets no setup from Rift, so only the line reports here.
        let mut s = Shell::login("dash", &env).await;
        let write = format!("mkdir -p {dir}/fish && cat > {dir}/{rc}");
        let out = sh_as("shells", "dash", &write, code.as_bytes());
        assert!(out.ok, "{out:?}");
        s.key(format!("{start}\r").as_bytes());
        s.until(shell, |s| s.term.cwd_signal().lock().unwrap().is_some())
            .await;
        s.follows_folders(shell).await;
        assert!(!s.term.integrated(), "{shell}");
        s.live.close().await;
    }
}

/// A shell without a snippet: no setup, the typed line runs at once.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_shell_unknown_shell_gets_the_input() {
    let env = env();
    let mut s = Shell::login("dash", &env).await;
    s.key(b"echo held-$((6*7))\r");
    s.until("the output", |s| s.screen().contains("held-42"))
        .await;
    assert!(!s.setup.active() && !s.term.integrated());
    s.live.close().await;
}

/// A login that asks for a passphrase: only its `read` gets the secret. Neither
/// the probe nor the secret reaches the shell or its history, whether the user
/// types at once or after a while.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_shell_secret_question_at_login_is_left_alone() {
    let env = env();
    for wait_ms in [0, 2000] {
        let mut s = Shell::login("asks", &env).await;
        let typing = Clock::now() + Duration::from_millis(wait_ms);
        s.until("the moment to type", |_| Clock::now() >= typing)
            .await;
        s.key(b"s3cret-phrase\r");
        s.until("the prompt", |s| s.screen().ends_with('$')).await;
        assert!(!s.setup.active() && !s.term.integrated());
        s.key(b"history > ~/hist; echo do\"ne\"\r");
        s.until("the history", |s| s.screen().contains("done"))
            .await;
        assert_eq!(s.live.run("cat ~/got").await, "s3cret-phrase", "{wait_ms}");
        let history = s.live.run("cat ~/hist").await;
        for trace in ["s3cret", "stty", "RiftReady"] {
            assert!(!history.contains(trace), "{wait_ms}: {history}");
            assert!(!s.screen().contains(trace), "{wait_ms}:\n{}", s.screen());
        }
        s.live.close().await;
    }
}

/// The way of a correction from the typo to the prompt: it shows at the empty
/// prompt of each shell, and Tab only types it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: scripts/docker-tests.ps1"]
async fn docker_shell_correction_lands_at_the_prompt() {
    let env = env();
    for user in SHELLS {
        let mut s = Shell::login(user, &env).await;
        s.until("the setup", |s| !s.setup.active()).await;
        let mut correction = Correction::new(true);
        correction.input(b"gti status\r", Clock::now());
        s.key(b"gti status\r");
        s.until("the typo", |s| !s.finished.is_empty()).await;
        let f = s.finished.remove(0);
        assert!(correction.finished(&f), "{user}");
        let output = s
            .term
            .spans()
            .into_iter()
            .find(|span| span.id == f.id)
            .and_then(|span| span.output)
            .map(|(from, to)| s.term.rows_text(from, to))
            .unwrap_or_default();
        let found = fix::suggest(&Failed {
            command: &f.command,
            exit: f.exit,
            output: &output,
            history: &[],
            shell: fix::Shell::Unknown,
        });
        correction.found(f.id, found.into_iter().next());
        // The shell draws its prompt in several steps, wait until it is done.
        let rest = Clock::now() + Duration::from_millis(500);
        s.until("the prompt", |_| Clock::now() >= rest).await;
        let prompt = s.term.open_prompt();
        let now = Clock::now();
        let shown = correction.visible(prompt.as_ref(), now);
        assert!(
            shown.is_some_and(|f| f.command == "git status"),
            "{user}: {prompt:?} {output:?}\n{}",
            s.screen()
        );
        let typed = correction
            .tab(
                prompt.as_ref(),
                s.term.bracketed_paste(),
                now + Duration::from_millis(300),
            )
            .expect("Tab takes it");
        s.key(&typed);
        s.until("the typed command", |s| s.screen().ends_with("git status"))
            .await;
        // It stays there: nothing ran.
        let rest = Clock::now() + Duration::from_millis(500);
        s.until("a moment", |_| Clock::now() >= rest).await;
        assert!(s.finished.is_empty(), "{user}");
        s.live.close().await;
    }
}
