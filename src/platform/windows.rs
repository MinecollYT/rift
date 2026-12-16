//! Everything that talks to Windows itself: window materials, fonts, sounds,
//! the registry, well-known folders, hiding the mouse cursor, Windows Hello and
//! the state of the session.
//!
//! Most calls go through `windows-sys`; `windows` is only used where COM or
//! WinRT objects are involved (DirectWrite, Windows Hello) or where it has the
//! nicer types. Calls that can block say so, and must not run on the UI
//! thread.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};

use gpui::{Window, WindowBackgroundAppearance};
use windows_sys::Win32::Foundation::HWND;

/// Registry key (under HKCU) that holds Rift's per-user settings pointer.
pub(super) const REGISTRY_KEY: &str = r"Software\Rift";
/// Registry value holding a user-chosen config folder.
pub(super) const CONFIG_DIR_VALUE: &str = "ConfigDir";

/// Puts the chosen Windows 11 material behind the window (or none).
pub fn apply_backdrop(window: &mut Window, backdrop: crate::model::Backdrop) {
    use crate::model::Backdrop;
    use windows_sys::Win32::Graphics::Dwm::{DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE};
    match backdrop {
        Backdrop::Solid => {
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        }
        // The picture is drawn by Rift and covers the material.
        Backdrop::Mica | Backdrop::Image => {
            window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
        }
        Backdrop::Acrylic => {
            // GPUI sets up the DWM frame for Mica; swap the material for
            // Acrylic on top of that.
            window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
            set_dwm_attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW);
        }
    }
}

/// Light or dark Mica tint and title bar. GPUI only follows the Windows
/// setting; Rift's Light/Dark theme setting can differ from it.
pub fn set_dark_backdrop(window: &Window, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::DWMWA_USE_IMMERSIVE_DARK_MODE;
    set_dwm_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, dark.into());
}

/// Sets a window attribute that takes a 32-bit value (an enum or a BOOL). A
/// Windows version that does not know the attribute ignores it.
fn set_dwm_attribute(
    window: &Window,
    attribute: windows_sys::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE,
    value: i32,
) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    // SAFETY: `window` is borrowed, so its handle is valid during the call.
    // The call reads the given size from the pointer, which is all of `value`.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute as u32,
            (&raw const value).cast(),
            std::mem::size_of_val(&value) as u32,
        );
    }
}

/// The Win32 handle of `window`. Valid as long as the window is open.
fn hwnd_of(window: &Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

/// Whether a font family named `family` is installed (any localized name,
/// case-insensitive). A miss rescans the system fonts (a font installed after
/// start) in an isolated DirectWrite factory, so GPUI's shared one is not
/// held up; that can take a while: call it off the UI thread.
pub fn font_family_installed(family: &str) -> bool {
    use ::windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE, DWRITE_FACTORY_TYPE_ISOLATED, DWRITE_FACTORY_TYPE_SHARED,
        DWriteCreateFactory, IDWriteFactory,
    };
    use ::windows::core::{BOOL, HSTRING};
    let name = HSTRING::from(family);
    let find =
        |kind: DWRITE_FACTORY_TYPE, check_for_updates: bool| -> ::windows::core::Result<bool> {
            // SAFETY: plain COM calls; every out pointer lives for its call.
            unsafe {
                let factory: IDWriteFactory = DWriteCreateFactory(kind)?;
                let mut collection = None;
                factory.GetSystemFontCollection(&mut collection, check_for_updates)?;
                let Some(collection) = collection else {
                    return Ok(false);
                };
                let (mut index, mut exists) = (0u32, BOOL(0));
                collection.FindFamilyName(&name, &mut index, &mut exists)?;
                Ok(exists.as_bool())
            }
        };
    find(DWRITE_FACTORY_TYPE_SHARED, false).unwrap_or(false)
        || find(DWRITE_FACTORY_TYPE_ISOLATED, true).unwrap_or(false)
}

