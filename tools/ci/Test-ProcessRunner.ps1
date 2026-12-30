[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'ProcessRunner.ps1')
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$scratch = Join-Path $repo ('artifacts\local-ci\process-runner-' + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $scratch
$program = Join-Path ([Environment]::SystemDirectory) 'cmd.exe'
foreach ($expected in @(0,7,23,3010,0,7,23,3010)) {
    $actual = Invoke-VerifiedProcess -FilePath $program -ArgumentList @('/d','/c',"exit $expected") `
        -WorkingDirectory $scratch -StdoutPath (Join-Path $scratch 'out.txt') `
        -StderrPath (Join-Path $scratch 'err.txt') -TimeoutMilliseconds 5000
    if ($actual -ne $expected) { throw "Exit code mismatch: expected $expected, got $actual" }
}
$timedOut = $false
try {
    $null = Invoke-VerifiedProcess -FilePath (Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell/v1.0/powershell.exe') `
        -ArgumentList @('-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 30') `
        -WorkingDirectory $scratch -StdoutPath (Join-Path $scratch 'timeout-out.txt') `
        -StderrPath (Join-Path $scratch 'timeout-err.txt') -TimeoutMilliseconds 200
}
catch { if ($_.Exception.Message -notlike '*exceeded its verification timeout*') { throw }; $timedOut = $true }
if (-not $timedOut) { throw 'Expected the bounded owned-process timeout.' }
Write-Host 'PASS: 8 actual zero/nonzero exits and owned-process timeout.'
