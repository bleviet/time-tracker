# The first start on a copy of a Python data folder, with the real startup path: APPDATA points
# at a scratch folder, so DataPaths::current() finds the copy, never the user's own data.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File crates\tt-app\scripts\first-run.ps1 `
#     -Source <folder with timetracker.db, user_prefs.json, ...> -Scratch <empty dir> `
#     [-App target\release\tt-app.exe] [-Cli target\release\tt-cli.exe]
#
# Checks, printing counts and PASS/FAIL only (the data may be private):
#   1. the first start (`--measure`, which quits after the first frame) imports: the app's
#      database, preferences and report settings appear in TimeTracker\rust;
#   2. every file of the Python folder has the same SHA-256 as before;
#   3. `tt-cli db info` row counts and kinds of the app's database equal those of a separate
#      copy of the Python database, migrated the same way;
#   4. a second start imports nothing: the app's files keep their SHA-256.
# Exit code 0 when every check passes.
param([Parameter(Mandatory)][string]$Source, [Parameter(Mandatory)][string]$Scratch,
      [string]$App = '', [string]$Cli = '')

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..\..").Path
if (-not $App) { $App = "$root\target\release\tt-app.exe" }
if (-not $Cli) { $Cli = "$root\target\release\tt-cli.exe" }
if (Test-Path $Scratch) { Remove-Item -Recurse -Force $Scratch }
$roaming = New-Item -ItemType Directory -Path (Join-Path $Scratch 'Roaming')
$python = New-Item -ItemType Directory -Path (Join-Path $roaming 'TimeTracker')
Copy-Item -Path (Join-Path $Source '*') -Destination $python -Recurse
Get-ChildItem $python -Recurse -File | ForEach-Object { $_.IsReadOnly = $false }
$own = Join-Path $python 'rust'
$failed = 0

function Check([string]$what, [bool]$ok) {
  if ($ok) { "PASS $what" } else { "FAIL $what"; $script:failed++ }
}

function Hashes([string]$dir, [string]$skip) {
  Get-ChildItem $dir -Recurse -File |
    Where-Object { -not $skip -or -not $_.FullName.StartsWith($skip) } |
    ForEach-Object { "{0} {1}" -f $_.FullName.Substring($dir.Length), (Get-FileHash $_.FullName).Hash } |
    Sort-Object
}

function Start-App([string]$log) {
  $saved = $env:APPDATA
  $env:APPDATA = $roaming.FullName
  try {
    $p = Start-Process -FilePath $App -ArgumentList '--measure' -Wait -PassThru `
      -RedirectStandardOutput "$log.out" -RedirectStandardError "$log.err"
  } finally {
    $env:APPDATA = $saved
  }
  $measured = (Get-Content "$log.out" -Raw) -match 'MEASURE '
  Write-Host "  exit $($p.ExitCode), MEASURE line: $measured"
  return $p.ExitCode
}

function Counts([string]$db) {
  & $Cli db info $db | Where-Object { $_ -match '^(accounting|tasks|kinds|kind_to_confirm|time_entries)\t' }
}

$before = Hashes $python.FullName $own
"python files: $(@($before).Count)"

"first start:"
$exit = Start-App (Join-Path $Scratch 'first')
Check 'first start exits 0' ($exit -eq 0)
foreach ($name in 'timetracker.db', 'user_prefs.json') {
  Check "rust\$name exists" (Test-Path (Join-Path $own $name))
}
if (Test-Path (Join-Path $python 'report_settings.yaml')) {
  Check 'rust\report_settings.yaml exists' (Test-Path (Join-Path $own 'report_settings.yaml'))
}
Check 'no partial database left' (-not (Test-Path (Join-Path $own 'timetracker.db.import')))
$after = Hashes $python.FullName $own
Check 'every Python file has its SHA-256 from before' (($before -join "`n") -eq ($after -join "`n"))

$copy = Join-Path $Scratch 'python-copy.db'
Copy-Item (Join-Path $python 'timetracker.db') $copy
$pythonCounts = Counts $copy
$ownCounts = Counts (Join-Path $own 'timetracker.db')
$pythonCounts | ForEach-Object { "  python copy: $_" }
Check 'row counts and kinds equal the Python copy' (($pythonCounts -join "`n") -eq ($ownCounts -join "`n"))

$ownBefore = Hashes $own ''
"second start:"
$exit = Start-App (Join-Path $Scratch 'second')
Check 'second start exits 0' ($exit -eq 0)
$ownAfter = Hashes $own '' | Where-Object { $_ -notmatch '^\\timetracker.lock ' }
$ownBefore = $ownBefore | Where-Object { $_ -notmatch '^\\timetracker.lock ' }
Check 'second start imports nothing (app files unchanged)' (($ownBefore -join "`n") -eq ($ownAfter -join "`n"))
Check 'Python files still unchanged' (((Hashes $python.FullName $own) -join "`n") -eq ($before -join "`n"))
"left running: " + @(Get-Process -Name tt-app -ErrorAction SilentlyContinue |
  Where-Object { $_.Path -eq (Resolve-Path $App).Path }).Count
"failed checks: $failed"
exit $failed