/// Whether Windows "Show animations in Windows" is on
/// (`SPI_GETCLIENTAREAANIMATION`). Off means reduced motion. On if the call
/// fails.
pub fn animations_enabled() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut on: i32 = 1;
    // SAFETY: this query writes one BOOL, and `on` outlives the call.
    let ok =
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    ok == 0 || on != 0
}

/// Plays the default system sound (terminal bell).
pub fn beep() {
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::MB_OK;
    // SAFETY: no pointers involved; failure only means no sound.
    unsafe {
        MessageBeep(MB_OK);
    }
}

/// Time since this process was created, including loader time before `main`
/// (for the startup measurements).
pub fn process_age() -> Option<std::time::Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user, mut now) = (zero, zero, zero, zero, zero);
    // SAFETY: all out pointers are FILETIMEs that outlive the calls.
    // `GetCurrentProcess` returns a pseudo handle that must not be closed.
    unsafe {
        if GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        ) == 0
        {
            return None;
        }
        GetSystemTimePreciseAsFileTime(&mut now);
    }
    let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    // FILETIME counts 100 ns ticks.
    let age = ticks(now).checked_sub(ticks(created))?;
    Some(std::time::Duration::from_nanos(age.saturating_mul(100)))
}

/// Reads a string value from `HKCU\<key>`. Missing key or value is `None`.
pub(super) fn read_registry_path(key: &str, value: &str) -> Option<PathBuf> {
    let s = windows_registry::CURRENT_USER
        .open(key)
        .ok()?
        .get_string(value)
        .ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

/// Writes `path` as a string value to `HKCU\<key>`, creating the key.
pub(super) fn write_registry_path(key: &str, value: &str, path: &Path) -> io::Result<()> {
    let s = path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path is not valid Unicode"))?;
    windows_registry::CURRENT_USER
        .create(key)?
        .set_string(value, s)?;
    Ok(())
}

/// `%APPDATA%\Rift`, the default config folder.
pub(super) fn default_config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join("AppData").join("Roaming")))
        .unwrap_or_default()
        .join("Rift")
}

/// `%USERPROFILE%`, the user's home folder.
pub(super) fn home_dir() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// PuTTY's saved sessions under HKCU.
pub(super) const PUTTY_SESSIONS_KEY: &str = r"Software\SimonTatham\PuTTY\Sessions";

/// The subkeys of `HKCU\<key>` with their names, one per saved session. A
/// missing key means no sessions; a subkey that cannot be opened is left out.
fn session_keys(key: &str) -> io::Result<Vec<(String, windows_registry::Key)>> {
    let Ok(root) = windows_registry::CURRENT_USER.open(key) else {
        return Ok(Vec::new());
    };
    let names = root.keys()?;
    Ok(names
        .filter_map(|name| {
            let session = root.open(&name).ok()?;
            Some((name, session))
        })
        .collect())
}

/// Reads the import-relevant values of every session under `HKCU\<key>`.
/// Only the named values are read, never secrets like `ProxyPassword`.
pub(super) fn read_putty_sessions(key: &str) -> io::Result<Vec<crate::import::PuttySession>> {
    let sessions = session_keys(key)?.into_iter().map(|(name, k)| {
        let s = |v: &str| k.get_string(v).ok();
        crate::import::PuttySession {
            host: s("HostName"),
            port: k.get_u32("PortNumber").ok(),
            user: s("UserName"),
            protocol: s("Protocol"),
            key_file: s("PublicKeyFile"),
            agent_fwd: k.get_u32("AgentFwd").ok(),
            key: name,
        }
    });
    Ok(sessions.collect())
}

/// MobaXterm's settings key (only `LastIniPath` is read).
pub(super) const MOBAXTERM_KEY: &str = r"Software\Mobatek\MobaXterm";

/// WinSCP's stored sessions under HKCU.
pub(super) const WINSCP_SESSIONS_KEY: &str = r"Software\Martin Prikryl\WinSCP 2\Sessions";

