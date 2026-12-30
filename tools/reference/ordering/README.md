# Original natural filename ordering oracle

Links the unchanged C# `NaturalFileNameComparer` from immutable reference
`020831ed3254c1b60ac652f96bedd3c50aab40b0`. It compares synthetic names, including
ASCII punctuation, arbitrary-length digit runs, zero padding, Unicode casing,
supplementary characters and non-ASCII digits; it opens no media or owner data.
The output also contains factual .NET8 BMP invariant-uppercase mappings.

Build using the portable .NET8 SDK with an explicit `ReferenceRoot` and output
directory under ignored `artifacts/`. Run `Reference.dll <new-output.json>`.
Package sources are cleared; build/output never goes into the reference checkout.
The regular Rust test consumes the factual golden and checks all pair signs.
This is valid-Unicode string parity; unpaired UTF-16 surrogates are not Rust `str`.
