//! Keyboard for RDP tabs. GPUI hands out layout-mapped key names, which
//! cannot tell numpad from digits or left from right Ctrl and never see the
//! Win key. So while an RDP view has the focus and its window is in front, a
//! low-level keyboard hook (`hook`) takes the real scancodes and keeps them
//! from Windows (no Start menu, no local shortcuts). [`translate`] turns a
//! hook event into what RDP expects; [`Keyboard`] tracks pressed keys.
//!
//! A scancode is the number of a key on the keyboard, whatever is printed on
//! it; the server maps it to a character with its own layout. Keys that came
//! later (right Ctrl, arrows, Win) share the number of an older key and are
//! told apart by the "extended" flag. A virtual key code (`vk`) is Windows'
//! own number for the same key.

use ironrdp_input::{Database, Operation, Scancode};
use ironrdp_pdu::input::fast_path::{FastPathInputEvent, KeyboardFlags, SynchronizeFlags};

/// One event of the hook, as Windows reports it (`KBDLLHOOKSTRUCT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawKey {
    /// Virtual key code.
    pub vk: u32,
    /// Hardware scancode, 0 for some keys that a program sends.
    pub scan: u32,
    /// `LLKHF_*` bits.
    pub flags: u32,
}

// Bits of `RawKey::flags` (winuser.h).
pub const LLKHF_EXTENDED: u32 = 0x01;
pub const LLKHF_UP: u32 = 0x80;

// Virtual key codes of the keys that need special treatment (winuser.h).
const VK_PAUSE: u32 = 0x13;
const VK_SNAPSHOT: u32 = 0x2C;
const VK_NUMLOCK: u32 = 0x90;
const VK_RSHIFT: u32 = 0xA1;

/// What a key is on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// An ordinary key.
    Scancode { extended: bool, code: u8 },
    /// Pause/Break: its own two-part sequence (E1 1D 45).
    Pause,
}

impl RawKey {
    pub fn is_up(&self) -> bool {
        self.flags & LLKHF_UP != 0
    }
}

/// The RDP key for a hook event. `scan` 0 (some injected keys) asks
/// `vk_to_scan` (`MapVirtualKeyW` with `MAPVK_VK_TO_VSC_EX`: 0xE0xx for
/// extended keys). `None`: no key RDP knows.
pub fn translate(k: RawKey, vk_to_scan: impl Fn(u32) -> u32) -> Option<Key> {
    match k.vk {
        VK_PAUSE => return Some(Key::Pause),
        // The hook marks NumLock extended; on the wire it is plain 0x45.
        VK_NUMLOCK => {
            return Some(Key::Scancode {
                extended: false,
                code: 0x45,
            });
        }
        // Some keyboards flag right Shift extended; it never is.
        VK_RSHIFT => {
            return Some(Key::Scancode {
                extended: false,
                code: 0x36,
            });
        }
        // Print Screen reports other scancodes together with Alt; the key
        // itself is always extended 0x37.
        VK_SNAPSHOT => {
            return Some(Key::Scancode {
                extended: true,
                code: 0x37,
            });
        }
        _ => {}
    }
    let (scan, extended) = match k.scan & 0xFF {
        0 => {
            let s = vk_to_scan(k.vk);
            (s & 0xFF, s & 0xFF00 == 0xE000)
        }
        s => (s, k.flags & LLKHF_EXTENDED != 0),
    };
    (scan != 0).then_some(Key::Scancode {
        extended,
        code: scan as u8,
    })
}

// Scancodes of the keys this module looks for or sends itself. Left and right
// Ctrl and Alt share a number; Del and Home are the extended ones.
const CTRL: u8 = 0x1D;
const ALT: u8 = 0x38;
const DEL: u8 = 0x53;
const HOME: u8 = 0x47;

/// Pressed keys and mouse buttons of one session.
#[derive(Default)]
pub struct Keyboard {
    db: Database,
}

impl Keyboard {
    /// The pressed state itself, for the view's mouse events.
    pub fn database(&mut self) -> &mut Database {
        &mut self.db
    }

    /// Whether the left or the right variant of a key is down.
    fn pressed(&self, code: u8) -> bool {
        self.db.is_key_pressed(Scancode::from_u8(false, code))
            || self.db.is_key_pressed(Scancode::from_u8(true, code))
    }

