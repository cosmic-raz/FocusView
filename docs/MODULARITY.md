# FocusView Rust module and component boundaries

## M8 exact legacy visual candidate

`ui_chrome` owns shared shell metrics, installed Fluent glyph controls and
toolbar visibility composition. Its pure `toolbar_proximity` state retains
the reference's hidden initial state, 160 ms leave grace, reentry and instant
reduced-motion behavior. `viewer_header`, `viewer_window`, `viewer_navigation`
and `viewer_welcome` compose the minimal title area, own-window resize targets,
edge navigation and Browse affordance. `viewer_toolbar` owns primary command
composition; `viewer_more` separately owns secondary command presentation.
Actions still call the existing navigation, component, file and editor owners.
The video worker owns Windows casting discovery, endpoint resolution and
playback routing. The transport overlay owns the picker and its focus.
The on-stage wipe divider owns its hit target and accessible position.
Navigation owns the normalized bounds and reentry reset.
The same floating toolbar is composed over the retained editor canvas.
`EditorScreen::begin_ui` reserves the contextual dock before the host's side
panels; `finish_ui` paints only the remaining canvas and editor dialogs.
`viewer_workspace` turns workspace changes into typed editor leave intents,
then opens the requested workspace only after the existing decision and worker
join. Rotation/flip target the editor recipe while it owns the image. Shared
management windows keep their existing service and transaction owners.
The client close button enters `viewer_close` and the existing dirty-editor
leave guard before any service teardown. Native shadows/border styling use the
already-locked winit Windows adapter on the viewer's own window only.

The DPI-aware Fit transform caps enlargement at one physical source pixel and
rounds the limiting physical edge like the reference. No codec, source raster,
WinRT cancellation, worker admission, file publication or settings transaction
policy moves into these modules. OS fonts are loaded from the Windows install
and are not redistributed. Visual and native qualification remains open in
[M8 visual parity](M8-VISUAL-PARITY.md).

## M8 responsive controls candidate

`CommandMenuFocus` tracks enabled submenu endpoints and hands only the popup
background's focus to the corresponding named command. It uses egui's public
focus APIs, consumes no key event and invokes no command. File, View and canvas
callers retain their controls and action policies. `command_menu` records owner
geometry to re-scroll existing focus after a resize/scale change, while ordinary
focus gains keep their existing behavior. This candidate is under focused/native
qualification; no GUI focus policy moves into file or service workers.

`preferences_window` separates native-DPI logical placement from egui's
application-zoomed viewport coordinates. Capture ignores UI zoom; restore clamps
in native logical units and converts only at the command boundary. Serialization
field names, storage transactions and the settings worker retain their existing
owners. Comparison caption selection stays in the existing pane painter: measure
the full label, then retain the full pane name and active dot if space is tight.
Accessible pane identity/state is unchanged. No geometry or caption policy moves
into codecs, metadata workers or persistence storage.

`browser_ui::filmstrip_ui` owns legacy viewport composition, while the pure
projection module owns virtual cycles, canonical indices, short-list center
padding, wrap dimming and the bounded visible range. The tile module paints
80-point previews and 8-point captions with complete accessible names,
selection/position/favorite semantics. Normal height is 116 points; a short
application-zoomed viewport temporarily caps it at half the remaining image
space without changing saved preferences. Thumbnail acquisition remains on
its lazy bounded worker. The Windows Shell adapter uses ListView/current-scale
previews and drains submitted WinRT operations before discarding stale output;
no file or bitmap work runs in Filmstrip composition. Raster thumbnails retain
their independent adapter and goldens. Short comparison windows keep their
existing pane/exit actions in More and preserve keyboard scopes.

`viewer_header` owns compact branding, primary picker composition and bounded
status presentation. Picker calls, persisted settings and navigation stay with
their established owners. `viewer_info` constrains only panel composition and
keeps compact resize state separate from the user's wide preference; metadata
capture/read/commit remain in their existing modules. Narrow metadata rows stack
their label and existing Edit action. `ui_accessibility::command_menu` owns named
bounded scrolling and focused-item visibility; callers retain focus scope, menu
lifetime and command policy. More/File/View/background reuse this GUI helper.
Discrete viewer commands now explicitly use `close_command_menu` after their
existing action; the helper closes only an enclosing Menu, including keyboard
and accessibility activation. It has no effect for the shared wide toolbar.
Root More uses the public Popup hover sense so its container adds no Tab stop;
child controls keep their normal input and the existing modal focus scope.
Continuous wipe adjustment retains its open menu. No output-event interception
or service dispatch policy moves into the shared layout helper.

`edit_toolbar` owns editor command layout and compact-menu composition only;
existing editor methods and lifecycle owners retain action and unsaved policy.
`edit_tool_panel` shares the existing tool renderers between the wide sidebar
and a bounded compact tool window. It owns visibility/layout only, including
returning Escape to the image; rendering, recipe history and worker cancellation
remain with their established owners. Guarded copy/leave dialogs bound their
scrolling form bodies separately from fixed actions and running-export progress.
Shared `ui_accessibility::color_button` owns only the color well's name/current
value and visible focus. Editor tool helpers preserve response focus and reuse
the existing recipe methods. Dialog failure text has a reserved live line outside
the scrolling form; it owns no publication or retry policy.
`library_ui::controls` owns filter/item-control composition, with a shared narrow
vertical/wide wrapped group helper used by adjacent Library UI children. Catalog
commands, persistence, selection, jobs and workers keep their existing owners.
Its root selector wraps complete paths within the popup and names the filter;
it retains owned PathBuf values rather than parsing display text. `viewer_toolbar`
shares existing favorite/view/compare commands between wide bars and compact
More, with a separate test child covering actual physical viewports and keyboard
scrolling. The wipe slider reuses the shared visible-focus helper. These are
composition and focus changes; navigation, component actions and file commands
stay with their established owners.
No codec, provider, native handoff or timer policy moves into UI rendering. Native
root-choice/viewer-bar qualification and the complete layout audit remain open; see
[responsive qualification](M8-RESPONSIVE-CONTROLS.md).

