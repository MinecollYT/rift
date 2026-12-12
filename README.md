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
  Screenshots. Every image has a light and a dark variant, all taken at the
  same window size (1280x800), fake example.com data only. Planned files in
  docs/screenshots/ (until they exist, the references below point to the
  current terminal.png and host-key.png):
    hero.png / hero-dark.png              main window: folders with color tags, several tabs, a split pane
    connections.png / connections-dark.png  connection editor next to the sidebar
    identities.png / identities-dark.png    identities page: imported key, key file, agent
    settings.png / settings-dark.png        settings page (appearance, terminal, keyboard)
    welcome.png / welcome-dark.png          first-run welcome page
    host-key.png / host-key-dark.png        unknown host key dialog with fingerprint
-->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/hero-dark.png">
  <img src="docs/screenshots/hero.png" alt="Rift with the connection list grouped in folders and a terminal tab showing colors and wide text">
</picture>

<div align="center">

### Download

**[Rift-Setup.exe from the latest release](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · installs per user, no admin rights

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~290 ms</h3>cold start to first frame<br><sub>with 500 connections in 20 folders</sub></td>
    <td align="center" width="25%"><h3>0</h3>secrets in config files<br><sub>Windows Credential Manager only</sub></td>
    <td align="center" width="25%"><h3>0</h3>"accept all" for host keys<br><sub>a changed key always blocks</sub></td>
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

<table>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/connections-dark.png"><img src="docs/screenshots/connections.png" alt="Connection list in folders and a terminal tab"></picture><br><b>Connections and folders</b><br>Folders, color tags, notes, search, and "Open all" to open a whole folder as tabs.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/host-key-dark.png"><img src="docs/screenshots/host-key.png" alt="Unknown host key dialog with the SHA-256 fingerprint"></picture><br><b>Host key checks</b><br>Shared <code>known_hosts</code> with OpenSSH. Unknown keys ask first, changed keys block.</td>
  </tr>
</table>

- **Connections**: add, edit, duplicate, delete, folders, search. Fields: name, host, port, user,
  identity, folder, color tag, note, startup command, keepalive.
- **Profiles**: separate sets of folders, identities and connections (`profiles\<name>.toml`),
  switchable from the sidebar, for example work and home.
- **Identities**: keys imported into Windows Credential Manager (import a file or paste, or generate
  ed25519, optional passphrase), key files (only the path is stored), and SSH agents (Windows OpenSSH
  agent, Pageant). Copy the public key with one click.
- **Terminal**: tabs and split panes, 256 colors and truecolor, scrollback, search, zoom, wide and
  non-ASCII text (umlauts, CJK, emoji), full-screen programs like vim and htop. A reconnect button
  appears when a session drops.
- **Copy and paste**: Windows Terminal style by default (select, then Ctrl+Shift+C; Ctrl+C without a
  selection sends SIGINT; right-click menu), switchable to PuTTY style (select copies, right-click
  pastes).
- **Keyboard**: every shortcut can be changed, starting from a preset. Conflicts are shown. What each
  preset sets and where the values come from: [docs/presets.md](docs/presets.md).
- **Settings**: language, theme, accent color, terminal font, size, line height, cursor, scrollback,
  bell, defaults for new connections, timeouts, close confirmation, update check, config folder.
- **English and German**, following the system language or set by hand.
- **Welcome page** on first start: pick the tool you come from, the look, existing keys and where the
  config lives. Everything is preselected, Enter accepts.
- **Signed updates**: Rift checks GitHub Releases and only installs a release whose signature and hash
  match (see [Security model](#security-model)).
- **Installer** for the current user, or **portable mode**: a `rift.portable` file next to `rift.exe`
  keeps the config next to the exe.

## Performance

Measured with the release build on the development PC (Windows 11): cold start to the first painted
frame with **500 connections in 20 folders** takes **about 290 ms** (median of 5 runs: 255, 270, 288,
292, 320 ms). Nothing slow
runs on the startup path (no network, no key decryption, no disk scan); the update check starts 5 s
later in the background. Start `rift.exe` from a console to see the `first frame after N ms` line.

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
| Find | Ctrl+Shift+F |
| Zoom in / out / reset | Ctrl++ / Ctrl+- / Ctrl+0 |
| Scroll page up / down | Ctrl+Shift+PageUp / PageDown |
| Fullscreen | F11 |
| Settings | Ctrl+, |

## Security model

- **Secrets never touch disk or logs.** Passwords, key passphrases and imported private keys live in
  Windows Credential Manager (DPAPI, bound to your Windows user). The config files hold no secrets, so
  a leaked config exposes host names only. Config files are written atomically.
- **Host keys are checked strictly** against `%USERPROFILE%\.ssh\known_hosts` (shared with OpenSSH).
  Unknown hosts show the fingerprint and ask before trusting. A changed key (also a changed key type)
  blocks the connection before authentication, shows the old and new fingerprint and writes nothing.
  There is no "accept all" option.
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
trying the terminal. `scripts\release.ps1 -Version x.y.z` builds the installer (Inno Setup), signs it
and publishes a release; it is run by the maintainer only, `-DryRun` stops before publishing.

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
