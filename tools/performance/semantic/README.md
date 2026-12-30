# Matched semantic-core benchmark

This separate tool links the unchanged accepted C# snapshot, embedding math and
search at `020831ed3254c1b60ac652f96bedd3c50aab40b0`, and the current Rust
`focusview-semantic`. It never opens synthetic paths as files, decodes media,
loads models, touches legacy state or downloads dependencies. It is not a
whole-application, inference or resource-soak comparison.

`Run.ps1 -ReferenceRoot <clean pinned checkout> -Dotnet <SDK-8.0.424 dotnet.exe>`
creates a fresh ignored `artifacts/m6-semantic-perf-<UTC>/` directory, copies
the harnesses there and builds before sampling. Rust uses production's thin LTO,
eight codegen units and stripped symbols. Requires cached Cargo/.NET packages,
Python and AC power; it does not install anything. Do not run while doing other
builds or native acceptance. Record thermal/power variation and retain every run.

Both implementations generate exactly the same deterministic 512-sbyte vectors,
paths and float32 query. Counts are bounded to 50,000 and 250,000. Cases are
top-100/all, top-500/all and top-500 with every other identity eligible. Each
process performs twelve warmups and fifteen measured searches per case. Fixed
C#,Rust,Rust,C# at 50k and Rust,C#,C#,Rust at 250k yields thirty samples per engine
and case. Median and nearest-rank P95 retain all samples. Paths and IEEE-754 score
bits, case shapes and fixture SHA256 must match exactly, or comparison fails.

Run `python -X utf8 Compare.py <directory> --output <new-summary.json>` for
existing raw files. `--series cache` admits e.g. `rust-50000-cache-b1.json`.
Each helper refuses existing outputs and only admits a parent whose name begins
`m6-semantic-perf-`; these guards do not substitute for choosing owned artifacts.

Search allocations use .NET's current-thread allocated bytes and a benchmark-only
Rust global allocator that delegates unchanged to `System`. Accounting differs
between runtimes; this verifies the finite 250k-byte 50k/top-100 allocation budget,
not memory superiority or residency. Rust's immutable cached UTF-16 ordinal keys
add snapshot memory. Allocation instrumentation lives only in this standalone
tool; product packages retain their unsafe-code restrictions. The fixture-build
duration includes hashing and eligibility preparation and is not startup latency.

No binaries, model weights, result files, logs or personal media belong in Git.
See `docs/M6-SEMANTIC-PERFORMANCE.md` for admitted and unfavorable measurements.