/// Reads the import-relevant values of every WinSCP session under
/// `HKCU\<key>`: only [`WinscpSession::NAMES`](crate::import::WinscpSession::NAMES),
/// never `Password` or the tunnel/proxy passwords.
pub(super) fn read_winscp_sessions(key: &str) -> io::Result<Vec<crate::import::WinscpSession>> {
    use crate::import::{WinscpSession, WinscpValue as Value};
    let sessions = session_keys(key)?.into_iter().map(|(name, k)| {
        let mut s = WinscpSession {
            key: name,
            ..Default::default()
        };
        for v in WinscpSession::NAMES {
            if let Ok(n) = k.get_u32(v) {
                s.set(v, Value::Num(n));
            } else if let Ok(t) = k.get_string(v) {
                s.set(v, Value::Str(t));
            }
        }
        s
    });
    Ok(sessions.collect())
}

/// Win32 handle of `window` as an integer (0 if it has none), for system
/// dialogs that need an owner window.
pub fn window_handle(window: &Window) -> isize {
    hwnd_of(window).map_or(0, |hwnd| hwnd as isize)
}

/// Window whose cursor is hidden over the client area (0 = none): the RDP
/// desktop draws the server's cursor itself. One at a time is enough, the
/// mouse is over one window.
static HIDE_CURSOR_IN: AtomicIsize = AtomicIsize::new(0);

/// Tells Rift's subclass from others on the same window ("RIFT" in ASCII).
const CURSOR_SUBCLASS_ID: usize = 0x5249_4654;

/// Hides the mouse cursor over `hwnd` until the mouse moves again: call it
/// from every mouse move over the area that should hide it. GPUI has no
/// hidden cursor style, so a window subclass answers `WM_SETCURSOR`; each
/// real `WM_MOUSEMOVE` clears [`HIDE_CURSOR_IN`] before GPUI dispatches the
/// move, so the cursor comes back as soon as the next move is not over that
/// area.
/// Moves to the same position are repaints under the mouse: GPUI drops them,
/// so they must not clear the flag.
pub fn hide_cursor(hwnd: isize) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    use windows_sys::Win32::UI::WindowsAndMessaging::SetCursor;
    if hwnd == 0 {
        return;
    }
    // SAFETY: the handle is only passed on, and the call fails for a window
    // that is gone. `cursor_subclass` has the signature of a subclass proc and,
    // as a function, lives as long as the program. The same proc and id replace
    // each other, so installing them on every move is harmless; Windows removes
    // them with the window.
    unsafe { SetWindowSubclass(hwnd as _, Some(cursor_subclass), CURSOR_SUBCLASS_ID, 0) };
    HIDE_CURSOR_IN.store(hwnd, Ordering::Relaxed);
    // SAFETY: a null cursor hides it until the next WM_SETCURSOR.
    unsafe { SetCursor(std::ptr::null_mut()) };
}