## M8 displayed-view handoff candidate

`focusview-external-apps::Handoff` owns fixed destination/consent policy only.
`view_handoff` composes existing raster/edit/output owners; `handoff_runtime`
owns one explicit joined task and retained results. Native `handoff`, `handoff_share`
and `handoff_web` children own OS effects and per-window/clipboard apartment
lifetime. Prepared agile references cross threads; raw apartment objects do not.
The native leaf has no renderer, catalog, codec or provider/network client.
Its Share session retains one callback outcome and a host-supplied wake function;
the native package does not depend on egui. Callback failure is reported to both
Windows and the owner. Viewer composition routes receipts into the editor's
separate presentation status without owning native callbacks or image work.
See [displayed handoffs](M8-DISPLAYED-HANDOFFS.md); UI/native acceptance is pending.

## M8 selected library jobs candidate

`focusview-external-windows::synced_sources` owns deterministic local-folder
candidate policy and a separate read-only Windows known-folder/registry leaf.
The existing explicit joined library-job worker runs discovery; `synced_sources_ui`
owns Cancel-first review only. Explicit Add returns one queued path to the existing
catalog service; discovery never owns a second writer or startup scan. See
[synced sources](M8-SYNCED-SOURCES.md).

`library_jobs` owns bounded sequential selected-file/import orchestration, composing
the existing file publisher, raster and editor encoder. `library_jobs_runtime`
owns one lazy joined thread and retained completion; `library_jobs_ui` owns only
captured review/progress state. The library's shared query-ordered selection
captures catalog facts without filesystem I/O. Selected ratings/album creation
stay with the existing catalog service and one store commit. Viewer composition
drains committed file effects before final settings capture. No parallel catalog
writer, new codec or startup scan is added. See [library candidate](M8-LIBRARY-JOBS.md).

## M8 canvas candidate

`viewer_background` owns session-only canvas modes, one lazy bounded checker
texture and an opaque custom-color modal. Viewer rendering composes it behind
the unchanged image textures with a shared stage origin. No codec, source write,
worker, network or persistence dependency is introduced. See the
[canvas candidate](M8-CANVAS-BACKGROUND.md).

## M8 metadata core and native-unit identity

`focusview-metadata-edit` separates Info notation, immutable captured edit targets
and bounded five-property values from header parsing/native I/O. Its proposed
40th-package core has eight focused passes. Full native Info/locale/source proof
and private-copy writes stay in `focusview-metadata-windows`. Its separate
recovery/publisher modules own durable intent, strong object guards and
recoverable no-replace publication, retaining live media/parent leases until
catalog acknowledgement. `metadata_runtime` owns one lazy joined reader
and cancellation; `metadata_ui` owns read-only rows and visibility lifetime.
Catalog schema5 exact-object replacement authorization stays in
`focusview-library`, which still writes only private catalog data. Durable photo
publication exists as a native candidate. `metadata_transaction` composes the
raster/native/catalog owners without GUI code. `metadata_writer` owns one lazy
joined save and retained completion. `library_ui::metadata` pauses/joins the
existing service and watcher before lease transfer; it never creates a second
active writer. `metadata_edit_ui` owns the captured draft, while `viewer_metadata`
composes results and invalidation. All five fields are wired; bounded NLS/date
parsing stays in separate calendar/culture/parser/timezone children of the
native package and runs only on the joined save worker. Catalog alias resolution
uses the existing identity package before staging, without migrating persisted
keys. `recovery_cleanup` owns explicit handle-based finalization of only the
proved remainder and journal while holding the current photo. Root
`metadata_recovery` composes bounded restart review/restore/catalog acknowledgement;
`metadata_recovery_ui` owns its explicit lazy joined job and controls, using the
same library/watch pause and lease handoff. No ordinary-startup scan is added.
These recovery host/UI additions remain under qualification. The library owns
single-path acknowledgement under its existing store lease, without a root scan. Current native UI and
whole-source acceptance remain pending. `focusview-raster::metadata_integrity`
owns bounded read-only full-sample/profile/orientation facts; it owns no metadata
I/O mutation or catalog state. The native stage owns its non-retargetable
directory and handle-based unpublished cleanup; layout inspection grants no
source reservation. `focusview-ordering::windows_path` owns
pure ephemeral path alias/casing keys, including invalid native units, shared by
viewer reconciliation and selected playlists. Persisted catalog/preferences
remain with their existing owners. See [metadata candidate](M8-METADATA-EDIT-CANDIDATE.md)
and [identity qualification](M8-PATH-IDENTITY.md).

## M8 ordinary worker candidate boundaries

