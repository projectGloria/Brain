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
# Description: Audit outdated/vulnerable dependencies (--apply to update lockfiles)
# gloria-dna-hash: 0db986888fb4
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

$apply = $false
foreach ($a in $args) { if ($a -eq '--apply') { $apply = $true } }
if ($apply) {
	& npm update; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
	& cargo update --manifest-path src-tauri/Cargo.toml; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
	Write-Host '[update-deps] Done.' -ForegroundColor Green
	exit 0
}
Write-Host '=== npm outdated ===' -ForegroundColor Cyan; & npm outdated; $global:LASTEXITCODE = 0
Write-Host "`n=== npm audit ===" -ForegroundColor Cyan; & npm audit; $global:LASTEXITCODE = 0
if (Get-Command cargo-outdated -ErrorAction SilentlyContinue) { Write-Host "`n=== cargo outdated ===" -ForegroundColor Cyan; & cargo outdated --manifest-path src-tauri/Cargo.toml; $global:LASTEXITCODE = 0 }
Write-Host "`nRun with --apply to update lockfiles." -ForegroundColor DarkGray
