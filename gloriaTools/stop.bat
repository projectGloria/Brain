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
# Description: Stop lingering repo binaries and dev server processes (--port N)
# gloria-dna-hash: fbabf9234ae3
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $env:GLORIA_TOOL_DIR.TrimEnd('\', '/')
Set-Location -LiteralPath $RepoRoot

$RepoRootWithSep = $RepoRoot.TrimEnd('\', '/') + '\'
$sha = [System.Security.Cryptography.SHA256]::Create()
try { $repoHash = ([BitConverter]::ToString($sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($RepoRoot.ToLowerInvariant()))) -replace '-','').Substring(0,8).ToLowerInvariant() } finally { $sha.Dispose() }
$tauriPrefix = "gloria-tauri-dev-$repoHash-"
$ports = 1420..1470
for ($i = 0; $i -lt $args.Count; $i++) {
	$a = [string]$args[$i]
	if ($a -eq '--port' -and ($i + 1) -lt $args.Count) { $parsed = 0; if ([int]::TryParse([string]$args[$i + 1], [ref]$parsed)) { $ports = @($parsed) }; $i++ }
	elseif ($a -like '--port=*') { $parsed = 0; if ([int]::TryParse($a.Substring(7), [ref]$parsed)) { $ports = @($parsed) } }
}
$stopped = 0
$procStem = 'Brain'
Get-Process -Name $procStem -ErrorAction SilentlyContinue | ForEach-Object {
	$procPath = $null; try { $procPath = $_.Path } catch {}
	if ($procPath -and $procPath.StartsWith($RepoRootWithSep, [System.StringComparison]::OrdinalIgnoreCase)) {
		Write-Host ("[stop] Stopping {0}.exe (PID {1})..." -f $procStem, $_.Id) -ForegroundColor Yellow
		Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
		$stopped++
	}
}
$pidsToCheck = New-Object System.Collections.Generic.HashSet[int]
if (Get-Command Get-NetTCPConnection -ErrorAction SilentlyContinue) {
	Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Where-Object { $ports -contains $_.LocalPort } | ForEach-Object { [void]$pidsToCheck.Add([int]$_.OwningProcess) }
}
foreach ($procId in $pidsToCheck) {
	if ($procId -le 4) { continue }
	$cim = Get-CimInstance Win32_Process -Filter "ProcessId = $procId" -ErrorAction SilentlyContinue
	if (-not $cim) { continue }
	$cmd = [string]$cim.CommandLine
	if ($cmd -and ($cmd.IndexOf($RepoRootWithSep, [System.StringComparison]::OrdinalIgnoreCase) -ge 0 -or $cmd.IndexOf($tauriPrefix, [System.StringComparison]::OrdinalIgnoreCase) -ge 0)) {
		Write-Host "[stop] Stopping $($cim.Name) (PID $procId)..." -ForegroundColor Yellow
		Stop-Process -Id $procId -Force -ErrorAction SilentlyContinue
		$stopped++
	}
}
if ($stopped -eq 0) { Write-Host '[stop] No active repo processes found.' -ForegroundColor DarkGray } else { Write-Host "[stop] Stopped $stopped process(es)." -ForegroundColor Green }
