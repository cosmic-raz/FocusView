# Windows photo search properties

Optional native adapter for `focusview_metadata::PhotoReader`. Constructing it
does no OS work. The GUI injects it into the library worker; the library's
default reader remains the independent bounded-header implementation.

An explicit read first retains bounded JPEG/PNG/classic-TIFF header facts, then
asks Windows for exactly the pinned C# service's five search properties:
title, keywords, date taken, camera manufacturer and camera model. It requests
no location properties and owns no catalog, GUI, watcher, HTTP, pixel decoder
or inference session. Sources over512MiB or without a verified file identity
retain bounded headers only. Paths and the returned StorageFile identity are
checked; source replacement/stamp changes abort derived publication.

Title/keywords join the existing description without a schema change. Each
field stays within256 UTF-8 bytes, at most32 keywords are admitted and controls
are sanitized. Known Windows dates use UTC at the catalog's existing whole-
second precision; subsecond data is deliberately rounded down. Unknown header
timezones remain unknown. The native operation polls cooperative cancellation;
installed Windows property handlers have no claimed hard runtime/memory bound.

See [reference, tests and acceptance scope](../../docs/M6-WINDOWS-PROPERTIES.md).
Existing locked windows-rs dependencies use the reviewed Microsoft MIT notice
in `third_party/windows-rs-MIT.txt`; no new external version is introduced.
