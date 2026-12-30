# Read-only semantic-index oracle

Copy this project into an ignored artifacts directory. Build with the portable
.NET SDK 8.0.424 and `-p:ReferenceRoot=<absolute clean pinned C# checkout>`.
It links the original snapshot, binary codec and embedding math at
`020831ed3254c1b60ac652f96bedd3c50aab40b0`, without modifying them.
Run the built DLL with one explicit owned output directory. Synthetic path
strings are never opened as media. Outputs contain original snapshot/codec bytes,
deterministic ranked results and .NET 8.0.30 ordinal case facts. No model, viewer,
legacy settings or installed index is accessed. Keep build/output under artifacts.

`Generate-Ordinal.py` validates the pinned runtime and long-s exclusion, then
emits the factual Rust uppercase mapping table. Format the generated file with
rustfmt before comparing it to the checked-in source. Scores retain explicit
IEEE-754 bits, and wire/embedding bytes use hex, avoiding JSON floating parsing
as a source of apparent tolerance or equality.

The `rank <owned-index.bin> <C#-text-goldens.json> <expected-revision> <new-output.json>`
mode uses the original codec and search math to read an explicit Rust checkpoint
and rank every supplied nonempty query. It never runs a model or opens media.
