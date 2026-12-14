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
# Description: Interactive launcher for all scripts in gloriaTools/
# gloria-dna-hash: 4ddc7c914ebc
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

$ToolDir = $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
while ($true) {
	$scripts = Get-ChildItem -LiteralPath $ToolDir -Filter '*.bat' -File | Where-Object { $_.Name -ine 'menu.bat' } | Sort-Object Name
	Write-Host "`n=== gloriaTools ($RepoRoot) ===" -ForegroundColor Cyan
	for ($i = 0; $i -lt $scripts.Count; $i++) {
		$raw = Get-Content -LiteralPath $scripts[$i].FullName -Encoding UTF8 -ErrorAction SilentlyContinue
		$descLine = $raw | Where-Object { $_ -match '^#\s*Description:\s*(.+)$' } | Select-Object -First 1
		$d = if ($descLine -and $descLine -match '^#\s*Description:\s*(.+)$') { $Matches[1].Trim() } else { '' }
		Write-Host ("  [{0,2}] {1,-18} {2}" -f ($i + 1), $scripts[$i].BaseName, $d)
	}
	Write-Host '  [ q] Quit'
	$choice = Read-Host "`nSelect tool"
	if (-not $choice -or $choice.Trim() -ieq 'q') { break }
	$idx = 0
	if ([int]::TryParse($choice.Trim(), [ref]$idx) -and $idx -ge 1 -and $idx -le $scripts.Count) {
		$target = $scripts[$idx - 1].FullName
		Write-Host "`n--- Running $($scripts[$idx - 1].Name) ---" -ForegroundColor Green
		$prevNested = $env:GLORIA_NESTED
		$env:GLORIA_NESTED = '1'
		try {
			& cmd.exe /c "`"$target`""
			Write-Host "--- Finished (exit $LASTEXITCODE) ---" -ForegroundColor DarkGray
		} finally {
			$env:GLORIA_NESTED = $prevNested
		}
	} else { Write-Host 'Invalid selection.' -ForegroundColor Yellow }
}
