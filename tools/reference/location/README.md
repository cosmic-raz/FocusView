# Original C# location oracle

Links unchanged `LibraryLocation.cs` from reference
`020831ed3254c1b60ac652f96bedd3c50aab40b0`. No package/network is needed.
Pass the pinned clean checkout and an explicit **new** output path:

```powershell
dotnet run --configuration Release --project tools/reference/location/Location.csproj -p:ReferenceRoot=<reference-checkout> -- artifacts/location-golden-r1.tsv
```

The .NET8.0.30 golden has140 actual parser/normalizer outputs:14 decimal pairs
and6 DMS cases, each with7 labels. Inputs include bounds/nonfinite values,
six-decimal away-from-zero ties/signed zero, whitespace/controls, UTF-16 budgets
and a surrogate-boundary truncation. f64 inputs are exact IEEE bits; labels use
hex UTF-8. The Rust test compares normalized coordinate text and UTF-8 labels.
This does not establish every Windows property-handler object type or raw
container behavior. The explicit raw-header reader has separate bounded tests.

Golden SHA256:
`6ab8873d4f09343578a891249aa7a92af70d3886a66e062ba2927966d613df51`.
