@echo off
setlocal
set "GLORIA_TOOL_DIR=%~dp0"
set "GLORIA_SELF=%~f0"
set "GLORIA_PS1="
for /f "usebackq delims=" %%T in (`powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$l=[System.IO.File]::ReadAllLines($env:GLORIA_SELF,[System.Text.Encoding]::UTF8);$i=[Array]::IndexOf($l,'# --- POWERSHELL_START ---');if($i -lt 0 -or ($i+1) -ge $l.Length){exit 1};$t=Join-Path ([System.IO.Path]::GetTempPath()) ('gloria-tool-'+[Guid]::NewGuid().ToString('N')+'.ps1');[System.IO.File]::WriteAllLines($t,$l[($i+1)..($l.Length-1)],[System.Text.UTF8Encoding]::new($false));Write-Output $t"`) do set "GLORIA_PS1=%%T"
if not defined GLORIA_PS1 (
	echo [gloriaTools] Failed to initialize script runner.
	exit /b 1
)
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%GLORIA_PS1%" %*
set "EXIT_CODE=%ERRORLEVEL%"
if exist "%GLORIA_PS1%" del /f /q "%GLORIA_PS1%" >nul 2>&1
if not "%EXIT_CODE%"=="0" (
	echo.
	echo [gloriaTools] Command failed with exit code %EXIT_CODE%.
	if /I not "%CI%"=="true" if not defined GLORIA_NESTED (
		setlocal EnableDelayedExpansion
		set "_gcmd=!CMDCMDLINE!"
		if not "!_gcmd:%~nx0=!"=="!_gcmd!" pause
		endlocal
	)
)
exit /b %EXIT_CODE%
# --- POWERSHELL_START ---
# Description: Build release binary, stage, pack GloriaSetup installer, and verify /S --dry-run
# gloria-dna-hash: da713fa34bda
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

$gloriaRaw = Get-Content -Raw -LiteralPath 'gloria.toml' -Encoding UTF8
if ($gloriaRaw -notmatch '(?m)^version\s*=\s*[''"]([^''"]+)[''"]') { throw 'Could not parse version from gloria.toml' }
$version = $Matches[1]
$appName = if ($gloriaRaw -match '(?m)^name\s*=\s*[''"]([^''"]+)[''"]') { $Matches[1] } else { 'Brain' }
$mainExe = if ($gloriaRaw -match '(?m)^main_exe\s*=\s*[''"]([^''"]+)[''"]') { $Matches[1] } else { 'Brain.exe' }

Write-Host "[pack] Validating gloria.toml (v$version)..." -ForegroundColor Cyan
& npx --yes gloria-setup@latest --check --manifest gloria.toml --version $version
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host '[pack] Building release binary...' -ForegroundColor Cyan
& npx tauri build --no-bundle
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$binPath = Join-Path $RepoRoot (Join-Path 'src-tauri\target\release' $mainExe)
if (-not (Test-Path -LiteralPath $binPath)) { throw "Built binary not found: $binPath" }

$stageDir = Join-Path $RepoRoot 'stage'
if (Test-Path -LiteralPath $stageDir) { Remove-Item -LiteralPath $stageDir -Recurse -Force }
New-Item -ItemType Directory -Path $stageDir | Out-Null
Copy-Item -LiteralPath $binPath -Destination (Join-Path $stageDir $mainExe) -Force

$distDir = Join-Path $RepoRoot 'dist'
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

Write-Host '[pack] Packing installer via gloria-setup@latest...' -ForegroundColor Cyan
$packArgs = @('--yes', 'gloria-setup@latest', '--app', $stageDir, '--manifest', 'gloria.toml', '--version', $version, '--out', $distDir)
$wv2Boot = if ($env:WEBVIEW2_BOOTSTRAPPER -and (Test-Path -LiteralPath $env:WEBVIEW2_BOOTSTRAPPER)) { $env:WEBVIEW2_BOOTSTRAPPER } elseif (Test-Path -LiteralPath (Join-Path $RepoRoot 'MicrosoftEdgeWebview2Setup.exe')) { Join-Path $RepoRoot 'MicrosoftEdgeWebview2Setup.exe' } else { $null }
if ($wv2Boot) { $packArgs += @('--webview2-bootstrapper', $wv2Boot) }
& npx @packArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$setupExe = Join-Path $distDir "${appName}_${version}_x64-setup.exe"
if (-not (Test-Path -LiteralPath $setupExe)) { throw "Expected installer not found: $setupExe" }

Write-Host "[pack] Verifying $setupExe with /S --dry-run..." -ForegroundColor Cyan
$proc = Start-Process -FilePath $setupExe -ArgumentList '/S --dry-run' -Wait -PassThru
if ($proc.ExitCode -ne 0) { throw "Installer dry-run failed with exit code $($proc.ExitCode)" }
Write-Host "[pack] Success: $setupExe (dry-run ExitCode=0)" -ForegroundColor Green