/// Sees the messages of a window before GPUI does. Keeps the cursor hidden
/// while [`HIDE_CURSOR_IN`] names this window and passes everything on.
///
/// Called by Windows on the thread of the window.
unsafe extern "system" fn cursor_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HTCLIENT, SetCursor, WM_MOUSEMOVE, WM_SETCURSOR,
    };
    /// `WM_MOUSELEAVE` (winuser.h); not exported by windows-sys 0.101.
    const WM_MOUSELEAVE: u32 = 0x02A3;
    /// Position (`lparam`) of the last `WM_MOUSEMOVE`.
    static LAST_MOVE: AtomicIsize = AtomicIsize::new(-1);
    let moved = msg == WM_MOUSEMOVE && LAST_MOVE.swap(lparam, Ordering::Relaxed) != lparam;
    if moved || msg == WM_MOUSELEAVE {
        // Only if it is this window's: another one may hide the cursor by now.
        let _ =
            HIDE_CURSOR_IN.compare_exchange(hwnd as isize, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
    let hidden = HIDE_CURSOR_IN.load(Ordering::Relaxed) == hwnd as isize;
    // The low word says which part of the window the mouse is over. Borders
    // and title bar keep their cursor.
    if msg == WM_SETCURSOR && hidden && (lparam & 0xffff) as u32 == HTCLIENT {
        // SAFETY: a null cursor is allowed and hides it.
        unsafe { SetCursor(std::ptr::null_mut()) };
        // Handled: nobody sets another cursor.
        return 1;
    }
    // SAFETY: called from inside the subclass proc with the arguments Windows
    // passed to it, which is what `DefSubclassProc` requires.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Whether Windows Hello (face, fingerprint or PIN) is set up for this
/// user. `Err` says why not. Blocking WinRT call: never on the UI thread.
pub fn hello_available() -> Result<(), String> {
    use ::windows::Security::Credentials::UI::{
        UserConsentVerifier, UserConsentVerifierAvailability as A,
    };
    let a = UserConsentVerifier::CheckAvailabilityAsync()
        .and_then(|op| op.join())
        .map_err(|e| e.message())?;
    match a {
        A::Available => Ok(()),
        A::DeviceNotPresent => Err("no Windows Hello device".into()),
        A::NotConfiguredForUser => Err("Windows Hello is not set up for this user".into()),
        A::DisabledByPolicy => Err("Windows Hello is disabled by policy".into()),
        A::DeviceBusy => Err("the Windows Hello device is busy".into()),
        other => Err(format!("Windows Hello unavailable ({})", other.0)),
    }
}

/// Shows the Windows Hello prompt in front of `owner` (an HWND, 0 = no
/// owner) and waits for the answer. Blocking: never on the UI thread.
pub fn hello_verify(owner: isize, message: &str) -> crate::hello::Verdict {
    use crate::hello::Verdict;
    use ::windows::Foundation::IAsyncOperation;
    use ::windows::Security::Credentials::UI::{
        UserConsentVerificationResult as R, UserConsentVerifier,
    };
    use ::windows::Win32::Foundation::HWND;
    use ::windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    use ::windows::core::HSTRING;
    let message = HSTRING::from(message);
    let run = || -> ::windows::core::Result<R> {
        let op: IAsyncOperation<R> = if owner != 0 {
            let interop =
                ::windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
            // SAFETY: `owner` is the handle of one of Rift's windows. It is
            // only passed on; if the window was closed, the call fails.
            unsafe { interop.RequestVerificationForWindowAsync(HWND(owner as _), &message)? }
        } else {
            UserConsentVerifier::RequestVerificationAsync(&message)?
        };
        op.join()
    };
    match run() {
        Ok(R::Verified) => Verdict::Verified,
        Ok(R::Canceled) => Verdict::Cancelled,
        Ok(R::RetriesExhausted) => Verdict::Failed("too many attempts".into()),
        Ok(R::DeviceNotPresent) => Verdict::Failed("no Windows Hello device".into()),
        Ok(R::NotConfiguredForUser) => {
            Verdict::Failed("Windows Hello is not set up for this user".into())
        }
        Ok(R::DisabledByPolicy) => Verdict::Failed("Windows Hello is disabled by policy".into()),
        Ok(R::DeviceBusy) => Verdict::Failed("the Windows Hello device is busy".into()),
        Ok(other) => Verdict::Failed(format!("result {}", other.0)),
        Err(e) => Verdict::Failed(e.message()),
    }
}

/// Time since the last keyboard or mouse input in this session.
pub fn input_idle_time() -> Option<std::time::Duration> {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a valid, sized LASTINPUTINFO for the call.
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return None;
    }
    // Both are 32-bit tick counts; wrapping_sub handles the 49.7-day wrap.
    // SAFETY: no arguments.
    let ms = unsafe { GetTickCount() }.wrapping_sub(info.dwTime);
    Some(std::time::Duration::from_millis(u64::from(ms)))
}

/// Whether this Windows session is locked (lock screen shown).
pub fn session_locked() -> bool {
    use ::windows::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory,
        WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
    };
    use ::windows::core::PWSTR;
    let mut buf = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: the out pointers outlive the call. On success Windows hands over
    // a heap buffer of `len` bytes, aligned for any structure. It is only read as
    // a WTSINFOEXW if it is at least that long, the level says which member of
    // the union is set, and it is freed once, after the last access.
    unsafe {
        if WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut len,
        )
        .is_err()
            || buf.is_null()
        {
            return false;
        }
        let locked = if len as usize >= std::mem::size_of::<WTSINFOEXW>() {
            let info = &*(buf.0 as *const WTSINFOEXW);
            info.Level == 1
                && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK
        } else {
            false
        };
        WTSFreeMemory(buf.0.cast());
        locked
    }
}

