$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $RepoRoot
try {
    $manifestPath = Join-Path $RepoRoot 'gloria.toml'
    $gloriaRaw = [System.IO.File]::ReadAllText($manifestPath, [System.Text.Encoding]::UTF8)
    if ($gloriaRaw -notmatch "(?m)^version\s*=\s*['`"]([^'`"]+)['`"]") {
        throw "Could not read version from gloria.toml"
    }
    $version = $Matches[1]
    $needsWebview2 = $gloriaRaw -match '(?m)^needs_webview2\s*=\s*true\b'
    Write-Host "Packaging Brain v$version..." -ForegroundColor Cyan

    npx --yes gloria-setup@latest --check --manifest $manifestPath --version $version
    if ($LASTEXITCODE -ne 0) { throw "gloria-setup --check failed" }

    npx tauri build --no-bundle
    if ($LASTEXITCODE -ne 0) { throw "Tauri release build failed" }

    $stageDir = Join-Path $RepoRoot 'stage'
    if (Test-Path -LiteralPath $stageDir) {
        Remove-Item -LiteralPath $stageDir -Recurse -Force
    }
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

    $exeSrc = Join-Path $RepoRoot 'src-tauri\target\release\Brain.exe'
    if (-not (Test-Path -LiteralPath $exeSrc -PathType Leaf)) {
        throw "Expected release binary not found at $exeSrc"
    }
    Copy-Item -LiteralPath $exeSrc -Destination (Join-Path $stageDir 'Brain.exe') -Force

    $outDir = Join-Path $RepoRoot 'dist'
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null

    $packArgs = @(
        '--yes', 'gloria-setup@latest',
        '--app', $stageDir,
        '--manifest', $manifestPath,
        '--version', $version,
        '--out', $outDir
    )
    if ($needsWebview2) {
        $wv2Candidates = @(
            $env:WEBVIEW2_BOOTSTRAPPER,
            (Join-Path $RepoRoot 'MicrosoftEdgeWebview2Setup.exe'),
            (Join-Path $RepoRoot 'scripts\MicrosoftEdgeWebview2Setup.exe')
        )
        $wv2 = $wv2Candidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
        if ($wv2) {
            $packArgs += @('--webview2-bootstrapper', $wv2)
        } else {
            Write-Warning "needs_webview2 = true in gloria.toml, but MicrosoftEdgeWebview2Setup.exe was not found (set WEBVIEW2_BOOTSTRAPPER to bundle it)."
        }
    }

    & npx @packArgs
    if ($LASTEXITCODE -ne 0) { throw "gloria-setup failed" }

    $setupExe = Get-ChildItem -LiteralPath $outDir -Filter "Brain_${version}_x64-setup.exe" | Select-Object -First 1
    if (-not $setupExe) {
        $setupExe = Get-ChildItem -LiteralPath $outDir -Filter 'Brain_*_x64-setup.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    }
    if (-not $setupExe) {
        throw "Expected installer Brain_${version}_x64-setup.exe not found in $outDir"
    }

    $dryRun = Start-Process -FilePath $setupExe.FullName -ArgumentList '/S --dry-run' -Wait -PassThru
    if ($dryRun.ExitCode -ne 0) {
        throw "Installer dry-run failed with exit code $($dryRun.ExitCode)"
    }

    Write-Host "Installer built and verified: $($setupExe.FullName)" -ForegroundColor Green
} finally {
    Pop-Location
}
