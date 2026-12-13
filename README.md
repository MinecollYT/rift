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

<img src="docs/screenshots/hero-image.png" alt="Rift with an image as window background: connection list in folders, two tabs, a split pane with fastfetch, a log and htop">

<div align="center">

### Download

**[Rift-Setup.exe from the latest release](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · installs per user, no admin rights

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~260 ms</h3>cold start to first frame<br><sub>with 500 connections in 20 folders</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>key login at 50 ms latency<br><sub>OpenSSH for Windows: ~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>secrets in config files<br><sub>Windows Credential Manager only</sub></td>
    <td align="center" width="25%"><h3>0</h3>telemetry, accounts<br>or cloud<br><sub>only an update check, can be turned off</sub></td>
  </tr>
</table>

## Why Rift

- **It is fast, measurably.** About 260 ms to the first frame with 500 connections, a key login
  about 100 ms faster than OpenSSH at 50 ms latency, and about 0.5 % CPU when idle. See
  [Performance](#performance).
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
- Right-click menu: open, open in split right or below, edit (F2), duplicate, delete (Del), new connection, new
  folder, edit folder (name and icon), change icon. Deleting a folder moves its content up one level, no connection is lost.
- Connection fields: name, host, port, credentials, folder, color tag, note, startup command (runs
  after login) and keepalive interval.
- Macros: saved commands per connection, per folder or global, typed into the session from the tab
  bar, the right-click menu, Ctrl+Shift+M or their own shortcut, with placeholders ({host}, {user},
  {input:...}) and optionally sent to several sessions at once. Per macro "Ask before running" shows
  the final text and the target sessions and waits for Run.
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
- Agent forwarding (`ssh -A`): per connection, off by default, only to the target (never to jump
  hosts). Root on that server can use your keys while you are connected; the editor warns. Profile
  and ssh config imports never turn it on.
- An empty user name is asked on connect. Identities can be edited, duplicated and deleted; the page
  shows how many connections use each one.
- Optional Windows Hello lock: saved passwords and keys need Windows Hello (face, fingerprint or PIN)
  again after N idle minutes, a Windows lock or sleep. Off by default. It protects against someone
  at your unlocked PC, not against malware running as you.
- Key files on network shares and network drives are refused by default (opening them could send
  your Windows credentials to that server); a setting allows trusted shares.
- Optional "Remember unlocked keys": a key unlocked once stays decrypted in memory until Rift closes,
  so later connects skip the passphrase prompt. Off by default, never written to disk.

### Terminal, tabs and splits

<img src="docs/animations/split.gif" width="100%" alt="Splitting a pane right and down with the keyboard, htop and df in the new panes, then moving focus back to the left pane">

- Tabs and split panes in any layout (split right, split down), move focus and resize panes with the
  keyboard, duplicate a tab, go to tab 1 to 9.
- Mix anything in one tab: SSH and local terminals, RDP desktops, SFTP/FTP file panels and the
  tools, each in its own pane with its own title. Open any of them in a split (sidebar menu,
  palette, the + dropdown).
- Docking: drag a tab, or a pane by its header, onto a pane and drop it on a side (split there) or
  the middle (next to it). Drop a pane on the tab bar for its own tab, on another tab to join it.
  Drag dividers to resize (double-click: 50/50), maximize a pane inside its tab (Ctrl+Shift+Z),
  swap panes from the palette. Sessions keep running while they move.
- 256 colors and truecolor, wide and non-ASCII text (umlauts, CJK, emoji), full-screen programs like
  vim and htop, scrollback, zoom per pane, full screen (F11).
- Search output and scrollback (Ctrl+Shift+F): match case, regular expressions, a match count, all
  matches highlighted.
- Copy and paste in Windows Terminal style (select, Ctrl+Shift+C / V, Ctrl+C without a selection is
  SIGINT, right-click menu) or PuTTY style (select copies, right-click pastes).
- Font family, size and line height, cursor style (bar, block, underline) and blinking, scrollback
  length, bell (off, flash, sound).
- Session logs like PuTTY: per connection or for all sessions, start and stop from the tab's
  right-click menu, plain text (colors stripped) or raw. Rift's own login prompts never reach the
  log, but echoed input does. A logging tab shows a pulsing red dot (static with Windows
  animations off; also on the pane header in a split), its tooltip names the file.
- Highlighting rules: words or regular expressions in a color of your choice (error, warning, ok
  preset). Display only, copy and search see the plain text.
- Shell integration (OSC 133, the standard also used by VS Code, Windows Terminal and iTerm2): a
  colored bar left of each command (green ok, red error), exit code and duration on hover, the
  command pinned at the top while you scroll through its long output, Ctrl+Up / Ctrl+Down jumps
  between prompts, copy a command or its output (right-click, palette or a key), a command history
  picker (Ctrl+Shift+R; Enter inserts, Shift+Enter runs; in memory only), and a notification when a
  long command (default 10 s) finishes while its tab is out of view. Per connection Off, Automatic
  (Rift sends a small one-line script into the session after login for bash, zsh and fish; nothing is
  written on the server, it also turns on follow-folder) or Manual (lines to copy into `.bashrc`,
  `.zshrc`, `config.fish`). Shells that already send the marks (starship, VS Code setup) need nothing.
  Local PowerShell tabs can turn it on too; cmd is not supported.
- Server widgets for the active tab: CPU with history, RAM and swap, load, disks, network, uptime
  and OS, plus your own command widgets, in the sidebar or a status bar. Read over the open SSH
  connection, nothing to install on the server. Each built-in widget has its own refresh interval
  (1 s to 5 min); due values share one command per tick.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/hero-dark.png"><img src="docs/screenshots/hero.png" alt="Two tabs, the active one split into a web server and a database pane"></picture>

### Command palette, quick connect, windows and local shells

- Command palette (Ctrl+Shift+P in every preset): fuzzy search over connections, macros, tab and pane
  actions, settings pages, import/export, theme and language. Typing `user@host` offers to connect.
- Quick connect: type `user@host:port` in the field above the sidebar search (Ctrl+Shift+N) and
  press Enter. Same host key check and prompts as saved connections; the tab offers "Save as
  connection". The last 10 targets are kept (no secrets).
- `ssh://` links: optional, off by default (Settings > Connections). A link never connects on its
  own, it asks first and offers a matching saved connection. A running Rift receives the link.
- Drag a tab or pane out of the window into its own window, or onto another Rift window. The
  session keeps running. Also in the right-click menus and the palette. Terminals and RDP move
  between windows; file panels, tools and settings stay in their window.
- Local shell tabs: PowerShell 7, Windows PowerShell, cmd, every WSL distro and your own profiles
  (program, arguments, start folder, environment). Ctrl+Shift+L opens the default one; splits,
  search, highlighting and copy/paste work as in SSH tabs.

### Jump hosts, port forwarding and files

- Jump hosts (ProxyJump), also chained. Every hop checks its own host key and logs in with its own
  identity. A deleted or broken jump host shows a warning icon with the reason.
- Port forwarding per connection: local (`-L`), remote (`-R`) and dynamic SOCKS5 (`-D`).
- File panel for SSH tabs (Ctrl+Shift+E): SFTP over the same login, next to the terminal. Browse,
  sort, rename, delete, new folder, chmod, upload by drag and drop, download, transfer queue with
  progress and cancel. Uploads go to a `.rift-part` file first, so a failed upload never destroys
  the old file.
- SFTP connections as file-only tabs: the full SSH login (keys, agent, jump hosts, host key check),
  no terminal. Quick connect with `sftp://`. Permissions dialog (also recursive), owner and group
  columns, toolbar with a follow-folder toggle.
- FTPS (explicit and implicit) and plain FTP as file-only tabs. Plain FTP warns first (always, once
  per run or never, plus "do not ask again for this connection"). FTPS certificates can be pinned
  (lenient or strict mode).
- Open a remote file in your editor: Rift uploads it again on save and asks first if the server copy
  changed. Only plain text types go to the default app, everything else opens in Notepad.
- Optional: the file panel follows the shell's current folder (OSC 7; Rift shows the line to add to
  your shell, it never changes the server).

### Remote desktop (RDP)

- RDP connections open as tabs, with Rift's own client (IronRDP): TLS and NLA/CredSSP, user, password
  and domain from identities or own credentials, fit to the tab (the remote desktop follows the tab
  size) or a fixed size.
- The server certificate is checked like an SSH host key: unknown asks with its fingerprint, a
  changed one blocks.
- Keyboard (including Win key and AltGr) and mouse go to the remote desktop while it has focus;
  Ctrl+Alt+Home gives the keyboard back to Rift, Ctrl+Alt+Del is a button. Text clipboard both
  ways. RDP tabs can move to their own window.
  top of the remote one.
### Keys and tools

- Key manager (Settings > Identities): every key in `~/.ssh`, in identities and in the agent, with
  type, bits, SHA256/MD5 fingerprints and randomart.
- Generate Ed25519, ECDSA or RSA keys, change passphrase or comment, add to the agent, create an
  identity.
- Convert like PuTTYgen: PuTTY `.ppk` (v2, v3) to OpenSSH and back, PEM/PKCS#8 to OpenSSH, public
  key as OpenSSH or RFC 4716. The PuTTY import converts `.ppk` keys on request.
- Copy a public key to a server (like `ssh-copy-id`) over an open tab, without duplicates.
- Tools tab: port check (lists and ranges), TCP and ICMP ping, DNS lookup, password generator (the
  clipboard is cleared after 30 s). Optional reachability dots in the sidebar.

### Import and sharing

- Import from `~/.ssh/config` (with Include, Host patterns, ProxyJump, and LocalForward/RemoteForward/
  DynamicForward as port forwards when ticked in the preview) and from PuTTY sessions, with
  a preview of what is imported and what is skipped and why.
- Import straight from installed MobaXterm, WinSCP and XPipe (no export file): SSH, SFTP, RDP, FTP
  and FTPS sessions with their folders, key files and jump hosts (gateways, tunnels). Passwords are
  never read; Rift asks on the first connect. The menu entries only show when the app's data is found.
- Export a profile to a file to share it, optionally encrypted with a password (Argon2id +
  XChaCha20-Poly1305) and optionally with saved secrets. Importing shows what would run on its own
  (startup commands, port forwards, jump hosts, agent forwarding) and turns it off unless you allow
  it.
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
- Shortcuts (actions and macros) are typed (`ctrl-alt-d`, also `Strg+Alt+D`) or recorded with the
  keyboard button next to the field: press the keys, a second key within a second makes a
  sequence. Ctrl+Alt shortcuts that type a character on your layout (AltGr, e.g. `ctrl-alt-q` is
  `@` on German keyboards) get a warning, since the character wins in the terminal.

### Profiles and settings

<img src="docs/animations/sidebar.gif" width="100%" alt="Typing in the sidebar search filters the connections, then switching from the Work profile to Home and back">

- Profiles: separate sets of folders, identities and connections, for example work and home. Switch
  from the sidebar; create, rename, duplicate and delete in Settings > Profiles.
- Settings pages: Appearance, Terminal, Local shells, Connections, Widgets, Identities, Keyboard, Macros,
  Profiles, Storage, Updates, About. A search box finds any setting, and each page can be reset
  with one click.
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
- Asks once whether to turn on shell integration (Off preselected, with what it does and that
  it sends a small script into the session).
- Everything is preselected: Enter applies, Esc skips. It can be reopened in Settings > About.

### Updates, install, languages

- **Signed updates**: Rift checks GitHub Releases and only installs a release whose signature and hash
  match (see [Security model](#security-model)). The check can be turned off.
- **Installer** for the current user, or **portable mode**: a `rift.portable` file next to `rift.exe`
  keeps the config next to the exe.
- **English and German**, following the Windows display language or set by hand.

## Performance

Release build on Windows 11, medians:

| | |
|---|---|
| Cold start to first frame, 500 connections in 20 folders | **~260 ms** (Rift's own code: ~11 ms) |
| Key login at 50 ms latency until the shell is ready | **~435 ms** (OpenSSH for Windows: ~540 ms) |
| Password login at 50 ms latency | **~370 ms** |
| Host whose IPv6 address does not answer | **~265 ms** instead of a 2 s timeout |
| Echo round trip, key to screen buffer | **~66 µs**, keys never wait for the terminal |
| Output throughput | **~100 MiB/s**, parsed off the UI thread, drawn with the next frame |
| Idle with 5 open sessions | **~0.5 %** of one CPU core, **~25 MB** private memory |
| Installer | **9 MiB**, one exe, no runtime to install |

How: nothing slow on the startup path, the tab opens in the same click as the connect, happy
eyeballs (RFC 8305) for IPv6/IPv4, terminal and shell requests sent together, RSA without waiting
for the server's algorithm list, key decryption off the network threads, and the cursor only
blinks in the active window.

All numbers and how to reproduce them: [docs/benchmarks.md](docs/benchmarks.md).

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
| Command palette | Ctrl+Shift+P |
| Quick connect | Ctrl+Shift+N |
| New local shell tab | Ctrl+Shift+L |
| File panel | Ctrl+Shift+E |
| Maximize / restore pane | Ctrl+Shift+Z |
| Previous / next command (shell integration) | Ctrl+Up / Ctrl+Down |
| Command history | Ctrl+Shift+R |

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
- **Shell integration types only a fixed script.** In Automatic mode Rift sends one fixed line from
  the binary (no user data or server output interpolated) into SSH terminal sessions only (never SFTP,
  FTP or RDP), only after the login shell reported itself as bash, zsh or fish, only before you typed
  anything, never when a startup command is set and never when the shell already sends OSC 133 marks.
  Nothing is written on the server. Off is the default. Command lines seen through it are kept in
  memory for the history picker and never logged. The snippet carries a random per-session nonce;
  reported command lines and history entries need it, so server output or a nested shell cannot
  plant commands in the history. History entries are single-line, without control or invisible
  bidi characters, and are inserted with bracketed paste. Windows notifications leave the command
  out unless you turn that on.
- The release signing key stays on the maintainer's PC, never in the repo or CI.

## Privacy

Rift collects nothing and has no accounts. Besides your own SSH connections, the only network access
is the update check against GitHub Releases, which can be turned off in Settings.

## FAQ

<details>
<summary><b>Can I import my sessions from PuTTY, MobaXterm or Windows Terminal?</b></summary>

Yes: PuTTY, MobaXterm, WinSCP, XPipe and `~/.ssh/config` (the sidebar's profile menu or the command
palette, "Import from ..."). The welcome page offers it for the tool you come from when it finds
that tool's sessions. A preview shows what is imported and what is skipped; passwords are not taken over.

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
- Built but not yet clicked through by hand in the running app: everything added on 2026-12-13
  (palette, quick connect, windows, local shells, file panel, key manager, tools, logging,
  highlighting, agent forwarding, Windows Hello). Automated tests cover their logic.
- Shell integration: not yet clicked through by hand; zsh and fish snippets are untested against real
  shells (bash and PowerShell were run). A command's mark is dropped when narrowing the window cuts off the
  marked cell.
- File panel: no folder upload/download yet. RDP: not yet tested by hand against a Windows host with NLA.
- Import from Royal TS and mRemoteNG: not yet (they need export files). No cloud sync (by design).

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
answers a few commands (`fastfetch`, `htop`, `df -h`, ...).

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
