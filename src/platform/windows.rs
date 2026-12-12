//! Windows 11 specifics: Mica backdrop, registry, well-known folders.

use std::io;
use std::path::{Path, PathBuf};

use gpui::{Window, WindowBackgroundAppearance};

/// Registry key (under HKCU) that holds Rift's per-user settings pointer.
pub(super) const REGISTRY_KEY: &str = r"Software\Rift";
/// Registry value holding a user-chosen config folder.
pub(super) const CONFIG_DIR_VALUE: &str = "ConfigDir";

/// Puts the chosen Windows 11 material behind the window (or none).
pub fn apply_backdrop(window: &mut Window, backdrop: crate::model::Backdrop) {
    use crate::model::Backdrop;
    match backdrop {
        Backdrop::Solid => {
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        }
        Backdrop::Mica | Backdrop::Image => {
            window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
        }
        Backdrop::Acrylic => {
            // GPUI sets up the DWM frame for Mica; swap the material for
            // Acrylic (DWMSBT_TRANSIENTWINDOW) on top of that.
            window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
            set_dwm_backdrop_type(window, 3);
        }
    }
}

/// `DWMWA_SYSTEMBACKDROP_TYPE`: 2 = Mica, 3 = Acrylic, 4 = Mica Alt.
fn set_dwm_backdrop_type(window: &Window, kind: i32) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_SYSTEMBACKDROP_TYPE, DwmSetWindowAttribute};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    // SAFETY: valid HWND of our own window; the attribute is a DWORD read
    // from a pointer that lives for the call.
    unsafe {
        DwmSetWindowAttribute(
            h.hwnd.get() as _,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&kind as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Light or dark Mica tint and title bar. GPUI only follows the Windows
/// setting; Rift's Light/Dark theme setting can differ from it.
pub fn set_dark_backdrop(window: &Window, dark: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    let value: i32 = dark.into();
    // SAFETY: valid HWND of our own window; the attribute is a BOOL read
    // from a pointer that lives for the call.
    unsafe {
        DwmSetWindowAttribute(
            h.hwnd.get() as _,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&value as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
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

/// Time since this process was created, including loader time before `main`.
pub fn process_age() -> Option<std::time::Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user, mut now) = (zero, zero, zero, zero, zero);
    // SAFETY: all out pointers are valid FILETIMEs; the pseudo handle needs no closing.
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

    #[test]
    fn default_config_dir_ends_in_rift() {
        assert!(default_config_dir().ends_with("Rift"));
        assert!(default_config_dir().is_absolute());
    }
}