Standard-library `worker_slots` owns fixed latest-value slots only.
`decoder_runtime` owns the paired foreground/prefetch threads and their shared
external lifetime; image decoding/LRU policy remain in `decoder`.
`folder_index_runtime` owns bounded scan work while `folder_index` retains
enumeration/order policy. `live_folder_runtime` owns subscription lifetime;
`live_folder` retains event/rename/selection policy. `thumbnails_runtime` owns its existing bounded viewport queue; refinement
retains codec policy in its own module. `file_actions_runtime` owns one explicit
operation and completion, while file staging/Shell policy stays in `file_actions`.
`m5_animation_runtime` and `m5_trim_runtime` own decoding/writer lifetimes; their
format, playback, render and publication policies remain in the existing modules.
`ui_fonts` retains lazy read-only font loading and adds nonblocking readiness.
`viewer_close` composes accepted close, hidden maintenance and final file-effect
before-settings ordering without owning codec or watcher logic. No package or dependency is added.
[Evidence and unfinished owners](M8-VIEWER-WORKERS.md) retain exact binary scopes.

## M8 editor lifecycle candidate boundaries

`edit_worker_runtime` owns the editor thread, serialized bounded admission/stop,
nonblocking joined readiness and fallback Drop. Image execution/export stays in
`edit_worker` and the shared editing packages. `edit_lifecycle` retains accepted
leave decisions until join; `viewer_editor` composes editor/optional-tool events
and hidden-window maintenance. The existing combined close owner includes editor
readiness without crossing the unresolved unsaved decision. No package or native
dependency is added; see [candidate evidence](M8-EDITOR-LIFECYCLE.md).

## M8 external-app candidate boundaries

GUI-free `focusview-external-apps` owns normalization/structured source plans and
finite retry policy. `focusview-external-windows` owns bounded discovery/icons/
process/chooser native resources, invoked only by the joined `external_runtime`.
`external_ui` children own draft/chooser/manager/focus; `viewer_external` composes
settings save acknowledgements. Schema5 persistence stays in the existing
atomic settings owner. No image export, shell command, network or ordinary-startup
service is added. Shared GUI semantics expose named dialog frames; external UI
children bound their scrolling bodies while keeping identity/actions visible.
The manager owns per-row text-state disposal and failed-save focus recovery.
[Candidate evidence](M8-EXTERNAL-APPS.md) retains finite gate/native results
and current707-test/exact-native pointer/recovery qualification; proposed
workspace39packages. Earlier scale/configuration/picker scopes remain distinct.

## M8 favorites candidate boundaries

`favorite_paths` owns ordered immutable shared snapshots, ordinal membership,
bounded normalization and indexed early-load merges. `path_identity` contains
the unchanged extracted transform identity policy, shared with favorites.
`favorites_ui` owns incremental CPU-only search, virtual rows and captured-path
navigation intent; no filesystem access moves onto the GUI thread.
GUI-free37th package `focusview-collation` owns bounded system-ICU keys and
immutable section ordering. `favorite_labels` owns lexical Windows labels;
`favorite_projection_runtime` owns a bounded joined CPU worker and
`favorite_projection_ui` owns stale-result/weak-cache lifecycle.
`favorite_availability` separately owns visible-only read-only I/O and its
joined task. Captured removal is an idempotent collection mutation, distinct
from file commands. The existing
settings owner retains serialization/schema4, its4 MiB budget and atomic save
receipts. [Current candidate evidence](M8-FAVORITES.md) keeps original flyout
ordering/duplicate/unavailable behavior and the full M8 qualification open.

## M8 installer candidate boundaries

`focusview-installer` is a separate36th workspace package, without GUI, network,
association or profile access. Its manifest/path children validate bounded portable
inventories, hashes, case collisions and reparse points. Its transaction child
owns the destination lease, staged publication, durable recovery journal,
previous-version rollback and ownership-aware removal. A separate small CLI
composes those APIs. Shared `focusview-ordering` supplies Windows ordinal path
identity. The Python builder admits only verified binaries/runtime and reviewed
notice inputs, emits portable manifests and a deterministic archive, and calls
the installer's verifier. A bounded Windows leaf owns a temporary Restart Manager
inspection session, refusing in-use files without shutdown/restart operations.
The transaction/schema/path modules deny unsafe code; that inspected native leaf
contains the four API calls.23 focused package tests and the593-test full
workspace gate pass, including strict Clippy/release. Rebuilt deterministic
archives and21 actual packaged CLI commands pass in the
[candidate record](M8-INSTALLER-CANDIDATE.md). Final clean-source distribution
and packaged-viewer native interaction remain pending.

## M8 settings candidate boundaries

`focusview-storage::VersionedFile` owns opaque bounded file transactions and
recovery policy, without GUI or schema dependencies. `preferences_file` owns
the legacy RON container/schema; `preferences_value` tolerates unknown values
only at the settings boundary. `preferences_runtime` owns one bounded joined
worker, coalescing and final flush. `preferences_window` captures/restores only
the application's own window; `viewer_preferences` composes these services.
The workspace remains35packages. [Candidate evidence and limits](M8-SETTINGS-STORAGE.md)
record570/0/35 plus strict Clippy and releaseB23E21A9; native acceptance is pending.

## M8 GUI semantics and input ownership

