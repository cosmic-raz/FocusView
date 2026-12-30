# Pinned local runtime package adapter

`focusview-model-package` has no GUI, HTTP, catalog, model session or startup
work. The explicit acquisition worker downloads a length/SHA256-pinned vendor
package; this leaf reads only allowlisted members into `focusview-models`'s
streaming, cancellable, independently pinned publication.

Archive limit256MiB; directory4MiB/4096 entries; member name1024 bytes; local
and central extra fields/comments4096 bytes;32 selected files/256MiB total
output. Stored/Deflate only; split archives, ZIP64, encryption, duplicate names,
unsafe paths, selected symlinks, inconsistent headers/sizes, truncation and bad
CRC/compressed lengths are refused. Archive member names never become output
paths. The full directory and all selected headers pass before publication.
No arbitrary extraction tree, shell, installer, native activation or file upload.

The exact `Microsoft.ML.OnnxRuntime.DirectML1.24.4` package matches the pinned
C# project; selecting its two Windows x64 DLLs retains the existing runtime
pins and CPU execution policy. Full archive SHA256 is pinned separately. The
other official CPU NuGet/GitHub binaries differ and are deliberately not used.
Completed members survive cancellation/failure; retry skips verified files.
The acquisition worker deletes its verified package cache after success and
uses no network when both DLLs already verify. Explicit removal includes a
retained installer package. Runtime process-residency still requires restart
before download/import/removal after first native activation.
