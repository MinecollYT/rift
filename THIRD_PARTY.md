# Third-party software

Rift is licensed under PolyForm Strict 1.0.0 (see `LICENSE`). It links
the crates below, each under its own license. No GPL or AGPL code is included.

## Direct dependencies

| Crate | Version | License | Source |
|---|---|---|---|
| gpui-pre (imported as `gpui`) | 0.3.16 | Apache-2.0 | https://github.com/zed-industries/zed |
| gpui-pre-platform (imported as `gpui_platform`) | 0.3.16 | Apache-2.0 | https://github.com/zed-industries/zed |
| gpui-component | 0.13.0 | Apache-2.0 | https://github.com/longbridge/gpui-kit |
| gpui-kit-assets | 0.13.0 | Apache-2.0, bundled Lucide icons under ISC | https://github.com/longbridge/gpui-kit |
| alacritty_terminal | 0.26.0 | Apache-2.0 | https://github.com/alacritty/alacritty |
| russh | 0.66.1 | Apache-2.0 | https://github.com/warp-tech/russh |
| tokio | 1.54.2 | MIT | https://github.com/tokio-rs/tokio |
| ureq | 3.6.0 | MIT OR Apache-2.0 | https://github.com/algesten/ureq |
| rustls | 0.23.49 | Apache-2.0 OR ISC OR MIT | https://github.com/rustls/rustls |
| keyring / keyring-core | 4.2.0 / 1.1.0 | MIT OR Apache-2.0 | https://github.com/open-source-cooperative/keyring-rs |
| rust-i18n | 4.2.4 | MIT | https://github.com/longbridge/rust-i18n |
| serde, serde_json, toml | 1.0.230, 1.0.157, 1.2.3 | MIT OR Apache-2.0 | https://github.com/serde-rs |
| anyhow, semver, uuid, zeroize, rand | 1.0.105, 1.0.28, 1.29.3, 1.9.2, 0.10.5 | MIT OR Apache-2.0 | crates.io |
| sha1, sha2, hmac, base64 | 0.11.0, 0.11.3, 0.13.0, 0.23.1 | MIT OR Apache-2.0 | https://github.com/RustCrypto |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib | https://github.com/rust-windowing/raw-window-handle |
| windows, windows-sys, windows-registry | 0.101.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| embed-resource (build) | 3.0.12 | MIT | https://github.com/nabijaczleweli/rust-embed-resource |
| resvg, ico (icon tool only, feature `icon-tool`) | 0.51.0, 0.6.0 | Apache-2.0 OR MIT, MIT | https://github.com/linebender/resvg |
| tempfile (tests only) | 3.27.0 | MIT OR Apache-2.0 | https://github.com/Stebalien/tempfile |

Only the GPUI framework crates are used from the Zed repository. Zed's GPL
terminal crates (`terminal`, `terminal_view`) are not used or copied.

## Transitive dependencies

About 850 crates in the full lockfile (fewer in the Windows build). Their licenses are all permissive:
MIT, Apache-2.0 (with or without LLVM exception), BSD-2-Clause, BSD-3-Clause,
ISC, Zlib, Unicode-3.0, Unlicense, 0BSD, BSL-1.0, CC0-1.0 and MPL-2.0
(`option-ext`, file-level copyleft, used unmodified). `self_cell` is
dual-licensed Apache-2.0 OR GPL-2.0-only; Rift uses it under Apache-2.0.
The full list with every license text is generated at release time by
`scripts/third-party-notices.ps1` and installed as `THIRD_PARTY_LICENSES.txt`
next to `rift.exe` (together with this file and `LICENSE.txt`).
19 crates ship no license file in their package (for example `russh`,
`accesskit`, `taffy`, `lyon_*`, `rust-i18n-*`). For those the generator
names the copyright holders from the upstream repository's LICENSE,
COPYRIGHT or AUTHORS file (or the Cargo authors) next to the license id,
and the standard license text appears in the same file.

## Bundled assets

| Asset | Version | License | Source |
|---|---|---|---|
| Lucide icons in `assets/icons/` (all SVGs except `rift-logo*.svg`) | 1.43.0 | ISC | https://github.com/lucide-icons/lucide |

The SVGs are copied unmodified from the Lucide set that gpui-kit-assets
bundles and are compiled into `rift.exe`. ISC License, Copyright (c) 2026
Lucide Icons and Contributors: Permission to use, copy, modify, and/or
distribute this software for any purpose with or without fee is hereby
granted, provided that the above copyright notice and this permission notice
appear in all copies. THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR
DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE.

## Copied code

None yet. Code taken from termy (MIT) or gpui-terminal (MIT/Apache-2.0) gets
a header comment naming origin and license, and an entry here.
