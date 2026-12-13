//! App icons: the Rift logo and the Lucide icons (ISC, vendored in
//! `assets/icons/`) that gpui-kit-assets' default bundle lacks. Everything is
//! compiled into the binary; nothing is read from disk or the network.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};
use gpui_component::IconNamed;

macro_rules! rift_icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        /// Vendored icons, usable wherever gpui-component takes an icon.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum RiftIcon {
            $($variant),*
        }

        impl IconNamed for RiftIcon {
            fn path(self) -> SharedString {
                match self {
                    $(Self::$variant => concat!("rift/", $file),)*
                }
                .into()
            }
        }

        /// Embedded files under the `rift/` asset prefix.
        const FILES: &[(&str, &[u8])] = &[
            $((concat!("rift/", $file), include_bytes!(concat!("../../assets/icons/", $file)))),*
        ];
    };
}

rift_icons! {
    Clipboard => "clipboard.svg",
    Clock => "clock.svg",
    ClipboardPaste => "clipboard-paste.svg",
    CloudUpload => "cloud-upload.svg",
    Columns2 => "columns-2.svg",
    CopyPlus => "copy-plus.svg",
    CornerDownLeft => "corner-down-left.svg",
    Cpu => "cpu.svg",
    Crosshair => "crosshair.svg",
    Command => "command.svg",
    Download => "download.svg",
    Droplet => "droplet.svg",
    FolderPlus => "folder-plus.svg",
    Folders => "folders.svg",
    Gauge => "gauge.svg",
    GripVertical => "grip-vertical.svg",
    Hash => "hash.svg",
    HeartPulse => "heart-pulse.svg",
    Hourglass => "hourglass.svg",
    Image => "image.svg",
    Keyboard => "keyboard.svg",
    KeyRound => "key-round.svg",
    Languages => "languages.svg",
    Layers => "layers.svg",
    Lock => "lock.svg",
    Maximize2 => "maximize-2.svg",
    MemoryStick => "memory-stick.svg",
    Minimize2 => "minimize-2.svg",
    Monitor => "monitor.svg",
    MoveVertical => "move-vertical.svg",
    Pencil => "pencil.svg",
    RotateCcw => "rotate-ccw.svg",
    Rows2 => "rows-2.svg",
    ScrollText => "scroll-text.svg",
    Shapes => "shapes.svg",
    Server => "server.svg",
    ShieldAlert => "shield-alert.svg",
    Sparkles => "sparkles.svg",
    SquarePen => "square-pen.svg",
    SunDim => "sun-dim.svg",
    SunMoon => "sun-moon.svg",
    TextCursor => "text-cursor.svg",
    Timer => "timer.svg",
    Trash => "trash.svg",
    Type => "type.svg",
    UserRound => "user-round.svg",
    Users => "users.svg",
    Zap => "zap.svg",
}

/// Rift logo in color, for `gpui::img` (16 to 32 px).
pub const LOGO: &str = "rift/rift-logo.svg";
/// Rift logo in color, for larger sizes (welcome page, About).
pub const LOGO_LARGE: &str = "rift/rift-logo-large.svg";

const LOGOS: &[(&str, &[u8])] = &[
    (LOGO, include_bytes!("../../assets/icons/rift-logo.svg")),
    (
        LOGO_LARGE,
        include_bytes!("../../assets/icons/rift-logo-large.svg"),
    ),
];

/// gpui-kit-assets' default icons plus Rift's own.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, data)) = FILES.iter().chain(LOGOS).find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(data)));
        }
        if let Some(data) = super::conn_icons::load(path) {
            return Ok(Some(Cow::Borrowed(data)));
        }
        gpui_kit_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut out = gpui_kit_assets::Assets.list(path)?;
        out.extend(
            FILES
                .iter()
                .chain(LOGOS)
                .filter(|(p, _)| p.starts_with(path))
                .map(|(p, _)| SharedString::from(*p)),
        );
        let catalog: Vec<SharedString> = super::conn_icons::CATALOG
            .iter()
            .filter(|i| i.path.starts_with(path) && !out.iter().any(|o| o == i.path))
            .map(|i| SharedString::from(i.path))
            .collect();
        out.extend(catalog);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_loads() {
        for (path, _) in FILES.iter().chain(LOGOS) {
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
        }
        assert!(
            Assets
                .load(&gpui_component::IconName::Search.path())
                .unwrap()
                .is_some()
        );
    }
}
