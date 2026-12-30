// Read-only original C# snapshot/codec/ranking oracle. No model or media access.
using System.Text;
using System.Text.Json;
using FocusView.Core.Intelligence;
if(args.Length==5&&args[0]=="rank"){
 using var input=File.OpenRead(args[1]);var snapshot=SemanticIndexBinaryCodec.Read(input,args[3]);
 using var prompts=JsonDocument.Parse(File.ReadAllText(args[2]));var rankSearches=new List<object>();
 foreach(var row in prompts.RootElement.GetProperty("results").EnumerateArray()){
  var query=row.GetProperty("query").GetString()!;if(string.IsNullOrWhiteSpace(query)||Encoding.UTF8.GetByteCount(query)>4096)continue;
  var vector=row.GetProperty("embedding").EnumerateArray().Select(v=>v.GetSingle()).ToArray();
  var hits=SemanticSearchEngine.Search(snapshot,vector,maximumResults:500);
  rankSearches.Add(new{query,hits=hits.Select(h=>new{path=h.Path,score=h.Score,score_bits=BitConverter.DoubleToInt64Bits(h.Score).ToString("X16")})});
 }
 File.WriteAllText(args[4],JsonSerializer.Serialize(new{entries=snapshot.Entries.Count,generation=snapshot.Generation,searches=rankSearches}));Console.WriteLine($"Original C# reads Rust checkpoint: {snapshot.Entries.Count} entries / {rankSearches.Count} searches");return;
}
if(args.Length!=1)throw new ArgumentException("Expected owned output directory");
Directory.CreateDirectory(args[0]);
var upper=new List<int[]>();var exceptions=new List<int[]>();
for(int c=0;c<=0x10FFFF;c++){
 if(!Rune.IsValid(c))continue;var rune=new Rune(c);var mapped=Rune.ToUpperInvariant(rune);if(mapped==rune)continue;
 if(StringComparer.OrdinalIgnoreCase.Equals(rune.ToString(),mapped.ToString()))upper.Add([c,mapped.Value]);else exceptions.Add([c,mapped.Value]);
}
File.WriteAllText(Path.Combine(args[0],"ordinal-facts.json"),JsonSerializer.Serialize(new{runtime=Environment.Version.ToString(),upper,exceptions}));
const string revision="semantic-golden-v1";
DateTimeOffset modified=new(2026,8,28,1,30,0,TimeSpan.Zero);
string[] names=["zeta","a","B","A","kelvin-k","kelvin-K","long-s-S","long-s-ſ","turkish-i","turkish-ı","turkish-İ","sigma-σ","sigma-ς","sigma-Σ","supp-𐐨","supp-𐐀","বাংলা","emoji-😀"];
static float[] Vector(int axis){var v=new float[512];v[axis%8]=1f;v[16]=0.125f;return v;}
SemanticIndexEntry Entry(string name,int ordinal)=>new(Path.GetFullPath(@"C:\FocusViewSynthetic\"+name+".png"),ordinal+1,modified.AddTicks(ordinal),SemanticEmbedding.Quantize(Vector(ordinal)));
var entries=names.Select((name,i)=>Entry(name,i)).ToArray();
var first=new SemanticIndexSnapshot(revision,4,entries,modified);
var updates=new[]{Entry("new",27),Entry("B",31),Entry("b",40)};
var second=first.WithUpdates(updates,modified.AddMinutes(1));
var current=second.Entries.Select(e=>new SemanticFileIdentity(e.Path,e.SizeBytes,e.ModifiedUtc)).ToArray();
current=[..current.Reverse(),new SemanticFileIdentity(second.Entries[0].Path,999,modified),new SemanticFileIdentity(second.Entries[0].Path,second.Entries[0].SizeBytes,second.Entries[0].ModifiedUtc)];
var unchanged=second.Reconcile(current,modified.AddMinutes(2));if(!ReferenceEquals(unchanged,second))throw new Exception("Expected unchanged reconciliation");
var final=second.Reconcile(current.Where(x=>!x.Path.Contains("emoji")).Select(x=>x.Path.Contains("zeta")?x with {SizeBytes=999}:x),modified.AddMinutes(3));
object State(string name,SemanticIndexSnapshot s){using var bytes=new MemoryStream();SemanticIndexBinaryCodec.Write(bytes,s);return new{name,revision=s.ModelRevision,generation=s.Generation,updated_ticks=s.UpdatedAtUtc.UtcDateTime.Ticks,entries=s.Entries.Select(e=>new{path=e.Path,size=e.SizeBytes,modified_ticks=e.ModifiedUtc.UtcDateTime.Ticks,embedding=Convert.ToHexString(e.Embedding.Span.ToArray().Select(x=>unchecked((byte)x)).ToArray())}),bytes_hex=Convert.ToHexString(bytes.ToArray())};}
var searches=new List<object>();
var dense=new float[512];uint seed=4821;for(int i=0;i<512;i++){seed=unchecked(seed*1664525+1013904223);dense[i]=((int)(seed%1024)-512)/512f;}
foreach(var query in new[]{Vector(0),Vector(1),Vector(5),Vector(0).Select(x=>-x).ToArray(),dense})foreach(var maximum in new[]{1,5,500})foreach(var filtered in new[]{false,true}){
 HashSet<string>? eligible=filtered?first.Entries.Where((_,i)=>i%3!=0).Select(e=>e.Path.ToUpperInvariant()).ToHashSet(StringComparer.OrdinalIgnoreCase):null;
 var hits=SemanticSearchEngine.Search(first,query,eligible,maximum);searches.Add(new{query,maximum,eligible=eligible?.ToArray(),hits=hits.Select(h=>new{path=h.Path,score=h.Score,score_bits=Convert.ToHexString(BitConverter.GetBytes(h.Score))})});
}
File.WriteAllText(Path.Combine(args[0],"index-golden.json"),JsonSerializer.Serialize(new{reference="020831ed3254c1b60ac652f96bedd3c50aab40b0",runtime=Environment.Version.ToString(),initial=entries.Select(e=>new{path=e.Path,size=e.SizeBytes,modified_ticks=e.ModifiedUtc.UtcDateTime.Ticks,embedding=Convert.ToHexString(e.Embedding.Span.ToArray().Select(x=>unchecked((byte)x)).ToArray())}),states=new[]{State("initial",first),State("updates",second),State("reconciled",final)},searches}));
Console.WriteLine($"Original semantic oracle: {first.Entries.Count} normalized entries, {searches.Count} searches, {upper.Count} ordinal uppercase facts, {exceptions.Count} exclusions; .NET {Environment.Version}");
