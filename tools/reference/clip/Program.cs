// Standalone read-only probe of original linked C# code; keep generated output under artifacts.
using System.Text.Json;
using FocusView.Core.Intelligence;
using FocusView.Services;
using Microsoft.ML.OnnxRuntime;
using System.Text;
using System.Text.RegularExpressions;
using System.Security.Cryptography;
if(args.Length!=4)throw new ArgumentException("mode private-model-directory queries.json output.json");
if(args[0] is not ("tokens" or "text" or "tables" or "prepare" or "image" or "raw"))throw new ArgumentException("Unknown probe mode");
if(args[0]=="tables"){
 static int[][] Ranges(Func<char,bool> predicate){var result=new List<int[]>();int start=-1;for(int c=0;c<=65536;c++){bool yes=c<65536&&predicate((char)c);if(yes&&start<0)start=c;if(!yes&&start>=0){result.Add([start,c-1]);start=-1;}}return result.ToArray();}
 var lower=new List<int[]>();for(int c=0;c<=0x10FFFF;c++){if(!Rune.IsValid(c))continue;var value=Rune.ToLowerInvariant(new Rune(c)).Value;if(value!=c)lower.Add([c,value]);}
 var regexes=Enumerable.Range('a',26).Select(c=>new Regex($"\\A{(char)c}\\z",RegexOptions.IgnoreCase|RegexOptions.CultureInvariant)).ToArray();
 var aliases=new List<int[]>();for(int c=128;c<=65535;c++){var s=((char)c).ToString();for(int i=0;i<26;i++)if(regexes[i].IsMatch(s))aliases.Add([c,'a'+i]);}
 File.WriteAllText(args[3],JsonSerializer.Serialize(new{runtime=Environment.Version.ToString(),letters=Ranges(char.IsLetter),numbers=Ranges(char.IsNumber),whitespace=Ranges(char.IsWhiteSpace),lower,aliases}));
 Console.WriteLine($"TABLES lower={lower.Count} aliases={aliases.Count} .NET={Environment.Version}");return;
}
var models=Path.GetFullPath(args[1]);

string[] inputs=JsonSerializer.Deserialize<string[]>(File.ReadAllText(args[2]))!;
if(args[0]=="raw"){
 Directory.CreateDirectory(args[3]);var rows=new List<object>();
 for(int i=0;i<inputs.Length;i++){using var image=new ImageMagick.MagickImage(inputs[i]);image.AutoOrient();image.ColorSpace=ImageMagick.ColorSpace.sRGB;image.Alpha(ImageMagick.AlphaOption.Remove);image.Depth=8;var bytes=image.ToByteArray(ImageMagick.MagickFormat.Rgb);var file=$"{i:D3}.rgb";File.WriteAllBytes(Path.Combine(args[3],file),bytes);rows.Add(new{source=inputs[i],file,width=image.Width,height=image.Height});}
 File.WriteAllText(Path.Combine(args[3],"raw.json"),JsonSerializer.Serialize(rows));Console.WriteLine($"Diagnostic original pre-resize RGB: {rows.Count} inputs");Console.WriteLine(ImageMagick.MagickNET.SupportedFormats.First(x=>x.Format==ImageMagick.MagickFormat.Jpeg).Description);return;
}
if(args[0]=="prepare"){
 Directory.CreateDirectory(args[3]);var rows=new List<object>();int preparedCount=0;
 var prepare=typeof(LocalSemanticSearchService).GetMethod("PrepareImage",System.Reflection.BindingFlags.Static|System.Reflection.BindingFlags.NonPublic)!;
 for(int i=0;i<inputs.Length;i++){var path=Path.GetFullPath(inputs[i]);using var metadata=new ImageMagick.MagickImage(path);metadata.AutoOrient();metadata.ColorSpace=ImageMagick.ColorSpace.sRGB;var meta=new{background=metadata.BackgroundColor?.ToString(),page=metadata.Page.ToString(),width=metadata.Width,height=metadata.Height};try{var values=(float[])prepare.Invoke(null,[path,CancellationToken.None])!;var bytes=new byte[values.Length*sizeof(float)];Buffer.BlockCopy(values,0,bytes,0,bytes.Length);string name=$"{i:D3}.f32";File.WriteAllBytes(Path.Combine(args[3],name),bytes);preparedCount++;rows.Add(new{source=path,file=name,elements=values.Length,sha256=Convert.ToHexString(SHA256.HashData(bytes)),meta});}catch(Exception e){rows.Add(new{source=path,error=e.InnerException?.Message??e.Message,meta});}}
 File.WriteAllText(Path.Combine(args[3],"prepared.json"),JsonSerializer.Serialize(rows));Console.WriteLine($"REFERENCE preprocessing: {preparedCount} tensors / {rows.Count} cases; errors retained");return;
}
var tokenizer=new ClipTokenizer(Path.Combine(models,"clip_vocab.json"),Path.Combine(models,"clip_merges.txt"));
using var service=new LocalSemanticSearchService(Path.Combine(models,"clip_text_quantized.onnx"),Path.Combine(models,"clip_vision_quantized.onnx"),Path.Combine(models,"clip_vocab.json"),Path.Combine(models,"clip_merges.txt"));
var results=new List<object>();
foreach(var input in inputs){
 var tokens=tokenizer.Tokenize(input);
 var cleaned=Regex.Replace(System.Net.WebUtility.HtmlDecode(System.Net.WebUtility.HtmlDecode(input)).Trim(),@"\s+"," ",RegexOptions.CultureInvariant).ToLowerInvariant();
 var pattern=(Regex)typeof(ClipTokenizer).GetField("TokenPattern",System.Reflection.BindingFlags.Static|System.Reflection.BindingFlags.NonPublic)!.GetValue(null)!;
 float[]? embedding=args[0]=="text"?await service.EncodeTextAsync(input,CancellationToken.None):args[0]=="image"?await service.EncodeImageAsync(input,CancellationToken.None):null;
 results.Add(new{query=input,cleaned,pieces=pattern.Matches(cleaned).Select(x=>x.Value).ToArray(),tokens,embedding,quantized=embedding is null?null:SemanticEmbedding.Quantize(embedding).Select(x=>(int)x).ToArray()});
}
File.WriteAllText(args[3],JsonSerializer.Serialize(new{runtime=OrtEnv.Instance().GetVersionString(),results}));
Console.WriteLine($"REFERENCE {args[0]} count={results.Count} ORT={OrtEnv.Instance().GetVersionString()}");
