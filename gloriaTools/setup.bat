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
# Description: Verify required toolchains and install missing project dependencies
# gloria-dna-hash: 97e1cd654ced
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

$missing = @()
$tools = @(@{ Name = 'node'; Args = @('--version'); Required = $true }, @{ Name = 'npm'; Args = @('--version'); Required = $true }, @{ Name = 'cargo'; Args = @('--version'); Required = $true }, @{ Name = 'rustc'; Args = @('--version'); Required = $true }, @{ Name = 'gh'; Args = @('--version'); Required = $false })
Write-Host '=== Toolchain Check ===' -ForegroundColor Cyan
foreach ($t in $tools) {
	$cmd = Get-Command $t.Name -ErrorAction SilentlyContinue
	if (-not $cmd) {
		$tag = if ($t.Required) { 'MISSING (required)' } else { 'missing (optional)' }
		Write-Host ("  {0,-8} : {1}" -f $t.Name, $tag) -ForegroundColor $(if ($t.Required) { 'Red' } else { 'Yellow' })
		if ($t.Required) { $missing += $t.Name }
	} else {
		$ver = (& $t.Name @($t.Args) 2>$null | Select-Object -First 1)
		Write-Host ("  {0,-8} : {1}" -f $t.Name, $ver) -ForegroundColor Green
	}
}
$wv2Keys = @('HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}','HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}','HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}')
$wv2Ver = $null
foreach ($k in $wv2Keys) { if (Test-Path $k) { $pv = (Get-ItemProperty -Path $k -ErrorAction SilentlyContinue).pv; if ($pv -and $pv -ne '0.0.0.0') { $wv2Ver = $pv; break } } }
if ($wv2Ver) { Write-Host ("  {0,-8} : {1}" -f 'WebView2', $wv2Ver) -ForegroundColor Green } else { Write-Host '  WebView2 : MISSING' -ForegroundColor Red; $missing += 'WebView2' }
if ($missing.Count -gt 0) { throw "Missing required prerequisites: $($missing -join ', ')" }
if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot 'node_modules'))) {
	if (Test-Path -LiteralPath (Join-Path $RepoRoot 'package-lock.json')) {
		Write-Host '[setup] Installing npm dependencies (npm ci)...' -ForegroundColor Cyan
		& npm ci
	} else {
		Write-Host '[setup] Installing npm dependencies (npm install)...' -ForegroundColor Cyan
		& npm install
	}
	if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
Write-Host '[setup] Environment is ready.' -ForegroundColor Green
