//! Stored widget settings: which built-in widgets show where (config.toml)
//! and the user's own command widgets (profile).
//!
//! Unknown kinds or placements (a newer Rift wrote the file) are skipped or
//! fall back to the sidebar instead of failing the whole file.

use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

/// A built-in widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetKind {
    Cpu,
    Memory,
    Disks,
    Load,
    Network,
    Uptime,
    Os,
}

impl WidgetKind {
    /// Default order.
    pub const ALL: [WidgetKind; 7] = [
        WidgetKind::Cpu,
        WidgetKind::Memory,
        WidgetKind::Disks,
        WidgetKind::Load,
        WidgetKind::Network,
        WidgetKind::Uptime,
        WidgetKind::Os,
    ];

    fn key(self) -> &'static str {
        match self {
            WidgetKind::Cpu => "cpu",
            WidgetKind::Memory => "memory",
            WidgetKind::Disks => "disks",
            WidgetKind::Load => "load",
            WidgetKind::Network => "network",
            WidgetKind::Uptime => "uptime",
            WidgetKind::Os => "os",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// On out of the box.
    fn default_on(self) -> bool {
        matches!(
            self,
            WidgetKind::Cpu | WidgetKind::Memory | WidgetKind::Disks
        )
    }
}

/// Where a widget is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetPlace {
    /// Widget area at the bottom of the sidebar.
    #[default]
    Sidebar,
    /// Slim bar under the terminal.
    StatusBar,
}

impl<'de> Deserialize<'de> for WidgetPlace {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(d)?.as_str() {
            "status_bar" => WidgetPlace::StatusBar,
            _ => WidgetPlace::Sidebar,
        })
    }
}

/// One built-in widget: on/off and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WidgetSlot {
    pub kind: WidgetKind,
    pub enabled: bool,
    pub place: WidgetPlace,
}

/// Widget part of `Settings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetSettings {
    /// Seconds between two polls of the built-in values.
    pub poll_secs: u32,
    /// The sidebar widget area is folded to its header.
    pub sidebar_collapsed: bool,
    /// Every built-in widget exactly once, in display order.
    #[serde(deserialize_with = "slots")]
    pub items: Vec<WidgetSlot>,
}

/// Bounds of `poll_secs`.
pub const POLL_SECS: (u32, u32) = (1, 300);

impl Default for WidgetSettings {
    fn default() -> Self {
        Self {
            poll_secs: 3,
            sidebar_collapsed: false,
            items: normalize(Vec::new()),
        }
    }
}

impl WidgetSettings {
    pub fn poll_interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.poll_secs.clamp(POLL_SECS.0, POLL_SECS.1)))
    }

    /// Enabled built-ins shown in `place`, in order.
    pub fn shown(&self, place: WidgetPlace) -> impl Iterator<Item = WidgetKind> + '_ {
        self.items
            .iter()
            .filter(move |s| s.enabled && s.place == place)
            .map(|s| s.kind)
    }

    /// Whether any built-in widget is on.
    pub fn any_enabled(&self) -> bool {
        self.items.iter().any(|s| s.enabled)
    }

    pub fn slot_mut(&mut self, kind: WidgetKind) -> Option<&mut WidgetSlot> {
        self.items.iter_mut().find(|s| s.kind == kind)
    }

    /// Moves `kind` one place up (`-1`) or down (`1`).
    pub fn shift(&mut self, kind: WidgetKind, step: isize) {
        shift(&mut self.items, |s| s.kind == kind, step);
    }
}

/// Moves the first item matching `is` by `step` places, if it stays inside.
pub fn shift<T>(items: &mut [T], is: impl Fn(&T) -> bool, step: isize) {
    let Some(ix) = items.iter().position(is) else {
        return;
    };
    let to = ix as isize + step;
    if (0..items.len() as isize).contains(&to) {
        items.swap(ix, to as usize);
    }
}

#[derive(Deserialize)]
struct RawSlot {
    kind: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    place: WidgetPlace,
}

fn yes() -> bool {
    true
}

fn slots<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<WidgetSlot>, D::Error> {
    let raw = Vec::<RawSlot>::deserialize(d)?;
    Ok(normalize(
        raw.into_iter()
            .filter_map(|r| {
                Some(WidgetSlot {
                    kind: WidgetKind::from_key(&r.kind)?,
                    enabled: r.enabled,
                    place: r.place,
                })
            })
            .collect(),
    ))
}

/// Drops repeats and appends missing kinds (with their defaults).
fn normalize(mut items: Vec<WidgetSlot>) -> Vec<WidgetSlot> {
    let mut seen = Vec::new();
    items.retain(|s| {
        let new = !seen.contains(&s.kind);
        seen.push(s.kind);
        new
    });
    for kind in WidgetKind::ALL {
        if !seen.contains(&kind) {
            items.push(WidgetSlot {
                kind,
                enabled: kind.default_on(),
                place: WidgetPlace::Sidebar,
            });
        }
    }
    items
}

