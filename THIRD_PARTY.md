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
| russh-sftp | 4.0.0 | Apache-2.0 | https://github.com/AspectUnk/russh-sftp |
| suppaftp | 13.1.0 | MIT OR Apache-2.0 | https://github.com/veeso/suppaftp |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 (Mozilla root list) | https://github.com/rustls/webpki-roots |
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
| libunftp, unftp-sbe-fs, unftp-core (tests only) | 0.27.1, 0.4.2, 0.1.2 | Apache-2.0 | https://github.com/bolcom/libunftp |
| rcgen, async-trait (tests only) | 0.14.12, 0.1.92 | MIT OR Apache-2.0 | https://github.com/rustls/rcgen, https://github.com/dtolnay/async-trait |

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
| Lucide icons in `assets/icons/` (all SVGs directly in that folder except `rift-logo*.svg`) | 1.43.0 | ISC | https://github.com/lucide-icons/lucide |
| Simple Icons logos in `assets/icons/brands/` (all except `windows.svg`) | 16.40.0 (npm `simple-icons`) | CC0-1.0, exceptions below | https://github.com/simple-icons/simple-icons |
| EFF short wordlist 1 in `assets/wordlists/eff_short_wordlist_1.txt` (password generator passphrase mode), unmodified | 2016 | CC BY 3.0 (Electronic Frontier Foundation) | https://www.eff.org/dice |

The SVGs are copied unmodified from the Lucide set that gpui-kit-assets
bundles and are compiled into `rift.exe`. ISC License, Copyright (c) 2026
Lucide Icons and Contributors: Permission to use, copy, modify, and/or
distribute this software for any purpose with or without fee is hereby
granted, provided that the above copyright notice and this permission notice
appear in all copies. THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR
DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE.

The Simple Icons SVGs come from the official npm package `simple-icons`
16.40.0 (`icons/<slug>.svg`); only the `<title>` element and the `role`
attribute were removed. Simple Icons is released under CC0 1.0 Universal
(public domain dedication). Its data file names its own license for some
logos; those are used under that license:

| Logo | License | Source |
|---|---|---|
| Debian | CC-BY-SA-3.0 | https://www.debian.org/logos |
| Rocky Linux | CC-BY-SA-4.0 | https://github.com/rocky-linux/branding (logo/src/icon-black.svg) |
| NixOS | CC-BY-4.0 | https://brand.nixos.org/logos/ |
| Gentoo | CC-BY-SA-2.5 | https://wiki.gentoo.org/wiki/Project:Artwork/Artwork |
| Apache | Apache-2.0 | https://www.apache.org/foundation/press/kit |
| Forgejo | CC-BY-SA-4.0 | https://codeberg.org/forgejo/meta (branding/logo/forgejo-monochrome.svg) |
| Jenkins | CC-BY-SA-3.0 | https://get.jenkins.io/art/ |

Logos with a custom license in Simple Icons (Fedora, Keycloak) are not
bundled. Microsoft and AWS logos are not part of Simple Icons;
`brands/windows.svg` is Rift's own four-square drawing. All logos are
trademarks of their owners; Rift shows them only to label a user's own
connections and implies no endorsement.

## Copied code

Code taken from termy (MIT) or gpui-terminal (MIT/Apache-2.0) gets a header
comment naming origin and license, and an entry here. None so far.

`src/term/fix/` (corrections for failed commands): the rules and many of the
message patterns follow thefuck (https://github.com/nvbn/thefuck), rewritten
in Rust. `testdata/fix/thefuck.txt` holds program outputs from its tests.
The MIT License (MIT):

> Copyright (c) 2015-2022 Vladimir Iakovlev
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in
> all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
> THE SOFTWARE.

## Test data

`testdata/keys/ppk/` holds key files from the test suite of the `ssh-key`
crate 0.7.0-rc.13 (MIT OR Apache-2.0, https://github.com/RustCrypto/SSH,
`ssh-key/tests/examples`): OpenSSH keys made with ssh-keygen and their PuTTY
`.ppk` (v2 and v3, plain and encrypted with "123") made with PuTTYgen. Only
used by tests, not shipped.
