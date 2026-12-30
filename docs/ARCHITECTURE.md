# FocusView Rust — architecture

## M7 optional component and Agent boundaries (2026-10-31)

The 32-package workspace adds eight independent packages. `focusview-components`
owns descriptors, dependencies, scoped services/actions, execution policy and
serialized runtime lifetimes. `focusview-component-abi` defines only a versioned
C layout; the separately built official Filmstrip DLL owns its allocation and
host callbacks. `focusview-components-windows` owns restricted loading and module
leases. This is trusted application-folder code, without a third-party sandbox.

`focusview-cloud` owns bounded provider protocols, exact single-use request
consent, streaming and credential reflection rejection. It has no transport or
credential-store dependency. `focusview-cloud-windows` owns worker-local WinHTTP
handles and explicitly accessed Rust-only Windows Credential Manager targets.
`focusview-agent` owns conversation epochs, serial allowlisted tools, cancellable
tasks, skill limits and protected image preparation/review/export using M6's
shared raster/output packages. The GUI adapters compose these services; ordinary
startup constructs no Agent worker, transport, credential lookup or component
loader. Conversation/image data and keys are excluded from preferences; password
undo is cleared and framework persistence is tested through its actual RON path.

`focusview-associations` owns the pure registration plan, ownership comparisons,
rollback and Windows adapter. Registration is explicit and per-user, uses Rust
identities, and never writes extension defaults or UserChoice. The viewer only
translates typed action and saved-copy intents; saved images enter the existing
editor/navigation guard. See [M7 acceptance scope](M7-COMPLETION-PLAN.md).

## M6 watched-folder and metadata continuation (2026-10-26)

The library core now receives bounded ReconcileRoot and EnrichMetadata
commands. `focusview-library-watch` owns optional recursive OS subscriptions
off the UI, coalescing one hint per root behind generation/debounce/retry
bounds. `library_ui/watch.rs` schedules them fairly through the existing
single-operation service; complete bounded root rebuilds avoid premature
incremental-performance claims and unchanged snapshots avoid publication.
Both workers participate in cooperative deactivation/application close.

`focusview-metadata` is a std/serde-only reusable bounded JPEG/PNG/classic TIFF
header reader. Explicit enrichment checks source stamps and canonical file
identity before/after, reads at most 128 × 256 KiB per batch, and persists
validated dimensions/orientation/camera/lens/text/capture-time fields. UTC
requires an explicit offset; GPS is never dereferenced/persisted. Changed
source stamps invalidate derived metadata while retaining same-path user
ratings/tags and album references. Schema 1 upgrades in memory; schema 2
publishes only on successful mutation. No C# data migration, pixel decode,
network/model service or viewer-coordinator expansion. See
[M6-WATCH-METADATA.md](M6-WATCH-METADATA.md) for precise scope and verification.

## M6 optional library package (2026-10-25; in progress)

`crates/focusview-library` is an independently testable workspace package with
model/query/scan/store/service modules. Its only normal dependencies are
serde, ron and sha2; it knows no GUI, codecs, Windows graphics, network or AI
runtime. The host supplies the accepted extension policy. Typed Command/Event
messages admit one operation at a time and at most 500 result rows; the worker
owns metadata-only traversal, query, validation, serialization and private
catalog publication. Bounds and failures preserve the last committed snapshot.

`src/library_ui.rs` owns explicit activation/deactivation, UI state and an
Open(path) intent. Ordinary viewing and showing the disabled surface do not
initialize it. Deactivate/close/editor entry cancels and drains it; app close
waits cooperatively without blocking egui. No sources are rewritten by this
module. Manual refresh is explicit; watchers and intelligence remain pending.
The store uses a single-writer lease, schema/byte limits, private staged writes,
flush, external-identity recheck and atomic publication. This coordinates
cooperating instances, not arbitrary hostile filesystem writers.

