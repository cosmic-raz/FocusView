# Read-only C# CLIP oracle

Links the original tokenizer, embedding math, verified installer and semantic
service from the clean reference at `020831ed3254c1b60ac652f96bedd3c50aab40b0`.
No C# source/install/settings are changed. Keep compiler output, public model
copies and oracle output under ignored `artifacts/`; never commit model weights.

Copy `Program.cs` and `Reference.csproj` to a new artifacts subdirectory. Build
with .NET SDK 8.0.424 and `-p:ReferenceRoot=<absolute-clean-reference-directory>`.
Run the resulting DLL with four explicit arguments: `tokens` or `text`, private
model directory, query JSON array, and output JSON path. `tables` uses the same
argument count and writes .NET 8.0.30 category/lowercase/regex facts; its model
and input arguments are unused. Use the pinned model files from the catalog.

`Generate-Tables.py` accepts that table JSON, the official .NET v8.0.30
`WebUtility.cs` (SHA256 checked), and an output directory. Run `cargo fmt` after
reviewing regenerated Rust. Preserve the .NET and Unicode notices under
`third_party/`. This probe is a development oracle, never a runtime sidecar.

`prepare` invokes the original private image preprocessor and writes indexed
little-endian f32 tensors plus metadata/errors to the specified output directory.
`raw` is a diagnostic copy of the pre-resize stages, explicitly Q8, and writes
packed RGB. `image` calls original image inference for an explicit list of paths;
select only the accepted `prepare` rows and retain excluded reference errors.
`Compare-Images.py` compares both manifests and vectors strictly, validates sizes
and reference digests, and separately records reference failures. No numeric
pixel/vector tolerance is used. These modes use the same four-argument syntax.
