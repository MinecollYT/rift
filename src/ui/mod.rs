//! Everything that draws: the GPUI views and the parts they share.
//!
//! `app` is the root view of a window. It owns the sidebar (`sidebar`,
//! `quick_connect`, `reach`), the tab area (`tabs` with the split layout in
//! `panes`), the status bar and the dialogs, and reacts to what they report.
//! `tab_window` knows all open windows. A pane shows a terminal
//! (`crate::term::view`), a file panel (`files`), a desktop (`rdp_view`), the
//! tools or the settings. On the first start, `welcome` takes the place of the
//! sidebar and the tabs.
//!
//! Logic that does not need a window lives outside of this module, where it can
//! be tested.

pub mod app;
pub mod auth_editor;
pub mod background;
pub mod conn_icons;
pub mod connection_editor;
pub mod dialogs;
pub mod files;
pub mod forward_list;
pub mod history_picker;
pub mod icon_picker;
pub mod icons;
pub mod identities;
pub mod key_manager;
pub mod macros;
pub mod menu;
pub mod notice;
pub mod number;
pub mod palette;
pub mod panes;
pub mod profile_share;
pub mod quick_connect;
pub mod rdp_view;
pub mod reach;
pub mod settings;
pub mod shell_help;
pub mod shortcut_recorder;
pub mod sidebar;
pub mod style;
pub mod tab_window;
pub mod tabs;
pub mod tools;
pub mod welcome;
pub mod widgets;
