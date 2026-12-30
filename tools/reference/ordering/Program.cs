// Read-only linked-source ordering oracle. Names are synthetic strings, never paths opened.
using System.Text.Json;
using FocusView.Core.Session;
string output=Path.GetFullPath(args[0]);
string[] names=["","0","00","000","01","1","2","02","10","image2.png","Image2.png","image02.png","image9.jpg","image99999999999999999999.jpg","image100000000000000000000.jpg","A","a","B","b","[","]","_","`","a2","A02","a10","a-2","a_2","a 2","a.2","é2","É2","é02","ä","Ä","İ","i","ı","I","ſ","s","S","ß","ẞ","K","K","k","σ","ς","Σ","á2","Á02","𐐀","𐐨","😀","বাংলা2","বাংলা10","٢","２","a0b2","a00b1"];
var rows=new List<int[]>();
for(int i=0;i<names.Length;i++)for(int j=0;j<names.Length;j++)
 rows.Add([i,j,Math.Sign(NaturalFileNameComparer.Instance.Compare(names[i],names[j]))]);
var upper=new List<int[]>();
for(int i=0;i<=char.MaxValue;i++){char value=(char)i;char folded=char.ToUpperInvariant(value);if(folded!=value)upper.Add([i,folded]);}
using var file=new FileStream(output,FileMode.CreateNew);
JsonSerializer.Serialize(file,new{reference="020831ed3254c1b60ac652f96bedd3c50aab40b0",runtime=Environment.Version.ToString(),names,rows,upper});
Console.WriteLine($"Original natural order: {names.Length} names, {rows.Count} comparisons, {upper.Count} BMP uppercase facts.");
