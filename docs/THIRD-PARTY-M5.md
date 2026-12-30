# M5 codec additions and notices

`Cargo.lock` pins the complete production dependency graph. This supplements the release-wide notice inventory; it is not a completed packaging audit.

- raw-window-handle 0.6.2: existing locked transitive eframe dependency now used directly for the viewer's own Win32 window handle. Unmodified, MIT/Apache-2.0/Zlib alternatives; this use retains the [MIT copyright/license](../third_party/raw-window-handle-LICENSE-MIT.md). No new runtime DLL, downloaded package version or MSRV change. The existing Windows SDK binding adds only its GDI feature for read-only monitor identity/DXGI descriptions.

- rav1d 1.1.0: BSD-2-Clause, unmodified Rust AV1 decoder from [memorysafety/rav1d](https://github.com/memorysafety/rav1d). The [copyright/license notice](../third_party/rav1d-COPYING.txt) is retained. Assembly features are disabled; no NASM installation or native codec DLL is required. Only the bounded worker path initializes decoding.
- avif-parse 2.1.0: MPL-2.0, unmodified container parser from [kornelski/avif-parse](https://github.com/kornelski/avif-parse). The [MPL text](../third_party/avif-parse-LICENSE.txt) is retained. Corresponding source for this exact dependency is available in the [2.1.0 source package](https://crates.io/api/v1/crates/avif-parse/2.1.0/download); its checksum is in Cargo.lock. Distributions must preserve these notices and make the MPL-covered dependency source available under that license. The application wrapper is separate code; the dependency sources were not modified.
- New supporting crates are MIT, Apache-2.0, BSD-2-Clause or CC0/Unlicense alternatives: assert_matches, atomig/atomig-macro, bitreader, byteorder, fallible_collections, heck, leb128, nasm-rs (build dependency; assembler disabled), paste, raw-cpuid, strum/strum_macros, to_method and zerocopy/zerocopy-derive. Preserve applicable upstream notices when packaging the full application.

The existing direct moxcms and jxl-oxide licenses are recorded in M5-MEDIA-ACCEPTANCE.md. No rav1d-safe/zenavif AGPL/commercial implementation is included. avif-decode was investigated but is not a dependency; direct rav1d configuration preserves MSRV 1.95 and explicit frame/thread limits.

Independent fixture tools (Pillow, Pillow-heif, tifffile and cached Magick.NET) remain local under ignored artifacts or the existing NuGet cache. They are not linked into or distributed with FocusView Rust. Public camera files used for acceptance are CC0 from raw.pixls.us via a digest-verified release mirror; their files and provenance remain local. No owner media is uploaded.

The 2026-10-24 AVIF fixtures also use the official, digest-verified
[libavif 1.4.2 Windows tools](https://github.com/AOMediaCodec/libavif/releases/tag/v1.4.2)
with dav1d/aom, kept only under ignored artifacts. libavif is
[BSD-2-Clause](https://github.com/AOMediaCodec/libavif/blob/v1.4.2/LICENSE).
Those tools are not shipped, imported or linked into the app. The implementation
adds no production dependency and leaves Cargo.lock unchanged.
