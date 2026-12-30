# Reference-only C# adapter of the accepted FocusView Direct2D graph.
# Requires PowerShell on .NET 10 and the existing cached Vortice packages.
# Does not load, launch, build or change the original C# app.
param(
 [string] $FixtureRoot = (Join-Path $PSScriptRoot '../../artifacts/m5-hdr-20261023'),
 [string] $NuGetRoot = (Join-Path $env:USERPROFILE '.nuget/packages'),
 [float] $OutputNits = 80,
 [string] $OutputRoot = ''
)
$ErrorActionPreference='Stop'
$fixtureDirectory=[IO.Path]::GetFullPath($FixtureRoot)
if (-not [float]::IsFinite($OutputNits) -or $OutputNits -lt 1 -or $OutputNits -gt 10000) { throw 'Invalid SDR output peak' }
$referenceDirectory=if($OutputRoot){[IO.Path]::GetFullPath($OutputRoot)}else{$fixtureDirectory}
[IO.Directory]::CreateDirectory($referenceDirectory) | Out-Null
$nuget=$NuGetRoot
$assemblies=@(
 "$nuget/sharpgen.runtime/2.4.2-beta/lib/net8.0/SharpGen.Runtime.dll",
 "$nuget/sharpgen.runtime.com/2.4.2-beta/lib/net8.0/SharpGen.Runtime.COM.dll",
 "$nuget/vortice.mathematics/2.1.0/lib/net10.0/Vortice.Mathematics.dll",
 "$nuget/vortice.directx/3.8.3/lib/net10.0/Vortice.DirectX.dll",
 "$nuget/vortice.dxgi/3.8.3/lib/net10.0/Vortice.DXGI.dll",
 "$nuget/vortice.direct3d11/3.8.3/lib/net10.0/Vortice.Direct3D11.dll",
 "$nuget/vortice.direct2d1/3.8.3/lib/net10.0/Vortice.Direct2D1.dll"
)
foreach($assembly in $assemblies){Add-Type -Path $assembly}
$references=$assemblies+@(Get-ChildItem (Join-Path $PSHOME ref) -Filter '*.dll' | Select-Object -ExpandProperty FullName)
Add-Type -CompilerOptions /unsafe,/nowarn:1701 -ReferencedAssemblies $references -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using Vortice.Direct3D;
using Vortice.Direct3D11;
using Vortice.Direct2D1;
using Vortice.DXGI;
using Vortice.Mathematics;
using ColorManagement = Vortice.Direct2D1.Effects.ColorManagement;
using AlphaMode = Vortice.DCommon.AlphaMode;
using PixelFormat = Vortice.DCommon.PixelFormat;
public static class CSharpHdrReference {
 [DllImport("combase.dll")] static extern int RoInitialize(uint kind);
 [DllImport("combase.dll")] static extern void RoUninitialize();
 public static string[] DisplayInventory(){
  var result=new System.Collections.Generic.List<string>();
  using var factory=DXGI.CreateDXGIFactory1<IDXGIFactory1>();
  for(uint a=0;a<16;a++){
   if(factory.EnumAdapters1(a,out IDXGIAdapter1 adapter).Failure)break;
   using(adapter)for(uint o=0;o<16;o++){
    if(adapter.EnumOutputs(o,out IDXGIOutput output).Failure)break;
    using(output){
     if(!output.Description.AttachedToDesktop)continue;
     using var advanced=output.QueryInterface<IDXGIOutput6>();var info=advanced.Description1;
     result.Add($"adapter={a}; output={o}; color_space={info.ColorSpace}; bits={info.BitsPerColor}; min_nits={info.MinLuminance}; max_nits={info.MaxLuminance}; max_full_frame_nits={info.MaxFullFrameLuminance}");
    }
   }
  }
  return result.ToArray();
 }
 public static byte[] Run(string raw,int width,int height,float peak,float outputNits) {
  if(width<=0||height<=0||(long)width*height>4000000||new FileInfo(raw).Length!=(long)width*height*8)throw new ArgumentException("Reference input has invalid geometry/length");
  return Task.Run(()=>Render(File.ReadAllBytes(raw),width,height,peak,outputNits)).GetAwaiter().GetResult();
 }
 static unsafe byte[] Render(byte[] raw,int width,int height,float peak,float outputNits){
  int hr=RoInitialize(1);if(hr<0)Marshal.ThrowExceptionForHR(hr);
  try {
   D3D11.D3D11CreateDevice(null,DriverType.Warp,DeviceCreationFlags.BgraSupport,new[]{Vortice.Direct3D.FeatureLevel.Level_11_1,Vortice.Direct3D.FeatureLevel.Level_11_0},out ID3D11Device d3d,out _,out ID3D11DeviceContext immediate).CheckError();
   using(d3d)using(immediate)using(var dxgi=d3d.QueryInterface<IDXGIDevice>())using(var device=D2D1.D2D1CreateDevice(dxgi,null))using(var ctx=device.CreateDeviceContext(DeviceContextOptions.None)){
    ctx.RenderingControls=new RenderingControls{BufferPrecision=BufferPrecision.PerChannel32Float};
    using var ctx5=ctx.QueryInterface<ID2D1DeviceContext5>();
    using var pq=ctx5.CreateColorContextFromDxgiColorSpace(ColorSpaceType.RgbFullG2084NoneP2020);
    using var linear=ctx.CreateColorContext(ColorSpace.ScRgb,Array.Empty<byte>());
    using var srgb=ctx.CreateColorContext(ColorSpace.Srgb,Array.Empty<byte>());
    using var sourceColor=new ColorManagement(ctx){SourceColorContext=pq,DestinationColorContext=linear,SourceRenderingIntent=ColorManagementRenderingIntent.Perceptual,DestinationRenderingIntent=ColorManagementRenderingIntent.Perceptual,AlphaMode=ColorManagementAlphaMode.Straight,Quality=ColormanagementQuality.Best};
    using var tone=new ID2D1Effect(ctx.CreateEffect(EffectGuids.HdrToneMap));
    tone.SetValue((uint)HDRToneMapProperties.InputMaxLuminance,peak);
    tone.SetValue((uint)HDRToneMapProperties.OutputMaxLuminance,outputNits);
    tone.SetValue((uint)HDRToneMapProperties.DisplayMode,HDRToneMapDisplayMode.Sdr);
    tone.SetInput(0,sourceColor.Output,true);
    using var white=new ID2D1Effect(ctx.CreateEffect(EffectGuids.WhiteLevelAdjustment));
    white.SetValue((uint)WhiteLevelAdjustmentProperties.InputWhiteLevel,80f);
    white.SetValue((uint)WhiteLevelAdjustmentProperties.OutputWhiteLevel,outputNits);
    white.SetInput(0,tone.Output,true);
    using var premultiply=new ID2D1Effect(ctx.CreateEffect(EffectGuids.Premultiply));
    premultiply.SetInput(0,white.Output,true);
    using var output=new ColorManagement(ctx){SourceColorContext=linear,DestinationColorContext=srgb,SourceRenderingIntent=ColorManagementRenderingIntent.Perceptual,DestinationRenderingIntent=ColorManagementRenderingIntent.Perceptual,AlphaMode=ColorManagementAlphaMode.Premultiplied,Quality=ColormanagementQuality.Best};
    output.SetInput(0,premultiply.Output,true);
    fixed(byte* p=raw){
     using var source=ctx.CreateBitmap(new SizeI(width,height),(IntPtr)p,(uint)(width*8),new BitmapProperties1(new PixelFormat(Format.R16G16B16A16_UNorm,AlphaMode.Premultiplied),96f,96f,BitmapOptions.None));
     sourceColor.SetInput(0,source,true);
     using var target=ctx.CreateBitmap(new SizeI(width,height),IntPtr.Zero,0,new BitmapProperties1(new PixelFormat(Format.R32G32B32A32_Float,AlphaMode.Premultiplied),96f,96f,BitmapOptions.Target));
     using var staging=ctx.CreateBitmap(new SizeI(width,height),IntPtr.Zero,0,new BitmapProperties1(new PixelFormat(Format.R32G32B32A32_Float,AlphaMode.Premultiplied),96f,96f,BitmapOptions.CpuRead|BitmapOptions.CannotDraw));
     ctx.Target=target;ctx.BeginDraw();ctx.DrawImage(output.Output,null,null,Vortice.Direct2D1.InterpolationMode.NearestNeighbor,CompositeMode.SourceCopy);var rendered=ctx.EndDraw();ctx.Target=null;rendered.CheckError();
     staging.CopyFromBitmap(target).CheckError();var mapped=staging.Map(MapOptions.Read);
     try {
      byte[] result=new byte[width*height*4];
      for(int y=0;y<height;y++)for(int x=0;x<width;x++){
       float* pixel=(float*)((byte*)mapped.Bits+y*mapped.Pitch)+4*x;float alpha=Math.Clamp(pixel[3],0,1);int a=(int)Math.Round(alpha*255,MidpointRounding.AwayFromZero);int i=(y*width+x)*4;
       if(a==0)continue;
       for(int c=0;c<3;c++)result[i+c]=(byte)Math.Round(Math.Clamp(pixel[c]/alpha,0,1)*255,MidpointRounding.AwayFromZero);
       result[i+3]=(byte)a;
      }
      return result;
     }finally{staging.Unmap();sourceColor.SetInput(0,null,true);}
    }
   }
  }finally{RoUninitialize();}
 }
}
'@
$results=@()
foreach($fixture in @(@{name='ramp';w=640;h=180;peak=10000},@{name='alpha';w=400;h=160;peak=1000})){
 $data=[CSharpHdrReference]::Run((Join-Path $fixtureDirectory ('reference-'+$fixture.name+'.rgba16le')),$fixture.w,$fixture.h,$fixture.peak,$OutputNits)
 [IO.File]::WriteAllBytes((Join-Path $referenceDirectory ('csharp-'+$fixture.name+'.rgba')),$data)
 $results+=@{fixture=$fixture.name;bytes=$data.Length;first_rgba=@($data[0..3]);output_reference_nits=$OutputNits;method='C# Vortice adapter of accepted Direct2D graph; RGBA32F readback then straight SDR8'}
}
$results | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $referenceDirectory 'csharp-hdr-reference.json') -Encoding utf8
$results | ConvertTo-Json -Depth 4
[CSharpHdrReference]::DisplayInventory() | Tee-Object (Join-Path $referenceDirectory 'display-inventory.txt')
