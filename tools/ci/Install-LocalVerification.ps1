# Opt-in once per checkout. Fails rather than overwriting an existing custom hook path.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$current = ((& git -C $repo config --local --get core.hooksPath) | Out-String).Trim()
if ($current -and $current -ne '.githooks') {
    throw ("Existing Git hook configuration '{0}' will not be replaced. Inspect and integrate the hook manually." -f $current)
}
$hook = Join-Path $repo '.githooks\pre-push'
if (-not (Test-Path -LiteralPath $hook)) { throw 'Version-controlled pre-push hook is missing.' }
& git -C $repo config --local core.hooksPath .githooks
if ($LASTEXITCODE -ne 0) { throw 'Git hook installation failed.' }
Write-Host 'Local CI pre-push gate is enabled for this FocusView Rust checkout.' -ForegroundColor Green
Write-Host 'Every normal Git push from this checkout will run fmt, tests, Clippy, and release build.'
