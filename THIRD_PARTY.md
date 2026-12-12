# Third-party software

Rift is licensed under PolyForm Noncommercial 1.0.0 (see `LICENSE`). It links
the crates below, each under its own license. No GPL or AGPL code is included.

## Direct dependencies

| Crate | Version | License | Source |
|---|---|---|---|
| gpui-pre (imported as `gpui`) | 0.3.16 | Apache-2.0 | https://github.com/zed-industries/zed |
| gpui-pre-platform (imported as `gpui_platform`) | 0.3.16 | Apache-2.0 | https://github.com/zed-industries/zed |
| gpui-component | 0.13.0 | Apache-2.0 | https://github.com/longbridge/gpui-kit |
| gpui-kit-assets | 0.13.0 | Apache-2.0, bundled Lucide icons under ISC | https://github.com/longbridge/gpui-kit |
| alacritty_terminal | 0.26.0 | Apache-2.0 | https://github.com/alacritty/alacritty |
| windows-registry | 0.101.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| tempfile (tests only) | 3.27.0 | MIT OR Apache-2.0 | https://github.com/Stebalien/tempfile |

Only the GPUI framework crates are used from the Zed repository. Zed's GPL
terminal crates (`terminal`, `terminal_view`) are not used or copied.

## Transitive dependencies

About 450 crates in the Windows build. Their licenses are all permissive:
MIT, Apache-2.0 (with or without LLVM exception), BSD-2-Clause, BSD-3-Clause,
ISC, Zlib, Unicode-3.0, Unlicense, 0BSD, BSL-1.0, CC0-1.0 and MPL-2.0
(`option-ext`, file-level copyleft, used unmodified).
The full list with every license text is generated at release time by
`scripts/third-party-notices.ps1` and installed as `THIRD_PARTY_LICENSES.txt`
next to `rift.exe` (together with this file and `LICENSE.txt`).

## Copied code

None yet. Code taken from termy (MIT) or gpui-terminal (MIT/Apache-2.0) gets
a header comment naming origin and license, and an entry here.
