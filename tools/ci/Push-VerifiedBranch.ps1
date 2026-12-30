# Push the active Rust branch through the local Git pre-push quality gate,
# then publish the verified commit status to the GitHub PR without GitHub Actions.
[CmdletBinding()]
param(
    [string] $Remote = 'origin',
    [switch] $StatusOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$branch = ((& git -C $repo branch --show-current) | Out-String).Trim()
$head = ((& git -C $repo rev-parse HEAD) | Out-String).Trim()
if ($LASTEXITCODE -ne 0 -or -not $branch -or -not $head) {
    throw 'Git branch/head missing.'
}

if ($StatusOnly) {
    Write-Host 'Rechecking already-pushed commit before publishing its status...'
    $invoke = Join-Path $PSScriptRoot 'Invoke-LocalVerification.ps1'
    $powershell = Join-Path $PSHOME 'powershell.exe'
    & $powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $invoke
    if ($LASTEXITCODE -ne 0) { throw 'Local tests failed. No green status published.' }
}
else {
    $hookPath = ((& git -C $repo config --local --get core.hooksPath) | Out-String).Trim()
    if ($hookPath -ne '.githooks') {
        throw 'Pre-push verification is not enabled. Run Install-LocalVerification.ps1 first.'
    }
    Write-Host ("Pushing {0} -> {1}, with mandatory local verification..." -f $branch, $Remote)
    & git -C $repo push --set-upstream $Remote ('HEAD:refs/heads/' + $branch)
    if ($LASTEXITCODE -ne 0) {
        throw 'Push refused or verification failed. Local logs: artifacts/local-ci/last-run.json'
    }
}

$publisher = Join-Path $PSScriptRoot 'Publish-LocalStatus.ps1'
& $publisher -Remote $Remote
if (-not $?) {
    throw 'GitHub status publication failed; the branch is still pushed.'
}
