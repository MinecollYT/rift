//! Runs a local shell on a ConPTY (`alacritty_terminal::tty`) and speaks
//! the session protocol of the terminal view: `Connected`, `Output`, one
//! `Closed` at the end. One thread per shell drives the PTY through
//! `polling`, like alacritty's own event loop.

use tokio::sync::mpsc;

use super::Launch;
use crate::ssh::{SessionEvent, SessionHandle};

/// Starts `launch` with a console of `size` (columns, rows). Returns at once;
/// a start failure arrives as `Closed`.
pub fn start(launch: &Launch, size: (u16, u16)) -> (SessionHandle, mpsc::Receiver<SessionEvent>) {
    let (handle, commands) = crate::ssh::session::custom_handle();
    let (events, rx) = mpsc::channel(256);
    imp::spawn(launch.clone(), size, commands, events);
    (handle, rx)
}

/// Exit code as Windows tools show it: NTSTATUS-like codes in hex.
pub fn exit_code_text(code: i32) -> String {
    if code < 0 {
        format!("0x{:08X}", code as u32)
    } else {
        code.to_string()
    }
}

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;
    use std::io::{Read as _, Write as _};
    use std::num::NonZeroUsize;
    use std::sync::Arc;
    use std::sync::mpsc as std_mpsc;

    use alacritty_terminal::event::{OnResize as _, WindowSize};
    use alacritty_terminal::tty::{
        self, ChildEvent, EventedPty as _, EventedReadWrite as _, Options, Shell,
    };
    use polling::{Event, Events, PollMode, Poller};
    use rust_i18n::t;
    use tokio::sync::mpsc;

    use super::super::{Args, Launch};
    use crate::ssh::error::{ConnectError, ErrorKind};
    use crate::ssh::session::Command;
    use crate::ssh::{ExecError, SessionEvent};

    const READ_CHUNK: usize = 64 * 1024;
    const DRAIN_QUIET: std::time::Duration = std::time::Duration::from_millis(100);
    const DRAIN_MAX: std::time::Duration = std::time::Duration::from_secs(1);

    /// ConPTY rejects a zero size (alacritty asserts on the result).
    fn window_size((cols, rows): (u16, u16)) -> WindowSize {
        WindowSize {
            num_cols: cols.clamp(2, i16::MAX as u16),
            num_lines: rows.clamp(1, i16::MAX as u16),
            cell_width: 1,
            cell_height: 1,
        }
    }

    fn options(launch: &Launch) -> Options {
        let (args, escape_args) = match &launch.args {
            Args::Escaped(a) => (a.clone(), true),
            Args::Raw(a) if a.is_empty() => (Vec::new(), false),
            Args::Raw(a) => (vec![a.clone()], false),
        };
        // Built-ins: the program is a full path; quote it like an argument.
        let program = if escape_args && launch.program.contains(' ') {
            format!("\"{}\"", launch.program)
        } else {
            launch.program.clone()
        };
        let cwd = launch
            .cwd
            .clone()
            .or_else(|| std::env::var_os("USERPROFILE").map(Into::into))
            .filter(|p: &std::path::PathBuf| p.is_dir());
        Options {
            shell: Some(Shell::new(program, args)),
            working_directory: cwd,
            drain_on_exit: true,
            env: launch
                .env
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<HashMap<_, _>>(),
            escape_args,
        }
    }

    pub(super) fn spawn(
        launch: Launch,
        size: (u16, u16),
        commands: mpsc::UnboundedReceiver<Command>,
        events: mpsc::Sender<SessionEvent>,
    ) {
        let spawned = std::thread::Builder::new().name("rift-pty".into()).spawn({
            let events = events.clone();
            move || {
                let reason = run(&launch, size, commands, &events);
                let _ = events.blocking_send(SessionEvent::Closed { reason });
            }
        });
        if let Err(e) = spawned {
            let reason = ConnectError::new(ErrorKind::ShellRefused, t!("local.start_failed"))
                .detail(t!("ssh.detail.error"), e);
            let _ = events.try_send(SessionEvent::Closed { reason });
        }
    }

    fn start_failed(launch: &Launch, e: &std::io::Error) -> ConnectError {
        ConnectError::new(ErrorKind::ShellRefused, t!("local.start_failed"))
            .hint(t!("local.start_failed_hint"))
            .detail(t!("local.detail.shell"), &launch.title)
            .detail(t!("local.detail.program"), &launch.program)
            .detail(t!("ssh.detail.error"), e)
    }

    /// Runs the shell until it exits or the view closes it; the reason.
    fn run(
        launch: &Launch,
        size: (u16, u16),
        commands: mpsc::UnboundedReceiver<Command>,
        events: &mpsc::Sender<SessionEvent>,
    ) -> ConnectError {
        let mut pty = match tty::new(&options(launch), window_size(size), 0) {
            Ok(pty) => pty,
            Err(e) => return start_failed(launch, &e),
        };
        let poller = match Poller::new() {
            Ok(p) => Arc::new(p),
            Err(e) => return start_failed(launch, &e),
        };
        let mut interest = Event::readable(0);
        // SAFETY: `pty` outlives its registration; it is deregistered below
        // before it is dropped.
        if let Err(e) = unsafe { pty.register(&poller, interest, PollMode::Level) } {
            return start_failed(launch, &e);
        }
        if events.blocking_send(SessionEvent::Connected).is_err() {
            return ConnectError::by_user();
        }

        let cmd_rx = forward_commands(commands, poller.clone());
        let mut buf = vec![0u8; READ_CHUNK];
        let mut pending: Vec<u8> = Vec::new();
        let mut list = Events::with_capacity(NonZeroUsize::new(64).expect("non-zero"));
        let reason = 'run: loop {
            list.clear();
            if let Err(e) = poller.wait(&mut list, None)
                && e.kind() != std::io::ErrorKind::Interrupted
            {
                break 'run io_failed(e);
            }
            if !take_commands(&cmd_rx, &mut pty, &mut pending) {
                break 'run ConnectError::by_user();
            }
            for ev in list.iter() {
                match ev.key {
                    tty::PTY_CHILD_EVENT_TOKEN => {
                        if let Some(ChildEvent::Exited(status)) = pty.next_child_event() {
                            drain(&mut pty, &poller, &mut buf, events);
                            break 'run exited(status.and_then(|s| s.code()));
                        }
                    }
                    // The view is gone.
                    tty::PTY_READ_WRITE_TOKEN
                        if !ev.is_interrupt()
                            && ev.readable
                            && !read_all(&mut pty, &mut buf, events) =>
                    {
                        break 'run ConnectError::by_user();
                    }
                    _ => {}
                }
            }
            // Input: as much as the pipe takes now, the rest when writable.
            if let Err(e) = write_pending(&mut pty, &mut pending) {
                break 'run io_failed(e);
            }
            let want_write = !pending.is_empty();
            if want_write != interest.writable {
                interest.writable = want_write;
                let _ = pty.reregister(&poller, interest, PollMode::Level);
            }
        };
        let _ = pty.deregister(&poller);
        // Closing the pseudo console ends the shell (and what runs in it).
        drop(pty);
        reason
    }

    /// The reason when reading, writing or waiting on the PTY itself failed.
    fn io_failed(e: std::io::Error) -> ConnectError {
        ConnectError::new(ErrorKind::ConnectionLost, t!("local.io_error"))
            .detail(t!("ssh.detail.error"), e)
    }

    /// Commands arrive on a tokio channel, but the PTY thread sleeps in
    /// `poller`. A small task moves each command to a channel that thread can
    /// read without blocking and wakes it up. When every handle to the session
    /// is gone (the view closed), the returned channel disconnects.
    fn forward_commands(
        mut commands: mpsc::UnboundedReceiver<Command>,
        poller: Arc<Poller>,
    ) -> std_mpsc::Receiver<Command> {
        let (tx, rx) = std_mpsc::channel();
        crate::ssh::runtime::get().spawn(async move {
            while let Some(c) = commands.recv().await {
                if tx.send(c).is_err() {
                    break;
                }
                let _ = poller.notify();
            }
            // Every handle is gone: the view closed. Drop the sender before
            // the wake-up, or the thread could look too early, find the
            // channel empty but still open and go back to sleep for good.
            drop(tx);
            let _ = poller.notify();
        });
        rx
    }

    /// Handles every command waiting in `commands`: input is appended to
    /// `pending`, a resize goes to the console at once. `false` when the view
    /// closed the session or is gone.
    fn take_commands(
        commands: &std_mpsc::Receiver<Command>,
        pty: &mut tty::Pty,
        pending: &mut Vec<u8>,
    ) -> bool {
        loop {
            match commands.try_recv() {
                Ok(Command::Write(bytes)) => pending.extend_from_slice(&bytes),
                Ok(Command::Resize(c, r)) => pty.on_resize(window_size((c, r))),
                // A local shell has no server to run extra commands or SFTP on.
                Ok(Command::Exec(_, reply)) | Ok(Command::ExecInput(_, _, reply)) => {
                    let _ = reply.send(Err(ExecError::NotConnected));
                }
                Ok(Command::Sftp(reply)) => {
                    let _ = reply.send(Err(ExecError::NotConnected));
                }
                Ok(Command::Close) | Err(std_mpsc::TryRecvError::Disconnected) => return false,
                Err(std_mpsc::TryRecvError::Empty) => return true,
            }
        }
    }

    /// Writes as much of `pending` as the pipe takes right now and removes it
    /// from the buffer. What is left goes out once the pipe is writable again.
    fn write_pending(pty: &mut tty::Pty, pending: &mut Vec<u8>) -> std::io::Result<()> {
        while !pending.is_empty() {
            match pty.writer().write(pending) {
                Ok(0) => break,
                Ok(n) => {
                    pending.drain(..n);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Reads what the shell wrote so far and sends it on. `false` when the
    /// view is gone.
    fn read_all(pty: &mut tty::Pty, buf: &mut [u8], events: &mpsc::Sender<SessionEvent>) -> bool {
        loop {
            match pty.reader().read(buf) {
                Ok(0) => return true,
                Ok(n) => {
                    if events
                        .blocking_send(SessionEvent::Output(buf[..n].to_vec()))
                        .is_err()
                    {
                        return false;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return true,
            }
        }
    }

    /// The console renders on its own timer, so the last output of a
    /// shell can arrive after its exit: read until the pipe stays quiet for
    /// [`DRAIN_QUIET`] (at most [`DRAIN_MAX`]).
    fn drain(
        pty: &mut tty::Pty,
        poller: &Poller,
        buf: &mut [u8],
        events: &mpsc::Sender<SessionEvent>,
    ) {
        let end = std::time::Instant::now() + DRAIN_MAX;
        let mut list = Events::new();
        while read_all(pty, buf, events) {
            list.clear();
            let left = end.saturating_duration_since(std::time::Instant::now());
            if left.is_zero()
                || matches!(
                    poller.wait(&mut list, Some(DRAIN_QUIET.min(left))),
                    Ok(0) | Err(_)
                )
            {
                break;
            }
        }
    }

    fn exited(code: Option<i32>) -> ConnectError {
        let headline = match code {
            Some(c) => t!("local.exited", code = super::exit_code_text(c)),
            None => t!("local.exited_unknown"),
        };
        ConnectError::new(ErrorKind::ClosedByServer, headline)
    }
}

#[cfg(not(windows))]
mod imp {
    use rust_i18n::t;
    use tokio::sync::mpsc;

    use super::super::Launch;
    use crate::ssh::SessionEvent;
    use crate::ssh::error::{ConnectError, ErrorKind};
    use crate::ssh::session::Command;

    pub(super) fn spawn(
        _: Launch,
        _: (u16, u16),
        _: mpsc::UnboundedReceiver<Command>,
        events: mpsc::Sender<SessionEvent>,
    ) {
        let reason = ConnectError::new(ErrorKind::ShellRefused, t!("local.start_failed"));
        let _ = events.try_send(SessionEvent::Closed { reason });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_read_like_windows_shows_them() {
        assert_eq!(exit_code_text(0), "0");
        assert_eq!(exit_code_text(1), "1");
        // STATUS_CONTROL_C_EXIT
        assert_eq!(exit_code_text(0xC000_013Au32 as i32), "0xC000013A");
    }

    /// Real ConPTY round trip: cmd echoes, exits with a code.
    #[cfg(windows)]
    #[test]
    fn cmd_runs_and_reports_its_exit_code() {
        use std::time::{Duration, Instant};
        let found = super::super::detect::Detected {
            cmd: std::env::var_os("ComSpec").map(Into::into),
            ..Default::default()
        };
        let launch = super::super::launch(&super::super::ShellId::Cmd, &found, &Default::default())
            .expect("cmd");
        let (handle, mut rx) = start(&launch, (80, 24));
        handle.write(b"echo rift-local-ok & exit 7\r".to_vec());
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut out = Vec::new();
        let mut connected = false;
        let reason = loop {
            assert!(Instant::now() < deadline, "timeout");
            match rx.blocking_recv().expect("events") {
                SessionEvent::Connected => connected = true,
                SessionEvent::Output(b) => out.extend(b),
                SessionEvent::Closed { reason } => break reason,
                other => panic!("unexpected {other:?}"),
            }
        };
        assert!(connected);
        assert!(
            String::from_utf8_lossy(&out).contains("rift-local-ok"),
            "{reason:?} {:?}",
            String::from_utf8_lossy(&out)
        );
        assert!(!reason.is_failure(), "{reason:?}");
        assert!(reason.headline.contains('7'), "{}", reason.headline);
    }
}
