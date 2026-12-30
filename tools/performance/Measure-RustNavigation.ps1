# Measures the app-owned foreground worker, prefetch hits and GPU reuse.
# Launches and closes only its own Rust process; never sends global keyboard input.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$ExecutablePath,
    [Parameter(Mandatory=$true)][string]$ImagePath,
    [ValidateRange(1,100)][int]$Steps = 6,
    [ValidateRange(100,2500)][int]$IntervalMs = 700,
    [ValidateSet('forward','bounce')][string]$Pattern = 'bounce',
    [string]$OutputDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$exe = (Resolve-Path -LiteralPath $ExecutablePath -ErrorAction Stop).Path
$image = (Resolve-Path -LiteralPath $ImagePath -ErrorAction Stop).Path
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $root 'artifacts\performance\navigation' }
$runId = (Get-Date).ToUniversalTime().ToString('yyyyMMddTHHmmssfffZ')
$runDirectory = Join-Path $OutputDirectory ($runId + '-' + [Guid]::NewGuid().ToString('N').Substring(0,6))
New-Item -ItemType Directory -Path $runDirectory -Force | Out-Null
$stdout = Join-Path $runDirectory 'stdout.log'
$stderr = Join-Path $runDirectory 'stderr.log'
$env:RUST_LOG = 'focusview_rust=info,warn'
$env:NO_COLOR = '1'
$env:RUST_LOG_STYLE = 'never'

if (-not ('FocusViewRustNavigationProbe' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class FocusViewRustNavigationProbe {
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr wp, IntPtr lp);
}
'@
}

function Get-Metric {
    param([double[]]$Values)
    if ($null -eq $Values -or $Values.Count -eq 0) { return $null }
    [double[]]$sorted = $Values | Sort-Object
    $middle = [int][Math]::Floor($sorted.Count / 2)
    $median = if ($sorted.Count % 2 -eq 1) {
        $sorted[$middle]
    } else {
        ($sorted[$middle - 1] + $sorted[$middle]) / 2.0
    }
    $p95index = [Math]::Max(0,[int][Math]::Ceiling($sorted.Count * 0.95)-1)
    return [pscustomobject]@{
        count=$sorted.Count
        median_ms=[Math]::Round($median,2)
        p95_ms=[Math]::Round($sorted[$p95index],2)
        min_ms=$sorted[0]
        max_ms=$sorted[$sorted.Count-1]
    }
}
$process = $null
$memory = @()
$windowReadyMs = $null
$closed = $false
try {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $exe -ArgumentList @($image) -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr
    while ($watch.ElapsedMilliseconds -lt 15000) {
        $process.Refresh()
        if ($process.HasExited) {throw 'Viewer exited before test input'}
        if ($process.MainWindowHandle -ne [IntPtr]::Zero -and $process.Responding) {
            $windowReadyMs = $watch.ElapsedMilliseconds
            break
        }
        Start-Sleep -Milliseconds 80
    }
    if ($null -eq $windowReadyMs) {throw 'Viewer did not expose a responsive window'}
    Start-Sleep -Milliseconds 1800
    for ($i=1; $i -le $Steps; $i++) {
        $process.Refresh()
        if ($process.HasExited -or -not $process.Responding) {
            throw "Viewer became unresponsive on navigation step $i"
        }
        $hwnd = $process.MainWindowHandle
        $key = if ($Pattern -eq 'bounce' -and ($i % 2) -eq 0) {0x25} else {0x27}
        [FocusViewRustNavigationProbe]::PostMessage($hwnd,0x100,[IntPtr]$key,[IntPtr]::Zero)|Out-Null
        Start-Sleep -Milliseconds 35
        [FocusViewRustNavigationProbe]::PostMessage($hwnd,0x101,[IntPtr]$key,[IntPtr]::Zero)|Out-Null
        Start-Sleep -Milliseconds $IntervalMs
        $process.Refresh()
        $memory += [pscustomobject]@{
            step = $i
            working_set_mib = [Math]::Round($process.WorkingSet64/1MB,1)
            private_mib = [Math]::Round($process.PrivateMemorySize64/1MB,1)
            responding = $process.Responding
        }
    }
} finally {
    if ($null -ne $process) {
        $process.Refresh()
        if (-not $process.HasExited) {
            $process.CloseMainWindow()|Out-Null
            if (-not $process.WaitForExit(3000)) {
                $process.Kill()
                $process.WaitForExit(3000)|Out-Null
            }
        }
        $closed = $process.HasExited
    }
}
$logs = @(Get-Content -LiteralPath $stdout -ErrorAction SilentlyContinue)
$events = @($logs | Where-Object {$_ -match 'image navigation presentation accepted'})
[double[]]$worker = @($events | ForEach-Object {
    if ($_ -match 'worker_ms=([0-9]+)') {[double]$Matches[1]}
})
$report = [pscustomobject]@{
    schema = 1
    executable = $exe
    sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    image = $image
    requested_steps = $Steps
    interval_ms = $IntervalMs
    pattern = $Pattern
    first_window_ready_ms = $windowReadyMs
    events_logged = $events.Count
    cache_hits = @($events | Where-Object {$_ -match 'cache_hit=true'}).Count
    gpu_reuses = @($events | Where-Object {$_ -match 'gpu_reused=true'}).Count
    worker_time = Get-Metric -Values $worker
    memory_samples = $memory
    owned_process_exited = $closed
    note = 'Worker decode time only; not end-to-end GPU frame latency or matched C# parity.'
}
$reportPath = Join-Path $runDirectory 'report.json'
$report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $reportPath -Encoding UTF8
$report | ConvertTo-Json -Depth 8
Write-Output "Report: $reportPath"
