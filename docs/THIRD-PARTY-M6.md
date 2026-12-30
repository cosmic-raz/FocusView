# M6 dependency review

The optional Windows search-property adapter reuses locked Microsoft
windows0.62.2/windows-future0.3.2/windows-collections0.3.2, chrono0.4.45 and the
existing attribute-only identity leaf. Microsoft's complete MIT text was read
before use and is retained in [windows-rs-MIT.txt](../third_party/windows-rs-MIT.txt).
No OS handler, codec, model, network client or vendor implementation is imported;
only the pinned C# reader's five non-GPS search keys are requested on explicit
metadata operations. The [366-test/native continuation](M6-WINDOWS-PROPERTIES.md)
records its finite implementation/acceptance scope; no external version changed.

The bounded runtime-package reader directly reuses locked, unmodified
`flate2 1.1.10` with its Rust backend. Full MIT terms were read before use;
[complete notice](../third_party/flate2-1.1.10-MIT.txt) retains Alex Crichton's
copyright. Existing locked miniz_oxide/crc32fast dependencies remain unchanged;
no ZIP library, installer, shell or new native component is introduced. The
restricted header reader is original Rust, using ordinary Stored/Deflate ZIP
records described by [PKWARE APPNOTE](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT);
the specification is referenced, not copied/distributed. Unsupported/encrypted
and proprietary ZIP features are refused.

Microsoft's exact DirectML1.24.4 NuGet package is the pinned C# project's
dependency. Its catalog SHA512/12,458,649-byte length are independently checked;
package SHA256 `57e9f11b73437bef7a309496135d4c1f96b1a8e9ddba60013fa27bfc1d788681`
and both previous DLL pins remain separate. Existing full ONNX Runtime MIT and
bundled third-party notices below apply. No DirectML provider is activated,
new weight is introduced or vendor binary enters Git. The24D0 candidate has
[native acquisition/inference/unload/restart evidence](M6-RUNTIME-PACKAGE.md);
earlier import evidence retains its original executable scope.

The rename-identity adapter reuses the already reviewed, pinned MIT
windows-sys0.61.2 binding and existing serde dependency. Only Foundation/FileSystem
bindings are enabled there; the existing complete
[Windows-sys-MIT.txt](../third_party/Windows-sys-MIT.txt) applies. It imports no
new third-party implementation, DLL, model or asset.

Calendar support adds unmodified `chrono 0.4.45`, pinned by Cargo.lock. Its
manifest declares MIT OR Apache-2.0, and its complete upstream copyright and
license text is retained in [chrono-LICENSE.txt](../third_party/chrono-LICENSE.txt).
Core enables only `std`; the UI host also enables `clock` for the machine's
local calendar/timezone. No timezone is guessed for offsetless photo metadata.
Windows uses the already-locked windows-link platform binding. Calendar calls
occur only in the explicitly enabled library adapter.

The lockfile additionally resolves iana-time-zone 0.1.65 and its Haiku adapter
0.1.2 for other targets; they are not compiled into this Windows build. This
record does not claim a completed cross-platform or M8 packaging notice audit.
Those earlier calendar changes leave codecs, graphics and watchers unchanged;
the subsequent shared-raster JPEG addition is recorded below.