`viewer_toolbar` owns command composition and responsive overflow;
`viewer_input` owns keyboard routing and shared text/menu/modal scope.
`viewer_accessibility` describes presented-image identity and comparison focus;
`ui_accessibility` supplies named controls, live labels and keyboard wipe.
`ui_motion` owns a read-only Windows subscription and GUI-thread style updates.
`ui_fonts` owns one bounded, joined, on-demand OS-font reader; font files are
never shipped. No codec, provider, catalog, model or native file-command policy
moves into the viewer. The35-package workspace passes546/0/35, fmt, strict
Clippy and release. [Evidence and native-input limits](M8-ACCESSIBILITY-CONTINUATION.md)
retain the complete M8 scope.

## M8 ordering and slideshow boundaries

`focusview-ordering` shares allocation-free natural and ordinal comparison
without GUI or filesystem dependencies. The semantic ordinal implementation
and factual table moved unchanged; browsing and library queries use the same
original-verified ordering. `focusview-slideshow` owns timing and immutable
selected order. `focusview-slideshow-io` owns an explicit read-only availability
task, cancellation and join. `library_ui/slides` captures ephemeral query-order
selection; `viewer_slideshow` composes existing navigation/decoder services and
close readiness. No codec, filesystem or timer implementation moves into the
viewer coordinator. The workspace has35 packages; [current evidence and limits](M8-SELECTED-SLIDESHOW.md)
retain the full milestone scope.

## M7 component and Agent boundaries

`focusview-components` owns validated catalog/dependency transitions, scoped
services/actions, risk/argument policy and a uniquely owned runtime. It has no
GUI, loader, HTTP, credential or image dependency. The fixed C ABI lives in
`focusview-component-abi`; `focusview-filmstrip-component` builds an independent
DLL depending only on that ABI. `focusview-components-windows` validates the
fixed official entrypoint and retains module/instance/callback lifetimes.
Trusted in-process components are not a third-party sandbox. Embedded feature
preferences remain distinct from actual managed runtimes; the unshipped
reference external Local Intelligence worker is not advertised as installed.

`components_ui` composes public host services with a bounded typed command queue.
`viewer_components` translates those intents to existing viewer operations.
Provider schemas, bounded JSON/SSE, single-use exact-request grants and serial
Matrix protocols live in `focusview-cloud`; it performs no network or credential
I/O. `focusview-cloud-windows` supplies explicit WinHTTP and Rust-only Credential
Manager adapters. `focusview-associations` keeps registration plans/ownership/
rollback policy separate from its per-user Windows adapter. Nothing registers
associations or reads credentials at ordinary startup. `focusview-agent` owns
conversation epochs, serial allowlisted tools, joined tasks, bounded skill
loading and private preparation/preview/export through M6 raster/output APIs.
`agent_ui` composes these services; `viewer_agent` translates only model input,
typed safe actions and saved-copy intents. Direct image modes do not load a
previously selected chat skill. Stopped/failed progress is discarded before it
can be reused in another intent. The 32-package workspace passes506/0/35, fmt,
strict Clippy and release. Each new package also passes strict Clippy separately.
The [M7 audit](M7-FINAL-AUDIT.md) records native Windows, rendered corrected-path
acceptance and clean verified publication of the completed milestone.

The earlier M6 records below retain their original scope and dates.

The final420-test profile continuation retains24 packages and moves the existing
M5 bounded PNG header/normalizer into GUI-free `focusview-raster`. Viewer color
code composes the existing frame/preview/HDR policy; all original tests remain.
Shared ICC pixel conversion, JPEG APP2 admission, TIFF IFD0 metadata and original-
precision TIFF/gray/associated-alpha samples have separate bounded children.
Hash/CLIP consumers only advance their preprocessing revisions4/3. No external
dependency version, schema, native implementation, startup-model or viewer-
coordinator business logic is added. Exact native/canonical-original outputs,
writer/worker release and source preservation pass; see [profile evidence](M6-SDR-PROFILE-CONSUMERS.md)
and [the complete functional audit](M6-FINAL-AUDIT.md). The M7 dynamic host remains
unstarted; runtime-optional Cargo packages do not claim that host is implemented.

RAW admission stays inside GUI-free raster: a bounded, cancellable IFD0 child
chooses the installed codec, while a shared Windows leaf owns apartment/stream/
async/pixel lifetimes. HEIF retains its prior color guard. Neither sensor/native
nor image-model work enters the viewer. Only two existing cache revision
constants change outside raster; no dependency, schema or package is added.
There remain24 packages. [407-test/exact native scope](M6-RAW-WORKING-SDR.md).

The persistence and image-worker repetition follow-up changes evidence only.
The explicitly invoked private probe composes public worker APIs, uses owned
model copies and never runs at product startup. No production package,
dependency, schema or viewer responsibility changes. See
[worker ownership](M6-IMAGE-WORKER-SOAK.md) and
[published-build catalog checks](M6-LIBRARY-FINAL-PERSISTENCE.md).

The AVIF EXIF continuation adds a pure bounded child of the shared primary-item
mapper. It owns association, extent and IFD0 validation; no filesystem/native/
model/UI responsibility enters that parser or the viewer. Existing color/alpha/
pixel conversion, schemas, dependency versions and24-package count stay intact.
[403-test/exact native scope](M6-AVIF-EXIF-ADMISSION.md). The OCR-format acceptance
adds evidence only; its adapter/worker/GUI boundaries are unchanged.

