// Read-only links to the pinned original C# core; no inference or media access.
using System.Diagnostics;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using FocusView.Core.Intelligence;

if (args.Length != 2 || !int.TryParse(args[0], out int count) || (count != 50000 && count != 250000))
    throw new ArgumentException("Expected 50000/250000 and NEW owned output");
string output = Path.GetFullPath(args[1]);
if (!Path.IsPathFullyQualified(args[1]) || File.Exists(output) ||
    !new DirectoryInfo(Path.GetDirectoryName(output)!).Name.StartsWith("m6-semantic-perf-", StringComparison.Ordinal))
    throw new ArgumentException("New owned artifact output required");

var build = Stopwatch.StartNew();
var entries = new SemanticIndexEntry[count];
var modified = DateTimeOffset.UnixEpoch.AddTicks(10000);
using var inputHash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
for (int row = 0; row < count; row++)
{
    string path = @"C:\FocusViewSynthetic\semantic-bench\image-" + row.ToString("D6", CultureInfo.InvariantCulture) + ".png";
    uint state = unchecked((uint)(row + 1) * 2654435761u);
    var vector = new sbyte[512];
    for (int d = 0; d < 512; d++)
    {
        state = unchecked(state * 1664525u + 1013904223u);
        vector[d] = unchecked((sbyte)(state >> 24));
    }
    entries[row] = new SemanticIndexEntry(path, 17, modified, vector);
    inputHash.AppendData(Encoding.UTF8.GetBytes(path));
    inputHash.AppendData([0]);
    inputHash.AppendData(System.Runtime.InteropServices.MemoryMarshal.AsBytes(vector.AsSpan()));
}
var snapshot = new SemanticIndexSnapshot("semantic-perf-v1", entries: entries);
string inputSha = Convert.ToHexString(inputHash.GetHashAndReset());
var eligible = new HashSet<string>(entries.Where((_, i) => i % 2 == 0).Select(e => e.Path), StringComparer.OrdinalIgnoreCase);
var query = Enumerable.Range(0, 512).Select(i => ((i * 13) % 101 - 50) / 50f).ToArray();
build.Stop();

var cases = new List<object>();
foreach (var spec in new[] { (K: 100, Filtered: false), (K: 500, Filtered: false), (K: 500, Filtered: true) })
{
    IReadOnlySet<string>? filter = spec.Filtered ? eligible : null;
    for (int warm = 0; warm < 12; warm++)
        _ = SemanticSearchEngine.Search(snapshot, query, filter, spec.K);
    GC.Collect();
    GC.WaitForPendingFinalizers();
    GC.Collect();
    var ms = new List<double>();
    var allocations = new List<long>();
    SemanticSearchHit[] hits = [];
    for (int run = 0; run < 15; run++)
    {
        long before = GC.GetAllocatedBytesForCurrentThread();
        long start = Stopwatch.GetTimestamp();
        hits = SemanticSearchEngine.Search(snapshot, query, filter, spec.K);
        long elapsed = Stopwatch.GetTimestamp() - start;
        long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
        ms.Add(elapsed * 1000d / Stopwatch.Frequency);
        allocations.Add(allocated);
    }
    cases.Add(new
    {
        k = spec.K, filtered = spec.Filtered, ms, allocations,
        hits = hits.Select(h => new { path = h.Path, score_bits = BitConverter.DoubleToInt64Bits(h.Score).ToString("X16") })
    });
}
using var outputStream = new FileStream(output, FileMode.CreateNew, FileAccess.Write, FileShare.None);
JsonSerializer.Serialize(outputStream, new
{
    engine = "original-csharp", runtime = Environment.Version.ToString(),
    processor_count = Environment.ProcessorCount, count, input_sha256 = inputSha,
    build_ms = build.Elapsed.TotalMilliseconds, cases
});
Console.WriteLine($"Original C# benchmark {count}: 3 cases x 15 samples; input {inputSha}");
