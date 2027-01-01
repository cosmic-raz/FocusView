# Third-party notices

FocusView is distributed under the **GNU General Public License v3.0 only
(`GPL-3.0-only`)**; see `LICENSE` and `NOTICE` in the repository root.

This index covers the licence texts retained in `third_party/`, the upstream
components this repository derives from, and optional runtime engines loaded on
demand. Per-milestone dependency reviews live in `docs/THIRD-PARTY-M5.md`,
`docs/THIRD-PARTY-M6.md` and `docs/THIRD-PARTY-M7.md`.

## Vendored source in this repository

| Component | Version | Licence | Location | Modified |
|---|---|---|---|---|
| eframe | 0.36.2 | MIT OR Apache-2.0 | `third_party/eframe/` | Yes — see `SOURCE.md` |
| turbojpeg-sys bindings | 1.2.0 | MIT OR Unlicense | `third_party/turbojpeg-sys/` | No (local Cargo/build files refresh the native source only) |
| libjpeg-turbo | 3.2.1 | BSD-3-Clause + IJG | `third_party/turbojpeg-sys/libjpeg-turbo-3.2.1.tar.gz` | No |

The libjpeg-turbo sources are vendored as an archive and compiled during the
build; no precompiled native binary is committed or downloaded. The build
verifies the published archive SHA-256 before extraction.

## Code adapted from upstream projects

| Upstream | Version / revision | Licence | Adapted files |
|---|---|---|---|
| ImageMagick | 7.1.2-29 | ImageMagick License | `crates/focusview-raster/src/color.rs`, `gaussian.rs`, `resize.rs` |
| .NET runtime | 8.0.30 (`a83db3e0`) | MIT | `crates/focusview-collation/src/rules.rs` |
| .NET runtime | 8.0.30 | MIT | `crates/focusview-semantic/src/text.rs`, `entities.rs`, `dotnet_tables.rs` |
| Unicode data | Unicode, Inc. | Unicode terms of use | `crates/focusview-semantic/src/dotnet_tables.rs` |

Each adapted file carries an in-file header naming the upstream project, the
copyright holder and the change. Do not remove those headers.

The ImageMagick License permits use, modification and redistribution, including
merging into a work under a different licence (including GPL-3.0-only), subject
to attribution and retention of the licence text. It forbids implying that
ImageMagick Studio LLC endorses this project.

## Optional dynamically loaded runtime components

| Runtime component | Interface | Upstream licence | Acquisition / location |
|---|---|---|---|
| `libmpv-2.dll` (`mpv` `v0.42.0-269-gafd386480` / FFmpeg, Copyright © 2000–2026 mpv/MPlayer/mplayer2 projects) | libmpv C client ABI v2 (`crates/focusview-media`) | GPL-2.0-or-later / GPL-3.0-or-later or LGPL-2.1-or-later (GPL-3.0-compatible; upstream source: `https://github.com/mpv-player/mpv` commit `afd386480`) | Bundled in official Windows installer/portable packages (`<app_dir>\libmpv-2.dll`) and loaded dynamically on demand via `LoadLibraryExW` (or from `%LOCALAPPDATA%\FocusViewRust\components\media\libmpv-2.dll`); binary not committed to git |
| `vcruntime140.dll`, `vcruntime140_1.dll` | Microsoft Visual C++ Redistributable runtime | Microsoft Visual Studio Redistributable License Terms | Bundled alongside `FocusView.exe` in official Windows packages for clean-install compatibility; not committed to git |
| ONNX Runtime + pinned AI models | `focusview-onnx` / `focusview-models` | MIT (`onnxruntime`) + per-model licences below | Downloaded on demand by the user; weights are not distributed in this repository |

Note: Legacy WinRT audio-effect (`focusview-audio-effect`) and external QA VLC
scaffolding have been completely removed in favor of the clean single-engine
`focusview-media` (`libmpv-2.dll`) runtime architecture.

## Retained licence texts

`third_party/` contains the reviewed notices listed below. Keep this directory
intact when redistributing source or binaries.

**Permissive (MIT / Apache-2.0 / BSD / ISC / Unlicense / CC0)**
`base64-0.22.1-LICENSE-MIT.txt`, `chrono-LICENSE.txt`, `cmake-0.1.58-MIT.txt`,
`dotnet-LICENSE.txt`, `dotnet-runtime8-collation-LICENSE.txt`,
`flate2-1.1.10-MIT.txt`, `gcd-2.3.0-MIT.txt`, `gif-LICENSE-MIT.txt`,
`itoa-LICENSE-MIT.txt`, `libjpeg-turbo-LICENSE.md`, `libjpeg-turbo-README.ijg`,
`libloading-0.9-LICENSE.txt`, `onnxruntime-LICENSE.txt`, `ort-LICENSE-MIT.txt`,
`rav1d-COPYING.txt`, `raw-window-handle-LICENSE-MIT.md`,
`serde-json-LICENSE-MIT.txt`, `tiff-LICENSE.txt`, `turbojpeg-MIT.txt`,
`windows-rs-MIT.txt`, `Windows-sys-MIT.txt`, `zmij-LICENSE-MIT.txt`,
`zune-core-LICENSE-MIT.txt`, `zune-jpeg-LICENSE-MIT.txt`,
`eframe/LICENSE-MIT`, `eframe/LICENSE-APACHE`, `turbojpeg-sys/LICENSE`,
`turbojpeg-sys/UNLICENSE`

**ImageMagick**
`ImageMagick-LICENSE.txt`, `ImageMagick-NOTICE.txt`

**MPL-2.0**
`avif-parse-LICENSE.txt` — file-level copyleft (GPL-3.0-compatible under MPL-2.0
§3.3); the dependency is used unmodified and its source is available from the
crates.io 2.1.0 package.

**Model provenance (weights are not distributed here)**
`CLIP-LICENSE.txt`, `DIS-LICENSE.txt`, `DIS-NOTICE.txt`,
`Real-ESRGAN-LICENSE.txt`, `Real-ESRGAN-NOTICE.txt`, `LaMa-LICENSE.txt`,
`LaMa-NOTICE.txt`

**Bundled third-party notices**
`dotnet-THIRD-PARTY-NOTICES.txt`, `onnxruntime-ThirdPartyNotices.txt`

## Binary distribution checklist

Before releasing an installer or portable archive:
1. Ensure `LICENSE` (GNU GPL v3.0), `NOTICE`, `THIRD-PARTY-NOTICES.md`, and
   `third_party/` notices accompany the binary package, along with complete
   corresponding source code (e.g., matching GitHub release tag).
2. If distributing a Full edition that bundles `libmpv-2.dll`, include the exact
   mpv/FFmpeg build's license notices and corresponding source archive/link as
   required by GPLv2+/GPLv3 or LGPLv2.1+.