The combined current-image continuation stays inside the analysis worker's
existing backend contract: declared hash revision selects a fresh second phase,
and one atomic snapshot publishes both fields. The core owns sequencing,
stamp/cancel checks and rollback; desktop/native/raster adapters retain their
separate implementations. No new package/dependency/schema/coordinator logic
is added. [398-test/exact native scope](M6-COMBINED-CURRENT-ANALYSIS.md).

The current-bitmap OCR continuation retains24 packages and existing schemas/
dependency versions. `focusview-analysis` owns a GUI/codec/native-free immutable
bitmap trait, bounded worker validation and atomic text publication. The Windows
adapter owns worker-local SoftwareBitmap conversion/recognition/lifetime.
`analysis_ui/current.rs` adapts loaded CPU pixels and source stamps; the viewer
only routes active input/refinement and releases CPU ownership from prior-GPU
cache entries. No native handle, image conversion, file decode or OCR model
enters the coordinator. See [395-test/exact native scope](M6-CURRENT-BITMAP-OCR.md).

Existing bounded M5 AVIF/JPEG XL decoding, HEIF color/metadata admission and
high-depth preview reduction now belong to GUI-free `focusview-raster`.
Viewer adapters compose existing preview/frame contracts; the lazy installed
Windows HEIC adapter owns only read-only decode/async/apartment lifetime.
No codec/model/file logic enters the viewer coordinator, no startup work or
external dependency version change is added, and the count remains24 packages.
See [389-test/exact-binary native scope and unresolved format contracts](M6-ANALYSIS-FORMATS.md).

Watcher lifecycle ownership remains entirely in `focusview-library-watch`.
Its subscription wrapper acknowledges actual vendor callback disposal before
the monitor worker finishes; the UI continues polling normal shutdown. No
catalog/model/media logic or new public API enters the viewer. Four new tests
and the explicitly invoked retained soak example compose the existing core and
adapter. Only a development serde_json edge is added, with no external version
change. [Native/source/soak scope](M6-WATCH-RECOVERY.md); still24 packages.

The edited-input continuation adds `focusview-edit`, making **24 packages**.
Existing bounded recipes/history and the SDR renderer move into this GUI-free
leaf; it owns no filesystem, codecs, workers or inference. The raster adapter
applies a captured recipe; protected-output/source proofs admit its loaded-byte
digest, and upscale/erase workers own generation, edited preparation and review
caches. Their panels own captured input/review/mask invalidation. The editor
owns its unsaved decision before the close-intent/readiness adapter begins
teardown. `viewer_close.rs` composes owners, with no model or rendering logic.
See [finite source/reference/native evidence](M6-EDITED-INPUT-ACCEPTANCE.md).
Full M6 remains open; the separate M7 host remains unstarted.

The workspace now has23 packages. The optional `focusview-metadata-windows`
adapter implements the core metadata reader trait; the library keeps its
header-only default and owns batching/atomic publication. Only explicit reads
reach Windows. The GUI injects the reader; no native property, filesystem or
metadata business logic enters the coordinator. No schema/external-version
change, GPS request, model or startup task is introduced. See
[current finite scope](M6-WINDOWS-PROPERTIES.md).

The22-package runtime candidate added `focusview-model-package`, a bounded ZIP/
allowlist leaf without GUI, HTTP, catalog or inference. Models owns pure pins/
atomic storage/leases; HTTP composes explicit joined acquisition/extraction.
ONNX reexports the unchanged pin API and remains transport-free; the viewer
selects operations and presents results/restart guard. Native standalone upscale
works without a catalog; Models/runtime acquisition does not activate inference.
See [358-test/native scope](M6-RUNTIME-PACKAGE.md). No external dependency
version, new native implementation or startup activity is introduced.

The scan metadata optimization stays in the catalog worker. The independent
identity adapter still validates live handles; the viewer receives no filesystem
or cache logic. No package/dependency/unsafe/startup work was added. See
[the349-test finite candidate](M6-SCAN-PERFORMANCE.md).

The native-verified rename continuation adds the21st package,
`focusview-file-identity`: attribute-only OS handles and serializable validated
keys, without catalog/GUI/codec/model/watch responsibilities. The catalog owns
conservative annotation/album relinking and schema4, and the UI only presents
tracking availability. Startup/old-catalog opening never captures media keys.
See [finite rename evidence](M6-RENAME-ACCEPTANCE.md).

The unpublished HTTPS continuation adds a20th workspace package:
`focusview-model-http` owns transport and an explicit cancel/join worker.
`focusview-models` stays HTTP-free; only `model_ui` composes operation types.
Inference, library, raster, metadata and viewer gain no HTTP responsibilities.
Opening a panel starts no network. Runtime acquisition and native/resource
acceptance remain open; [finite HTTPS evidence](M6-HTTPS-ACCEPTANCE.md).

Updated 2026-10-30. Modularity is a product requirement. Separate source files
alone do not establish the accepted C# component/runtime behavior.

## Current implementation

