# Creates synthetic raster fixture images only in the ignored artifacts folder.
# Does not modify any user's original photos or the C# FocusView installation.
[CmdletBinding()]
param(
    [string]$OutputDirectory,
    [ValidateRange(3, 40)][int]$Count = 12,
    [ValidateRange(100, 4096)][int]$Width = 1920,
    [ValidateRange(100, 4096)][int]$Height = 1080,
    [switch]$HighContrastCenters
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
if (-not $OutputDirectory) {
    $OutputDirectory = Join-Path $root 'artifacts\navigation-fixtures'
}
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
# Refuse to replace existing files from earlier runs.
if (Test-Path -LiteralPath $OutputDirectory) {
    if (@(Get-ChildItem -LiteralPath $OutputDirectory -Force).Count -gt 0) {
        throw "Refusing to overwrite a nonempty directory: $OutputDirectory"
    }
} else {
    [IO.Directory]::CreateDirectory($OutputDirectory) | Out-Null
}
Add-Type -AssemblyName System.Drawing
$random = New-Object System.Random(1729)
$watch = [Diagnostics.Stopwatch]::StartNew()
$files = @()
for ($i = 1; $i -le $Count; $i++) {
    $bitmap = New-Object System.Drawing.Bitmap($Width, $Height)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.Clear([Drawing.Color]::FromArgb(7, 7, 7))
        for ($j = 0; $j -lt 100; $j++) {
            $paint = [Drawing.Color]::FromArgb(
                255,
                $random.Next(20, 255),
                $random.Next(20, 255),
                $random.Next(20, 255))
            $brush = New-Object Drawing.SolidBrush($paint)
            try {
                $left = $random.Next(0, $Width)
                $top = $random.Next(0, $Height)
                $cw = $random.Next(4, 200)
                $ch = $random.Next(4, 180)
                $graphics.FillRectangle($brush, $left, $top, $cw, $ch)
            } finally {
                $brush.Dispose()
            }
        }
        if ($HighContrastCenters) {
            $palette = @(
                [Drawing.Color]::FromArgb(245, 85, 26),
                [Drawing.Color]::FromArgb(26, 190, 245),
                [Drawing.Color]::FromArgb(220, 52, 166),
                [Drawing.Color]::FromArgb(35, 214, 92),
                [Drawing.Color]::FromArgb(232, 211, 41),
                [Drawing.Color]::FromArgb(101, 77, 230)
            )
            $centerBrush = New-Object Drawing.SolidBrush($palette[($i-1) % $palette.Count])
            try {
                $graphics.FillRectangle(
                    $centerBrush,
                    [int]($Width * 0.25),
                    [int]($Height * 0.25),
                    [int]($Width * 0.50),
                    [int]($Height * 0.50))
            } finally {
                $centerBrush.Dispose()
            }
        }
        $out = Join-Path $OutputDirectory ('image{0}.jpg' -f $i)
        $bitmap.Save($out, [Drawing.Imaging.ImageFormat]::Jpeg)
        $files += Get-Item -LiteralPath $out
    } finally {
        $graphics.Dispose()
        $bitmap.Dispose()
    }
}
$watch.Stop()
[pscustomobject]@{
    path = $OutputDirectory
    count = $files.Count
    format = 'synthetic JPEG'
    dimensions = "$Width x $Height"
    high_contrast_centers = [bool]$HighContrastCenters
    creation_seconds = [Math]::Round($watch.Elapsed.TotalSeconds, 2)
    total_bytes = ($files | Measure-Object Length -Sum).Sum
    first_sha256 = (Get-FileHash -LiteralPath $files[0].FullName -Algorithm SHA256).Hash
} | ConvertTo-Json -Depth 3