    /// Ctrl+Alt+Home: give the keyboard back to Rift (checked before the
    /// key is sent; the Home press itself is not sent).
    pub fn is_release_combo(&self, key: Key) -> bool {
        key == Key::Scancode {
            extended: true,
            code: HOME,
        } && self.pressed(CTRL)
            && self.pressed(ALT)
    }

    /// Events for a key going down (`up` false) or up. A held key repeats
    /// as plain presses, like Windows sends them.
    pub fn key(&mut self, key: Key, up: bool) -> Vec<FastPathInputEvent> {
        match key {
            Key::Pause => pause(up),
            Key::Scancode { extended, code } => {
                let sc = Scancode::from_u8(extended, code);
                if !up && self.db.is_key_pressed(sc) {
                    let flags = if extended {
                        KeyboardFlags::EXTENDED
                    } else {
                        KeyboardFlags::empty()
                    };
                    return vec![FastPathInputEvent::KeyboardEvent(flags, code)];
                }
                let op = if up {
                    Operation::KeyReleased(sc)
                } else {
                    Operation::KeyPressed(sc)
                };
                self.db.apply([op]).into_vec()
            }
        }
    }

    /// Releases every key and button still down (focus lost).
    pub fn release_all(&mut self) -> Vec<FastPathInputEvent> {
        self.db.release_all().into_vec()
    }

    /// Ctrl+Alt+Del for the server (Windows keeps the real one local).
    pub fn ctrl_alt_del(&mut self) -> Vec<FastPathInputEvent> {
        let mut ev = Vec::new();
        for (ext, code) in [(false, CTRL), (false, ALT), (true, DEL)] {
            ev.extend(self.key(
                Key::Scancode {
                    extended: ext,
                    code,
                },
                false,
            ));
        }
        for (ext, code) in [(true, DEL), (false, ALT), (false, CTRL)] {
            ev.extend(self.key(
                Key::Scancode {
                    extended: ext,
                    code,
                },
                true,
            ));
        }
        ev
    }
}

/// Pause is sent as Ctrl with the E1 prefix followed by the NumLock code. The
/// pressed state does not know it, so `release_all` never has to undo it.
fn pause(up: bool) -> Vec<FastPathInputEvent> {
    let r = if up {
        KeyboardFlags::RELEASE
    } else {
        KeyboardFlags::empty()
    };
    vec![
        FastPathInputEvent::KeyboardEvent(KeyboardFlags::EXTENDED1 | r, CTRL),
        FastPathInputEvent::KeyboardEvent(r, 0x45),
    ]
}

/// Lock key states for the server, so that Caps Lock and the others mean the
/// same on both sides (sent when the view takes the keys).
pub fn sync_event(caps: bool, num: bool, scroll: bool) -> FastPathInputEvent {
    let mut f = SynchronizeFlags::empty();
    if caps {
        f |= SynchronizeFlags::CAPS_LOCK;
    }
    if num {
        f |= SynchronizeFlags::NUM_LOCK;
    }
    if scroll {
        f |= SynchronizeFlags::SCROLL_LOCK;
    }
    FastPathInputEvent::SyncEvent(f)
}

/// Lock key states of this PC: (caps, num, scroll).
pub fn local_locks() -> (bool, bool, bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyState, VK_CAPITAL, VK_NUMLOCK, VK_SCROLL,
        };
        // SAFETY: plain state queries.
        let on = |vk| unsafe { GetKeyState(i32::from(vk)) } & 1 != 0;
        (on(VK_CAPITAL), on(VK_NUMLOCK), on(VK_SCROLL))
    }
    #[cfg(not(windows))]
    {
        (false, false, false)
    }
}

/// The scancode of `vk` in the active layout, 0 if it has none: the lookup
/// [`translate`] needs, `MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX)`.
pub fn vk_to_scan(vk: u32) -> u32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC_EX, MapVirtualKeyW};
        // SAFETY: pure lookup in the active layout.
        unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX) }
    }
    #[cfg(not(windows))]
    {
        let _ = vk;
        0
    }
}

#[cfg(windows)]
pub mod hook {
    //! The low-level keyboard hook. It runs on its own thread with a
    //! message loop (Windows calls it there), started on first use and
    //! kept for the process. It only takes keys while a view has claimed
    //! them for a window that is in front; everything else passes on.

    use std::sync::{Mutex, OnceLock};

