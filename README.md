<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Rift logo"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>A native connection manager for Windows 11: SSH, SFTP, FTP/FTPS, RDP and local shells.</b><br>
GPU-rendered, written in Rust. One small exe, no Electron, no cloud.</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="License: PolyForm Strict 1.0.0"></a>
</p>

<p align="center"><b>English</b> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/hero-light.png">
  <img src="docs/screenshots/hero.png" alt="Rift main window: connection folders in the sidebar with server widgets below, three tabs, the active one split into an SSH terminal showing fastfetch and the SFTP file panel of the same server">
</picture>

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

- **One window for every way into a machine.** SSH terminals, SFTP and FTP file panels, RDP
  desktops, local shells and small network tools, side by side in tabs and splits.
- **It is fast, measurably.** About 260 ms to the first frame with 500 connections and a key login
  about 100 ms faster than OpenSSH at 50 ms latency. See [Performance](#performance).
- **It keeps secrets where Windows keeps them.** Passwords, passphrases and imported keys live in
  Windows Credential Manager. The config holds host names, not credentials.
- **It is strict about host keys.** Unknown keys are shown before you trust them, changed keys block
  the connection. There is no switch to turn that off.
- **It fits the tools you already know.** Import from `~/.ssh/config`, PuTTY, MobaXterm, WinSCP and
  XPipe, and start from a Windows Terminal, MobaXterm, Royal TS, PuTTY or tmux shortcut preset.

## Features

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/animations/connect-hostkey.gif"><img src="docs/screenshots/connect.png" alt="Opening web-01: the unknown host key dialog shows the SHA256 fingerprint of 127.0.0.2:22 with Cancel and Trust and connect"></a><br><b>Connect</b><br>The tab opens in the same click; an unknown host key shows its fingerprint first. <a href="docs/animations/connect-hostkey.gif">Watch the animation</a>.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/connection-editor.png" alt="Connection editor for web-02: protocol SSH with a short hint, host, port, saved identity, folder, color tag and icon, jump host bastion and a local port forward 8080 to 127.0.0.1:80"><br><b>Connection editor</b><br>SSH, SFTP, FTP, FTPS and RDP, with jump hosts and port forwards.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-gutter.png" alt="Terminal with a colored bar left of each command: green for ls, git pull, uptime and df, red for cat /etc/shadow which failed with Permission denied"><br><b>Command blocks</b><br>Green bar for success, red for a failed command; exit code and duration on hover.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-sticky.png" alt="Scrolled into the long output of journalctl, the command line stays pinned at the top with Exit 0 on the right"><br><b>Sticky command header</b><br>The command stays on top while you scroll through its output.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-history.png" alt="Command history picker over the terminal, listing journalctl -u nginx -n 80, df -h, uptime, cat /etc/shadow, git pull and ls -la, with the hint Enter: insert at the prompt, Shift+Enter: run"><br><b>Command history</b><br>Ctrl+Shift+R lists past commands; Enter inserts, Shift+Enter runs.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/file-permissions-light.png" alt="Light theme: SFTP tab of the shop files connection in /var/www/shop with size, modified, permissions, owner and group columns, and the permissions dialog for deploy.sh with octal 750, read/write/execute checkboxes and owner and group dropdowns"><br><b>File panel</b><br>SFTP, FTP and FTPS next to the terminal or in their own tab.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/rdp.png" alt="RDP tab for office-pc asking for user name and password, with Cancel and Connect"><br><b>Remote desktop</b><br>Rift's own RDP client; the server certificate is checked like a host key.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/docking.png" alt="The web-01 terminal pane being dragged over the file panel; the right half of the target pane is highlighted as the drop zone"><br><b>Docking</b><br>Drop tabs and panes on any side of a pane, or into their own window.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/key-manager.png" alt="Settings > Identities: the deploy key identity, and the SSH keys list with one key expanded: type, comment, SHA256 and MD5 fingerprints, file, randomart and buttons to copy, save as RFC 4716 or PuTTY, change passphrase or comment, add to agent and copy to server"><br><b>Key manager</b><br>Every key with fingerprints and randomart; generate, convert, copy to a server.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/macro-confirm.png" alt="Confirm dialog Run Restart nginx? typed into web-01 and web-02, showing both lines with an Enter symbol at the end of each, Cancel and Run"><br><b>Macros</b><br>Saved commands for one or several sessions, shown exactly before they run.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/settings-widgets.png" alt="Settings > Widgets: CPU 2 s, RAM 10 s, Disks 1 min, Load 10 s, Network 2 s, Uptime 1 min and System 5 min, each with a place (sidebar or status bar), an on/off switch and arrows to reorder"><br><b>Server widgets</b><br>CPU, RAM, disks, network and more, read over the open SSH connection.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/import-preview.png" alt="Import from MobaXterm preview: four sessions (SSH, RDP, FTP and one in Work / Lab) will be imported, one VNC session is skipped because Rift has no VNC; saved passwords are not imported"><br><b>Import</b><br>From ssh config, PuTTY, MobaXterm, WinSCP and XPipe, with a preview.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/command-palette.png" alt="Command palette over the main window listing Connect entries for every saved connection with their hosts and Connect in split right entries"><br><b>Command palette</b><br>Fuzzy search over connections, macros, tab actions and settings.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/welcome.png" alt="Welcome page, Customize view: where are you coming from (Windows Terminal), import connections from ~/.ssh/config, language, theme, accent color, terminal font and font size with a live preview"><br><b>Welcome page</b><br>Pick the tool you come from and Rift matches its shortcuts and copy and paste.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-port-check.png" alt="Tools tab, port check of 127.0.0.2 for 22, 80, 443, 3306, 5432 and 8080: 22 open (ssh), the others closed"><br><b>Port check</b><br>Lists and ranges, open, closed and filtered with service names.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-passphrase.png" alt="Password generator in passphrase mode: six capitalized words with a digit, about 68 bits of entropy"><br><b>Password and passphrase generator</b><br>The clipboard is cleared again after 30 s (configurable).</td>
  </tr>
</table>

- **Connections**: SSH, SFTP, FTP, FTPS and RDP in folders with color tags and icons, sorted by name
  or by drag and drop, chained jump hosts, local, remote and SOCKS5 port forwards.
- **Terminal**: tabs and splits, truecolor, scrollback search, highlighting rules, session logs, and
  local shells (PowerShell, cmd, WSL).
- **Shell integration**: command blocks via OSC 133, jump between prompts, a notification when a long
  command finishes.
- **Files**: SFTP, FTP and FTPS panels with a transfer queue, safe uploads, permissions, edit in your
  own editor, follow the shell's folder.
- **Remote desktop**: RDP with TLS and NLA, fit to the tab, full keyboard, text clipboard both ways.
- **Docking and windows**: any content in any pane, drag to split or join, tear-off windows.
- **Tools**: port check, TCP and ICMP ping, DNS lookup, password and passphrase generator.
- **Keys and identities**: reusable logins, a PuTTYgen-style key manager, `.ppk` conversion,
  `ssh-copy-id`, Windows OpenSSH agent or Pageant, opt-in agent forwarding.
- **Macros**: per connection, folder or global, with placeholders and an optional confirm step.
- **Server widgets**: Linux server stats in the sidebar or status bar, nothing to install on the
  server.
- **Import and sharing**: from ssh config, PuTTY, MobaXterm, WinSCP and XPipe; profile export,
  optionally encrypted.
- **Quick connect and shortcuts**: `user@host` from a field or the palette, opt-in `ssh://` links, five
  shortcut presets, every key rebindable.
- **Look and settings**: light, dark, accent color, Mica, Acrylic or an image background, profiles,
  portable mode, ten UI languages.

[All features in detail](#all-features) · [Default shortcuts](#default-shortcuts) · [Security model](#security-model)

## All features

Click an area to expand it.

<details>
<summary><b>Connections and protocols</b></summary>

- Connection types: **SSH** (terminal), **SFTP** (file panel only), **FTP**, **FTPS** (explicit and
  implicit) and **RDP**. Local shells open from the + menu (see Terminal).
- Sidebar with folders and subfolders, color tags (9 colors) and a search box that filters as you
  type and keeps the folder path of each match.
- Sort by name or in your own order: drag connections and folders above, below or into a folder
  (Alt+Up/Down, "Move to folder..." in the right-click menu), with Undo in the toast. The order
  travels with profile export.
- Deleting a connection or folder shows a toast with Undo: the entry comes back in the same place
  with all its settings, a folder takes its content back, saved passwords and passphrases are kept
  until the toast is gone.
- Icons for connections and folders: about 240 to pick from (Lucide symbols plus OS and service logos
  like Debian, Proxmox, Docker or PostgreSQL), searchable in English and your UI language, tinted with the
  color tag. Sidebar and tabs show them.
- Double-click or Enter opens a connection in a new tab, Shift+Enter opens it in a split next to the
  current pane. "Open all" on a folder opens every connection in it as tabs.
- Right-click menu: open, open in split right or below, edit (F2), duplicate, delete (Del), new
  connection, new folder, edit folder (name and icon), change icon. Deleting a folder moves its
  content up one level, no connection is lost.
- Connection fields: name, host, port, credentials, folder, color tag, icon, note, startup command
  (runs after login), keepalive interval, jump host, port forwards, agent forwarding and shell
  integration mode. The editor shows a short hint per protocol and only the fields that protocol uses.
- Jump hosts (ProxyJump), also chained. Every hop checks its own host key and logs in with its own
  identity. A deleted or broken jump host shows a warning icon with the reason.
- Port forwarding per connection: local (`-L`), remote (`-R`) and dynamic SOCKS5 (`-D`).
- The tab opens in the same click and shows "Connecting to ..." until the shell is ready. A failed
  or dropped session shows the reason with Reconnect, Close and Edit connection.
- Optional reachability dots in the sidebar (Settings > Connections > Tools).

</details>

<details>
<summary><b>Terminal</b></summary>

- Tabs and split panes in any layout (split right, split down), move focus and resize panes with the
  keyboard, duplicate a tab, go to tab 1 to 8.
- 256 colors and truecolor, wide and non-ASCII text (umlauts, CJK, emoji), full-screen programs like
  vim and htop, scrollback, zoom per pane, full screen (F11).
- Search output and scrollback (Ctrl+Shift+F): match case, regular expressions, a match count, all
  matches highlighted.
- Copy and paste in Windows Terminal style (select, Ctrl+Shift+C / V, Ctrl+C without a selection is
  SIGINT, right-click menu) or PuTTY style (select copies, right-click pastes).
- Font family, size and line height, cursor style (bar, block, underline) and blinking, scrollback
  length, bell (off, flash, sound).
- Highlighting rules: words or regular expressions in a color of your choice (error, warning and ok
  presets). Display only, copy and search see the plain text.
- Session logs like PuTTY: per connection or for all sessions, start and stop from the tab's
  right-click menu, plain text (colors stripped) or raw. Rift's own login prompts never reach the
  log, but echoed input does. A logging tab shows a pulsing red dot (static with Windows animations
  off; also on the pane header in a split), its tooltip names the file.
- Local shell tabs: PowerShell 7, Windows PowerShell, cmd, every WSL distro and your own profiles
  (program, arguments, start folder, environment). Ctrl+Shift+L opens the default one; splits,
  search, highlighting and copy/paste work as in SSH tabs.

</details>

<details>
<summary><b>Shell integration</b></summary>

Shell integration uses OSC 133, the same marks VS Code, Windows Terminal and iTerm2 use, and turns
the output into command blocks:

- A colored bar left of each command (green ok, red error), exit code and duration on hover, a click
  on the bar selects the output.
- The command stays pinned at the top while you scroll through its long output; a click jumps to it.
- Ctrl+Up / Ctrl+Down jumps between prompts. Copy a command or its output from the right-click menu,
  the palette or a key.
- Command history picker (Ctrl+Shift+R): Enter inserts, Shift+Enter runs. Kept in memory only.
- Corrections for failed commands: after `gti status` a small `git status` appears next to the cursor.
  Tab or a click inserts it, Esc or typing on hides it; it never runs by itself. Worked out on your
  PC from built-in rules (inspired by [thefuck](https://github.com/nvbn/thefuck)), can be switched off.<br>
  <img src="docs/screenshots/command-fix.png" alt="Terminal of build-01: gti pull failed with command not found and has a red bar, next to the cursor of the new prompt a small box offers git pull with a Tab key hint" width="720">
- A notification when a long command (default 10 s) finishes while its tab is out of view; a click
  focuses the pane.
- Setup, globally and per connection: Automatic (default; Rift sends a small one-line script into the
  session after login for bash, zsh and fish; nothing is written on the server, it also turns on
  follow-folder), Off, or Manual (lines to copy into `.bashrc`, `.zshrc`, `config.fish`). Shells that
  already send the marks (starship, VS Code setup) need nothing. Local PowerShell tabs have it too,
  with a switch of their own; cmd is not supported.
  Automatic also covers the shell of another user that you open there with `sudo su -`, `sudo -i` or
  `su - user`.
  Bash before 4.4 does not report when a command starts, so in such a shell there is no command
  history, no corrections and no setup after a user switch.

</details>

<details>
<summary><b>Files: SFTP, FTP and FTPS</b></summary>

- File panel for SSH tabs (Ctrl+Shift+E): SFTP over the same login, next to the terminal.
- SFTP connections as file-only tabs: the full SSH login (keys, agent, jump hosts, host key check),
  no terminal. Quick connect with `sftp://`.
- FTPS (explicit and implicit) and plain FTP as file-only tabs. Plain FTP warns first (always, once
  per run or never, plus "do not ask again for this connection"). FTPS certificates can be pinned
  (lenient or strict mode).
- Browse, sort, rename, delete, new folder, upload by drag and drop, download, transfer queue with
  progress and cancel. Uploads go to a `.rift-part` file first, so a failed upload never destroys
  the old file.
- Permissions dialog (octal or checkboxes, setuid/setgid/sticky, also recursive for folders) with
  owner and group (SFTP), plus owner, group and permission columns. FTP uses `SITE CHMOD`. A
  recursive change never follows a link that was swapped in meanwhile.
- Toolbar with the common actions; on a narrow pane they move into an overflow menu.
- Open a remote file in your editor: Rift uploads it again on save and asks first if the server copy
  changed. Only plain text types go to the default app, everything else opens in Notepad.
- Follow folder: the panel follows the shell's current folder (OSC 7, toggle in the toolbar; Rift
  shows the line to add to your shell or sets it up with shell integration on Automatic).

</details>

<details>
<summary><b>Remote desktop (RDP)</b></summary>

- RDP connections open as tabs, with Rift's own client (IronRDP): TLS and NLA/CredSSP, user, password
  and domain from identities or own credentials, fit to the tab (the remote desktop follows the tab
  size) or a fixed size.
- The server certificate is checked like an SSH host key: unknown asks with its fingerprint, a
  changed one blocks.
- Keyboard (including Win key and AltGr) and mouse go to the remote desktop while it has focus;
  Ctrl+Alt+Home gives the keyboard back to Rift, Ctrl+Alt+Del is a button. Text clipboard both ways.

</details>

<details>
<summary><b>Docking and windows</b></summary>

- Any content in any pane: SSH and local terminals, RDP desktops, SFTP/FTP file panels, the tools
  and settings, each in its own pane with its own title. Open any of them in a split (sidebar menu,
  palette, the + dropdown).
- Drag a tab, or a pane by its header, onto a pane and drop it on a side (split there) or the middle
  (next to it). Drop a pane on the tab bar for its own tab, on another tab to join it. Drag dividers
  to resize (double-click: 50/50), maximize a pane inside its tab (Ctrl+Shift+Z), swap panes from
  the palette. Sessions keep running while they move.
- Tear-off windows: drag a tab or pane out of the window into its own window, or onto another Rift
  window (also in the right-click menus and the palette). Terminals and RDP move between windows;
  file panels, tools and settings stay in their window.

</details>

<details>
<summary><b>Tools</b></summary>

- Tools tab: port check (lists and ranges, with a notice to only scan your own hosts), TCP and ICMP
  ping, DNS lookup, password generator and passphrase generator (EFF word list).
- Copied passwords are removed from the clipboard after a set time (default 30 s, 0 = never).

</details>

<details>
<summary><b>Keys and identities</b></summary>

- An identity is a reusable login: a user name plus password, private key or SSH agent. Connections
  pick one, or use their own user name and login method. An empty user name is asked on connect.
- Passwords: saved in Windows Credential Manager or asked on every connect.
- Keys: import a file, paste a key (OpenSSH or PEM), generate one, or point to a key file on disk
  (only the path is stored). Optional saved passphrase. Copy the public key with one click.
- Key manager like PuTTYgen (Settings > Identities): every key in `~/.ssh`, in identities and in the
  agent, with type, bits, SHA256/MD5 fingerprints and randomart. Generate Ed25519, ECDSA or RSA
  keys, change passphrase or comment, add to the agent, create an identity.
- Convert: PuTTY `.ppk` (v2, v3) to OpenSSH and back, PEM/PKCS#8 to OpenSSH, public key as OpenSSH
  or RFC 4716. The PuTTY import converts `.ppk` keys on request.
- Copy a public key to a server (like `ssh-copy-id`) over an open tab, without duplicates.
- SSH agent: Windows OpenSSH agent or Pageant, optionally limited to one public key.
- Agent forwarding (`ssh -A`): per connection, off by default, only to the target (never to jump
  hosts). Root on that server can use your keys while you are connected; the editor warns. Profile
  and ssh config imports never turn it on.
- Optional "Remember unlocked keys": a key unlocked once stays decrypted in memory until Rift closes,
  so later connects skip the passphrase prompt. Off by default, never written to disk.

</details>

<details>
<summary><b>Macros</b></summary>

- Saved commands per connection, per folder or global, typed into the session from the tab bar, the
  right-click menu, the palette, Ctrl+Shift+M or their own shortcut.
- Placeholders (`{host}`, `{user}`, `{input:...}`), optionally sent to several sessions at once.
- "Ask before running" per macro: shows the exact text that will be typed, with Enter, trailing
  spaces and hidden characters made visible, and the target sessions, and waits for Run. Macros with
  control characters always ask.

</details>

<details>
<summary><b>Server widgets</b></summary>

- CPU with history, RAM and swap, load, disks, network, uptime and OS for the active tab's server,
  plus your own command widgets, in the sidebar or a status bar.
- Read over the open SSH connection, nothing to install on the server. Linux servers only.
- Each built-in widget has its own refresh interval (1 s to 5 min); due values share one command per
  tick. Only the active tab's server is polled, and only while Rift is not minimized.

</details>

<details>
<summary><b>Import and sharing</b></summary>

- Import from `~/.ssh/config` (with Include, Host patterns, ProxyJump, and LocalForward /
  RemoteForward / DynamicForward as port forwards when ticked in the preview) and from PuTTY
  sessions, with a preview of what is imported and what is skipped and why.
- Import straight from installed MobaXterm, WinSCP and XPipe (no export file): SSH, SFTP, RDP, FTP
  and FTPS sessions with their folders, key files and jump hosts (gateways, tunnels). Passwords are
  never read; Rift asks on the first connect. The menu entries only show when the app's data is
  found.
- Profile export to a file to share it, optionally encrypted with a password (Argon2id +
  XChaCha20-Poly1305) and optionally with saved secrets. Importing shows what would run on its own
  (startup commands, port forwards, jump hosts, agent forwarding) and turns it off unless you allow
  it.

</details>

<details>
<summary><b>Quick connect, links, command palette, shortcuts</b></summary>

- Command palette (Ctrl+Shift+P in every preset): fuzzy search over connections, macros, tab and pane
  actions, settings pages, import/export, theme and language. Typing `user@host` offers to connect.
- Quick connect: type `user@host:port` in the field above the sidebar search (Ctrl+Shift+N) and
  press Enter. Same host key check and prompts as saved connections; the tab offers "Save as
  connection". The last 10 targets are kept (no secrets).
- `ssh://` links: optional, off by default (Settings > Connections). A link never connects on its
  own, it asks first and offers a matching saved connection. A running Rift receives the link.
- Shortcut presets: Windows Terminal (default), MobaXterm, Royal TS, PuTTY and tmux (Ctrl+B prefix,
  sequences like `ctrl-b c`). What each preset sets and where the values come from:
  [docs/presets.md](docs/presets.md).
- Every shortcut can be changed or unbound; your changes stay on top of the preset. Clashes are
  shown, changed bindings can be reset one by one.
- Shortcuts (actions and macros) are typed (`ctrl-alt-d`, also `Strg+Alt+D`) or recorded with the
  keyboard button next to the field: press the keys, a second key within a second makes a sequence.
  Ctrl+Alt shortcuts that type a character on your layout (AltGr, e.g. `ctrl-alt-q` is `@` on German
  keyboards) get a warning, since the character wins in the terminal.

<img src="docs/animations/keymap.gif" width="100%" alt="Settings > Keyboard: the shortcut preset switched from Windows Terminal to MobaXterm and then to tmux, the bindings below change">

</details>

<details>
<summary><b>Look, profiles and settings</b></summary>

- Light, dark or follow Windows. Accent color: Rift purple or your own.
- Window background: Mica, Acrylic, Solid, or an image of your choice (PNG, JPEG, WebP) with blur and
  dim sliders. Rift keeps a copy of the image in its config folder.
- Windows 11 style menus and popups with keyboard navigation and shortcut hints. Numbers follow the
  UI language (`1,5` in German, `1.5` in English).
- Profiles: separate sets of folders, identities and connections, for example work and home. Switch
  from the sidebar; create, rename, duplicate and delete in Settings > Profiles.
- Settings pages: Appearance, Terminal, Local shells, Connections, Widgets, Identities, Keyboard,
  Macros, Profiles, Storage, Updates, About. A search box finds any setting, and each page can be
  reset with one click.
- Defaults for new connections (port, user, keepalive), connect timeout, close confirmation with open
  sessions.
- Config folder: `%APPDATA%\Rift`, any folder you pick (Rift moves the files), or portable mode.
- **Ten languages**: English, German, Spanish, French, Portuguese (Brazil), Russian, Chinese
  (Simplified and Traditional), Japanese and Korean, following the Windows display language or set
  by hand. All but English and German are AI translations that no native speaker has checked yet.

<img src="docs/animations/background.gif" width="100%" alt="Settings: window background switched from Solid to Image, blur and dim sliders moved, then the terminal on the new background">

</details>

<details>
<summary><b>Welcome page</b></summary>

- On first start: pick the tool you come from (Windows Terminal / OpenSSH, MobaXterm, Royal TS, PuTTY,
  XPipe, tmux) and Rift sets shortcuts, copy and paste, cursor and bell to match, and offers to
  import its connections.
- Customize language, theme, accent color, font and size with a live preview, tick existing keys from
  `%USERPROFILE%\.ssh` and the running SSH agent to turn them into identities, choose the config
  folder.
- Asks once about shell integration (Automatic preselected, with what it does and that it sends a
  small script into the session).
- Everything is preselected: Enter applies, Esc skips. It can be reopened in Settings > About.

</details>

## Default shortcuts

Windows Terminal preset. The default never takes plain Ctrl+letter keys away from the shell. All
bindings can be changed in Settings > Keyboard.

| Action | Keys |
|---|---|
| Command palette | Ctrl+Shift+P |
| Quick connect | Ctrl+Shift+N |
| New tab / duplicate tab | Ctrl+Shift+T / Ctrl+Shift+D |
| New local shell tab | Ctrl+Shift+L |
| Close pane | Ctrl+Shift+W |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Go to tab 1 to 8 | Ctrl+Alt+1 to 8 |
| Split right / down | Alt+Shift++ / Alt+Shift+- |
| Move focus between panes | Alt+Arrow |
| Resize pane | Alt+Shift+Arrow |
| Maximize / restore pane | Ctrl+Shift+Z |
| File panel | Ctrl+Shift+E |
| Copy / paste | Ctrl+Shift+C / Ctrl+Shift+V |
| Search | Ctrl+Shift+F |
| Run macro | Ctrl+Shift+M |
| Previous / next command (shell integration) | Ctrl+Up / Ctrl+Down |
| Command history | Ctrl+Shift+R |
| Zoom in / out / reset | Ctrl++ / Ctrl+- / Ctrl+0 |
| Scroll page up / down | Ctrl+Shift+PageUp / PageDown |
| Fullscreen | F11 |
| Settings | Ctrl+, |

In the sidebar: Enter opens, Shift+Enter opens in a split, F2 edits, Del deletes, Alt+Up/Down moves. In an RDP tab,
Ctrl+Alt+Home gives the keyboard back to Rift.

## Security model

- **Secrets never touch disk or logs.** Passwords, key passphrases and imported private keys live in
  Windows Credential Manager (DPAPI, bound to your Windows user). The config files hold no secrets, so
  a leaked config exposes host names only. Config files are written atomically.
- **Host keys are checked strictly** against `%USERPROFILE%\.ssh\known_hosts` (shared with OpenSSH,
  including hashed entries, `@revoked` and `[host]:port`). Unknown hosts show the fingerprint and ask
  before trusting. A changed key (also a changed key type) or a revoked key blocks the connection
  before authentication, shows the old and new fingerprint and writes nothing. There is no
  "accept all" option. RDP server certificates are checked the same way; FTPS certificates can be
  pinned.
- **Optional Windows Hello lock.** Saved passwords and keys need Windows Hello (face, fingerprint or
  PIN) again after N idle minutes, a Windows lock or sleep. Off by default. It protects against
  someone at your unlocked PC, not against malware running as you.
- **Key files on network paths are refused by default.** Opening a key on a share or network drive
  could send your Windows credentials to that server; a setting allows trusted shares.
- **Unlocked keys stay locked by default.** "Remember unlocked keys" is opt-in; with it on, decrypted
  keys are held in memory only, until Rift exits, and are dropped when you turn it off.
- **Nothing runs on its own from an import.** Shared profiles and imports show startup commands,
  port forwards, jump hosts and agent forwarding and turn them off unless you allow them; agent
  forwarding is never turned on by an import.
- **A broken config is never overwritten silently.** A hand-edited or truncated file is renamed to
  `*.bad-<timestamp>` and the app starts with an error banner.
- **Signed updates.** Rift checks GitHub Releases over HTTPS (can be turned off). Each release ships
  the installer plus a small manifest `rift-release <version> <sha256 of installer>` signed with an
  ed25519 key (`ssh-keygen -Y sign`, namespace `rift-release`). The public key is built into the
  binary. Rift verifies signature and hash, requires a strictly newer version (no downgrade) and runs
  nothing otherwise. You can verify a download yourself with `ssh-keygen -Y verify`; the public key is
  `RELEASE_PUBKEY` in `src/update.rs`.
  With "Install updates automatically" (on by default, only while the check is on) a new release is
  downloaded and verified in the background into `%LOCALAPPDATA%\Rift\updates`, a toast offers
  "Restart now", and otherwise it installs silently when you close Rift. Right before the installer
  runs, Rift locks the file and checks signature and hash again, so a file swapped on disk never runs.
  With the switch off, a toast offers the one-click install instead. Rift restarts on its own after
  "Restart now" or "Install and restart", never with admin rights.
- **Shell integration types only a fixed script.** In Automatic mode Rift sends one fixed line from
  the binary (no user data or server output interpolated) into SSH terminal sessions only (never SFTP,
  FTP or RDP), only after the login shell reported itself as bash, zsh or fish, never when a startup
  command is set and never when the shell already sends OSC 133 marks. What you type during those
  first moments is held in memory (at most 64 KiB, never logged) and follows unchanged once the shell
  is ready, so it cannot mix with the script. If that does not work out, your input goes out after a
  few seconds without a setup; Ctrl+C skips the wait. A login that asks for a password or anything
  else gets no script. If the screen shows no prompt after a failed setup, only the first line of your
  input is sent, without Enter, and Rift says so.
  The shell of another user (`sudo su -`, `sudo -i`, `su - user`) gets the script too, but only at
  an empty line that looks like a shell prompt, never at the question for the password. What you
  type until then, the password included, goes straight to the server and is neither held nor
  logged. That shell gets a nonce of its own that is void once you leave it, and of such commands
  only root's go into the history.
  Nothing is written on the server. Automatic is the default; you can turn it off on the welcome page,
  in the settings and per connection. Command lines seen through it are kept in
  memory for the history picker and never logged. The snippet carries a random per-session nonce;
  reported command lines and history entries need it, so server output or a nested shell cannot
  plant commands in the history.
  (Bash before 4.4 gets no history for that reason.)
  History entries are single-line, without control or invisible
  bidi characters, and are inserted with bracketed paste. Windows notifications leave the command
  out unless you turn that on.
- The release signing key stays on the maintainer's PC, never in the repo or CI.

## Privacy

Rift collects nothing and has no accounts. Besides your own connections, the only network access is
the update check against GitHub Releases, which can be turned off in Settings.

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

Portable mode: a `rift.portable` file next to `rift.exe` keeps the config next to the exe.

The installer has no Authenticode signature yet, so SmartScreen warns on the first download. Check the
release signature instead, as described under [Security model](#security-model).

Requires Windows 11 (x64).

## FAQ

<details>
<summary><b>Can I import my sessions from PuTTY, MobaXterm or WinSCP?</b></summary>

Yes: PuTTY, MobaXterm, WinSCP, XPipe and `~/.ssh/config` (the sidebar's profile menu or the command
palette, "Import from ..."). The welcome page offers it for the tool you come from when it finds
that tool's sessions. A preview shows what is imported and what is skipped; passwords are not taken
over.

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
in-process server, SFTP and FTP/FTPS against local test servers, terminal emulation and command
blocks, imports, profile sharing, signed update verification. Opt-in integration tests run SSH,
SFTP, FTP/FTPS, RDP, key and import paths against real OpenSSH, vsftpd, xrdp and puttygen in Docker,
and the shell integration in real bash, zsh and fish. Every view was checked in three
screenshot audit rounds (English and German, light and dark).

Limits:

- Windows 11 x64 only. No Authenticode signature (SmartScreen warning).
- Most features added on 2026-12-13 (palette, quick connect, windows, local shells, file panel, SFTP
  tabs, key manager, tools, logging, highlighting, agent forwarding, Windows Hello, RDP, docking,
  shell integration), the sidebar drag and drop order and Undo for delete (2026-12-14) have
  automated tests for their logic but are not yet clicked through by hand against real servers.
- RDP: not yet tested by hand against a Windows host with NLA. No audio, drive redirection, RD
  Gateway or Kerberos; text clipboard only. Against xrdp (no NLA) a wrong password ends on xrdp's
  own login screen, so Rift cannot show it as an auth error (with Windows and NLA it does).
- Shell integration: a command's mark is dropped when narrowing the window cuts off the marked cell.
  bash does not report the command line itself, so Rift reads it from the screen; with a wrong locale
  on the server a wrapped line can come out cut off.
- File panel: no folder upload or download yet.
- Splits and tabs to the same server open their own SSH connection each.
- Import from Royal TS and mRemoteNG: not yet (they need export files). No cloud sync (by design).
- `cargo audit` reports no vulnerabilities. It warns about transitive crates only: unmaintained
  `atomic-polyfill`, `instant`, `paste`, `pin-utils`, `rustls-pemfile`, `ttf-parser`, `zbus_names`,
  `zvariant`, `zvariant_derive` (mostly via GPUI), and unsoundness notices for `heapless` 0.7 (via
  IronRDP's smart card support).

## Building from source

You need Windows 11, the stable Rust toolchain (rustup picks it from `rust-toolchain.toml`) and the
MSVC Build Tools with a Windows SDK. Building for your own personal use is fine. Distributing builds
or modified versions is not allowed (see [License](#license)).

```
cargo build --release
cargo test
```

Test servers for trying things out:

- `cargo run --example echo_server` starts a local SSH test server on port 2222 (password `test`).
- `cargo run --example demo_server` is the server behind the screenshots: it listens on 127.0.0.2
  to 127.0.0.5 port 22, accepts any user with password `test` or any key, answers a few commands
  (`fastfetch`, `htop`, `df -h`, `git pull`, ...) with shell integration marks, feeds the server
  widgets and serves a small fake web root over SFTP.
- `scripts/audit-tour.ps1 -Out <folder> -Readme` rebuilds the README screenshots with a demo profile
  in an isolated portable config (dev-only `audit-tour` feature, never in release builds). With
  `-Lang de` it takes the German images for `docs/screenshots/de/`. Without
  `-Readme` it captures every view for a visual check.
- `scripts/docker-tests.ps1` runs the integration tests against real OpenSSH, vsftpd, xrdp and
  puttygen in Docker (opt-in, needs Docker, about 1 min; removes its containers afterwards).

## Credits

Built on [GPUI](https://www.gpui.rs/), [gpui-component](https://github.com/longbridge/gpui-kit),
[russh](https://github.com/warp-tech/russh), [alacritty_terminal](https://github.com/alacritty/alacritty),
[IronRDP](https://github.com/Devolutions/IronRDP) and many other open source crates. Licenses and
sources: [THIRD_PARTY.md](THIRD_PARTY.md); the installer adds every license text as
`THIRD_PARTY_LICENSES.txt`; Settings > About opens the license files. Rift copies no code from GPL or AGPL projects. The look is inspired by
[Arke](https://github.com/Koimsurai/Arke) and rebuilt from scratch.

## License

[PolyForm Strict 1.0.0](LICENSE): personal use only. You may not change or redistribute the code or
the program. All other rights reserved. Commercial use is possible only by separate written agreement;
contact the author via [GitHub](https://github.com/MinecollYT).

## AI Disclaimer

Rift is made with Claude but tested by a normal human :)
