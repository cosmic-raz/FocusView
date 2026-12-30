# M7 dependency review

The provider protocol core adds `base64 = 0.22.1`, under its MIT license option
(crate declares `MIT OR Apache-2.0`). The cached original manifest and MIT text
were inspected. [The original MIT notice](../third_party/base64-0.22.1-LICENSE-MIT.txt)
is retained for distribution. It encodes/decodes bounded in-memory payloads and
contains no provider transport or authentication behavior.

Existing reviewed/pinned `serde`, `serde_json`, `sha2`, `url`, `windows` and
`windows-sys` packages are reused. New Windows adapter features reference
Credential Manager, WinHTTP, LibraryLoader, Registry and Shell SDK APIs. No new
third-party native DLL, downloaded model, plugin binary or asset is imported.
The official Filmstrip DLL and its C ABI are original repository source.

M7 uses no billable service or uploaded photo for implementation/acceptance.
Paid provider endpoints exist only as future explicitly approved application
operations; all current HTTP acceptance traffic is synthetic loopback traffic.
