using System.Text.Json;
using FocusView.Core.Integrations;

const string profile = @"C:\Users\Ada";
string pictures = Path.Combine(profile, "Pictures");
string personal = Path.Combine(profile, "OneDrive");
string work = Path.Combine(profile, "OneDrive - Work");
var cases = new List<object>();
void Add(string name, string? user, string? pics, string?[] roots, string[] existing)
{
    var present = new HashSet<string>(existing, StringComparer.OrdinalIgnoreCase);
    var sources = SyncedPhotoSourceDiscovery.Discover(user, pics, roots, present.Contains);
    cases.Add(new {name, profile=user, pictures=pics, roots, existing,
        sources=sources.Select(s => new {provider=(int)s.Provider,name=s.DisplayName,path=s.Path})});
}
Add("original-existing", profile, pictures, [personal, personal.ToUpperInvariant(), work, null, ""],
    [Path.Combine(personal,"Pictures"),Path.Combine(personal,"Photos"),Path.Combine(work,"Camera Roll"),
     Path.Combine(pictures,"iCloud Photos"),Path.Combine(pictures,"iCloud Photos","Photos")]);
Add("original-malformed",profile,"relative-pictures",["relative-onedrive","\0bad"],[]);
Add("original-no-root",profile,pictures,[personal],[personal,Path.Combine(personal,"Photos"),Path.Combine(personal,"Pictures")]);
Add("original-nested",profile,pictures,[personal,Path.Combine(personal,"Pictures")],
    [Path.Combine(personal,"Pictures"),Path.Combine(personal,"Pictures","Photos")]);
Add("icloud-container",profile,pictures,[],[Path.Combine(pictures,"iCloud Photos")]);
Add("icloud-profile",profile,pictures,[],[Path.Combine(profile,"iCloudPhotos","Photos"),Path.Combine(profile,"iCloud Photos","Photos")]);
Add("null",null,null,[],[]);
Add("relative",@"C:relative",@"\relative",[@"C:OneDrive",@"\OneDrive","", "   "],[]);
Add("trim-root",profile,pictures,[personal+"\\",personal+"/"],[Path.Combine(personal,"Photos")]);
Add("lexical",profile,pictures,[personal+@"\one\..\.", personal+@"\..\OneDrive"],[Path.Combine(personal,"Photos")]);
Add("separators",profile,pictures,[personal.Replace('\\','/')+"//"],[Path.Combine(personal,"Photos")]);
Add("volume-root",null,null,[@"C:\"],[@"C:\Photos",@"C:\Pictures",@"C:\Camera Roll"]);
Add("unc-root",null,null,[@"\\owned-server\owned-share\OneDrive\"],
    [@"\\owned-server\owned-share\OneDrive\Photos",@"\\owned-server\owned-share\OneDrive\Pictures"]);
Add("extended",null,null,[@"\\?\C:\owned\OneDrive"],[@"\\?\C:\owned\OneDrive\Photos"]);
Add("different-provider-overlap",profile,personal,[personal],[Path.Combine(personal,"Pictures"),Path.Combine(personal,"iCloud Photos","Photos")]);
Add("global-dedup",profile,personal,[Path.Combine(personal,"iCloud Photos")],[Path.Combine(personal,"iCloud Photos","Photos")]);
Add("boundary",null,null,[@"C:\owned\OneDrive",@"C:\owned\OneDrive\PicturesExtra"],
    [@"C:\owned\OneDrive\Pictures",@"C:\owned\OneDrive\PicturesExtra\Photos"]);
foreach (var label in new[]{"OneDrive - বাংলা","OneDrive - 中","OneDrive - 😀","OneDrive - ẞ","OneDrive - ı","OneDrive - ſ"})
{
    string root=Path.Combine(profile,label);
    Add("unicode-"+label,profile,pictures,[root,root.ToUpperInvariant()],
        [Path.Combine(root,"Photos"),Path.Combine(root,"Pictures"),Path.Combine(root,"Camera Roll")]);
}
Add("provider-order",profile,pictures,[work,personal],
    [Path.Combine(work,"Photos"),Path.Combine(work,"Pictures"),Path.Combine(work,"Camera Roll"),
     Path.Combine(personal,"Photos"),Path.Combine(personal,"Pictures"),Path.Combine(personal,"Camera Roll"),
     Path.Combine(profile,"iCloudPhotos","Photos"),Path.Combine(pictures,"iCloud Photos","Photos")]);
Console.WriteLine(JsonSerializer.Serialize(cases,new JsonSerializerOptions{WriteIndented=true}));
