# Live check of the per-user MSI: install without elevation, start the installed exe, uninstall,
# and confirm nothing is left behind.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File packaging\windows\test-install.ps1 -Msi <msi> -Seed <db> -Scratch <dir> [-Keep]
#
# The app only ever runs with --data-dir <Scratch>\data (a copy of -Seed), never on the user's
# real data. -Keep stops after the install checks and leaves the app installed (for
# measure-startup.ps1 -Exe); run again without -Keep to uninstall. Exit code 0 when every check passes.
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$Seed,
      [Parameter(Mandatory)][string]$Scratch, [switch]$Keep)

$ErrorActionPreference = 'Stop'
$installDir = "$env:LOCALAPPDATA\Programs\TimeTracker"
$exe = "$installDir\tt-app.exe"
$shortcut = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Time Tracker.lnk"
$appKey = 'HKCU:\Software\TimeTracker'
$failures = 0

function Check($what, [bool]$ok) {
  if ($ok) { Write-Host "PASS $what" -ForegroundColor Green }
  else { Write-Host "FAIL $what" -ForegroundColor Red; $script:failures++ }
}

# Settings > Apps lists a per-user MSI from the Installer's per-user data, not from the
# Uninstall key; the UninstallString holds the product code.
function UninstallEntry {
  $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  Get-ChildItem "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\$sid\Products" -ErrorAction SilentlyContinue |
    ForEach-Object { Get-ItemProperty "$($_.PSPath)\InstallProperties" -ErrorAction SilentlyContinue } |
    Where-Object { $_.DisplayName -eq 'Time Tracker' }
}

function Msiexec($arguments) {
  $p = Start-Process msiexec.exe -ArgumentList $arguments -Wait -PassThru
  return $p.ExitCode
}

function Assert-Gone {
  Check 'install folder removed' (-not (Test-Path $installDir))
  Check 'Start menu shortcut removed' (-not (Test-Path $shortcut))
  Check 'uninstall entry removed' (-not (UninstallEntry))
  Check 'HKCU\Software\TimeTracker removed' (-not (Test-Path $appKey))
}

New-Item -ItemType Directory -Force $Scratch | Out-Null
$Msi = (Resolve-Path $Msi).Path
$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
  [Security.Principal.WindowsBuiltInRole]::Administrator)
Write-Host "elevated: $elevated"
Check 'runs without elevation' (-not $elevated)

if (Test-Path $exe) {
  Write-Host 'already installed: uninstalling first'
} else {
  Check 'no earlier install' ((-not (UninstallEntry)) -and (-not (Test-Path $appKey)))
  # /qn: no UI, so a package that needs elevation fails instead of prompting.
  $code = Msiexec @('/i', "`"$Msi`"", '/qn', '/l*v', "`"$Scratch\install.log`"")
  Check "install exit code 0 (got $code)" ($code -eq 0)
  Check 'tt-app.exe installed' (Test-Path $exe)
  Check 'video tutorial installed next to tt-app.exe' (Test-Path (Join-Path (Split-Path $exe) 'TimeTracker_VideoTutorial.mp4'))
  $entry = UninstallEntry
  Check 'uninstall entry (Settings > Apps)' ($null -ne $entry)
  if ($entry) {
    Write-Host ("  {0} {1}, publisher {2}, location {3}" -f $entry.DisplayName, $entry.DisplayVersion, $entry.Publisher, $entry.InstallLocation)
    $code = [regex]::Match($entry.UninstallString, '\{[0-9A-F-]+\}').Value
    $icon = (New-Object -ComObject WindowsInstaller.Installer).ProductInfo($code, 'ProductIcon')
    Check "uninstall entry has the app icon ($icon)" ($icon -like '*TimeTracker.ico')
  }
  Check 'Start menu shortcut' (Test-Path $shortcut)
  if (Test-Path $shortcut) {
    $target = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath
    Check "shortcut targets the installed exe ($target)" ($target -eq $exe)
  }
  $info = (Get-Item $exe).VersionInfo
  Check "version info ($($info.ProductName) $($info.ProductVersion))" ($info.ProductName -eq 'Time Tracker')

  $data = "$Scratch\data"
  if (Test-Path $data) { Remove-Item -Recurse -Force $data }
  # The seed is the app's own database (<data>\rust), so no start imports Python data.
  New-Item -ItemType Directory -Force "$data\rust" | Out-Null
  Copy-Item $Seed "$data\rust\timetracker.db"

  # Startup to the first frame, with the tray icon added on the way.
  $m = Start-Process $exe -ArgumentList '--measure', '--data-dir', "`"$data`"" -Wait -PassThru `
    -RedirectStandardError "$Scratch\measure.err" -RedirectStandardOutput "$Scratch\measure.out"
  $out = (Get-Content "$Scratch\measure.out", "$Scratch\measure.err" -Raw) -join "`n"
  Write-Host "  exit $($m.ExitCode): $($out.Trim())"
  Check 'installed exe prints a MEASURE line with tray_ms' ($out -match 'MEASURE .*tray_ms=[0-9.]+')
  Check 'no tray error' ($out -notmatch 'no tray icon')

  # A normal run: still up after 3 s, then quit.
  $p = Start-Process $exe -ArgumentList '--data-dir', "`"$data`"" -PassThru `
    -RedirectStandardError "$Scratch\run.err" -RedirectStandardOutput "$Scratch\run.out"
  Start-Sleep -Seconds 3
  Check 'installed app runs for 3 s' (-not $p.HasExited)
  Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
  $p.WaitForExit()
  $err = Get-Content "$Scratch\run.err" -Raw
  Check 'no tray error in the normal run' ("$err" -notmatch 'no tray icon')
  if ($Keep) {
    Write-Host "left installed at $installDir"
    exit [int]($failures -ne 0)
  }
}

$product = [regex]::Match((UninstallEntry).UninstallString, '\{[0-9A-F-]+\}').Value
$code = Msiexec @('/x', $product, '/qn', '/l*v', "`"$Scratch\uninstall.log`"")
Check "uninstall exit code 0 (got $code)" ($code -eq 0)
Assert-Gone
Write-Host "failures: $failures"
exit [int]($failures -ne 0)
