# Local synced-source original oracle

`Reference.csproj` links the unchanged `SyncedPhotoSourceDiscovery.cs` from pinned
C#`020831ed3254c1b60ac652f96bedd3c50aab40b0`. No original source is copied or
modified. `Program.cs` supplies24 synthetic Windows path/existence scenarios;
the callback never inspects a real provider account or photo. `golden.json` is
the actual .NET8 output, consumed by the Rust Windows policy test.

Use the local .NET8 SDK, an empty NuGet source list and private build paths:

```powershell
dotnet build Reference.csproj -c Release -p:ReferenceRoot=C:\path\to\pinned-reference -p:BaseIntermediateOutputPath=C:\owned\oracle\obj\ -p:OutputPath=C:\owned\oracle\bin\
dotnet C:\owned\oracle\bin\Reference.dll > golden.json
```

Run the built DLL directly when relocating output; `dotnet run` may still look
in its default output directory. The first such launcher failure is retained
privately. The oracle covers the four original test scenarios plus iCloud
fallback/profile variants, lexical and separator normalization, relative/empty
input, drive/UNC/extended paths, cross-provider/global duplicates, nested path
boundaries and six Unicode account names. Resource limits and cancellation are
separate Rust tests; they are deliberate bounds beyond this pure original policy.