/// Local wall-clock time (session log file names).
pub fn local_time() -> crate::term::log::LocalTime {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut st = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    // SAFETY: `st` is a valid, writable SYSTEMTIME.
    unsafe { GetLocalTime(&mut st) };
    crate::term::log::LocalTime {
        year: st.wYear,
        month: st.wMonth as u8,
        day: st.wDay as u8,
        hour: st.wHour as u8,
        minute: st.wMinute as u8,
        second: st.wSecond as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_roundtrip_under_test_key() {
        // Own throwaway key so the real Software\Rift setting is never touched.
        let key = format!(r"Software\Rift-test-{}", std::process::id());
        let dir = PathBuf::from(r"D:\Some Folder\Rift config ä");
        assert_eq!(read_registry_path(&key, CONFIG_DIR_VALUE), None);
        write_registry_path(&key, CONFIG_DIR_VALUE, &dir).unwrap();
        let read = read_registry_path(&key, CONFIG_DIR_VALUE);
        windows_registry::CURRENT_USER.remove_tree(&key).unwrap();
        assert_eq!(read, Some(dir));
    }

    /// Read-only system queries of the Hello watcher do not crash (CI
    /// runs in a service session, so the answers are not checked).
    #[test]
    fn hello_watcher_queries_run() {
        let _ = input_idle_time();
        let _ = session_locked();
    }

    #[test]
    fn default_config_dir_ends_in_rift() {
        assert!(default_config_dir().ends_with("Rift"));
        assert!(default_config_dir().is_absolute());
    }

    #[test]
    fn putty_sessions_from_test_key() {
        let key = format!(r"Software\Rift-test-putty-{}", std::process::id());
        assert!(read_putty_sessions(&key).unwrap().is_empty());
        let reg = windows_registry::CURRENT_USER;
        let s = reg.create(format!(r"{key}\My%20Box")).unwrap();
        s.set_string("HostName", "box.lan").unwrap();
        s.set_u32("PortNumber", 2222).unwrap();
        s.set_string("UserName", "alice").unwrap();
        s.set_string("Protocol", "ssh").unwrap();
        s.set_u32("AgentFwd", 1).unwrap();
        s.set_string("ProxyPassword", "never-read").unwrap();
        let read = read_putty_sessions(&key);
        reg.remove_tree(&key).unwrap();
        let read = read.unwrap();
        assert_eq!(
            read,
            vec![crate::import::PuttySession {
                key: "My%20Box".into(),
                host: Some("box.lan".into()),
                port: Some(2222),
                user: Some("alice".into()),
                protocol: Some("ssh".into()),
                key_file: None,
                agent_fwd: Some(1),
            }]
        );
    }

    /// A PuTTY export as `regedit /e` writes it (UTF-16 with BOM, escaped
    /// backslashes, dwords, URL-encoded names, values the import must not
    /// read), loaded with `reg import` under a test key, read and mapped.
    #[test]
    fn putty_reg_export_imports() {
        let key = format!(r"Software\Rift-test-putty-reg-{}", std::process::id());
        let dir = tempfile::tempdir().unwrap();
        let keys = dir.path().join("keys");
        std::fs::create_dir(&keys).unwrap();
        // A converted copy next to the .ppk, as the key manager writes it.
        std::fs::write(keys.join("work"), "converted").unwrap();
        let ppk = keys
            .join("work.ppk")
            .display()
            .to_string()
            .replace('\\', r"\\");
        let root = format!(r"HKEY_CURRENT_USER\{key}");
        let text = format!(
            "Windows Registry Editor Version 5.00\r\n\r\n\
             [{root}]\r\n\r\n\
             [{root}\\Default%20Settings]\r\n\"HostName\"=\"\"\r\n\"PortNumber\"=dword:00000016\r\n\r\n\
             [{root}\\Prod%20DB%20%C3%BC]\r\n\
             \"Present\"=dword:00000001\r\n\
             \"HostName\"=\"admin@db.example.com\"\r\n\
             \"PortNumber\"=dword:00000d3d\r\n\
             \"UserName\"=\"\"\r\n\
             \"Protocol\"=\"ssh\"\r\n\
             \"PublicKeyFile\"=\"{ppk}\"\r\n\
             \"AgentFwd\"=dword:00000001\r\n\
             \"ProxyPassword\"=\"never-read\"\r\n\
             \"PortForwardings\"=\"L8080=localhost:80\"\r\n\r\n\
             [{root}\\router]\r\n\"HostName\"=\"192.168.1.1\"\r\n\"PortNumber\"=dword:00000017\r\n\"Protocol\"=\"telnet\"\r\n\r\n"
        );
        let file = dir.path().join("putty.reg");
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&file, bytes).unwrap();
        let status = std::process::Command::new("reg")
            .arg("import")
            .arg(&file)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        let read = read_putty_sessions(&key);
        let _ = windows_registry::CURRENT_USER.remove_tree(&key);
        assert!(status.success(), "reg import failed");
        let mut read = read.unwrap();
        read.sort_by(|a, b| a.key.cmp(&b.key));
        assert_eq!(read.len(), 3, "{read:?}");
        let prod = &read[1];
        assert_eq!(prod.key, "Prod%20DB%20%C3%BC");
        assert_eq!(prod.port, Some(3389));

        let p = crate::import::putty(read);
        assert_eq!(p.items.len(), 1, "{p:?}");
        let c = &p.items[0];
        assert_eq!(c.name, "Prod DB ü");
        assert_eq!(
            (c.host.as_str(), c.port, c.user.as_str()),
            ("db.example.com", 3389, "admin")
        );
        assert_eq!(c.key_file, Some(keys.join("work")));
        let skipped: Vec<_> = p.skipped.iter().map(|s| format!("{:?}", s)).collect();
        assert!(skipped.iter().any(|s| s.contains("telnet")), "{skipped:?}");
        assert!(
            skipped.iter().any(|s| s.contains("AgentForwardOff")),
            "{skipped:?}"
        );
        assert!(!format!("{p:?}").contains("never-read"));
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SendMessageW, WM_MOUSEMOVE,
    };

    /// Windows sends `WM_MOUSEMOVE` with an unchanged position whenever the
    /// window repaints under the mouse (every RDP frame). GPUI drops those,
    /// so nothing would hide the cursor again.
    #[test]
    fn repaint_moves_keep_the_cursor_hidden() {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a window that is never shown, used and destroyed on this thread.
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let hidden = || HIDE_CURSOR_IN.load(Ordering::Relaxed) == hwnd as isize;
            hide_cursor(hwnd as isize);
            // A real move shows it again; the RDP view hides it anew.
            SendMessageW(hwnd, WM_MOUSEMOVE, 0, 0x0005_0005);
            assert!(!hidden());
            hide_cursor(hwnd as isize);
            // Same position: only a repaint.
            SendMessageW(hwnd, WM_MOUSEMOVE, 0, 0x0005_0005);
            assert!(hidden());
            // Off the desktop: visible again.
            SendMessageW(hwnd, WM_MOUSEMOVE, 0, 0x0005_0006);
            assert!(!hidden());
            DestroyWindow(hwnd);
        }
    }
}
