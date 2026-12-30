using FocusView.Core.Intelligence;
using System.Security.Cryptography;
using System.Text;
// Calls the original methods unchanged; never writes to the reference checkout.
string target=Path.GetFullPath(args[0]);if(File.Exists(target))throw new IOException("New golden output required");
var sizes=new(int W,int H)[]{(1,1),(2,7),(33,25),(400,300),(6000,4000),(32768,1),(1000,1000),(127,129)};
var rows=new List<string>{"# Original C# 020831ed3254c1b60ac652f96bedd3c50aab40b0; .NET "+Environment.Version+"; sourceW,sourceH,pattern,maskW,maskH,x,y,width,height,painted,sha256"};
foreach(var(w,h)in sizes)for(int pattern=0;pattern<6;pattern++)foreach(var(ow,oh)in new[]{(512,512),(32,17)}){
    var strokes=Strokes(pattern);var p=GenerativeEraseMaskBuilder.PlanContext(w,h,strokes);byte[] mask=GenerativeEraseMaskBuilder.RasterizeForContext(w,h,strokes,p,ow,oh);
    rows.Add($"{w},{h},{pattern},{ow},{oh},{p.X},{p.Y},{p.Width},{p.Height},{mask.Count(v=>v==255)},{Convert.ToHexString(SHA256.HashData(mask)).ToLowerInvariant()}");
}
using(var file=new FileStream(target,FileMode.CreateNew))file.Write(Encoding.UTF8.GetBytes(string.Join('\n',rows)+"\n"));
Console.WriteLine($"Original context/mask rows: {rows.Count-1}");
static GenerativeEraseStroke[] Strokes(int p){
    GenerativeEraseStroke S(float r,params(float X,float Y)[] points)=>new(r,points.Select(p=>new SubjectMaskPoint(p.X,p.Y)).ToArray());
    return p switch{0=>[S(.05f,(.5f,.5f))],1=>[S(.0025f,(0,0))],2=>[S(.025f,(-.1f,.2f),(.4f,.8f),(1.1f,1.2f))],3=>[S(.01f,(.1f,.9f),(.8f,.1f)),S(.25f,(.6f,.6f))],4=>[S(.25f,(1,1))],5=>[S(.0025f,(.5f,.5f),(.5f,.5f))],_=>throw new ArgumentOutOfRangeException()};
}
