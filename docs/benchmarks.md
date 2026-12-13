# Benchmarks

Measured 2026-12-13 on Windows 11 (NVIDIA RTX 5070), release build (`lto = "fat"`,
`codegen-units = 1`, `panic = "abort"`), machine otherwise idle. Test data: portable config with
500 fake connections in 20 folders, update check off. Medians.

## Startup

| | |
|---|---|
| Process start to first painted frame, 500 connections | **~260 ms** (median of 11) |
| of that, Rift's own code | **~11 ms** |
| rest | Direct3D 11 device and window setup in GPUI and the GPU driver |

Nothing slow runs on the startup path: no network, no key decryption, no disk scan. The update
check starts 5 s later in the background, the SSH runtime only on the first connect.

## Connect

Time from "connect" to "shell ready". WAN = 50 ms round trip latency (emulated).

| Case | Rift | OpenSSH for Windows 9.5 |
|---|---|---|
| localhost, password | **2.1 ms** | |
| localhost, Ed25519 key | **2.9 ms** | ~44 ms (mostly process start) |
| 50 ms latency, password | **371 ms** | |
| 50 ms latency, Ed25519 key | **435 ms** | ~540 ms |
| 50 ms latency, RSA key | **435 ms** | |
| `localhost` by name, IPv6 not answering | **265 ms** | waits for the IPv6 timeout |
| Other tabs stalled while one tab unlocks an encrypted key | **max 17 ms** | |

- The tab opens in the click that starts the connection.
- Happy eyeballs (RFC 8305): IPv6 and IPv4 are tried in parallel with a 250 ms stagger.
- Terminal and shell requests go out together, one round trip less.
- RSA keys try `rsa-sha2-512` at once instead of waiting for the server's algorithm list.
- Modern key exchange first (ML-KEM hybrid, curve25519), no SHA-1 groups.
- Key decoding and the passphrase KDF run off the network threads.
- Optional (off by default): keep unlocked keys in memory until exit, so the second connect skips
  the passphrase and the ~185 ms KDF.

## Typing and output

| | |
|---|---|
| Echo round trip over loopback (key to echo parsed) | **~66 µs** |
| Key press waiting for the terminal during heavy output | **0** (bytes go out before the parser lock) |
| Output through session and parser | **~99 MiB/s** |
| Parser alone, `yes` / colored output | 93 / 110 MiB/s |
| Snapshot of a 200x50 colored screen | 138 µs |
| Output on screen | with the next vsync, steady 60 fps under heavy output (2.4 ms paint per frame) |

## Idle

7 instances side by side, connected to `examples/demo_server.rs`, 20 s settle, then 60 s. CPU in %
of one core.

| Scenario | CPU | Private working set |
|---|---|---|
| no session, window in background | 0.31 % | 21.7 MB |
| 1 session, background | 0.57 % | 23.9 MB |
| 5 sessions, background | 0.44 % | 25.2 MB |
| 5 sessions, minimized | 0.52 % | 25.2 MB |

The cursor only blinks in the active window. What remains is GPUI's vsync thread.

## Size

| | |
|---|---|
| `rift.exe` | 24.3 MiB, no VC++ runtime needed |
| Installer | 9.0 MiB |

## How to reproduce

1. `cargo build --release` and `cargo build --release --example demo_server`.
2. A folder with a copy of `rift.exe`, an empty `rift.portable`, a `config.toml`
   (`[settings] check_updates = false`) and `profiles/default.toml` with 500 fake connections.
   Start `rift.exe` with `USERPROFILE` pointing to a temp folder whose `.ssh/known_hosts` holds the
   demo server's host key (`testdata/keys/ed25519_plain`).
3. Startup: `rift.exe` prints `first frame after N ms` to stderr.
4. Idle: sample `TotalProcessorTime` before and after 60 s and `WorkingSetPrivate` from
   `Win32_PerfRawData_PerfProc_Process`.
5. Typing and output: `cargo test --release -- --ignored --nocapture data_path_timing term_timing
   lock_wait_timing`.
6. Connect: `cargo test --config 'profile.dev.package."*".opt-level=3' -- --ignored --nocapture
   connect_timing` (in-process test server, optional 25 ms proxy each way for the WAN numbers).