/// Minimum seconds between two runs of a command widget.
pub const MIN_CUSTOM_SECS: u32 = 2;
/// Most output lines a command widget shows.
pub const MAX_LINES: u32 = 20;

/// A user-defined widget: runs `command` on the server every
/// `interval_secs` and shows the first `lines` lines of its output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomWidget {
    pub id: Uuid,
    pub title: String,
    pub command: String,
    pub interval_secs: u32,
    pub lines: u32,
    pub enabled: bool,
    pub place: WidgetPlace,
}

impl Default for CustomWidget {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            title: String::new(),
            command: String::new(),
            interval_secs: 10,
            lines: 3,
            enabled: true,
            place: WidgetPlace::Sidebar,
        }
    }
}

impl CustomWidget {
    pub fn interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.interval_secs.max(MIN_CUSTOM_SECS)))
    }

    pub fn line_limit(&self) -> usize {
        self.lines.clamp(1, MAX_LINES) as usize
    }

    /// Whether it is on and has something to run.
    pub fn active(&self) -> bool {
        self.enabled && !self.command.trim().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Profile, Settings};

    #[test]
    fn defaults_cpu_ram_disk_in_sidebar() {
        let w = WidgetSettings::default();
        assert_eq!(w.poll_secs, 3);
        let side: Vec<_> = w.shown(WidgetPlace::Sidebar).collect();
        assert_eq!(
            side,
            [WidgetKind::Cpu, WidgetKind::Memory, WidgetKind::Disks]
        );
        assert_eq!(w.shown(WidgetPlace::StatusBar).count(), 0);
        assert_eq!(w.items.len(), WidgetKind::ALL.len());
    }

    #[test]
    fn settings_round_trip() {
        let mut s = Settings::default();
        s.widgets.poll_secs = 7;
        s.widgets.sidebar_collapsed = true;
        s.widgets.shift(WidgetKind::Os, -1);
        let slot = s.widgets.slot_mut(WidgetKind::Network).unwrap();
        slot.enabled = true;
        slot.place = WidgetPlace::StatusBar;
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.widgets, s.widgets);
        let bar: Vec<_> = back.widgets.shown(WidgetPlace::StatusBar).collect();
        assert_eq!(bar, [WidgetKind::Network]);
    }

    #[test]
    fn unknown_and_repeated_kinds_are_tolerated() {
        let text = r#"
            [widgets]
            poll_secs = 5
            [[widgets.items]]
            kind = "gpu"
            [[widgets.items]]
            kind = "load"
            place = "status_bar"
            [[widgets.items]]
            kind = "load"
            enabled = false
            [[widgets.items]]
            kind = "uptime"
            place = "somewhere_new"
        "#;
        let s: Settings = toml::from_str(text).unwrap();
        let w = &s.widgets;
        assert_eq!(w.items.len(), WidgetKind::ALL.len());
        assert_eq!(w.items[0].kind, WidgetKind::Load);
        assert!(w.items[0].enabled);
        assert_eq!(w.items[0].place, WidgetPlace::StatusBar);
        assert_eq!(w.items[1].kind, WidgetKind::Uptime);
        assert_eq!(w.items[1].place, WidgetPlace::Sidebar);
    }

    #[test]
    fn old_config_gets_defaults() {
        let s: Settings = toml::from_str("font_size = 14.0").unwrap();
        assert_eq!(s.widgets, WidgetSettings::default());
    }

    #[test]
    fn shift_stays_inside() {
        let mut v = vec![1, 2, 3];
        shift(&mut v, |x| *x == 1, -1);
        assert_eq!(v, [1, 2, 3]);
        shift(&mut v, |x| *x == 1, 1);
        assert_eq!(v, [2, 1, 3]);
        shift(&mut v, |x| *x == 3, 1);
        assert_eq!(v, [2, 1, 3]);
    }

    #[test]
    fn custom_widgets_round_trip_in_profile() {
        let mut p = Profile::default();
        p.custom_widgets.push(CustomWidget {
            title: "Docker".into(),
            command: "docker ps --format '{{.Names}}'".into(),
            interval_secs: 1,
            lines: 99,
            place: WidgetPlace::StatusBar,
            ..CustomWidget::default()
        });
        let text = toml::to_string_pretty(&p).unwrap();
        let back: Profile = toml::from_str(&text).unwrap();
        assert_eq!(back.custom_widgets, p.custom_widgets);
        let w = &back.custom_widgets[0];
        assert_eq!(w.interval(), Duration::from_secs(2));
        assert_eq!(w.line_limit(), 20);
        // A profile without any writes no empty table.
        let empty = toml::to_string_pretty(&Profile::default()).unwrap();
        assert!(!empty.contains("custom_widgets"), "{empty}");
    }
}
