//! Single instance hand-off for `ssh://` links: the running Rift listens on
//! a named pipe of the current user; a Rift started with a link hands it
//! over and exits. Only links travel here, and the receiver still treats
//! them as untrusted (parsed strictly, confirmed by a click).
//!
//! - Pipe `\\.\pipe\rift-<16 hex of SHA-256(user SID)>`, DACL: only the
//!   current user. `FILE_FLAG_FIRST_PIPE_INSTANCE` and one instance that is
//!   reused, so the name is never free for another process while Rift runs.
//!   Remote clients are rejected.
//! - The client only talks to a server running as the same user (checked
//!   through the server's process token) and connects with
//!   `SECURITY_IDENTIFICATION`, so the server cannot impersonate it.
//! - Normal starts never connect; the server is created off the UI thread.

use std::io;
use std::thread;

use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_WRITE,
    GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, OPEN_EXISTING,
    PIPE_ACCESS_INBOUND, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

/// Longest message accepted (a link; see `crate::link::MAX_LEN`).
const MAX_MSG: usize = crate::link::MAX_LEN;
/// How long a client waits for a busy pipe (another hand-off in progress).
const BUSY_WAIT_MS: u32 = 500;

/// A handle closed on drop.
struct Owned(HANDLE);

// SAFETY: a kernel handle may be used and closed from any thread.
unsafe impl Send for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and owned by this value.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// String SID (`S-1-5-21-...`) of the user `process` runs as.
fn process_user_sid(process: HANDLE) -> Option<String> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is a valid out pointer; the token is closed by `Owned`.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let token = Owned(token);
    let mut len = 0u32;
    // SAFETY: size query with a null buffer; only `len` is written.
    unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut len) };
    if len == 0 {
        return None;
    }
    // u64 elements: TOKEN_USER holds a pointer and needs its alignment.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` holds at least `len` bytes.
    let ok =
        unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) };
    if ok == 0 {
        return None;
    }
    // SAFETY: the call filled `buf` with a TOKEN_USER whose SID points into `buf`.
    let sid = unsafe { (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid };
    let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: `sid` is valid while `buf` lives; `text` is freed with LocalFree.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return None;
    }
    // SAFETY: `text` is a NUL-terminated wide string from the call above.
    let s = unsafe {
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        s
    };
    Some(s)
}

fn current_user_sid() -> Option<String> {
    // SAFETY: the pseudo handle needs no closing.
    process_user_sid(unsafe { GetCurrentProcess() })
}

/// `\\.\pipe\rift-<hash>` of the current user.
pub fn pipe_name() -> Option<String> {
    let sid = current_user_sid()?;
    let hash = Sha256::digest(sid.as_bytes());
    let hex: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
    Some(format!(r"\\.\pipe\rift-{hex}"))
}

/// Hands `url` to a running Rift of the same user. `true` if it took it
/// (then this process should exit); `false` when none runs or anything
/// looks wrong, and this process handles the link itself.
pub fn send(url: &str) -> bool {
    pipe_name().is_some_and(|name| send_on(&name, url))
}

