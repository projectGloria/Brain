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
# Description: Show git status, version manifest sync, Brain sync, active ports, and cache sizes
# gloria-dna-hash: a279a671e9f9
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

Write-Host '=== Git ===' -ForegroundColor Cyan
if (Get-Command git -ErrorAction SilentlyContinue) {
	$branch = (& git branch --show-current 2>$null)
	$dirty = @(& git status --porcelain 2>$null)
	Write-Host ("  Branch : {0}" -f $(if ($branch) { $branch } else { '<detached>' }))
	Write-Host ("  Dirty  : {0} file(s)" -f $dirty.Count)
} else {
	Write-Host '  git not found on PATH.' -ForegroundColor Yellow
}

Write-Host "`n=== Versions ===" -ForegroundColor Cyan
$versions = [ordered]@{}
if (Test-Path -LiteralPath 'package.json') { $versions['package.json'] = (Get-Content -Raw -LiteralPath 'package.json' -Encoding UTF8 | ConvertFrom-Json).version }
if (Test-Path -LiteralPath 'package-lock.json') {
	$lockRaw = Get-Content -Raw -LiteralPath 'package-lock.json' -Encoding UTF8
	if ($lockRaw -match '"version"\s*:\s*"([^"]+)"') { $versions['package-lock.json'] = $Matches[1] }
	if ($lockRaw -match '(?s)"packages"\s*:\s*\{\s*""\s*:\s*\{[^}]*?"version"\s*:\s*"([^"]+)"') { $versions['package-lock.json (root)'] = $Matches[1] }
}
foreach ($tc in @('src-tauri/tauri.conf.json', 'tauri.conf.json')) {
	if (Test-Path -LiteralPath $tc) { $versions[$tc] = (Get-Content -Raw -LiteralPath $tc -Encoding UTF8 | ConvertFrom-Json).version }
}
foreach ($ct in @('src-tauri/Cargo.toml', 'Cargo.toml')) {
	if (Test-Path -LiteralPath $ct) {
		$raw = Get-Content -Raw -LiteralPath $ct -Encoding UTF8
		if ($raw -match '(?ms)^\[(?:workspace\.)?package\](?:(?!^\[).)*?^version\s*=\s*[''"]([^''"]+)[''"]') { $versions[$ct] = $Matches[1] }
	}
}
if (Test-Path -LiteralPath 'gloria.toml') {
	$raw = Get-Content -Raw -LiteralPath 'gloria.toml' -Encoding UTF8
	if ($raw -match '(?m)^version\s*=\s*[''"]([^''"]+)[''"]') { $versions['gloria.toml'] = $Matches[1] }
}
if ($versions.Count -eq 0) {
	Write-Host '  No version manifests found.' -ForegroundColor DarkGray
} else {
	foreach ($k in $versions.Keys) { Write-Host ("  {0,-26} {1}" -f $k, $versions[$k]) }
	$uniq = @($versions.Values | Select-Object -Unique)
	if ($uniq.Count -gt 1) { Write-Host '  Status : MISMATCH across manifests!' -ForegroundColor Yellow } else { Write-Host '  Status : In sync' -ForegroundColor Green }
}

Write-Host "`n=== Brain Sync ===" -ForegroundColor Cyan
$brainBat = if (Test-Path -LiteralPath (Join-Path $env:USERPROFILE '.brain\brain.cmd')) { Join-Path $env:USERPROFILE '.brain\brain.cmd' } elseif (Test-Path -LiteralPath (Join-Path $RepoRoot 'install-brain.bat')) { Join-Path $RepoRoot 'install-brain.bat' } elseif (Test-Path -LiteralPath (Join-Path $env:USERPROFILE '.brain\install-brain.bat')) { Join-Path $env:USERPROFILE '.brain\install-brain.bat' } else { $null }
if ($brainBat) {
	$global:LASTEXITCODE = 0
	& $brainBat check .
	$rc = $LASTEXITCODE
	if ($rc -eq 2) { Write-Host '  (Brain reported drift; run brain sync to update.)' -ForegroundColor Yellow }
	$global:LASTEXITCODE = 0
} else {
	Write-Host '  brain.cmd / install-brain.bat not found.' -ForegroundColor DarkGray
}

Write-Host "`n=== Active Ports (1420..1470) ===" -ForegroundColor Cyan
$found = $false
if (Get-Command Get-NetTCPConnection -ErrorAction SilentlyContinue) {
	Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Where-Object { $_.LocalPort -ge 1420 -and $_.LocalPort -le 1470 } | ForEach-Object {
		$cim = Get-CimInstance Win32_Process -Filter "ProcessId = $($_.OwningProcess)" -ErrorAction SilentlyContinue
		Write-Host ("  Port {0} -> PID {1} ({2})" -f $_.LocalPort, $_.OwningProcess, $(if ($cim) { $cim.Name } else { '?' }))
		$found = $true
	}
}
if (-not $found) { Write-Host '  None active.' -ForegroundColor DarkGray }

Write-Host "`n=== Cache Sizes ===" -ForegroundColor Cyan
$anyCache = $false
foreach ($dir in @('node_modules', 'target', 'src-tauri\target', 'dist', '.next', '.venv')) {
	$full = Join-Path $RepoRoot $dir
	if (Test-Path -LiteralPath $full) {
		$bytes = (Get-ChildItem -LiteralPath $full -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object -Property Length -Sum).Sum
		$mb = [math]::Round(($bytes / 1MB), 1)
		Write-Host ("  {0,-20} {1,8} MB" -f $dir, $mb)
		$anyCache = $true
	}
}
if (-not $anyCache) { Write-Host '  No build caches present.' -ForegroundColor DarkGray }
