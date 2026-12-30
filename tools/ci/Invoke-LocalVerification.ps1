# FocusView Rust local Windows verification. No GitHub Actions or paid runner.
# Usage: powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools/ci/Invoke-LocalVerification.ps1
[CmdletBinding()]
param([switch] $AllowDirty)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# Verification is a one-shot build. Repeated workspace/dependency variants must
# not accumulate multi-GB incremental compiler state. Inherit this setting only
# in this verifier and its child Cargo processes, never in the user's profile.
[Environment]::SetEnvironmentVariable('CARGO_INCREMENTAL', '0', 'Process')
. (Join-Path $PSScriptRoot 'ProcessRunner.ps1')

# Restricted command environments may omit standard Windows variables that MSVC
# discovery needs even when all artifacts are cached. Restore only missing,
# non-secret values in THIS process; never edit persistent machine/user settings.
$toolchainFolders = @{
    'USERPROFILE' = [Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile)
    'ProgramFiles(x86)' = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86)
    'ProgramFiles' = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
    'ProgramW6432' = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
    'ProgramData' = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
}
if ($env:SystemRoot) {
    $toolchainFolders['SystemDrive'] = [IO.Path]::GetPathRoot($env:SystemRoot).TrimEnd([char]92)
}
foreach ($entry in $toolchainFolders.GetEnumerator()) {
    if (-not [Environment]::GetEnvironmentVariable($entry.Key, 'Process') -and $entry.Value) {
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
    }
}

