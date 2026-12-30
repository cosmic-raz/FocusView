# Publish a verified local result as a normal GitHub commit status, NOT GitHub Actions.
# Uses GitHub's Commit Status API and the user's existing GitHub CLI login.
[CmdletBinding()]
param(
    [string] $Repository = 'cosmic-raz/FocusView',
    [string] $Remote = 'origin'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$reportPath = Join-Path $repo 'artifacts\local-ci\last-run.json'
if (-not (Test-Path -LiteralPath $reportPath)) {
    throw 'No local verification report. Run Invoke-LocalVerification.ps1 first.'
}
$report = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
$head = ((& git -C $repo rev-parse HEAD) | Out-String).Trim()
$branch = ((& git -C $repo branch --show-current) | Out-String).Trim()
if ($LASTEXITCODE -ne 0 -or -not $branch) { throw 'Invalid branch or repository.' }

if ($report.status -ne 'success' -or $report.dirty -or
    $report.commit -ne $head -or $report.branch -ne $branch) {
    throw 'The last local CI result does not verify this exact clean commit/branch.'
}
if (@(& git -C $repo status --porcelain=v1).Count -gt 0) {
    throw 'Current worktree is dirty. Do not publish an unverified result.'
}
$remoteLine = @(& git -C $repo ls-remote $Remote ('refs/heads/' + $branch))
if ($LASTEXITCODE -ne 0 -or $remoteLine.Count -ne 1) {
    throw 'Could not confirm the exact GitHub remote branch.'
}
$remoteSha = ($remoteLine[0] -split '\s+')[0]
if ($remoteSha -ne $head) {
    throw ("Remote {0}/{1} is {2}, not verified local {3}." -f $Remote, $branch, $remoteSha, $head)
}
$gh = Get-Command gh.exe -ErrorAction SilentlyContinue
if (-not $gh) { throw 'GitHub CLI is unavailable. Install gh or publish the result manually.' }

$tests = if ($null -ne $report.tests_passed) { [string]$report.tests_passed } else { 'all' }
$description = "Windows laptop: format, $tests tests, Clippy and release passed"
$target = "https://github.com/$Repository/blob/$head/docs/LOCAL-CI.md"
$api = "repos/$Repository/statuses/$head"
$ghArgs = @('api', $api, '--method', 'POST', '-f', 'state=success',
    '-f', 'context=FocusView/local-windows', '-f', ('description=' + $description),
    '-f', ('target_url=' + $target))
$result = & $gh.Source @ghArgs
if ($LASTEXITCODE -ne 0) { throw 'GitHub commit status API rejected the local test result.' }
$response = ($result | Out-String) | ConvertFrom-Json
if ($response.state -ne 'success' -or $response.context -ne 'FocusView/local-windows') {
    throw 'GitHub did not confirm the expected commit status.'
}
Write-Host ("Published GitHub commit status SUCCESS for {0} (local verification {1})." -f $head.Substring(0, 12), $report.id) -ForegroundColor Green
