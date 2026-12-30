# Paired AB/BA native pixel-response comparison of Rust M2-C and M2-D.
# Tests exact same disposable source images, sends input to owned windows only.
# This is NOT a C# vs Rust performance parity benchmark.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$BaselineExecutable,
    [Parameter(Mandatory=$true)][string]$CandidateExecutable,
    [Parameter(Mandatory=$true)][string]$FixtureDirectory,
    [ValidateRange(1,10)][int]$Pairs = 3,
    [ValidateRange(2,12)][int]$Steps = 6,
    [string]$OutputDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$runner = Join-Path $PSScriptRoot 'Measure-ViewerVisualNavigation.ps1'
if (-not $OutputDirectory) {
    $OutputDirectory = Join-Path $root 'artifacts\performance\paired-visual'
}
$runDirectory = Join-Path $OutputDirectory ((Get-Date).ToUniversalTime().ToString('yyyyMMddTHHmmssfffZ') + '-' + [Guid]::NewGuid().ToString('N').Substring(0,6))
[IO.Directory]::CreateDirectory($runDirectory)|Out-Null
$samples = @()
$entries = @()
for($pair=1;$pair -le $Pairs;$pair++){
    $order = if ($pair%2 -eq 1) {
        @('Baseline','Candidate')
    } else {
        @('Candidate','Baseline')
    }
    foreach($variant in $order){
        $exe = if($variant -eq 'Baseline'){$BaselineExecutable}else{$CandidateExecutable}
        $testDir=Join-Path $runDirectory ("pair{0}-{1}" -f $pair,$variant)
        & powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $runner -ExecutablePath $exe -FixtureDirectory $FixtureDirectory -Steps $Steps -Pattern bounce -PostFrameIdleMs 250 -OutputDirectory $testDir | Out-Null
        if($LASTEXITCODE -ne 0){throw "Visual navigation test failed for pair $pair variant $variant"}
        $reportFile=Get-ChildItem -LiteralPath $testDir -Filter report.json -Recurse -File |Sort-Object LastWriteTimeUtc -Descending|Select-Object -First 1 -ExpandProperty FullName
        if(-not $reportFile){throw "No report for pair $pair variant $variant"}
        $report=Get-Content $reportFile -Raw|ConvertFrom-Json
        foreach($measurement in $report.requests){
            if(-not $measurement.visible){throw "Missing visual frame for pair $pair variant $variant"}
            $samples += [pscustomobject]@{
                pair=$pair
                variant=$variant
                milliseconds=[double]$measurement.visible_after_ms
            }
        }
        $entries += [pscustomobject]@{
            pair=$pair
            variant=$variant
            report=$reportFile
            median_ms=$report.visual_latency.median_ms
            p95_ms=$report.visual_latency.p95_ms
            sha=$report.binary_sha256
        }
        Write-Output ("Pair {0} {1}: median {2} ms, p95 {3} ms" -f $pair,$variant,$report.visual_latency.median_ms,$report.visual_latency.p95_ms)
    }
}
function Get-Summary([double[]]$values) {
    [double[]]$sorted=$values|Sort-Object
    $mid=[int][Math]::Floor($sorted.Count/2)
    $median=if($sorted.Count%2 -eq 1){$sorted[$mid]}else{($sorted[$mid-1]+$sorted[$mid])/2.0}
    $p95=[Math]::Max(0,[Math]::Ceiling($sorted.Count*0.95)-1)
    [pscustomobject]@{count=$sorted.Count;median_ms=[Math]::Round($median,2);p95_ms=[Math]::Round($sorted[$p95],2);min_ms=$sorted[0];max_ms=$sorted[$sorted.Count-1]}
}
[double[]]$baseValues=@($samples|Where-Object variant -eq 'Baseline'|ForEach-Object milliseconds)
[double[]]$newValues=@($samples|Where-Object variant -eq 'Candidate'|ForEach-Object milliseconds)
$report=[pscustomobject]@{
    schema=1
    test='Rust M2C vs Rust M2D visual navigation (paired AB/BA)'
    fixture=$FixtureDirectory
    pairs=$Pairs
    steps=$Steps
    source_sha256=(Get-FileHash -LiteralPath $BaselineExecutable -Algorithm SHA256).Hash
    candidate_sha256=(Get-FileHash -LiteralPath $CandidateExecutable -Algorithm SHA256).Hash
    baseline=Get-Summary $baseValues
    candidate=Get-Summary $newValues
    sample_runs=$entries
    methodological_limits='PrintWindow polling impacts latency, environmental background apps may be active, small sample. Not matched C# feature/image-quality parity.'
}
$path=Join-Path $runDirectory 'comparison.json'
$report|ConvertTo-Json -Depth 9|Set-Content -LiteralPath $path -Encoding UTF8
$report|ConvertTo-Json -Depth 9
Write-Output ("Comparison report: "+$path)
