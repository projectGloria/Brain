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
# Description: Stop locked project processes and clean build/cache directories (--deep, --dry-run)
# gloria-dna-hash: 8cb48603f248
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

$deep = $false
$dryRun = $false
foreach ($a in $args) {
	if ($a -eq '--deep') { $deep = $true }
	elseif ($a -eq '--dry-run') { $dryRun = $true }
}
if (-not $dryRun) {
	$stopBat = Join-Path $env:GLORIA_TOOL_DIR 'stop.bat'
	if (Test-Path -LiteralPath $stopBat) {
		$prevNested = $env:GLORIA_NESTED
		$env:GLORIA_NESTED = '1'
		try {
			& cmd.exe /c "`"$stopBat`""
			if ($LASTEXITCODE -ne 0) { Write-Host "[clean] Warning: stop.bat exited with $LASTEXITCODE" -ForegroundColor Yellow }
		} finally {
			$env:GLORIA_NESTED = $prevNested
		}
		Start-Sleep -Milliseconds 300
	}
}
$targets = @('dist', 'stage', 'src-tauri\target', 'node_modules\.vite')
if ($deep) { $targets += 'node_modules' }
foreach ($rel in $targets) {
	$full = Join-Path $RepoRoot $rel
	if (Test-Path -LiteralPath $full) {
		if ($dryRun) { Write-Host "[clean --dry-run] Would remove: $rel" -ForegroundColor Yellow }
		else { Write-Host "[clean] Removing $rel..." -ForegroundColor Cyan; Remove-Item -LiteralPath $full -Recurse -Force }
	}
}
Write-Host '[clean] Done.' -ForegroundColor Green
