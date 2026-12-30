using System.Text.Json;
using FocusView.Core.Library;
using FocusView.Core.Session;
string output=Path.GetFullPath(args[0]);
string root=@"C:\FocusViewSynthetic";
string[] names=["Image2.png","image2.png","image02.png","image10.png","[.png","_.png","é2.png","É02.png","a2.png","A2.png","a10.png","𐐀2.png","𐐨2.png","σ.png","ς.png","Σ.png","ſ.png","s.png","K.png","k.png","same.png","same.png","same.png","same.png"];
string[] folders=["a","[","é","𐐨","𐐀","A"];
var facts=names.Select((name,i)=>new {id=i,path=Path.Combine(root,folders[i%folders.Length],$"case{i:000}",name),name,bytes=(i%5+1)*100L,created_ms=(i%4+1)*1000L,modified_ms=(i%3+1)*1000L}).ToArray();
var entries=facts.Select(x=>new LibraryMediaEntry(x.path,root,x.name,".png",MediaKind.StaticImage,x.bytes,DateTimeOffset.FromUnixTimeMilliseconds(x.created_ms),DateTimeOffset.FromUnixTimeMilliseconds(x.modified_ms))).ToArray();
var snapshot=new LibraryCatalogSnapshot(7,[root],entries,updatedAtUtc:DateTimeOffset.UnixEpoch);
var ids=facts.ToDictionary(x=>x.path,x=>x.id,StringComparer.Ordinal);
var queries=new List<object>();
foreach(var field in new[]{LibrarySortField.Name,LibrarySortField.DateModified,LibrarySortField.DateCreated,LibrarySortField.FileSize,LibrarySortField.DateTaken})foreach(bool descending in new[]{false,true}) {
 var options=new LibraryQueryOptions(SortField:field,SortDirection:descending?LibrarySortDirection.Descending:LibrarySortDirection.Ascending);
 queries.Add(new {field=field.ToString(),descending,ids=LibraryQueryEngine.Query(snapshot,options).Select(x=>ids[x.Path]).ToArray()});
}
using var stream=new FileStream(output,FileMode.CreateNew);
JsonSerializer.Serialize(stream,new{reference="020831ed3254c1b60ac652f96bedd3c50aab40b0",runtime=Environment.Version.ToString(),root,entries=facts,queries});
Console.WriteLine($"Original library query: {facts.Length} entries, {queries.Count} complete orderings.");
