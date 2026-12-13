<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Rift logo"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>An SSH connection manager and terminal for Windows 11.</b><br>
Native, GPU-rendered, written in Rust. One small exe, no Electron, no cloud.</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="Latest release"></a>
  <a href="https://github.com/MinecollYT/rift/actions/workflows/ci.yml"><img src="https://github.com/MinecollYT/rift/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="License: PolyForm Strict 1.0.0"></a>
</p>

<!--
  Screenshots: docs/screenshots/, 1280x800, light and dark variants, fake
  example.com data from examples/demo_server.rs. hero-image.png uses the
  "Image" window background with a generated gradient.
  Animations: docs/animations/, 960 px wide GIFs recorded from the running app.
-->
<img src="docs/screenshots/hero-image.png" alt="Rift with an image as window background: connection list in folders, two tabs, a split pane with fastfetch, a log and htop">

<div align="center">

### Download

**[Rift-Setup.exe from the latest release](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · installs per user, no admin rights

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~290 ms</h3>cold start to first frame<br><sub>with 500 connections in 20 folders</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>key login at 50 ms latency<br><sub>OpenSSH for Windows: ~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>secrets in config files<br><sub>Windows Credential Manager only</sub></td>
    <td align="center" width="25%"><h3>0</h3>telemetry, accounts<br>or cloud<br><sub>only an update check, can be turned off</sub></td>
  </tr>
</table>

## Why Rift

- **It starts fast and stays out of the way.** One native exe, no runtime, no web view. Nothing slow
  runs on the startup path.
- **It keeps secrets where Windows keeps them.** Passwords, passphrases and imported keys live in
  Windows Credential Manager. The config holds host names, not credentials.
- **It is strict about host keys.** Unknown keys are shown before you trust them, changed keys block
  the connection. There is no switch to turn that off.
- **It fits the keys you already know.** Start from a Windows Terminal, MobaXterm, Royal TS, PuTTY or
  tmux-style preset and change any binding.

## Features

### Connections

<img src="docs/animations/connect.gif" width="100%" alt="Double-click on web-01, the unknown host key dialog shows the fingerprint, Trust and connect, password prompt, then the shell prompt and fastfetch">

- Sidebar with folders and subfolders, color tags (9 colors) and a search box that filters as you
  type and keeps the folder path of each match.
- Icons for connections and folders: about 240 to pick from (Lucide symbols plus OS and service logos
  like Debian, Proxmox, Docker or PostgreSQL), searchable in English and German, tinted with the
  color tag. Sidebar and tabs show them.
- Double-click or Enter opens a connection in a new tab, Shift+Enter opens it in a split next to the
  current pane. "Open all" on a folder opens every connection in it as tabs.
- Right-click menu: open, open in split, edit (F2), duplicate, delete (Del), new connection, new
  folder, edit folder (name and icon), change icon. Deleting a folder moves its content up one level, no connection is lost.
- Connection fields: name, host, port, credentials, folder, color tag, note, startup command (runs
  after login) and keepalive interval.
- Macros: saved commands per connection, per folder or global, typed into the session from the tab
  bar, the right-click menu, Ctrl+Shift+M or their own shortcut, with placeholders ({host}, {user},
  {input:...}) and optionally sent to several sessions at once.
- The tab opens in the same click and shows "Connecting to ..." until the shell is ready. A dropped
  session shows the reason and a Reconnect button.

<table>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/connections-dark.png"><img src="docs/screenshots/connections.png" alt="Connection editor with host, port, own credentials and key login"></picture><br><b>Connection editor</b><br>Use a saved identity or own credentials just for this connection.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/host-key-dark.png"><img src="docs/screenshots/host-key.png" alt="Unknown host key dialog with the SHA-256 fingerprint"></picture><br><b>Host key check</b><br>Unknown keys ask first, changed or revoked keys block.</td>
  </tr>
</table>

### Identities

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/identities-dark.png"><img src="docs/screenshots/identities.png" alt="Identities page with a key file identity, an SSH agent identity and a saved password identity"></picture>

- An identity is a reusable login: a user name plus password, private key or SSH agent. Connections
  pick one, or use their own user name and login method.
- Passwords: saved in Windows Credential Manager or asked on every connect.
- Keys: import a file, paste a key (OpenSSH or PEM), generate an Ed25519 key, or point to a key file
  on disk (only the path is stored). Optional saved passphrase. Copy the public key with one click.
- SSH agent: Windows OpenSSH agent or Pageant, optionally limited to one public key.
- An empty user name is asked on connect. Identities can be edited, duplicated and deleted; the page
  shows how many connections use each one.
- Optional "Remember unlocked keys": a key unlocked once stays decrypted in memory until Rift closes,
  so later connects skip the passphrase prompt. Off by default, never written to disk.

### Terminal, tabs and splits

<img src="docs/animations/split.gif" width="100%" alt="Splitting a pane right and down with the keyboard, htop and df in the new panes, then moving focus back to the left pane">

- Tabs and split panes in any layout (split right, split down), move focus and resize panes with the
  keyboard, duplicate a tab, go to tab 1 to 9.
- 256 colors and truecolor, wide and non-ASCII text (umlauts, CJK, emoji), full-screen programs like
  vim and htop, scrollback, zoom per pane, full screen (F11).
- Copy and paste in Windows Terminal style (select, Ctrl+Shift+C / V, Ctrl+C without a selection is
  SIGINT, right-click menu) or PuTTY style (select copies, right-click pastes).
- Font family, size and line height, cursor style (bar, block, underline) and blinking, scrollback
  length, bell (off, flash, sound).

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/hero-dark.png"><img src="docs/screenshots/hero.png" alt="Two tabs, the active one split into a web server and a database pane"></picture>

### Look

<img src="docs/animations/background.gif" width="100%" alt="Settings: window background switched from Solid to Image, blur and dim sliders moved, then the terminal on the new background">

- Light, dark or follow Windows. Accent color: Rift purple or your own.
- Window background: Mica, Acrylic, Solid, or an image of your choice (PNG, JPEG, WebP) with blur and
  dim sliders. Rift keeps a copy of the image in its config folder.
- Windows 11 style menus and popups with keyboard navigation and shortcut hints.

### Keyboard presets

<img src="docs/animations/keymap.gif" width="100%" alt="Settings > Keyboard: the shortcut preset switched from Windows Terminal to MobaXterm and then to tmux, the bindings below change">

- Presets: Windows Terminal (default), MobaXterm, Royal TS, PuTTY and tmux (Ctrl+B prefix,
  sequences like `ctrl-b c`). What each preset sets and where the values come from:
  [docs/presets.md](docs/presets.md).
- Every shortcut can be changed or unbound; your changes stay on top of the preset. Clashes are
  shown, changed bindings can be reset one by one.

### Profiles and settings

<img src="docs/animations/sidebar.gif" width="100%" alt="Typing in the sidebar search filters the connections, then switching from the Work profile to Home and back">

- Profiles: separate sets of folders, identities and connections, for example work and home. Switch
  from the sidebar; create, rename, duplicate and delete in Settings > Profiles.
- Settings pages: Appearance, Terminal, Connections, Identities, Keyboard, Profiles, Storage, Updates,
  About. A search box finds any setting, and each page can be reset with one click.
- Defaults for new connections (port, user, keepalive), connect timeout, close confirmation with open
  sessions.
- Config folder: `%APPDATA%\Rift`, any folder you pick (Rift moves the files), or portable mode.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-dark.png"><img src="docs/screenshots/settings.png" alt="Settings > Connections with defaults for new connections, connect timeout, remember unlocked keys and close confirmation"></picture>

### Welcome page

<img src="docs/animations/welcome.gif" width="100%" alt="Welcome page: Customize, coming from MobaXterm, teal accent, scroll to keys and storage, Get started">

- On first start: pick the tool you come from (Windows Terminal / OpenSSH, MobaXterm, Royal TS, PuTTY,
  XPipe, tmux) and Rift sets shortcuts, copy and paste, cursor and bell to match.
- Customize language, theme, accent color, font and size with a live preview, tick existing keys from
  `%USERPROFILE%\.ssh` and the running SSH agent to turn them into identities, choose the config
  folder.
- Everything is preselected: Enter applies, Esc skips. It can be reopened in Settings > About.

### Updates, install, languages

- **Signed updates**: Rift checks GitHub Releases and only installs a release whose signature and hash
  match (see [Security model](#security-model)). The check can be turned off.
- **Installer** for the current user, or **portable mode**: a `rift.portable` file next to `rift.exe`
  keeps the config next to the exe.
- **English and German**, following the Windows display language or set by hand.

## Performance

**Start.** Measured with the release build on the development PC (Windows 11): cold start to the
first painted frame with **500 connections in 20 folders** takes **about 260 ms** (median of 11
runs). About 11 ms of that is Rift's own code, the rest is Direct3D and GPU driver setup inside
GPUI. Nothing slow runs on the startup path (no network, no key decryption, no disk scan); the
update check starts 5 s later in the background. Start `rift.exe` from a console to see the
`first frame after N ms` line.

**Idle.** About 0.3 to 0.6 % of one CPU core and 22 to 25 MB private working set, with 0 to 5
open sessions. The cursor only blinks in the active window.

**Typing and output.** Typed keys go to the network without waiting for the terminal parser;
echo round trip over loopback is about 70 µs. Output is parsed at about 100 MiB/s off the UI
thread and drawn with the next frame.

All numbers, before/after and how to reproduce: [docs/perf.md](docs/perf.md).

**Connect.** The tab opens in the click that starts the connection. With 50 ms network latency a
password login takes about 370 ms and an Ed25519 key login about 435 ms until the shell is ready
(OpenSSH for Windows: about 540 ms for the key login, most of it process start). What makes the
difference:

- Happy eyeballs (RFC 8305): IPv6 and IPv4 addresses are tried in parallel with a 250 ms stagger, so
  a host whose IPv6 address does not answer no longer waits 2 s per address.
- The terminal request and the shell request are sent together, which saves one round trip.
- RSA keys try `rsa-sha2-512` right away instead of waiting for the server's algorithm list.
- Modern key exchange first (ML-KEM hybrid, curve25519), no SHA-1 groups.
- Key decoding and the passphrase KDF run off the network threads, so one slow key does not stall
  other sessions.

Details, method and all numbers: [docs/perf-connect.md](docs/perf-connect.md).

## Install

Download `Rift-Setup-<version>.exe` from the [Releases](https://github.com/MinecollYT/rift/releases)
page and run it. It installs per user to `%LOCALAPPDATA%\Programs\Rift` without admin rights (the
folder can be changed). Uninstalling keeps your settings unless you tick "remove settings".

The installer has no Authenticode signature yet, so SmartScreen warns on the first download. Check the
release signature instead, as described under [Security model](#security-model).

Requires Windows 11 (x64).

## Default shortcuts

Windows Terminal preset. The default never takes plain Ctrl+letter keys away from the shell. All
bindings can be changed in Settings > Keyboard.

| Action | Keys |
|---|---|
| New tab / duplicate tab | Ctrl+Shift+T / Ctrl+Shift+D |
| Close pane | Ctrl+Shift+W |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Go to tab 1 to 8 | Ctrl+Alt+1 to 8 |
| Split right / down | Alt+Shift++ / Alt+Shift+- |
| Move focus between panes | Alt+Arrow |
| Resize pane | Alt+Shift+Arrow |
| Copy / paste | Ctrl+Shift+C / Ctrl+Shift+V |
| Zoom in / out / reset | Ctrl++ / Ctrl+- / Ctrl+0 |
| Scroll page up / down | Ctrl+Shift+PageUp / PageDown |
| Fullscreen | F11 |
| Settings | Ctrl+, |

In the sidebar: Enter opens, Shift+Enter opens in a split, F2 edits, Del deletes.

## Security model

- **Secrets never touch disk or logs.** Passwords, key passphrases and imported private keys live in
  Windows Credential Manager (DPAPI, bound to your Windows user). The config files hold no secrets, so
  a leaked config exposes host names only. Config files are written atomically.
- **Host keys are checked strictly** against `%USERPROFILE%\.ssh\known_hosts` (shared with OpenSSH,
  including hashed entries, `@revoked` and `[host]:port`). Unknown hosts show the fingerprint and ask
  before trusting. A changed key (also a changed key type) or a revoked key blocks the connection
  before authentication, shows the old and new fingerprint and writes nothing. There is no
  "accept all" option.
- **Unlocked keys stay locked by default.** "Remember unlocked keys" is opt-in; with it on, decrypted
  keys are held in memory only, until Rift exits, and are dropped when you turn it off.
- **A broken config is never overwritten silently.** A hand-edited or truncated file is renamed to
  `*.bad-<timestamp>` and the app starts with an error banner.
- **Signed updates.** Rift checks GitHub Releases over HTTPS (can be turned off). Each release ships
  the installer plus a small manifest `rift-release <version> <sha256 of installer>` signed with an
  ed25519 key (`ssh-keygen -Y sign`, namespace `rift-release`). The public key is built into the
  binary. Rift verifies signature and hash, requires a strictly newer version (no downgrade) and runs
  nothing otherwise. You can verify a download yourself with `ssh-keygen -Y verify`; the public key is
  `RELEASE_PUBKEY` in `src/update.rs`.
- The release signing key stays on the maintainer's PC, never in the repo or CI.

## Privacy

Rift collects nothing and has no accounts. Besides your own SSH connections, the only network access
is the update check against GitHub Releases, which can be turned off in Settings.

## FAQ

<details>
<summary><b>Can I import my sessions from PuTTY, MobaXterm or Windows Terminal?</b></summary>

Not yet. The welcome page takes over the keyboard preset and copy behavior of the tool you come from,
and it can pick up existing keys from `%USERPROFILE%\.ssh`. Connections have to be added by hand.

</details>

<details>
<summary><b>Does Rift use my existing <code>known_hosts</code> and keys?</b></summary>

Yes. Host keys are read from and written to `%USERPROFILE%\.ssh\known_hosts`, the same file OpenSSH
uses. Key files are used in place (only the path is stored), and the Windows OpenSSH agent and Pageant
work as identities.

</details>

<details>
<summary><b>Where is my config, and can I sync it?</b></summary>

`%APPDATA%\Rift` by default, or any folder you pick in Settings > Storage, or next to the exe in
portable mode. The files contain no secrets, so a synced folder is fine; secrets stay in the Credential
Manager of each PC.

</details>

<details>
<summary><b>Can I use Rift at work?</b></summary>

See [License](#license). Rift is for private persons only. Use at work or in a company needs a
separate written agreement with the author.

</details>

## Status and known limitations

Rift is young. Covered by automated tests: config handling, host key logic, the SSH client against an
in-process server, terminal emulation, signed update verification.

Limits:

- Windows 11 x64 only. No Authenticode signature (SmartScreen warning).
- `cargo audit` reports no vulnerabilities, only 7 "unmaintained" notices for transitive crates pulled
  in by GPUI (`instant`, `paste`, `rustls-pemfile`, `ttf-parser`, `zbus_names`, `zvariant`,
  `zvariant_derive`).
- Not in v1: SFTP, port forwarding, jump hosts, local shells, cloud sync, import from other tools.

## Building from source

You need Windows 11, the stable Rust toolchain (rustup picks it from `rust-toolchain.toml`) and the
MSVC Build Tools with a Windows SDK. Building for your own personal use is fine. Distributing builds
or modified versions is not allowed (see [License](#license)).

```
cargo build --release
cargo test
```

`cargo run --example echo_server` starts a local SSH test server on port 2222 (password `test`) for
trying the terminal. `cargo run --example demo_server` is the server behind the screenshots: it
listens on 127.0.0.2 to 127.0.0.5 port 22, accepts any user with password `test` or any key, and
answers a few commands (`fastfetch`, `htop`, `df -h`, ...). `scripts\release.ps1 -Version x.y.z`
builds the installer (Inno Setup), signs it and publishes a release; it is run by the maintainer only,
`-DryRun` stops before publishing.

## Credits

Built on [GPUI](https://www.gpui.rs/), [gpui-component](https://github.com/longbridge/gpui-kit),
[russh](https://github.com/warp-tech/russh), [alacritty_terminal](https://github.com/alacritty/alacritty)
and many other open source crates. Licenses and sources: [THIRD_PARTY.md](THIRD_PARTY.md); the
installer adds every license text as `THIRD_PARTY_LICENSES.txt`. Rift copies no code from GPL or AGPL
projects. The look is inspired by [Arke](https://github.com/Koimsurai/Arke) and rebuilt from scratch.

## License

[PolyForm Strict 1.0.0](LICENSE): personal use only. You may not change or redistribute the code or
the program. All other rights reserved. Commercial use is possible only by separate written agreement;
contact the author via [GitHub](https://github.com/MinecollYT).

## AI Disclaimer

Rift is made with Claude but tested by a normal human :)