    use tokio::sync::mpsc::UnboundedSender;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetForegroundWindow, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG,
        SetWindowsHookExW, WH_KEYBOARD_LL,
    };

    use super::RawKey;

    /// Who gets the keys at the moment.
    struct Claim {
        /// The view, so that only it can give the claim back.
        owner: u64,
        /// The window that must be in front.
        hwnd: isize,
        tx: UnboundedSender<RawKey>,
    }

    /// At most one view holds the keys. `None`: all keys go to Windows.
    static CLAIM: Mutex<Option<Claim>> = Mutex::new(None);
    /// Whether the hook could be installed; tried once per process.
    static STARTED: OnceLock<bool> = OnceLock::new();

    /// Locks the claim. A poisoned lock is used as is: the hook uses it too,
    /// and a panic in there would end Rift.
    fn claim() -> std::sync::MutexGuard<'static, Option<Claim>> {
        CLAIM.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends the keys of window `hwnd` to `tx` while it is in front, until
    /// [`release`] by the same `owner`. False if the hook could not start.
    pub fn capture(owner: u64, hwnd: isize, tx: UnboundedSender<RawKey>) -> bool {
        if !*STARTED.get_or_init(start) {
            return false;
        }
        *claim() = Some(Claim { owner, hwnd, tx });
        true
    }

    /// Stops taking keys for `owner` (another view may hold them by now).
    pub fn release(owner: u64) {
        let mut c = claim();
        if c.as_ref().is_some_and(|c| c.owner == owner) {
            *c = None;
        }
    }

    /// Starts the hook thread and waits until Windows accepted the hook.
    fn start() -> bool {
        let (ok_tx, ok_rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("rift-rdp-keys".into())
            .spawn(move || {
                // SAFETY: a process-wide LL hook with this module's handle;
                // the proc below only reads the event and the claim.
                let hook = unsafe {
                    SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(proc),
                        GetModuleHandleW(std::ptr::null()),
                        0,
                    )
                };
                let _ = ok_tx.send(!hook.is_null());
                if hook.is_null() {
                    return;
                }
                // SAFETY: standard message loop; LL hooks are called from it.
                unsafe {
                    let mut msg: MSG = std::mem::zeroed();
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
                }
            });
        spawned.is_ok() && ok_rx.recv().unwrap_or(false)
    }

    /// Windows calls this for every key on the whole desktop and holds the key
    /// back until it returns, so it must be quick: it only passes the event to
    /// the view. Returning 1 swallows the key.
    unsafe extern "system" fn proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            // SAFETY: for WH_KEYBOARD_LL, lparam points to a KBDLLHOOKSTRUCT.
            let k = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            let c = claim();
            if let Some(c) = c.as_ref()
                // SAFETY: plain query.
                && unsafe { GetForegroundWindow() } as isize == c.hwnd
                && c
                    .tx
                    .send(RawKey {
                        vk: k.vkCode,
                        scan: k.scanCode,
                        flags: k.flags,
                    })
                    .is_ok()
            {
                // Taken: Windows and Rift's own window never see it.
                return 1;
            }
        }
        // SAFETY: passes the event on unchanged.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(vk: u32, scan: u32, ext: bool) -> RawKey {
        RawKey {
            vk,
            scan,
            flags: if ext { LLKHF_EXTENDED } else { 0 },
        }
    }

    fn no_map(_: u32) -> u32 {
        0
    }

    fn sc(extended: bool, code: u8) -> Option<Key> {
        Some(Key::Scancode { extended, code })
    }

    #[test]
    fn plain_and_extended_keys() {
        // A (German layout or not: the scancode is the key's position).
        assert_eq!(translate(raw(0x41, 0x1E, false), no_map), sc(false, 0x1E));
        // Right Ctrl, numpad Enter, arrows, Del are extended.
        assert_eq!(translate(raw(0xA3, 0x1D, true), no_map), sc(true, 0x1D));
        assert_eq!(translate(raw(0x0D, 0x1C, true), no_map), sc(true, 0x1C));
        assert_eq!(translate(raw(0x0D, 0x1C, false), no_map), sc(false, 0x1C));
        assert_eq!(translate(raw(0x25, 0x4B, true), no_map), sc(true, 0x4B));
        // Numpad 4 (NumLock on) is the same scancode, not extended.
        assert_eq!(translate(raw(0x64, 0x4B, false), no_map), sc(false, 0x4B));
        // Left and right Win.
        assert_eq!(translate(raw(0x5B, 0x5B, true), no_map), sc(true, 0x5B));
        assert_eq!(translate(raw(0x5C, 0x5C, true), no_map), sc(true, 0x5C));
    }

    #[test]
    fn altgr_arrives_as_left_ctrl_and_right_alt() {
        // Windows reports AltGr as a fake LCtrl (scan 0x21D) plus RAlt.
        assert_eq!(translate(raw(0xA2, 0x21D, false), no_map), sc(false, 0x1D));
        assert_eq!(translate(raw(0xA5, 0x38, true), no_map), sc(true, 0x38));
    }

    #[test]
    fn special_keys() {
        assert_eq!(translate(raw(0x13, 0x45, false), no_map), Some(Key::Pause));
        assert_eq!(translate(raw(0x90, 0x45, true), no_map), sc(false, 0x45));
        assert_eq!(translate(raw(0xA1, 0x36, true), no_map), sc(false, 0x36));
        assert_eq!(translate(raw(0x2C, 0x54, false), no_map), sc(true, 0x37));
    }

    #[test]
    fn missing_scancode_uses_the_layout() {
        let map = |vk| if vk == 0x2E { 0xE053 } else { 0 };
        assert_eq!(translate(raw(0x2E, 0, false), map), sc(true, 0x53));
        assert_eq!(translate(raw(0xFF, 0, false), map), None);
    }

    #[test]
    fn repeat_is_press_only_and_release_once() {
        let mut k = Keyboard::default();
        let a = Key::Scancode {
            extended: false,
            code: 0x1E,
        };
        assert_eq!(
            k.key(a, false),
            [FastPathInputEvent::KeyboardEvent(
                KeyboardFlags::empty(),
                0x1E
            )]
        );
        assert_eq!(
            k.key(a, false),
            [FastPathInputEvent::KeyboardEvent(
                KeyboardFlags::empty(),
                0x1E
            )]
        );
        assert_eq!(
            k.key(a, true),
            [FastPathInputEvent::KeyboardEvent(
                KeyboardFlags::RELEASE,
                0x1E
            )]
        );
        // Not pressed any more: nothing to release.
        assert!(k.key(a, true).is_empty());
    }

    #[test]
    fn focus_loss_releases_held_keys() {
        let mut k = Keyboard::default();
        let rctrl = Key::Scancode {
            extended: true,
            code: 0x1D,
        };
        k.key(rctrl, false);
        assert_eq!(
            k.release_all(),
            [FastPathInputEvent::KeyboardEvent(
                KeyboardFlags::RELEASE | KeyboardFlags::EXTENDED,
                0x1D
            )]
        );
        assert!(k.release_all().is_empty());
    }

    #[test]
    fn pause_sequence() {
        let mut k = Keyboard::default();
        assert_eq!(
            k.key(Key::Pause, false),
            [
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::EXTENDED1, 0x1D),
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::empty(), 0x45),
            ]
        );
        assert_eq!(
            k.key(Key::Pause, true),
            [
                FastPathInputEvent::KeyboardEvent(
                    KeyboardFlags::EXTENDED1 | KeyboardFlags::RELEASE,
                    0x1D
                ),
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::RELEASE, 0x45),
            ]
        );
    }

    #[test]
    fn release_combo_needs_ctrl_and_alt() {
        let mut k = Keyboard::default();
        let home = Key::Scancode {
            extended: true,
            code: 0x47,
        };
        assert!(!k.is_release_combo(home));
        k.key(sc(false, 0x1D).unwrap(), false);
        assert!(!k.is_release_combo(home));
        // Right Alt counts too.
        k.key(sc(true, 0x38).unwrap(), false);
        assert!(k.is_release_combo(home));
        // Numpad 7 (Home without NumLock, not extended) does not.
        assert!(!k.is_release_combo(sc(false, 0x47).unwrap()));
    }

    #[test]
    fn ctrl_alt_del_presses_and_releases_in_order() {
        let mut k = Keyboard::default();
        let ev = k.ctrl_alt_del();
        assert_eq!(ev.len(), 6);
        assert_eq!(
            ev[2],
            FastPathInputEvent::KeyboardEvent(KeyboardFlags::EXTENDED, 0x53)
        );
        assert_eq!(
            ev[5],
            FastPathInputEvent::KeyboardEvent(KeyboardFlags::RELEASE, 0x1D)
        );
        assert!(k.release_all().is_empty());
    }

    #[test]
    fn lock_sync() {
        assert_eq!(
            sync_event(true, true, false),
            FastPathInputEvent::SyncEvent(SynchronizeFlags::CAPS_LOCK | SynchronizeFlags::NUM_LOCK)
        );
    }
}