The unpublished Places continuation retains19 packages. Pure location values
and explicit bounded GPS header reads belong to `focusview-metadata`; default
metadata still excludes GPS. Opt-in, source-stamped records, schema/persistence,
filtering and atomic forgetting belong to the library core. Source file I/O
stays on its worker; `library_ui/places.rs` only composes explicit controls.
The viewer coordinator gains no GPS/file logic or dependency. Disabled views
carry no Places payload; enabled pages carry a bounded optional boxed payload.
See [finite331 gate,140 C# facts and remaining acceptance](M6-PLACES-ACCEPTANCE.md).

The newer **unpublished** erase continuation has19 workspace packages.
`focusview-matte::erase` keeps context/mask geometry pure, with96 exact original
golden cases and separate bounded-work tests. `focusview-erase` owns lazy LaMa
inference and context composition; it depends on matte/model/runtime/raster,
never another image tool. Shared Gaussian/Over math moved into the raster
adapter; background's thin wrapper retains its original sigma policy. Ten
actual original C# output comparisons pass, including alpha flattening,
orientation, subcontexts and a1024×768 downsample/upsample case. Its bounded
worker now owns prepared-source fingerprints/review cache and joins on shutdown;
`erase_ui` owns brush presentation/intent. The viewer adds mutual activation,
selection, polling/output opening and close barriers, with no image/model/file
business logic. Actual worker PNG/cache/unload/active-stop checks pass; full/native
acceptance remains open.

The **unpublished** upscale continuation has18 workspace packages including the
viewer. `focusview-upscale` owns lazy tiled inference, progress and a bounded
worker/result cache. `focusview-image-output` owns source identity/fingerprint
validation and no-overwrite PNG publication, shared by upscale and backgrounds.
Neither depends on GUI, catalog, watcher or network. `upscale_ui` holds controls,
bounded preview textures and typed intent; the viewer only composes mutual
activation, source selection, polling, output opening and shutdown. Shared ONNX
cancellation uses safe I/O binding and a scoped observer joined before native
options are released. No unsafe code, transport or startup model work is added.
See [upscale evidence and remaining native gaps](M6-UPSCALE-ACCEPTANCE.md).
This code is not yet accepted natively; the published checkpoint below has16
packages. The separate M7 dynamic host remains unstarted.

The subject/background continuation makes **16 workspace packages including
the viewer**. `focusview-matte` owns dependency-free normalization and ordered,
bounded corrections. `focusview-background` owns source fingerprints, lazy
inference, rendering, protected PNG publication and its serial worker; it has
no GUI, catalog, watcher or HTTP dependency. `background_ui` holds presentation
and input intent; the viewer only composes activation, selection, polling and
shutdown. The model manager owns the separate SUBJECT file set. Native cold
startup/import does not load ONNX, and background work creates no library or
semantic store. The shared Q8 math change retains 63 exact CLIP input tensors
and 65 exact similarity hashes/sample arrays. See [partial background
acceptance](M6-BACKGROUND-ACCEPTANCE.md); earlier package counts below describe
their checkpoints, not the current total. The M7 dynamic host remains separate.

Incremental source traversal/validation belongs to `focusview-library` through
the bounded `ReconcilePaths` command. `focusview-library-watch` only coalesces
paths and chooses full recovery hints; it owns no catalog or media processing.
The host maps a hint to a command in its existing composition module. Scale
acceptance is an explicit example, never an automatic job. No new dependencies
or viewer-coordinator logic; see [finite evidence](M6-LIBRARY-INCREMENTAL-SCALE.md).

Restart-aware runtime state stays in `focusview-onnx`; its pure query performs no
filesystem discovery or activation. The optional model panel only presents that
policy and guards explicit runtime mutations. Session ownership and model writer
leases remain independent. No dependency, IPC or viewer responsibility is added.
See [finite native lifecycle evidence](M6-RUNTIME-LIFECYCLE.md). Process-lifetime
DLLs do not establish the separate M7 dynamic component host.

Oversized-index recovery stays in `focusview-storage` as an explicit metadata-only
admission/preserve API. Normal callers retain bounded refusal and content identity
checks. The semantic worker owns the recovery command and backend guard; its UI
only confirms and displays the preserved path. Storage adds no dependencies and
forbids unsafe code. The viewer coordinator gains no recovery/filesystem logic.

The semantic continuation adds `focusview-semantic-index`, making **14 workspace
packages including the viewer**. The pure semantic core owns immutable snapshots,
ordinal keys, codec and ranking; the index package owns checkpointed storage and
a bounded worker/backend contract. `semantic_ui` composes the CLIP adapter and
library's typed metadata selection. Cached ordinal keys stay inside the pure
core and add no GUI, filesystem, codec, model or network dependencies. Older
package counts below describe their earlier checkpoint.

The image-encoder continuation extracts `focusview-raster` for shared decoding,
Q8 channel operations and resampling, then adds `focusview-clip` for lazy
worker-local text/image inference. Similarity consumes the raster interface;
neither package depends on the GUI, catalog, watcher or HTTP transport. The
library core gains no model/codec dependency. An isolated third-party native
build adapter owns the pinned JPEG source refresh. The workspace now has 13
packages including the viewer; the external binding patch is a dependency.
See [independent image evidence](M6-CLIP-IMAGE-ACCEPTANCE.md). Semantic indexing
and UI integration remain separate work; the full dynamic host remains M7.

Imaging, geometry/navigation, browser, guarded files, editor recipes/rendering/
worker, native shell, animation, display and native video already have explicit
Rust modules. COM/apartment-bound media objects stay on their owning workers.
The viewer remains the composition/coordinator layer; it is still large and
does not yet expose the complete C# action/component host.

M6 introduces an actual independently testable Cargo package:
`crates/focusview-library`. Its normal dependencies are the local
`focusview-metadata` package plus `serde`, `ron`, `sha2` and calendar-only
`chrono` (`std`, no clock in the core). The UI host supplies local midnight
conversion; the core has no OS timezone dependency. See [M6 dependency review](THIRD-PARTY-M6.md).
It has no dependency on
egui/eframe, the viewer, image codecs, Windows graphics, watchers, network
clients or AI/model runtimes. It can be built/tested independently:

```powershell
cargo test -p focusview-library --locked
cargo tree -p focusview-library --edges normal
```

The continuation adds two independent workspace packages:
`focusview-metadata` reads bounded headers using only std/serde;
`focusview-library-watch` owns optional OS subscriptions using core path identity
and already-locked notify. It never owns catalog state. The UI composes them
through typed enrichment/reconciliation commands in `library_ui/watch.rs`;
the viewer gains no watch, metadata parsing or filesystem logic. Every package
joins the workspace test/lint gate. See [watch/metadata contract](M6-WATCH-METADATA.md).

The organization continuation adds core date suggestions, date/size filters,
session-only size-first streamed SHA256 duplicate discovery, cached sort keys
and bounded pages with access to all results. `library_ui/organize.rs` owns
controls/host timezone conversion and `library_ui/results.rs` owns virtualized
rows/keyboard focus. Hashing remains in the bounded cancellable catalog worker;
the viewer coordinator gains no catalog, hashing or filesystem logic. Results
and hashes are discarded on deactivation; source reconciliation invalidates
the duplicate snapshot. Third-party code is not copied into the core.

```mermaid
flowchart LR
  Host[Viewer composition] --> UI[Library UI adapter]
  Formats[Media inventory] -->|extension policy| UI
  UI -->|typed commands| Service[Library service]
  Service --> Model[Catalog and query model]
  Service --> Scan[Bounded metadata scanner]
  Service --> Store[Private catalog store]
  Service --> Metadata[Bounded header metadata package]
  UI --> Watch[Optional OS watch adapter]
  Watch -->|coalesced root hints| UI
  Service -->|bounded result view| UI
  UI -->|Open path intent| Host
```

`src/library_ui.rs` owns activation, control state and result display. The
host supplies the existing media-extension policy; the library does not copy
the viewer's format registry or initialize codecs to index a folder. Opening
an item returns a path intent to the existing guarded viewer workflow. Library
code cannot reach viewer internals, caches, editor pixels or native players.

## Optional lifecycle and safety contract

- The library starts off. Showing its surface does not instantiate a service.
  Explicit Enable creates one worker and opens only its independent Rust store.
- With Watch folders off, only explicit Add/Refresh scans roots. Loading the
  saved catalog does not walk roots. Explicit Watch registers/reconciles saved
  roots and then coalesces notifications; it stops on deactivation. Explicit
  photo-metadata commands read bounded headers. Neither path decodes pixels
  or initializes intelligence models.
- Typed commands serialize mutations. One in-flight command, one bounded
  result slot and cancellation/progress atomics prevent an unbounded backlog.
  The UI receives at most 500 result entries rather than the entire catalog.
- Only the private catalog is writable. Root/album removal edits references;
  scanning, ratings and tags never rewrite, move or delete source media.
- Deactivate, closing the library surface and entering the editor cancel work
  and release both catalog and OS-watch workers when acknowledged. Application close waits
  cooperatively. Source files remain read-only and cancellation cannot publish
  a partially scanned snapshot.
- The store uses a single-writer OS lease, bounded schema validation, private
  staging, flush, external-identity recheck and atomic publication. Corrupt or
  unknown catalogs are preserved and reported rather than silently reset.

The package is linked at build time and optional at runtime. It is **not** a
user-installable or dynamically unloaded plugin. Those are distinct claims.

## Historical M6 boundary and C# component reference

Local OCR continuation adds independent `focusview-analysis` (model/store/worker,
no GUI/OS OCR/codecs/network/models) and `focusview-ocr-windows` (native adapter).
`focusview-storage` now shares the catalog's opaque-byte publication/lease policy
with analysis; each caller retains schema/validation ownership. Library depends
on neither analysis nor OCR. `analysis_ui` routes explicit jobs and results;
`shutdown` combines readiness from independent owners. The viewer owns no OCR
implementation or catalog I/O. These are build-time packages with lazy services,
not the complete dynamically managed M7 component host. Current source/native
acceptance scopes are in [M6-OCR-ACCEPTANCE.md](M6-OCR-ACCEPTANCE.md).

The similarity continuation adds GUI-free `focusview-similarity` for codec and
Q8 raster work. It depends on the analysis identity/hash contract; analysis
depends on no codec. `analysis_ui/backend.rs` composes the two worker-local
adapters; `analysis_ui/proposal.rs` holds frozen intent. Ranking/store policy
stays in the analysis package and saved selection in the library package.
Current tests and remaining native/format scope are recorded in
[M6-SIMILARITY-ACCEPTANCE.md](M6-SIMILARITY-ACCEPTANCE.md).

The model/text continuation adds `focusview-models` (streaming verified artifacts,
file-set leases and explicit jobs; no GUI/HTTP/inference), `focusview-semantic`
(bounded tokenizer/vector math; no GUI/activation/native session) and
`focusview-onnx` (explicit pinned CPU adapter; no transport/viewer). `model_ui`
routes setup intents; the viewer adds routing and close readiness only. The
same file-set leases prevent replacement while native sessions use their models.
Showing setup creates neither workers/directories nor model sessions. Backend
and exact-binary native scopes are in
[M6-MODELS-SEMANTIC-ACCEPTANCE.md](M6-MODELS-SEMANTIC-ACCEPTANCE.md).

Reference pin remains `020831ed3254c1b60ac652f96bedd3c50aab40b0`.
The boundaries follow its `FocusView.Core/Library/*`, lazy
`MainPage.Library.cs`, `Services/LibraryIndexService.cs` and deferred-startup
contracts. Its component architecture additionally includes
`FocusView.Contracts/Components/*`, `FocusViewComponentHost`,
`FocusViewInProcessComponentRuntimeManager`, `FocusViewActionRegistry`,
runtime service/context leases and component enablement/preferences.

M7 now implements the registry/action/runtime/loader boundary
described above. Bounded milestone acceptance is tracked in the [M7 audit](M7-FINAL-AUDIT.md);
the older M6 boundary description below retains its historical scope.
This library service is a concrete unit that a future host can activate and
adapt to actions; no fake plugin registry or placeholder AI implementation is
introduced to imply parity. M6's OCR/search/local image tools should follow
similarly separate services and explicit lifecycle boundaries. Existing viewer
coordination should keep shrinking as behavior moves behind those interfaces.

CI runs tests and strict Clippy over **all workspace packages**, with formatting
and release compilation retained. New modules must join that gate; a successful
viewer-only build is insufficient evidence for an independent package.

## M8 viewer orientation continuation

The Info continuation extracts `viewer_info` and `edit_dialogs`. Pure
`telemetry_pixels`, joined `telemetry_runtime` and `telemetry_ui` separate
sampling, source/worker lifetime and GUI state. Captures borrow loaded pixels;
Info starts no analysis/model service or full oriented CPU image. Shared modal
semantics stay in `ui_accessibility`. [Current evidence](M8-INFO-ACCESSIBILITY.md)
records255 root passes,635/0/36 full gate and exact optimizedC59623DA native
modal/Info/Explorer checks plus schema4 restart. The complete M8 table remains
open; finite application-zoom evidence does not accept physical DPI/hardware.

The GUI-free edit package owns normalized D4 math and exact CPU permutations. Root preferences_transforms owns lexical durable identities; viewer_orientation coordinates acknowledged state and captured-path UI intent. Raw decoder/refinement/cache identities stay with their owners. Editor snapshots keep original SHA and a separate base without consuming user recipe slots. The analysis core adds only a generic worker preparation hook; the host owns orientation materialization and epoch guards. Clipboard source proof and pixel work remain on its worker. See M8-VIEWER-ORIENTATION.md for tested scopes and remaining native acceptance.


The M8 visual gate exposed a root folder-monitor shutdown race. The small
`live_folder_subscription` adapter waits on native callback destruction on the
folder worker; callback state and GUI context are released before acknowledgement.
The UI continues polling its existing joined-close guard. Event coalescing,
path identity and index reconciliation remain in their existing owners.

`native_window_gestures` owns only the captured viewer window's UI-thread
subclass and bounded non-client hit regions. `viewer_header` and `viewer_window`
provide caption and border geometry; Windows retains native move/resize and
double-click semantics. The adapter never manufactures input or touches another
process's window. Removal/destroy handling retains callback-state lifetime.
Headless/other-platform layouts keep their existing viewport-command path.
`ui_chrome` retains keyboard discovery until pointer activity and uses the same
pure visibility timer for pointer hide behavior; idle keyboard reveal does not
schedule continuous frames. No worker, codec or settings transaction moves into
these boundaries.

## Contextual editor visual continuation

`ui_icon_transform` mirrors or rotates a single Fluent glyph galley while
retaining the normal text renderer's atlas/clipping path. The common action
widget keeps its existing focus, keyboard and accessibility semantics. No new
font or bitmap asset is imported.

`edit_stroke_input` bounds ordered pointer packets that complete between frames;
canvas ownership/overlay checks remain in `edit_canvas`. `edit_save` owns legacy
save/revert command routing and Cancel-first overwrite consent. Automatic copy
name selection, immutable recipe rendering and staged filesystem commits remain
in `edit_worker`; only the explicit overwrite job uses `native_shell`'s atomic
existing-file replacement. Save As/copy commits retain no-replace semantics.

`focusview-edit::markup_erase` owns whole-stroke intersection and transformed
convex visibility clipping. Its bounded, cancellable search runs only on the
editor worker; the UI blocks recipe commands until one result is committed as
one undo step. Completed short pointer packets and ordinary captured drags use
the same operation. Pixel rendering, source files and thumbnail work stay with
their previous owners.

`edit_dock` owns the fixed right dock, history/tab rows, scrolling tool body
and save/revert composition. `edit_crop` owns pending crop presentation,
including original pixel ratios and orientation swap; pure ratio fitting stays
in `focusview-edit`. `edit_controls` paints legacy rails and labels over egui's
existing keyboard/accessibility slider input. `edit_tonal_dock` and
`edit_markup_dock` compose adjustment/filter and Draw choices; recipe commits,
source snapshots, renders and copy transactions remain with their original
owners. No optional model or native Share implementation moves into these UI
modules. Adjacent `Navigate` is distinct from external `Open`: both use the
unsaved guard and joined editor lifetime, while accepted in-folder navigation
reuses only the tool selection on a fresh source/history. The viewer still owns
canonical file selection and the native edge controls. All native/optimized
visual qualification remains scoped in STATUS and M8-VISUAL-PARITY.