See [MODULARITY.md](MODULARITY.md) and
[M6 acceptance](M6-LIBRARY-FOUNDATION.md). The large viewer coordinator and full
C# component/action/runtime registry remain future refactoring/M7 work; this
package is build-linked and runtime optional. M5's supported SDR scope is now
complete; its historical implementation notes below retain their date/scope.

## M5 motion/color extension (2026-10-23; historical implementation)

2026-10-24 AVIF extension: `m5_avif_meta.rs` resolves the primary item's
property associations and validates bounded collected item extents before
container assembly. `m5_avif_pipeline.rs` retains 8/10/12-bit source samples in
RGBA16 through ICC/CICP, straight-alpha restoration, crop/rotate/mirror and
premultiplied reduction, then quantizes once to SDR8. Two decoder permits now
cover assembly/conversion as well as AV1 decode. Unknown essential metadata,
conflicting color/HDR declarations and unsupported EXIF-only orientation fail
closed; AVIF remains outside the compact editor. No codec dependency changed.
The older paragraph below describes the initial eight-bit fallback; the new
accepted scope and explicit refusals are in M5-AVIF-DEPTH-ACCEPTANCE.md.
`main.rs` requests wgpu's memory-usage policy while retaining framework device
limits and presentation settings; measured private commitment is not GPU usage.

`m5_formats.rs` is the catalog/dialog routing inventory; extension recognition is distinct from codec availability and successful decode. Static native/managed stills retain the existing preview/refinement/cache pipeline. `m5_png.rs` admits bounded/CRC-checked PNG color metadata with cICP precedence; `m5_color.rs` normalizes ICC or accepted sRGB/P3 cICP through original-precision moxcms transforms. `m5_hdr.rs` admits 16-bit full-range PQ/BT.2020 PNG and owns one lazy MTA/WARP Direct2D graph worker: PQ→scRGB, tone map/white adjustment, premultiply, sRGB output, float-safe aspect-preserving resample, straight SDR8 quantization. Its SDR output now follows the matched DXGI display peak through `m5_display.rs`; HDR scan-out and calibration remain open. Two producer admissions and one queued job bound work before pixel allocation, and coordinated close drains the owned color worker. See M5-HDR-COLOR-ACCEPTANCE.md. `m5_heif.rs` inspects bounded BMFF color/item/location tables and refuses unaccepted Windows HEIF conversion variants. `m5_avif.rs` instead uses bounded avif-parse/rav1d for 8-bit SDR AVIF, explicit matrix/range/alpha conversion, native frame-size/thread limits and two active decode permits; unnormalized item transforms/ICC/high-depth/HDR are refused. `m5_jxl.rs` provides a lazy single-threaded jxl-oxide still path with tracked allocation/input/pixel limits. `m5_icon.rs` bounds icon directory/input/embedded PNG geometry and decodes RGB/RGBA PNG entries through the existing Rust PNG codec; DIB entries use the ICO codec. High or unknown decoded depth and advanced/motion sources stay outside the compact editor.

`m5_animation.rs` owns lazy per-pane latest-only workers and playback clocks. GIF uses image disposal; `m5_webp.rs` owns ANMF disposal/composition after a non-overlap disposal regression, global ICC conversion before composition and EXIF. Still previews, first-frame thumbnails and source-size WebP refinement share that ICC/EXIF/composition path without retaining the full sequence. Source delays/loops, pause/step/rates and limits are explicit. Current textures are updated in place; animation sequences never enter the ordinary GPU cache.

`m5_video.rs` lazily owns two MTA worker threads, each reusing one MediaPlayer and D3D device/context after replacement tests found OS handle growth on object recreation. Four global job slots include active, queued and obsolete cleanup; no apartment-bound COM interfaces cross to egui. Events signal a one-slot readiness channel, 32 control commands bound input, and one latest RGBA8 frame bounds presentation backlog. Per-job event tokens are removed, MediaSource is detached/closed even on failed installation, controls reset, and current MediaOpened gates frame capture. Empty cached players/devices stay on their owning thread until coordinated shutdown. `viewer_motion.rs` binds pane/generation/path identity, status, compact controls and frame uploads. Navigation drops old controllers; close cooperatively awaits native shutdown for up to two seconds without blocking egui. This is SDR8, not a verified HDR video bridge.

