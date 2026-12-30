# Measures visible pixel changes of a newly launched Windows Rust viewer.
# Works with an unmodified M2-C or M2-D EXE. Draws snapshots via PrintWindow.
# Only sends background key messages to its own HWND. Does not touch user input.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$ExecutablePath,
    [Parameter(Mandatory=$true)][string]$FixtureDirectory,
    [ValidateRange(2,12)][int]$Steps = 8,
    [ValidateSet('bounce','forward')][string]$Pattern = 'bounce',
    [ValidateRange(10,500)][int]$PostFrameIdleMs = 180,
    [ValidateRange(1000,10000)][int]$FrameTimeoutMs = 5000,
    [string]$OutputDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $ExecutablePath).Path
$dir = (Resolve-Path -LiteralPath $FixtureDirectory).Path
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
if (-not $OutputDirectory) {$OutputDirectory = Join-Path $repo 'artifacts\performance\visual'}
$runDir = Join-Path $OutputDirectory ((Get-Date).ToUniversalTime().ToString('yyyyMMddTHHmmssfffZ') + '-' + [Guid]::NewGuid().ToString('N').Substring(0,5))
[IO.Directory]::CreateDirectory($runDir) | Out-Null

Add-Type -AssemblyName System.Drawing
if (-not ('FocusViewVisualProbeNative' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
[StructLayout(LayoutKind.Sequential)]
public struct FocusViewVisualRect { public int Left, Top, Right, Bottom; }
public static class FocusViewVisualProbeNative {
 [DllImport("user32.dll")]public static extern bool GetWindowRect(IntPtr h,out FocusViewVisualRect rect);
 [DllImport("user32.dll")]public static extern bool PrintWindow(IntPtr h,IntPtr hdc,uint flags);
 [DllImport("user32.dll")]public static extern bool PostMessage(IntPtr h,uint msg,IntPtr w,IntPtr l);
}
'@
}

function Get-ExpectedColor([string]$file) {
    $bm = [Drawing.Bitmap]::FromFile($file)
    try {
        $c = $bm.GetPixel([int]($bm.Width*0.5),[int]($bm.Height*0.5))
        return @([int]$c.R,[int]$c.G,[int]$c.B)
    } finally { $bm.Dispose() }
}
function Is-ColorMatch([int[]]$actual,[int[]]$expected) {
    return [Math]::Abs($actual[0]-$expected[0]) -lt 25 -and
           [Math]::Abs($actual[1]-$expected[1]) -lt 25 -and
           [Math]::Abs($actual[2]-$expected[2]) -lt 25
}
function Get-Metric([double[]]$values) {
    if($null -eq $values -or $values.Count -eq 0){return $null}
    [double[]]$s=$values|Sort-Object
    $mid=[int][Math]::Floor($s.Count/2)
    $median=if($s.Count%2 -eq 1){$s[$mid]}else{($s[$mid-1]+$s[$mid])/2}
    $p95=[Math]::Max(0,[Math]::Ceiling($s.Count*0.95)-1)
    return [pscustomobject]@{count=$s.Count;median_ms=[Math]::Round($median,1);p95_ms=[Math]::Round($s[$p95],1);min_ms=$s[0];max_ms=$s[$s.Count-1]}
}

$expected=@{}
for($i=1;$i -le ($Steps+1);$i++){
    $path=Join-Path $dir ("image$i.jpg")
    if(-not(Test-Path -LiteralPath $path)){throw "Fixture missing: $path"}
    $expected[$i] = @(Get-ExpectedColor $path)
}

$process=$null
$canvas=$null
$readFailures=0
$measurements=@()
try {
    $process=Start-Process -FilePath $exe -ArgumentList @(Join-Path $dir 'image1.jpg') -PassThru
    $wait=[Diagnostics.Stopwatch]::StartNew()
    while($wait.ElapsedMilliseconds -lt 15000){
        $process.Refresh()
        if($process.HasExited){throw 'Viewer exited during warmup'}
        if($process.MainWindowHandle -ne [IntPtr]::Zero -and $process.Responding){break}
        Start-Sleep -Milliseconds 80
    }
    if($process.MainWindowHandle -eq [IntPtr]::Zero){throw 'No responsive HWND'}
    $rect=New-Object FocusViewVisualRect
    $viewportWait=[Diagnostics.Stopwatch]::StartNew()
    do {
        $process.Refresh()
        if ($process.HasExited) {throw 'Viewer exited before viewport creation'}
        $hwnd=$process.MainWindowHandle
        if($hwnd -ne [IntPtr]::Zero){
            [FocusViewVisualProbeNative]::GetWindowRect($hwnd,[ref]$rect)|Out-Null
        }
        $w=$rect.Right-$rect.Left; $h=$rect.Bottom-$rect.Top
        if($w -ge 600 -and $h -ge 400) {break}
        Start-Sleep -Milliseconds 90
    } while ($viewportWait.ElapsedMilliseconds -lt 15000)
    if($w -lt 600 -or $h -lt 400){throw "Native viewport stayed $w x $h after warmup"}
    $x=[int]($w*0.425); $y=[int]($h*0.60)
    $canvas=New-Object Drawing.Bitmap($w,$h)
    function Read-FrameColor {
        $graphics=[Drawing.Graphics]::FromImage($canvas)
        try {
            $dc=$graphics.GetHdc()
            try {
                $ok=[FocusViewVisualProbeNative]::PrintWindow($hwnd,$dc,2)
            } finally {$graphics.ReleaseHdc($dc)}
        } finally {$graphics.Dispose()}
        if(-not $ok){$script:readFailures++;return @(0,0,0)}
        $c=$canvas.GetPixel($x,$y)
        return @([int]$c.R,[int]$c.G,[int]$c.B)
    }

    $initial=[Diagnostics.Stopwatch]::StartNew()
    $firstReady=$false
    do {
        $actual=@(Read-FrameColor)
        if (Is-ColorMatch $actual $expected[1]) {
            $firstReady=$true
            break
        }
        Start-Sleep -Milliseconds 20
    } while ($initial.ElapsedMilliseconds -lt 12000)
    if(-not $firstReady){
        $failedCapture = Join-Path $runDir 'initial-frame-debug.png'
        $canvas.Save($failedCapture, [Drawing.Imaging.ImageFormat]::Png)
        throw ("Initial sample mismatch; actual="+($actual -join ',')+
            ' expected='+($expected[1] -join ',')+
            ' printwindow_failures='+$readFailures+
            ' window='+$w+'x'+$h+
            ' capture='+$failedCapture)
    }
    $initialVisibleMs=[Math]::Round($initial.Elapsed.TotalMilliseconds,2)
    Start-Sleep -Milliseconds 1500

    $current=1
    for ($step=1;$step -le $Steps;$step++) {
        if ($Pattern -eq 'bounce') {
            $next=if($current -eq 1){2}else{1}
            $key=if($next -gt $current){0x27}else{0x25}
        } else {
            $next=$current+1
            $key=0x27
        }
        $watch=[Diagnostics.Stopwatch]::StartNew()
        [FocusViewVisualProbeNative]::PostMessage($hwnd,0x100,[IntPtr]$key,[IntPtr]::Zero)|Out-Null
        Start-Sleep -Milliseconds 32
        [FocusViewVisualProbeNative]::PostMessage($hwnd,0x101,[IntPtr]$key,[IntPtr]::Zero)|Out-Null
        $settled=$false
        do {
            $actual=@(Read-FrameColor)
            if (Is-ColorMatch $actual $expected[$next]) {
                $settled=$true
                break
            }
            Start-Sleep -Milliseconds 12
        } while ($watch.ElapsedMilliseconds -lt $FrameTimeoutMs)
        $watch.Stop()
        $process.Refresh()
        $measurements += [pscustomobject]@{
            step=$step
            from=$current
            to=$next
            visible=$settled
            visible_after_ms=if($settled){[Math]::Round($watch.Elapsed.TotalMilliseconds,2)}else{$null}
            responding=$process.Responding
            private_memory_mib=[Math]::Round($process.PrivateMemorySize64/1MB,1)
            sample_rgb=$actual -join ','
        }
        if(-not $settled){throw "Step $step did not render target image $next within timeout"}
        $current=$next
        Start-Sleep -Milliseconds $PostFrameIdleMs
    }
} finally {
    if($canvas){$canvas.Dispose()}
    if($process){
        $process.Refresh()
        if(-not $process.HasExited){
            $process.CloseMainWindow()|Out-Null
            if(-not $process.WaitForExit(3000)){
                $process.Kill()
                $process.WaitForExit(3000)|Out-Null
            }
        }
    }
}
[double[]]$times=@($measurements|Where-Object visible|ForEach-Object { [double]$_.visible_after_ms })
$report=[pscustomobject]@{
    schema=1
    measurement_class='visual-printwindow-approximate'
    binary_sha256=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    executable=$exe
    pattern=$Pattern
    fixture_dir=$dir
    fixture_count=$expected.Count
    sample_position=@($x,$y)
    initial_visible_ms=$initialVisibleMs
    visual_latency=Get-Metric $times
    requests=$measurements
    printwindow_failures=$readFailures
    note='Approximate PrintWindow visual response; includes screenshot polling overhead, not GPU-present latency. Compare matched binaries and identical input on a quiet machine.'
}
$reportPath=Join-Path $runDir 'report.json'
$report|ConvertTo-Json -Depth 8|Set-Content -LiteralPath $reportPath -Encoding UTF8
$report|ConvertTo-Json -Depth 8
Write-Output ("Report: "+$reportPath)
