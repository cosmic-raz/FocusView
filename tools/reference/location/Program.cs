using FocusView.Core.Library;
using System.Text;
using System.Globalization;
CultureInfo.CurrentCulture=CultureInfo.InvariantCulture;
string target=Path.GetFullPath(args[0]);if(File.Exists(target))throw new IOException("New output required");
string Hex(string s)=>Convert.ToHexString(Encoding.UTF8.GetBytes(s)).ToLowerInvariant();string Bits(double d)=>BitConverter.DoubleToUInt64Bits(d).ToString("x16");
string[] labels=["","  Example\t place\n","a\0\u001bb",new string('x',200),new string('z',159)+"😀",new string('z',159)+" a","🦀 test\u00a0place"];
var coordinates=new(double,double)[]{(0,-0d),(48.8584,2.2945),(-33.8587,151.214),(90,180),(-90,-180),(1.2345675,-1.2345675),(1.2345685,-1.2345685),(.0000005,-.0000005),(Math.BitDecrement(.0000005),Math.BitIncrement(-.0000005)),(90.000001,0),(0,180.000001),(double.NaN,0),(0,double.PositiveInfinity),(double.NegativeInfinity,0)};
var rows=new List<string>{"# Original C# 020831ed3254c1b60ac652f96bedd3c50aab40b0; .NET "+Environment.Version+"; f64 bits / UTF8 hex / original normalized output"};
foreach(var(lat,lon)in coordinates)foreach(string label in labels){var p=new Dictionary<string,object>{{LibraryGpsMetadataParser.LatitudeDecimalProperty,lat},{LibraryGpsMetadataParser.LongitudeDecimalProperty,lon},{LibraryGpsMetadataParser.AreaInformationProperty,label}};var r=LibraryGpsMetadataParser.Parse(p);rows.Add(string.Join('\t',"D",Bits(lat),Bits(lon),Hex(label),r?.CoordinateText??"-",Hex(r?.Label??""),"end"));}
var dms=new(double[] Lat,string LR,double[] Lon,string OR)[]{(new[]{48d,51,30.24},"n",new[]{2d,17,40.2},"e"),(new[]{33d,51,31.32}," S ",new[]{151d,12,50.4}," E "),(new[]{90d,0,0},"N",new[]{180d,0,0},"W"),(new[]{90d,0,1},"N",new[]{0d,0,0},"E"),(new[]{1d,60,0},"N",new[]{0d,0,0},"E"),(new[]{1d,0,60},"N",new[]{0d,0,0},"E")};
foreach(var c in dms)foreach(string label in labels){var p=new Dictionary<string,object>{{LibraryGpsMetadataParser.LatitudeProperty,c.Lat},{LibraryGpsMetadataParser.LongitudeProperty,c.Lon},{LibraryGpsMetadataParser.LatitudeReferenceProperty,c.LR},{LibraryGpsMetadataParser.LongitudeReferenceProperty,c.OR},{LibraryGpsMetadataParser.AreaInformationProperty,label}};var r=LibraryGpsMetadataParser.Parse(p);rows.Add(string.Join('\t',new[]{"M"}.Concat(c.Lat.Select(Bits)).Append(Hex(c.LR)).Concat(c.Lon.Select(Bits)).Append(Hex(c.OR)).Append(Hex(label)).Append(r?.CoordinateText??"-").Append(Hex(r?.Label??"")).Append("end")));}
using(var f=new FileStream(target,FileMode.CreateNew))f.Write(Encoding.UTF8.GetBytes(string.Join('\n',rows)+"\n"));Console.WriteLine($"Original location rows: {rows.Count-1}");