`m5_trim.rs` owns lazy Windows MediaComposition export: source/range/frame validation, selected-source snapshot identity, preserved dimensions/rate, progress/cancel, private staging, completed-container duration check and atomic no-replace publication. Closing waits for cancellation acknowledgement. Successful publication wins a late cancellation race. Resource policies are per operation/buffer, not total process-memory guarantees. See `M5-MEDIA-ACCEPTANCE.md` for exact tested configurations and unresolved gates.


## M3 completed browser/live-file extension (2026-10-21)

Current additions: live_folder.rs owns bounded non-recursive OS notifications and conservatively pairs Windows From/To rename halves; viewer_files.rs reconciles current selections, caches, zoom and delayed writes independently for both panes. Same-folder refresh preserves partially edited address text even without keyboard focus. file_actions.rs captures immutable explicit targets and runs bounded asynchronous, cancellable, no-overwrite operations. native_shell.rs encapsulates Unicode clipboard, copy/move and Shell recycle/reveal with DOS/UNC parsing names separate from filesystem extended paths. browser.rs adds stable metadata sorting and rename-aware history; preferences retain image/folder favorites. Labelled address/filter AccessKit nodes publish their full authoritative values.

Native and automated evidence: M3-COMPLETION.md. The M3 feature scope is accepted within documented safety boundaries; earlier pending-M3 notes below are historical. This does not introduce an editor, automatic C# preference migration, HDR/tiled decoding, or all-platform/native file-provider parity.


## M3-A browsing update — 2026-10-20

The renderer described below is retained. M3-A adds `browser.rs` (stable file-index maps, bounded successful-only history and viewport calculations), `browser_ui.rs` (Explorer list/tiles and horizontal thumbnail strip), `thumbnails.rs` (lazy foreground-aware worker, 96 wanted paths, eight pixel results, four uploads/frame, 24 MiB/512-entry estimated GPU LRU), and `preferences.rs` (independent schema-v1 sanitized layout/browser settings). Child directories are now part of async folder snapshots. No UI-thread filesystem operations or user-photo writes are introduced.

Named item hit and automation bounds are clipped to visible scroll areas. Empty filmstrip content retains the user-selected panel height; native process restart verifies this behavior. Thumbnails and browser controls use canonical catalogue indices so filtering/sorting do not change file identity or select an unrelated photo. Browser visibility releases thumbnail cache residency. These are bounded payload/work-queue policies, not a total GPU/codec-memory guarantee.

See `M3A-THUMBNAIL-BROWSER.md` for the 70-test result, native 65-image and 12k catalogue checks, resize/restart regression fix and remaining input/accessibility gaps. Older milestone details below describe the retained imaging foundation; their standalone-preview UI is superseded by this browser slice.


Current slice: M2-F (2026-10-20). The finalized C# commit `020831ed3254c1b60ac652f96bedd3c50aab40b0` is the feature/behavior oracle; the Rust app remains an independent experimental executable, not a replacement installation.

## Module boundaries

