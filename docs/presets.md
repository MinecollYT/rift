# Origin presets

Preset values for the first-run "Where are you coming from?" page. Only values backed by an official source are set. "not set, no source" means the value stays at Rift's default.

Keymap bindings per preset: `TABLE` in [`src/keymap.rs`](../src/keymap.rs).

Research date: 2026-12-12.

## Windows Terminal / OpenSSH

| setting | value | source |
|---|---|---|
| copy_mode | WindowsTerminal (select + Ctrl+C copies, Ctrl+V pastes, right-click menu). Docs: `copyOnSelect` default false (selection persists, right-click copies); `experimental.rightClickContextMenu` default false, Preview only (right-click pastes when off). Rift keeps the spec'd right-click menu. | https://learn.microsoft.com/en-us/windows/terminal/customize-settings/interaction |
| cursor style | Bar (`cursorShape` default `bar`) | https://learn.microsoft.com/en-us/windows/terminal/customize-settings/profile-appearance |
| cursor_blink | not set, no source | - |
| bell | Sound (`bellStyle` default `audible`) | https://learn.microsoft.com/en-us/windows/terminal/customize-settings/profile-advanced |
| keymap | WindowsTerminal | https://learn.microsoft.com/en-us/windows/terminal/customize-settings/actions |

OpenSSH (ssh.exe) is a CLI without its own terminal, so it has no terminal presets. It uses the host terminal (Windows Terminal), so this preset applies.

## MobaXterm

| setting | value | source |
|---|---|---|
| copy_mode | not set, no source (docs list "Use the right mouse button for pasting" as a Terminal setting, default not stated; Shift+Insert pastes) | https://mobaxterm.mobatek.net/documentation.html |
| cursor style | not set, no source | - |
| cursor_blink | not set, no source | - |
| bell | not set, no source | - |
| keymap | MobaXterm | https://mobaxterm.mobatek.net/documentation.html |

## Royal TS

| setting | value | source |
|---|---|---|
| copy_mode | not set, no source (Terminal plugin has "Mouse Paste Enabled" and "Selection Mode", defaults not stated) | https://github.com/royalapplications/docs/blob/main/src/r2023/royalts/reference/connections/terminal-rebex.md |
| cursor style | not set, no source | - |
| cursor_blink | not set, no source (option exists, default not stated) | https://github.com/royalapplications/docs/blob/main/src/r2023/royalts/reference/connections/terminal-rebex.md |
| bell | not set, no source ("Disable Bell" option exists, default not stated) | same |
| keymap | RoyalTs (V3 help is the only official shortcut table found; V6+ shortcuts are user-editable under View > Options > Keyboard Shortcuts) | https://content2.royalapplications.com/Help/RoyalTS/V3/ui_keyboardshortcuts.htm |

## PuTTY

| setting | value | source |
|---|---|---|
| copy_mode | Putty (default "Compromise" mouse mode: right button pastes, middle extends selection; auto-copy on select is an option, default not stated) | https://the.earth.li/~sgtatham/putty/latest/htmldoc/Chapter4.html |
| cursor style | not set, no source (block/underline/vertical line selectable, default not stated on page) | https://the.earth.li/~sgtatham/putty/latest/htmldoc/Chapter4.html |
| cursor_blink | not set, no source | - |
| bell | Sound ("Make default system alert sound" is the default) | https://the.earth.li/~sgtatham/putty/latest/htmldoc/Chapter4.html |
| keymap | Putty (almost no shortcuts, see `src/keymap.rs`) | same |

## XPipe

| setting | value | source |
|---|---|---|
| copy_mode | not set, no source (XPipe has no integrated terminal) | https://docs.xpipe.io/ |
| cursor style | not set, no source | - |
| cursor_blink | not set, no source | - |
| bell | not set, no source | - |
| keymap | not set, no source (falls back to default WindowsTerminal) | - |

## tmux user

| setting | value | source |
|---|---|---|
| copy_mode | not set, no source (tmux has its own copy mode, `prefix [` / `prefix ]`; no mouse defaults documented in the bindings table) | https://man.openbsd.org/tmux.1 |
| cursor style | not set, no source | - |
| cursor_blink | not set, no source | - |
| bell | not set, no source | - |
| keymap | Tmux (prefix `ctrl-b`) | https://man.openbsd.org/tmux.1 |

## Rift as it is

| setting | value | source |
|---|---|---|
| all settings | unchanged, Rift's own defaults (Windows Terminal keymap) | - |
