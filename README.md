# Rift

Fast, native SSH connection manager and terminal for Windows 11, written in
Rust with [GPUI](https://www.gpui.rs/). One small exe: a list of connections, a
place for SSH keys and a tabbed terminal. No Electron, no telemetry, no cloud.

![Connection list and a terminal tab showing colors and wide text](docs/screenshots/terminal.png)

## Features

- **Connections:** add, edit, duplicate, delete, folders, search. Fields: name,
  host, port, user, identity, folder, color tag, note, startup command,
  keepalive. "Open all" on a folder opens every connection as a tab.
- **Identities:** keys imported into Windows Credential Manager (import or
  generate ed25519, optional passphrase), key files (only the path is stored),
  and SSH agents (Windows OpenSSH agent, Pageant).
- **Terminal:** tabs and split panes, 256 colors and truecolor, scrollback,
  search, zoom, wide and non-ASCII text (umlauts, CJK, emoji), vim/htop work.
  Reconnect button when a session drops.
- **Copy/paste:** Windows Terminal style by default (select + Ctrl+Shift+C,
  Ctrl+C without selection sends SIGINT, right-click menu), switchable to PuTTY
  style (select copies, right-click pastes).
- **Profiles:** separate sets of folders, identities and connections
  (`profiles\<name>.toml`), switchable from the sidebar. Handy for work vs. home.
- **Settings:** language (English, German, system), theme, accent color,
  terminal font, size, line height, cursor, scrollback, bell, defaults for new
  connections, timeouts, close confirmation, update check, config folder.
- **Shortcuts:** fully remappable, starting from a preset (Windows Terminal,
  MobaXterm, Royal TS, PuTTY, tmux-style prefix). Conflicts are shown.
- **First-run welcome page:** pick where you come from, look, existing keys
  and storage. Everything is preselected, Enter accepts.
- **Portable mode:** a `rift.portable` file next to `rift.exe` keeps the config
  next to the exe.

![Unknown host key dialog](docs/screenshots/host-key.png)

## Install

Download `Rift-Setup-<version>.exe` from the
[Releases](https://github.com/MinecollYT/rift/releases) page and run it. It
installs per user to `%LOCALAPPDATA%\Programs\Rift` without admin rights (the
folder is selectable). Uninstalling keeps your settings unless you tick
"remove settings".

The installer has no Authenticode signature yet, so SmartScreen warns on first
download. Check the release signature instead (see Security model).

Requires Windows 11 (x64).

### Build from source

Needs the stable Rust toolchain and the MSVC Build Tools with a Windows SDK.

```
cargo build --release
```

`scripts\release.ps1 -Version x.y.z` builds the installer (Inno Setup), signs
it and publishes a release. It is run by the maintainer only; `-DryRun` stops
before publishing.

## Default shortcuts (Windows Terminal preset)

| Action | Keys |
|---|---|
| New tab / close pane | Ctrl+Shift+T / Ctrl+Shift+W |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Go to tab 1 to 8 | Ctrl+Alt+1 to 8 |
| Split right / down | Alt+Shift++ / Alt+Shift+- |
| Move focus between panes | Alt+Arrow |
| Resize pane | Alt+Shift+Arrow |
| Copy / paste | Ctrl+Shift+C / Ctrl+Shift+V |
| Find | Ctrl+Shift+F |
| Zoom in / out / reset | Ctrl++ / Ctrl+- / Ctrl+0 |
| Scroll page up / down | Ctrl+Shift+PageUp / PageDown |
| Fullscreen | F11 |
| Settings | Ctrl+, |

The default never takes plain Ctrl+letter keys away from the shell. All
bindings can be changed in Settings > Keyboard.

## Security model

- **Secrets never touch disk or logs.** Passwords, key passphrases and
  imported private keys live in Windows Credential Manager (DPAPI, bound to
  your Windows user). The config files hold no secrets, so a leaked config
  exposes host names only. Config files are written atomically.
- **Host keys are checked strictly** against `%USERPROFILE%\.ssh\known_hosts`
  (shared with OpenSSH). Unknown hosts show the fingerprint and ask before
  trusting. A changed key (also a changed key type) blocks the connection
  before authentication, shows old and new fingerprint and writes nothing.
  There is no "accept all" option.
- **A broken config is never overwritten silently.** A hand-edited or
  truncated file is renamed to `*.bad-<timestamp>` and the app starts with an
  error banner.
- **Signed updates.** Rift checks GitHub Releases over HTTPS (can be turned
  off). Each release ships the installer plus a small manifest
  `rift-release <version> <sha256 of installer>` signed with an ed25519 key
  (`ssh-keygen -Y sign`, namespace `rift-release`). The public key is built into
  the binary. Rift verifies signature and hash, requires a strictly newer
  version (no downgrade) and runs nothing otherwise. You can verify a download
  yourself with `ssh-keygen -Y verify`; the public key is `RELEASE_PUBKEY` in
  `src/update.rs`.
- The release signing key stays on the maintainer's PC, never in the repo or CI.
- The only network access besides your SSH connections is the update check.

## Performance

Measured with the release build on the development PC (Windows 11): cold start
to the first painted frame with **500 connections in 20 folders** takes
**about 290 ms** (median of 5 runs: 255, 270, 288, 292, 320 ms). Nothing slow runs on
the startup path (no network, no key decryption, no disk scan); the update
check starts 5 s later in the background. Start `rift.exe` from a console to
see the `first frame after N ms` line.

## Status / known limitations

Rift is young. Covered by automated tests: config handling, host key logic,
the SSH client against an in-process server, terminal emulation, signed update
verification.

Limits:

- Windows 11 x64 only. No Authenticode signature (SmartScreen warning).
- `cargo audit` reports no vulnerabilities, only 7 "unmaintained" notices for
  transitive crates pulled in by GPUI (`instant`, `paste`, `rustls-pemfile`,
  `ttf-parser`, `zbus_names`, `zvariant`, `zvariant_derive`).
- Not in v1: SFTP, port forwarding, jump hosts, local shells, cloud sync,
  import from other tools.

## License

[PolyForm Noncommercial 1.0.0](LICENSE): free for personal and
non-commercial use. For commercial licensing, contact the author via
[GitHub](https://github.com/MinecollYT).

## Credits

Built on GPUI, gpui-component, russh, alacritty_terminal and many other open
source crates. Licenses and sources: [THIRD_PARTY.md](THIRD_PARTY.md). Rift
copies no code from GPL or AGPL projects.

## AI Disclaimer

Rift is made with Claude but tested by a normal human :)
