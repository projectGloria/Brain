$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot
try {
    $gloriaRaw = [System.IO.File]::ReadAllText((Join-Path $RepoRoot 'gloria.toml'), [System.Text.Encoding]::UTF8)
    if ($gloriaRaw -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
        throw "Could not read version from gloria.toml"
    }
    $version = $Matches[1]
    Write-Host "Packaging Brain v$version..." -ForegroundColor Cyan

    npx --yes gloria-setup@latest --check --manifest (Join-Path $RepoRoot 'gloria.toml')
    if ($LASTEXITCODE -ne 0) { throw "gloria-setup --check failed" }

    npx tauri build --no-bundle
    if ($LASTEXITCODE -ne 0) { throw "Tauri release build failed" }

    $stageDir = Join-Path $RepoRoot 'stage'
    if (Test-Path -LiteralPath $stageDir) {
        Remove-Item -LiteralPath $stageDir -Recurse -Force
    }
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

    $exeSrc = Join-Path $RepoRoot 'src-tauri\target\release\Brain.exe'
    if (-not (Test-Path -LiteralPath $exeSrc)) {
        throw "Expected release binary not found at $exeSrc"
    }
    Copy-Item -LiteralPath $exeSrc -Destination (Join-Path $stageDir 'Brain.exe') -Force

    $outDir = Join-Path $RepoRoot 'dist'
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null

    npx --yes gloria-setup@latest --app $stageDir --manifest (Join-Path $RepoRoot 'gloria.toml') --version $version --out $outDir
    if ($LASTEXITCODE -ne 0) { throw "gloria-setup failed" }

    $setupExe = Get-ChildItem -LiteralPath $outDir -Filter 'Brain-*-Setup.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($setupExe) {
        & $setupExe.FullName /S --dry-run
        if ($LASTEXITCODE -ne 0) { throw "Installer dry-run failed" }
    }

    Write-Host "Installer built and verified in $outDir" -ForegroundColor Green
} finally {
    Pop-Location
}
