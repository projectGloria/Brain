@echo off
setlocal
set "GLORIA_TOOL_DIR=%~dp0"
set "GLORIA_SELF=%~f0"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$lines = [System.IO.File]::ReadAllLines($env:GLORIA_SELF, [System.Text.Encoding]::UTF8); $idx = [Array]::IndexOf($lines, '# --- POWERSHELL_START ---'); $code = ($lines[($idx+1)..($lines.Length-1)] -join \"`n\"); & ([scriptblock]::Create($code)) @args" -- %*
set "EXIT_CODE=%ERRORLEVEL%"
if "%EXIT_CODE%" NEQ "0" (
    echo.
    echo [gloriaTools] Command failed with exit code %EXIT_CODE%.
    setlocal enabledelayedexpansion
    echo !CMDCMDLINE!| findstr /I /C:"%~nx0" >nul && (
        if /I "%CI%" NEQ "true" pause
    )
    endlocal
)
exit /b %EXIT_CODE%
# --- POWERSHELL_START ---
# Description: Launch the compiled release Brain.exe (--build to rebuild first)
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

$rebuild = $false
foreach ($a in $args) {
    if ($a -eq '--build') { $rebuild = $true }
}

$binPath = Join-Path $RepoRoot 'src-tauri\target\release\Brain.exe'
if ($rebuild -or -not (Test-Path -LiteralPath $binPath)) {
    Write-Host '[run] Building release binary (npx tauri build --no-bundle)...' -ForegroundColor Cyan
    & npx tauri build --no-bundle
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

if (-not (Test-Path -LiteralPath $binPath)) {
    throw "Release binary not found: $binPath"
}

Write-Host "[run] Launching $binPath..." -ForegroundColor Green
Start-Process -FilePath $binPath -WorkingDirectory $RepoRoot