fn send_on(name: &str, url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_MSG {
        return false;
    }
    let wname = wide(name);
    let open = || {
        // SAFETY: valid NUL-terminated name; no security attributes.
        unsafe {
            CreateFileW(
                wname.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                std::ptr::null_mut(),
            )
        }
    };
    let mut h = open();
    // SAFETY: plain error query / wait on a valid name.
    if h == INVALID_HANDLE_VALUE
        && unsafe { GetLastError() } == ERROR_PIPE_BUSY
        && unsafe { WaitNamedPipeW(wname.as_ptr(), BUSY_WAIT_MS) } != 0
    {
        h = open();
    }
    if h == INVALID_HANDLE_VALUE {
        return false;
    }
    let pipe = Owned(h);
    let mut pid = 0u32;
    // SAFETY: valid pipe handle and out pointer.
    if unsafe { GetNamedPipeServerProcessId(pipe.0, &mut pid) } == 0 {
        return false;
    }
    // SAFETY: plain call; a null handle means no access.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    let process = Owned(process);
    let same_user = process_user_sid(process.0).is_some_and(|s| Some(s) == current_user_sid());
    if !same_user {
        eprintln!("ssh link: pipe server runs as another user, not handing over");
        return false;
    }
    // Lets the running Rift bring its window to the front.
    // SAFETY: plain call.
    unsafe { AllowSetForegroundWindow(pid) };
    let bytes = url.as_bytes();
    let mut written = 0u32;
    // SAFETY: `bytes` lives for the call; synchronous write.
    let ok = unsafe {
        WriteFile(
            pipe.0,
            bytes.as_ptr(),
            bytes.len() as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || written as usize != bytes.len() {
        return false;
    }
    // Waits until the server read it.
    // SAFETY: valid handle.
    unsafe { FlushFileBuffers(pipe.0) };
    true
}

/// Creates this user's pipe (only the first instance may).
fn create_pipe(name: &str) -> io::Result<Owned> {
    let sid = current_user_sid().ok_or_else(|| io::Error::other("no user SID"))?;
    // Protected DACL: generic all for the current user, nobody else.
    let sddl = wide(&format!("D:P(A;;GA;;;{sid})"));
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: valid SDDL string; `sd` is freed with LocalFree below.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let wname = wide(name);
    // SAFETY: valid name and security attributes for the call.
    let h = unsafe {
        CreateNamedPipeW(
            wname.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            MAX_MSG as u32,
            0,
            &sa,
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: allocated by the conversion above.
    unsafe { LocalFree(sd) };
    if h == INVALID_HANDLE_VALUE {
        return Err(err);
    }
    Ok(Owned(h))
}

/// Reads one message: up to EOF, `None` if longer than [`MAX_MSG`] or not UTF-8.
fn read_message(pipe: &Owned) -> Option<String> {
    let mut msg = Vec::new();
    let mut buf = [0u8; 256];
    loop {
        let mut read = 0u32;
        // SAFETY: `buf` lives for the call; synchronous read.
        let ok = unsafe {
            ReadFile(
                pipe.0,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            // SAFETY: plain error query.
            if unsafe { GetLastError() } == ERROR_BROKEN_PIPE {
                break;
            }
            return None;
        }
        if read == 0 {
            break;
        }
        msg.extend_from_slice(&buf[..read as usize]);
        if msg.len() > MAX_MSG {
            return None;
        }
    }
    String::from_utf8(msg).ok().filter(|s| !s.is_empty())
}

/// Serves clients on `pipe` forever, one at a time, on the same instance.
fn serve_pipe(pipe: Owned, on_link: impl Fn(String)) {
    loop {
        // SAFETY: valid pipe handle; blocking connect.
        let connected = unsafe { ConnectNamedPipe(pipe.0, std::ptr::null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if connected && let Some(msg) = read_message(&pipe) {
            on_link(msg);
        }
        // SAFETY: valid pipe handle.
        unsafe { DisconnectNamedPipe(pipe.0) };
    }
}

/// Listens for links from later starts on a background thread; `on_link`
/// runs on that thread. A second Rift (started without a link) cannot
/// create the pipe and simply runs without it.
pub fn serve(on_link: impl Fn(String) + Send + 'static) {
    let spawned = thread::Builder::new()
        .name("rift-link-pipe".into())
        .spawn(move || {
            let Some(name) = pipe_name() else {
                return;
            };
            match create_pipe(&name) {
                Ok(pipe) => serve_pipe(pipe, on_link),
                Err(e) => eprintln!("ssh link pipe not available: {e}"),
            }
        });
    if let Err(e) = spawned {
        eprintln!("could not start the ssh link pipe: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn test_name(tag: &str) -> String {
        format!(
            r"\\.\pipe\rift-test-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        )
    }

    #[test]
    fn pipe_name_is_per_user_and_stable() {
        let a = pipe_name().unwrap();
        assert_eq!(a, pipe_name().unwrap());
        assert!(a.starts_with(r"\\.\pipe\rift-"));
        assert_eq!(a.len(), r"\\.\pipe\rift-".len() + 16);
    }

    #[test]
    fn hand_over_round_trip() {
        let name = test_name("rt");
        let pipe = create_pipe(&name).unwrap();
        // Only the first instance: a squatter (or a second Rift) is refused.
        assert!(create_pipe(&name).is_err());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || serve_pipe(pipe, move |m| tx.send(m).unwrap()));
        assert!(send_on(&name, "ssh://alice@host:2222"));
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got, "ssh://alice@host:2222");
        // The instance is reused for the next client.
        assert!(send_on(&name, "ssh://second"));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            "ssh://second"
        );
        // Too long: refused by the client before anything is sent.
        assert!(!send_on(&name, &"a".repeat(MAX_MSG + 1)));
        assert!(!send_on(&name, ""));
    }

    #[test]
    fn no_server_means_no_hand_over_and_is_fast() {
        let start = Instant::now();
        assert!(!send_on(&test_name("none"), "ssh://host"));
        assert!(start.elapsed() < Duration::from_millis(200));
    }
}
