<#
.SYNOPSIS
    Converts a Windows 11 screen recording (.mp4/.mkv/.mov) into an optimized,
    looping GitHub-friendly GIF (<= MaxSizeMB, default 5 MB) using ffmpeg's
    two-pass palettegen/paletteuse pipeline.

.DESCRIPTION
    Generates a per-clip optimal 256-color palette (stats_mode=diff) and encodes
    using Bayer dithering with rectangle diff mode (diff_mode=rectangle). If the
    resulting GIF exceeds MaxSizeMB, the script automatically steps down through
    clean quality presets (width, fps, max_colors) until the file fits cleanly
    under the size budget.

    Requires `ffmpeg` on PATH (install via `winget install Gyan.FFmpeg` or Scoop).

.EXAMPLE
    .\scripts\make-demo-gif.ps1 -InputPath .\demo-capture.mp4 -OutputPath .\docs\demo-loop.gif

.EXAMPLE
    .\scripts\make-demo-gif.ps1 -InputPath .\raw.mp4 -OutputPath .\docs\demo-loop.gif -StartSeconds 2 -DurationSeconds 12 -MaxSizeMB 4.8
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$InputPath,

    [string]$OutputPath = "docs\demo-loop.gif",

    [double]$StartSeconds = 0.0,

    [double]$DurationSeconds = 0.0,

    [int]$Width = 1080,

    [int]$Fps = 18,

    [double]$MaxSizeMB = 5.0
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
    throw "ffmpeg was not found on PATH. Install it first (e.g. 'winget install Gyan.FFmpeg')."
}
if (-not (Test-Path -LiteralPath $InputPath)) {
    throw "Input video not found: $InputPath"
}
if ($MaxSizeMB -le 0.2) {
    throw "MaxSizeMB must be > 0.2."
}

$ResolvedInput = (Resolve-Path -LiteralPath $InputPath).Path
$OutDir = Split-Path -Parent $OutputPath
if (-not [string]::IsNullOrWhiteSpace($OutDir) -and -not (Test-Path -LiteralPath $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}

$MaxBytes = [int64][Math]::Floor($MaxSizeMB * 1MB)
$TempPalette = Join-Path ([System.IO.Path]::GetTempPath()) ("motly_gif_palette_{0}.png" -f [guid]::NewGuid().ToString("N"))

# Progressive quality ladder: starts from requested Width/Fps, then gracefully steps down
# if the recording has high motion and exceeds MaxSizeMB.
$Profiles = @(
    @{ Width = $Width;                             Fps = $Fps;                         Colors = 256; BayerScale = 3 },
    @{ Width = [Math]::Min($Width, 960);           Fps = [Math]::Min($Fps, 15);        Colors = 256; BayerScale = 3 },
    @{ Width = [Math]::Min($Width, 880);           Fps = [Math]::Min($Fps, 14);        Colors = 192; BayerScale = 4 },
    @{ Width = [Math]::Min($Width, 800);           Fps = [Math]::Min($Fps, 12);        Colors = 160; BayerScale = 4 },
    @{ Width = [Math]::Min($Width, 720);           Fps = [Math]::Min($Fps, 10);        Colors = 128; BayerScale = 5 }
)

function Invoke-FfmpegGifPass {
    param(
        [int]$TargetWidth,
        [int]$TargetFps,
        [int]$MaxColors,
        [int]$BayerScale
    )

    $trimArgs = New-Object System.Collections.Generic.List[string]
    if ($StartSeconds -gt 0.0) {
        $trimArgs.Add("-ss")
        $trimArgs.Add($StartSeconds.ToString([System.Globalization.CultureInfo]::InvariantCulture))
    }
    if ($DurationSeconds -gt 0.0) {
        $trimArgs.Add("-t")
        $trimArgs.Add($DurationSeconds.ToString([System.Globalization.CultureInfo]::InvariantCulture))
    }

    $scaleFilter = "fps={0},scale={1}:-1:flags=lanczos" -f $TargetFps, $TargetWidth
    $paletteFilter = "{0},palettegen=max_colors={1}:stats_mode=diff" -f $scaleFilter, $MaxColors
    $useFilter = "{0} [x]; [x][1:v] paletteuse=dither=bayer:bayer_scale={1}:diff_mode=rectangle" -f $scaleFilter, $BayerScale

    # Pass 1: Generate optimal global+diff color palette
    $pass1Args = @("-y", "-v", "error") + $trimArgs.ToArray() + @(
        "-i", $ResolvedInput,
        "-vf", $paletteFilter,
        $TempPalette
    )
    & ffmpeg @pass1Args
    if ($LASTEXITCODE -ne 0) {
        throw "ffmpeg palettegen failed (exit code $LASTEXITCODE)."
    }

    # Pass 2: Encode looping GIF with optimized palette
    $pass2Args = @("-y", "-v", "error") + $trimArgs.ToArray() + @(
        "-i", $ResolvedInput,
        "-i", $TempPalette,
        "-lavfi", $useFilter,
        "-loop", "0",
        $OutputPath
    )
    & ffmpeg @pass2Args
    if ($LASTEXITCODE -ne 0) {
        throw "ffmpeg paletteuse failed (exit code $LASTEXITCODE)."
    }
}

Write-Host "=== MotlySCL Demo GIF Optimizer (ffmpeg palettegen/paletteuse) ===" -ForegroundColor Cyan
Write-Host ("Input  : {0}" -f $ResolvedInput)
Write-Host ("Output : {0} (budget <= {1:N2} MB)" -f $OutputPath, $MaxSizeMB)

try {
    $succeeded = $false
    foreach ($p in $Profiles) {
        Write-Host ("Encoding {0}px @ {1} fps ({2} colors)..." -f $p.Width, $p.Fps, $p.Colors) -ForegroundColor Yellow
        Invoke-FfmpegGifPass -TargetWidth $p.Width -TargetFps $p.Fps -MaxColors $p.Colors -BayerScale $p.BayerScale

        $fileInfo = Get-Item -LiteralPath $OutputPath
        $sizeMB = [Math]::Round($fileInfo.Length / 1MB, 2)
        Write-Host ("  -> {0:N2} MB ({1:N0} bytes)" -f $sizeMB, $fileInfo.Length)

        if ($fileInfo.Length -le $MaxBytes) {
            Write-Host ("Done! Saved optimized GIF within budget: {0} ({1:N2} MB)" -f $OutputPath, $sizeMB) -ForegroundColor Green
            $succeeded = $true
            break
        }
    }

    if (-not $succeeded) {
        $finalInfo = Get-Item -LiteralPath $OutputPath
        $finalMB = [Math]::Round($finalInfo.Length / 1MB, 2)
        Write-Warning ("Smallest preset still produced {0:N2} MB (> {1:N2} MB). Trim clip length (-DurationSeconds 10) or lower -Width." -f $finalMB, $MaxSizeMB)
    }
} finally {
    if (Test-Path -LiteralPath $TempPalette) {
        Remove-Item -LiteralPath $TempPalette -Force -ErrorAction SilentlyContinue
    }
}
