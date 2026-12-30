param(
    [Parameter(Mandatory)][string] $ReferenceRoot,
    [Parameter(Mandatory)][string] $Dotnet
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
$reference = (Resolve-Path -LiteralPath $ReferenceRoot).Path
$sdk = (Resolve-Path -LiteralPath $Dotnet).Path
$pin = '020831ed3254c1b60ac652f96bedd3c50aab40b0'
$referenceHead = & git -C $reference rev-parse HEAD
if ($LASTEXITCODE -ne 0 -or $referenceHead -ne $pin) { throw 'C# reference pin mismatch.' }
$referenceStatus = & git -C $reference status --porcelain
if ($LASTEXITCODE -ne 0 -or $referenceStatus) { throw 'C# checkout must be clean.' }
$version = & $sdk --version
if ($LASTEXITCODE -ne 0 -or $version -ne '8.0.424') { throw 'Use portable SDK 8.0.424.' }
$battery = Get-CimInstance Win32_Battery
if ($battery -and @($battery | Where-Object BatteryStatus -ne 2).Count -gt 0) {
    throw 'Connect AC power before matched sampling.'
}
$owned = Join-Path $repo ('artifacts/m6-semantic-perf-' + [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffffffZ'))
$null = New-Item -ItemType Directory -Path $owned
foreach ($part in @('rust', 'csharp')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $part) -Destination $owned -Recurse
}
$manifest = Join-Path $owned 'rust/Cargo.toml'
$text = [IO.File]::ReadAllText($manifest).Replace('../../../../crates/', '../../../crates/')
[IO.File]::WriteAllText($manifest, $text, (New-Object Text.UTF8Encoding $false))
$config = Join-Path $owned 'NuGet.Config'
[IO.File]::WriteAllText($config, '<configuration><packageSources><clear /></packageSources></configuration>')
. (Join-Path $repo 'tools/ci/ProcessRunner.ps1')
function Run-Owned([string] $Name, [string] $Exe, [string[]] $Arguments) {
    $code = Invoke-VerifiedProcess -FilePath $Exe -ArgumentList $Arguments -WorkingDirectory $repo `
        -StdoutPath (Join-Path $owned ($Name + '.stdout.txt')) `
        -StderrPath (Join-Path $owned ($Name + '.stderr.txt')) -TimeoutMilliseconds 600000
    if ($code -ne 0) { throw "$Name failed ($code); all evidence retained in $owned" }
}
function Quote([string] $Value) {
    if ($Value.Contains('"')) { throw 'Quote in argument is unsupported.' }
    return '"' + $Value + '"'
}
$project = Join-Path $owned 'csharp/Reference.csproj'
Run-Owned 'csharp-restore' $sdk @('restore', (Quote $project), '--configfile', (Quote $config))
Run-Owned 'csharp-build' $sdk @('build', (Quote $project), '--no-restore', '--configuration', 'Release',
    (Quote ('-p:ReferenceRoot=' + $reference)))
$cargo = (Get-Command cargo -ErrorAction Stop).Source
$target = Join-Path $repo 'target/semantic-perf'
Run-Owned 'rust-build' $cargo @('build', '--release', '--offline', '--locked', '--manifest-path',
    (Quote $manifest), '--target-dir', (Quote $target))
$rust = Join-Path $target 'release/m6-semantic-perf.exe'
$csharp = Join-Path $owned 'csharp/bin/Release/net8.0/Reference.dll'
$order = @('csharp-50000-a1', 'rust-50000-b1', 'rust-50000-b2', 'csharp-50000-a2',
    'rust-250000-b1', 'csharp-250000-a1', 'csharp-250000-a2', 'rust-250000-b2')
$protocol = [ordered]@{
    prepared_utc = [DateTime]::UtcNow.ToString('o')
    source_head = (& git -C $repo rev-parse HEAD)
    source_status = @(& git -C $repo status --porcelain)
    csharp_reference = $pin
    sdk = $version
    rustc = (& rustc --version)
    cpu = @(Get-CimInstance Win32_Processor | Select-Object Name, NumberOfLogicalProcessors)
    battery = @($battery | Select-Object BatteryStatus, EstimatedChargeRemaining)
    scope = 'Matched pure semantic search; no media/model/catalog/render access'
    warmups_per_case = 12
    samples_per_case = 15
    order = $order
    rust_binary_sha256 = (Get-FileHash -LiteralPath $rust).Hash
    csharp_dll_sha256 = (Get-FileHash -LiteralPath $csharp).Hash
    source_hashes = @(Get-ChildItem -LiteralPath (Join-Path $repo 'crates/focusview-semantic/src') -Filter '*.rs' |
        ForEach-Object { [ordered]@{ name = $_.Name; sha256 = (Get-FileHash -LiteralPath $_.FullName).Hash } })
}
$protocol | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $owned 'protocol.json') -Encoding UTF8
foreach ($name in $order) {
    $count = ($name -split '-')[1]
    $output = Quote (Join-Path $owned ($name + '.json'))
    if ($name.StartsWith('csharp-')) { Run-Owned $name $sdk @((Quote $csharp), $count, $output) }
    else { Run-Owned $name $rust @($count, $output) }
}
$python = (Get-Command python -ErrorAction Stop).Source
Run-Owned 'compare' $python @('-X', 'utf8', (Quote (Join-Path $PSScriptRoot 'Compare.py')),
    (Quote $owned), '--output', (Quote (Join-Path $owned 'summary.json')))
$referenceAfter = & git -C $reference status --porcelain
if ($LASTEXITCODE -ne 0 -or $referenceAfter) { throw 'C# reference changed; comparison not accepted.' }
Write-Host "All samples and exact ranked results verified: $owned"