- `main.rs`: independent process identity, window creation and local tracing. No editor/library/video/AI initialization during ordinary image startup.
- `catalog.rs`: explicit format allowlist and deterministic overflow-safe natural filename ordering. Synchronous folder helpers are test-only.
- `folder_index.rs`: bounded background shallow directory enumeration, natural sorting, progress and per-open generation cancellation. At most 250,000 entries; no recursive traversal through linked directories. A debug-only opt-in scan delay supports reproducible preview-before-index tests, never release behavior.
- `opening.rs`: a preview-first transaction binds selected-file decode and folder-index generations/path. Either completion order is valid; old and duplicate results cannot overwrite a new open.
- `model.rs`: independent pane selections, request identities, compare/wipe and active-pane state.
- `geometry.rs`: fit/physical-pixel 1:1 sizing, anchored zoom, clamped pan and continuous bounded wheel scaling. Geometric 1:1 is not full-resolution detail when the texture remains a smaller preview.
- `decoder.rs`: one foreground decoder and one debounced, low-priority neighbor-prefetch worker. Shared metadata-stamped 96 MiB CPU preview LRU; at most three neighboring paths scheduled, a coalesced one-plan mailbox, 16 MP speculative-source ceiling. Foreground requests carry independent pane generations. Native and portable frame origins are explicit.
- `windows_imaging.rs` (Windows only): read-only Windows.Graphics.Imaging preview path for JPEG/PNG/BMP/TIFF, matching the finalized C# transform/EXIF/sRGB contract. Native objects remain thread-local and are released before returning owned pixels. No .NET runtime.
- `gpu_cache.rs`: recent presented textures in a 64 MiB estimated RGBA-payload LRU, excluding currently presented textures. Optimistic reuse is followed by asynchronous file-signature validation. This is not a cap on total GPU/driver memory.
- `viewer.rs`: egui/eframe/wgpu shell, two independently textured panes, comparison/wipe/linked transforms, metadata labels, input and rendering. Labels explicitly distinguish Windows-managed previews from portable unmanaged frames.
- `experiments/slint-poc`: separate historical native shell comparison, not an equivalent image viewer or a performance verdict.

## M2-F source-resolution upgrade

`refinement.rs` owns one additional thread, one pending job and one result slot. After the active preview settles for 300 ms, supported native still images may decode at exact oriented source size, within min(device texture side, 8192) and 128 MiB RGBA8 per output. A new navigation/open cancels outstanding jobs; both the worker and UI validate ticket, pane generation, path, source size and file stamp. Final pixels do not enter preview caches, and the texture upgrade preserves view geometry. Two compare panes may each retain a current final surface, but only the active pane is automatically scheduled. Oversized images remain explicitly labeled previews. The 128 MiB cap is not a bound on native/transient/GPU/process memory.

The native preview and full-size entry points share EXIF and sRGB code. Source-size means RGBA8 at all source pixel positions, not original bit-depth or HDR. The Info panel reports actual displayed raster and quality state. See `M2F-SOURCE-RESOLUTION.md` for 54-test and native UIA evidence, explicit limits and remaining tile work.

## Native decoder contract

Read the source oracle `Services/ImageDecodeService.cs` lines 370–448 before changing this boundary. The C# implementation uses Windows.Graphics.Imaging Fant scaling, RespectExifOrientation and ColorManageToSRgb. Rust now follows that contract through `windows 0.62.2` / `windows-future 0.3.2`.

A read-only UTF-16 stream is opened with CreateRandomAccessStreamOnFile. BitmapDecoder obtains source/oriented dimensions; the native transform sets scaled dimensions before extraction. GetPixelDataTransformedAsync requests straight-alpha RGBA8, respected EXIF orientation and embedded profile conversion to sRGB. Source limit is 100 MP; preview edge at most 4096; application-owned output at most 64 MiB. Pixel count is checked before allocation, and the WinRT array is copied to a fallibly allocated Vec in cancellation-aware chunks.

Native completion objects and file handles are never placed in image caches. WinRT initialization is balanced on the same decoder thread; stream closure and object drops are scoped. The legacy portable image path remains for GIF/WebP first-frame previews. Native-format errors are not silently downgraded to unmanaged or incorrectly oriented fallback data.

Cancellation calls IAsyncOperation::Cancel once when superseded, then waits for the operation's completion. This deliberately avoids accumulating abandoned native operations. It does not guarantee immediate interruption inside a Windows codec. Native codec-internal allocations, the transient WinRT-array-plus-Vec copy, and GPU allocations are distinct from retained CPU/GPU cache budgets.

## Loading and navigation