The image-encoder continuation adds unmodified `turbojpeg 1.5.1` (MIT selected;
[complete notice](../third_party/turbojpeg-MIT.txt)). Its `turbojpeg-sys 1.2.0`
bindings/lib entry point are preserved in `third_party/turbojpeg-sys`; local Cargo
and build files refresh native sources to the official **libjpeg-turbo 3.2.1**
[source release](https://github.com/libjpeg-turbo/libjpeg-turbo/releases/tag/3.2.1).
The vendored file is source, not compiled code. Its release-published SHA256 is
`c27ad72a68da151177929aa969ae773a2da5ac2af9ce946079314fdac8cece7f`;
the build checks it before extraction and performs no download. The native
sources and upstream bindings are unmodified. Local changes are identified in
the [adapter README](../third_party/turbojpeg-sys/README.md).

Reviewed full IJG/Modified BSD terms are retained as
[LICENSE](../third_party/libjpeg-turbo-LICENSE.md) and
[README.ijg](../third_party/libjpeg-turbo-README.ijg), with the original component
notices also inside the source release. **This software is based in part on the
work of the Independent JPEG Group.** The TurboJPEG API is statically linked;
CMake/tar are build tools and no new native codec DLL is loaded at runtime.
Native-source compilation uses the matching dynamic MSVC CRT. SIMD availability
and matched performance remain acceptance work; NASM was not found in this run.

Transitive `gcd 2.3.0` and build-only `cmake 0.1.58` retain their complete
[gcd MIT](../third_party/gcd-2.3.0-MIT.txt) and
[CMake MIT](../third_party/cmake-0.1.58-MIT.txt) notices. For this checkout only,
an ignored portable CMake 4.1.3 tool cache was prepared with
`python -m pip install --target artifacts/build-tools/python cmake==4.1.3`.
The build prefers an explicit CMAKE environment value, otherwise recognizes that
local cache or the ordinary system CMake command. No persistent machine setting
is changed. This does not close the full distribution/packaging notice audit.

The similarity adapter derives its fixed 8×8 Q8 resampling and grayscale math
from ImageMagick **7.1.2-29**, matching the pinned reference's actual native
runtime. Reviewed upstream [license](https://imagemagick.org/license/),
[resize source](https://raw.githubusercontent.com/ImageMagick/ImageMagick/7.1.2-29/MagickCore/resize.c)
and [colorspace source](https://raw.githubusercontent.com/ImageMagick/ImageMagick/7.1.2-29/MagickCore/colorspace.c).
The original terms permit modification/distribution subject to attribution,
license/notice retention and identifying modifications. Full unmodified
[LICENSE](../third_party/ImageMagick-LICENSE.txt) and
[NOTICE](../third_party/ImageMagick-NOTICE.txt) accompany the attributed modified
Rust implementation. This imports a small math subset; Rust links no Magick
binary/runtime and makes no upstream endorsement claim.

Direct codec adapters reuse already-locked unmodified gif 0.14.2, tiff 0.11.3,
zune-core 0.5.3 and zune-jpeg 0.5.15; no external version is upgraded. Their
reviewed MIT copyright/permission/warranty texts are retained as
`third_party/gif-LICENSE-MIT.txt`, `tiff-LICENSE.txt`,
`zune-core-LICENSE-MIT.txt` and `zune-jpeg-LICENSE-MIT.txt`.

The earlier OCR/similarity continuation imported no model/runtime asset.
Its independent Python/Pillow/hashlib fixture generator remains under ignored
artifacts, outside production dependencies.

## Model/text continuation — 2026-10-29

The exact C# CLIP manifest pins four Xenova quantized ViT-B/32 artifacts at
`6ef1ebc8b0766a7a8d11b146462c99cdf74dd22d`. Its model card points to OpenAI CLIP;
the original C# labels the model MIT. Reviewed that provenance chain and the
full upstream OpenAI MIT terms, retained in `third_party/CLIP-LICENSE.txt`.
The derived model card has no separate license file; this records the source
chain rather than inventing a downstream notice. Existing installed artifacts
were verified before making private local copies. No weights enter Git.

The unmodified Microsoft.ML.OnnxRuntime.DirectML 1.24.4 Windows x64 CPU runtime
comes from source commit `2d924974ef147392ced8409d36bd6d2e7fcc8a74`. Reviewed
the package MIT terms, signed Microsoft DLL and notices, including bundled
Intel/Eigen/MPL conditions. Both DLL sizes/SHA256 are pinned; full package
`onnxruntime-LICENSE.txt` and `onnxruntime-ThirdPartyNotices.txt` are retained.
The package points to Microsoft's third-party source offer; the upstream source
is [this exact revision](https://github.com/microsoft/onnxruntime/tree/2d924974ef147392ced8409d36bd6d2e7fcc8a74).
There is no DirectML GPU activation or system installation in this checkpoint.
Complete redistribution/source-offer packaging still needs its own audit.

New unmodified bindings `ort`/`ort-sys` 2.0.0-rc.13 select MIT, retaining
`ort-LICENSE-MIT.txt`. Defaults, binary downloads, model fetches and GPU features
are disabled; `std`, `load-dynamic`, API 24 match the pinned native runtime.
New compiled dependencies serde_json 1.0.149, itoa 1.0.18 and zmij 1.0.23 retain
their MIT notices. libloading 0.9.0 retains its ISC notice. Other existing
dependency versions stay unchanged. Optional lockfile resolutions are not a
claim that every target/feature has been compiled or audited for release.

Text cleaning ports the .NET v8.0.30 HTML4/apos table and decoding rules and uses
generated .NET 8.0.30 Unicode/category/case facts to retain the reference's
UTF-16 regex behavior. Changes are identified; complete .NET MIT and Unicode
third-party notices are retained. The read-only generator lives under
`tools/reference/clip/`; it reproduces both tables exactly. Native model/text
proof and remaining license/lifecycle gates are in
[M6-MODELS-SEMANTIC-ACCEPTANCE.md](M6-MODELS-SEMANTIC-ACCEPTANCE.md).

## IS-Net/background continuation (native acceptance pending)

The pinned unofficial ONNX conversion is176,213,804 bytes, SHA256
`4c56bbc21588459dda11efba5a4a8ee163969da109ae170fb1988c1c2ea4a90a`,
from distributor revision `892a1bf4b12e74aa38a5e0d5e1e28ab9748beaed`.
Its [pinned model card](https://huggingface.co/x-Liola-x/isnet-general-use-onnx/blob/892a1bf4b12e74aa38a5e0d5e1e28ab9748beaed/README.md)
declares Apache-2.0 and identifies an unofficial implementation. Full upstream
[DIS license](../third_party/DIS-LICENSE.txt) and
[attribution/conversion notice](../third_party/DIS-NOTICE.txt) are retained;
upstream license blob `261eeb9e9f8b2b4b0d119366dda99c6fd7d35c64` was reviewed.
The weight file stays in ignored private evidence, not Git. The model manager
labels the conversion/size/license; no network acquisition was added.

Background Gaussian kernel/convolution and Q8 Over, plus expanded shared
Mitchell/SincFast arithmetic, derive from the same reviewed ImageMagick7.1.2-29
sources and license/notice above. Modified source files retain attribution and
identify the bounded Rust adaptation. The SincFast polynomial also credits
Nicolas Robidoux/Chantal Racette and their NSERC funding. No ImageMagick native
DLL or .NET runtime is introduced into the product. Original C# oracles remain
separate local verification processes. See [background scope/evidence](M6-BACKGROUND-ACCEPTANCE.md).

## Real-ESRGAN continuation (unpublished, native acceptance pending)

The pinned67,073,434-byte ONNX conversion has SHA256
`7115ba92e8a1bfa63d68558ef006ef3d91273a068d321b1439f8bb1c9179002c`,
[SceneWorks revision09f741bac80a246b407da3ee902bf5f3291b602f](https://huggingface.co/SceneWorks/real-esrgan-onnx/tree/09f741bac80a246b407da3ee902bf5f3291b602f).
Its public pinned card declares BSD-3-Clause and identifies the canonical
RealESRGAN x2plus weights. Upstream license blob
`552a1eeaf01f4e7077013ed3496600c608f35202` was reviewed before use; full
[license](../third_party/Real-ESRGAN-LICENSE.txt) and
[conversion/attribution notice](../third_party/Real-ESRGAN-NOTICE.txt) remain.
No weights enter Git or the owner's installation. Upscale/shared-output packages
reuse existing locked dependencies; no native runtime/HTTP library is added.
Shared I/O binding/cancellation introduces no unsafe code or vendor changes.
See [finite verification and remaining scope](M6-UPSCALE-ACCEPTANCE.md).

## OpenCV LaMa continuation (unpublished, native acceptance pending)

The exact92,591,623-byte artifact is pinned by the C# reference: SHA256
`7df918ac3921d3daf0aae1d219776cf0dc4e4935f035af81841b40adcf74fdf2`,
[public revisionaee6d22f0a13e5e35af1c9a1c3afd62841fc6f3f](https://huggingface.co/opencv/inpainting_lama/tree/aee6d22f0a13e5e35af1c9a1c3afd62841fc6f3f).
Pinned metadata/card/LICENSE were reviewed before acquisition. Its license Git
blob `f542a480d07100c4534eed4e24b9414947d742ef` matches the independently reviewed
OpenCV Zoo inpainting directory terms. Full [Apache-2.0 terms](../third_party/LaMa-LICENSE.txt)
and [conversion/source-chain notice](../third_party/LaMa-NOTICE.txt) are retained.
The pinned directory has no separate NOTICE. Model bytes remain ignored/private;
no OpenCV runtime, new external dependency, startup download or photo upload is
added. Gaussian/Over reuse the reviewed ImageMagick terms above, with explicit
bounded Rust adaptations. Original C# methods remain unchanged in local oracles.
See [erase evidence and gaps](M6-ERASE-ACCEPTANCE.md).

## HTTPS transport continuation (unpublished)

`focusview-model-http` reuses locked windows-sys0.61.2 and url2.5.8. Its Microsoft
MIT terms were read before direct use and full [MIT text](../third_party/Windows-sys-MIT.txt)
is retained. It adds no third-party HTTP client, vendored code,
runtime archive or distributed DLL. WinHTTP/Kernel32 are OS components; only
request/session settings are set. Model pins and previously reviewed notices
remain unchanged. Public badssl endpoints supply failure observations only;
no site source, certificate or trust configuration is imported.
See [scope/finite proof](M6-HTTPS-ACCEPTANCE.md).
