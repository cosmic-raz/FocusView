# Original C# erase-mask oracle

This project links unchanged `GenerativeEraseMaskBuilder.cs` and
`SubjectMaskCorrection.cs` from immutable reference
`020831ed3254c1b60ac652f96bedd3c50aab40b0`. It calls their actual public methods.
It neither rewrites those methods nor writes to that checkout. No NuGet source
or package is needed. Use the portable .NET8 SDK and an explicit **new** output:

```powershell
dotnet run --configuration Release --project tools/reference/erase/Mask.csproj -p:ReferenceRoot=<reference-checkout> -- artifacts/mask-golden-r1.csv
```

The checked golden uses .NET8.0.30:96 contexts/binary masks across eight source
shapes, six stroke patterns and512×512/32×17 masks. Inputs include clamps,
minimum/maximum radii, repeated points, edges, non-square and1-pixel axes.
Exact CSV SHA256:
`b3dd7db0ef40e9ff66926406c38197c5b0914eb4385b310e7a04e29900f94070`.
The regular Rust test compares context rectangles, painted counts and complete
mask SHA256. Rust's independent admission/cancel/work limits are tested
separately; C# success beyond those limits is not implied.