$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$targetDirectory = if ($env:CARGO_TARGET_DIR) {
    if ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) {
        [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)
    }
    else {
        [IO.Path]::GetFullPath((Join-Path $repo $env:CARGO_TARGET_DIR))
    }
}
else {
    Join-Path $repo 'target'
}
$artifacts = Join-Path $repo 'artifacts\local-ci'
$runId = (Get-Date).ToUniversalTime().ToString('yyyyMMddTHHmmssfffZ') + '-' + [Guid]::NewGuid().ToString('N').Substring(0, 8)
$runDir = Join-Path $artifacts ('runs\' + $runId)
New-Item -ItemType Directory -Path $runDir -Force | Out-Null
$lockPath = Join-Path $artifacts 'verification.lock'
try {
    $lock = [IO.File]::Open($lockPath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
}
catch {
    Write-Error 'Another FocusView Rust local CI run is already using this checkout. Wait for it to finish.'
    exit 2
}

$report = [ordered]@{
    schema = 1
    id = $runId
    started_utc = (Get-Date).ToUniversalTime().ToString('o')
    finished_utc = $null
    repository = $repo
    branch = $null
    commit = $null
    dirty = $null
    host = $env:COMPUTERNAME
    cargo_incremental = [Environment]::GetEnvironmentVariable('CARGO_INCREMENTAL', 'Process')
    cargo_target_directory = $targetDirectory
    status = 'failure'
    error = $null
    checks = @()
    tests_passed = $null
    tests_failed = $null
    tests_ignored = $null
    executable_sha256 = $null
    executable_size_bytes = $null
    filmstrip_component_sha256 = $null
    filmstrip_component_size_bytes = $null
    installer_sha256 = $null
    installer_size_bytes = $null
}
$steps = @(
    @{ name = 'format'; args = @('fmt', '--all', '--check') },
    @{ name = 'tests'; args = @('test', '--workspace', '--locked', '--all-targets') },
    @{ name = 'clippy'; args = @('clippy', '--workspace', '--locked', '--all-targets', '--', '-D', 'warnings') },
    @{ name = 'release'; args = @('build', '--release', '--locked') }
)

try {
    $report.branch = ((& git -C $repo branch --show-current) | Out-String).Trim()
    $report.commit = ((& git -C $repo rev-parse HEAD) | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $report.commit -or -not $report.branch) {
        throw 'The checkout must have a valid commit and an active branch.'
    }

    $changes = @(& git -C $repo status --porcelain=v1 --untracked-files=normal)
    if ($LASTEXITCODE -ne 0) { throw 'Unable to inspect local Git changes.' }
    $report.dirty = $changes.Count -ne 0
    if ($report.dirty -and -not $AllowDirty) {
        throw 'Working tree is not clean. Commit or safely stash your changes before publishing a verified commit.'
    }

    $cargo = if (Get-Command cargo.exe -ErrorAction SilentlyContinue) {
        (Get-Command cargo.exe).Source
    }
    else {
        Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    }
    if (-not (Test-Path -LiteralPath $cargo)) {
        throw 'Cargo was not found. Install stable x64 MSVC Rust before verification.'
    }

    Write-Host "LOCAL CI  $($report.branch) @ $($report.commit.Substring(0, 12))"
    if ($report.dirty) {
        Write-Host 'WARNING: verifying dirty worktree; this result is not publishable to GitHub.' -ForegroundColor Yellow
    }

    foreach ($step in $steps) {
        $name = [string]$step.name
        $stdoutFile = Join-Path $runDir ($name + '.stdout.log')
        $stderrFile = Join-Path $runDir ($name + '.stderr.log')
        $timer = [Diagnostics.Stopwatch]::StartNew()
        Write-Host ("  RUN {0}: cargo {1}" -f $name, ($step.args -join ' '))
        $stepTimeoutSeconds = switch ($name) {
            'format'  { 120 }
            'tests'   { 900 }
            'clippy'  { 600 }
            'release' { 1800 }
        }
        $exitCode = Invoke-VerifiedProcess -FilePath $cargo -ArgumentList ([string[]]$step.args) `
            -WorkingDirectory $repo -StdoutPath $stdoutFile -StderrPath $stderrFile `
            -TimeoutMilliseconds ($stepTimeoutSeconds * 1000)
        $timer.Stop()
        $report.checks += [ordered]@{
            name = $name
            exit_code = $exitCode
            seconds = [Math]::Round($timer.Elapsed.TotalSeconds, 2)
            stdout = ('runs/' + $runId + '/' + $name + '.stdout.log')
            stderr = ('runs/' + $runId + '/' + $name + '.stderr.log')
        }

        if ($name -eq 'tests') {
            $lines = @(Get-Content -Path $stdoutFile -ErrorAction SilentlyContinue)
            $summaries = @($lines | Select-String -Pattern '^test result: (?:ok|FAILED)\. ([0-9]+) passed; ([0-9]+) failed; ([0-9]+) ignored;')
            if ($summaries.Count -eq 0) { throw 'Cargo did not report any executed test suites.' }
            $report.tests_passed = 0
            $report.tests_failed = 0
            $report.tests_ignored = 0
            foreach ($summary in $summaries) {
                $report.tests_passed += [int]$summary.Matches[0].Groups[1].Value
                $report.tests_failed += [int]$summary.Matches[0].Groups[2].Value
                $report.tests_ignored += [int]$summary.Matches[0].Groups[3].Value
            }
        }

        if ($exitCode -ne 0) {
            $errTail = @(Get-Content -Path $stderrFile -Tail 35 -ErrorAction SilentlyContinue)
            if ($errTail.Count -eq 0) {
                $errTail = @(Get-Content -Path $stdoutFile -Tail 35 -ErrorAction SilentlyContinue)
            }
            if ($errTail.Count -gt 0) { Write-Host ($errTail -join [Environment]::NewLine) -ForegroundColor Red }
            throw ("{0} failed (exit {1}). See {2}" -f $name, $exitCode, $runDir)
        }
        Write-Host ("  PASS {0} ({1}s)" -f $name, [Math]::Round($timer.Elapsed.TotalSeconds, 1)) -ForegroundColor Green
    }

    function Get-ArtifactSha256([string] $Path, [string] $MissingMessage) {
        if (-not (Test-Path -LiteralPath $Path)) {
            throw $MissingMessage
        }
        # Git's minimal Windows PowerShell environment can expose the compiled
        # Utility cmdlets without its Get-FileHash script function. Hash the exact
        # artifact with the same SHA256 algorithm without optional module discovery.
        $stream = [IO.File]::OpenRead($Path)
        $hasher = $null
        try {
            $hasher = [Security.Cryptography.SHA256]::Create()
            return [BitConverter]::ToString($hasher.ComputeHash($stream)).Replace('-', '')
        }
        finally {
            if ($hasher) { $hasher.Dispose() }
            $stream.Dispose()
        }
    }

    $exe = Join-Path $targetDirectory 'release\FocusView.exe'
    $report.executable_sha256 = Get-ArtifactSha256 $exe 'The release command exited successfully but no Windows executable was found.'
    $report.executable_size_bytes = (Get-Item -LiteralPath $exe).Length

    $filmstrip = Join-Path $targetDirectory 'release\focusview_filmstrip_component.dll'
    $report.filmstrip_component_sha256 = Get-ArtifactSha256 $filmstrip 'Bundled filmstrip component DLL missing from release.'
    $report.filmstrip_component_size_bytes = (Get-Item -LiteralPath $filmstrip).Length

    $installer = Join-Path $targetDirectory 'release\focusview-setup.exe'
    $report.installer_sha256 = Get-ArtifactSha256 $installer 'Bundled installer executable missing from release.'
    $report.installer_size_bytes = (Get-Item -LiteralPath $installer).Length

    $finishedHead = ((& git -C $repo rev-parse HEAD) | Out-String).Trim()
    $finishedChanges = @(& git -C $repo status --porcelain=v1 --untracked-files=normal)
    if ($LASTEXITCODE -ne 0 -or $finishedHead -ne $report.commit -or (-not $report.dirty -and $finishedChanges.Count -ne 0)) {
        throw 'Source HEAD or clean working-tree state changed during verification; no committed result can be published.'
    }
    $report.status = 'success'
}
catch {
    $report.error = $_.Exception.Message
    Write-Host ("  FAILED: " + $report.error) -ForegroundColor Red
}
finally {
    $report.finished_utc = (Get-Date).ToUniversalTime().ToString('o')
    $serialized = $report | ConvertTo-Json -Depth 8
    $serialized | Set-Content -LiteralPath (Join-Path $runDir 'report.json') -Encoding UTF8
    $serialized | Set-Content -LiteralPath (Join-Path $artifacts 'last-run.json') -Encoding UTF8
    $lock.Dispose()
}
if ($report.status -eq 'success') {
    Write-Host ("LOCAL CI PASSED: {0} tests; binary SHA256 {1}" -f $report.tests_passed, $report.executable_sha256)
    Write-Host ("Report: " + (Join-Path $artifacts 'last-run.json'))
    exit 0
}
Write-Host ("Local logs: " + $runDir) -ForegroundColor Red
exit 1
