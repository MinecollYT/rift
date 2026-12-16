//! Settings > Connections > Tools: port scan, reachability dots, clipboard.

use gpui_component::IconName;

use super::{Control, Field, Row, Section};
use crate::ui::conn_icons::connection_icon;
use crate::ui::icons::RiftIcon;

/// `Field` of a `settings.tools` member.
macro_rules! tool_field {
    ($f:ident) => {
        Some(Field {
            changed: |s, d| s.tools.$f != d.tools.$f,
            reset: |s, d| s.tools.$f = d.tools.$f,
        })
    };
}

/// The "Tools" section of the connections page.
pub(super) fn tools_section() -> Section {
    Section::new()
        .title("settings.group.tools")
        .row(
            Row::new(
                "scan-concurrency",
                connection_icon(Some("ethernet-port")),
                "settings.tools.scan_concurrency",
                Control::Number {
                    range: (1., 1024., 8.),
                    get: |s| s.tools.scan_concurrency as f64,
                    set: |s, v| s.tools.scan_concurrency = v as u16,
                },
            )
            .desc("settings.tools.scan_concurrency_desc")
            .field(tool_field!(scan_concurrency)),
        )
        .row(
            Row::new(
                "scan-timeout",
                RiftIcon::Hourglass,
                "settings.tools.scan_timeout",
                Control::Number {
                    range: (50., 30_000., 250.),
                    get: |s| s.tools.scan_timeout_ms as f64,
                    set: |s, v| s.tools.scan_timeout_ms = v as u32,
                },
            )
            .desc("settings.tools.scan_timeout_desc")
            .field(tool_field!(scan_timeout_ms)),
        )
        .row(
            Row::new(
                "reachability",
                connection_icon(Some("activity")),
                "settings.tools.reachability",
                Control::Switch(|s| s.tools.reachability, |s, v| s.tools.reachability = v),
            )
            .desc("settings.tools.reachability_desc")
            .field(tool_field!(reachability)),
        )
        .row(
            Row::new(
                "reachability-secs",
                RiftIcon::Timer,
                "settings.tools.reachability_secs",
                Control::Number {
                    range: (10., 3600., 10.),
                    get: |s| s.tools.reachability_secs as f64,
                    set: |s, v| s.tools.reachability_secs = v as u32,
                },
            )
            .field(tool_field!(reachability_secs)),
        )
        .row(
            Row::new(
                "clipboard-clear",
                IconName::Copy,
                "settings.tools.clipboard_clear",
                Control::Number {
                    range: (0., 600., 5.),
                    get: |s| s.tools.clipboard_clear_secs as f64,
                    set: |s, v| s.tools.clipboard_clear_secs = v as u32,
                },
            )
            .desc("settings.tools.clipboard_clear_desc")
            .field(tool_field!(clipboard_clear_secs)),
        )
}