An explicit selected file begins decoding independently of its directory scan. Current pixels can appear before navigation indexing is ready. Folder completion reconciles the existing selected preview without issuing a duplicate decode; scan failure can leave an explicit file in single-image mode. A folder-only error retains the prior folder. Holding an arrow uses the established immediate/220 ms/55 ms cadence with no backlog after UI stalls. Generation checks protect both panes and separate folder transactions.

Native preview tests cover all eight EXIF orientations, PNG alpha, BMP/TIFF values, embedded linear-RGB profile conversion, Unicode/read-only file preservation, source/output limits and cancellation completion. See `M2E-NATIVE-IMAGING.md` for actual measurements and native UI observations, and `M2D-PERFORMANCE.md` for earlier neutral/negative visual-latency results.

## Still missing

Tiled/region refinement beyond the bounded source-size surface, HDR/high-bit-depth output, monitor-profile-aware presentation, broader RAW/HEIF/AVIF color configurations, GIF/WebP still-preview/thumbnail color normalization, sustained motion/resource acceptance, optional intelligence/components, installation, complete physical-input/DPI/accessibility and matched C# visual/functional parity. The accepted M3/M4 and current M5 extensions above supersede the earlier standalone-preview scope.

## Verification and privacy policy

Local pre-push CI verifies format, workspace tests, strict Clippy, and release builds. Preserve private photographs and generated artifacts locally; never commit logs, binaries, credentials, or personal files.


`m5_gif.rs` shares bounded whole-container ICC admission and composited canvases across still/thumbnail/refinement/animation routes, including late profiles. `m5_pixels.rs` reduces GIF/WebP via premultiplied 16-bit samples in encoded sRGB, excluding hidden RGB from transparent edges. Existing stamp/generation ownership and motion mailboxes remain. See M5-GIF-COLOR-ACCEPTANCE.md.


Active editor markup is rendered as a temporary recipe through the existing bounded EditWorker, throttled at 30ms and retaining pointer input while a snapshot renders. Mouse release creates one history item. Pixel snapshots reuse an edited texture after splitting it from the Before snapshot handle; no display-resolution vector guide or new UI-thread pixel rendering is used. See M5-MARKUP-PREVIEW.md for the low-resolution output contract and native-observation limits.

Normalized ICC/cICP PNG now retains RGBA16 through EXIF and preview reduction. `m5_pixels::thumbnail16` premultiplies before shrinking, restores straight RGB after filtering and performs final RGBA8 quantization once. The source-sample buffer drops before reduction; normalized storage remains bounded by the 16 MP source admission (up to 128 MiB per RGBA16 buffer). This PNG normalization adds no native COM or queue. Display-derived PQ cache identity is handled separately by the display binding described below. Native-size output conversion and high-depth editor refusal remain unchanged. See M5-PNG-ALPHA-ACCEPTANCE.md for independent edge/precision references and memory boundaries.


## M5 display-bound SDR policy (2026-10-24; in progress)

`m5_display.rs` takes the viewer's own borrowed Win32 handle via the existing locked raw-window-handle dependency. The first HDR source activates one bounded MTA DXGI probe worker; SDR-only startup leaves it absent. MonitorFromWindow identifies the attached output, while owned scalar facts cross back to the UI. The worker retains/recreates its own DXGI factory, enumerates bounded adapters/outputs, and never changes settings. Only the accepted SDR color space, supported channel depth and finite reported peak form a target. Other configurations fail explicitly.

The UI publishes changed output facts before decoded/refined results. A separate display generation cancels native HDR jobs, clears CPU/GPU/thumbnail residents and retickets PNG selections in both panes, preserving file stamps, zoom/pan and selection. Thumbnail epochs now advance independently across resets. Source admission, queue/buffer limits and immutable SDR editor sessions remain; publication resumes on returning from the editor. Coordinated close also drains the display worker. Tone-map and white-level output peaks match the reported display value; white input remains 80 nits. Actual SDR output, independent C# pixels, generation cancellation/resources and synthetic viewer transitions pass within M5-DISPLAY-HDR-ACCEPTANCE.md. Physical monitor transitions, HDR output and calibrated presentation remain open.
