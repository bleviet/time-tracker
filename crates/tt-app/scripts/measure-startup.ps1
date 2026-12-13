# Startup benchmark for tt-app on Windows: cold and warm launches to the tray icon and to the
# timer window's first presented frame, adapted from the UI prototype's measure.ps1.
#
#   cargo build --release -p tt-app      (without dev-hooks)
#   powershell -NoProfile -ExecutionPolicy Bypass -File crates\tt-app\scripts\measure-startup.ps1 -Seed <db> [-N 20] [-Exe <tt-app.exe>]
#
# -Exe measures another build, such as the copy the MSI installed (packaging\windows); the default
# is target\release\tt-app.exe.
#
# Protocol (fixed before the first run):
#   Each launch runs `tt-app --measure --data-dir <scratch>` on a copy of -Seed, so no real profile
#   is read or written. The app prints milliseconds since its process was created (GetProcessTimes)
#   at each startup point; paint_ms is when a zero timer queued on the first redraw fires, after
#   Slint drew and presented the frame. One untimed launch first migrates the scratch database, which
#   sits in <scratch>\rust as the app's own, so no launch imports Python data.
#   cold = a fresh copy of the exe made with `xcopy /J` (unbuffered, so the image is not in the file
#          cache and the path has no prefetch trace) into a coldcopies folder next to the exe,
#          launched after a process touched -HogGB GiB of memory. System DLLs stay cached: purging
#          the standby list needs admin.
#   warm = the same exe launched twice back to back; the second launch is the sample.
#   A run with no MEASURE line within -TimeoutMs, or a nonzero exit, counts as failed; the
#   percentiles leave failed runs out and the summary prints how many there were.
# Budget: tray_ms p90 < 100 and paint_ms p90 < 150, in both modes.
param([Parameter(Mandatory)][string]$Seed, [int]$N = 20, [int]$HogGB = 8, [int]$TimeoutMs = 10000,
      [string]$Out = '', [string]$Exe = '')

$ErrorActionPreference = 'Stop'
[Threading.Thread]::CurrentThread.CurrentCulture = [Globalization.CultureInfo]::InvariantCulture
$root = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$exe = if ($Exe) { (Resolve-Path $Exe).Path } else { "$root\target\release\tt-app.exe" }
$work = "$root\target\startup-bench"
if (-not $Out) { $Out = "$work\results" }
$coldDir = "$(Split-Path $exe)\coldcopies"
$data = "$work\data"
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
if (Test-Path $coldDir) { Remove-Item -Recurse -Force $coldDir }
if (Test-Path $data) { Remove-Item -Recurse -Force $data }
New-Item -ItemType Directory -Force $Out, $coldDir, "$data\rust" | Out-Null
Copy-Item $Seed "$data\rust\timetracker.db"

Add-Type -TypeDefinition @"
using System.Collections.Generic;
public static class Hog {
  public static long Touch(int gb) {
    var keep = new List<byte[]>(); long sum = 0;
    for (int i = 0; i < gb; i++) { var a = new byte[1 << 30]; for (int j = 0; j < a.Length; j += 4096) { a[j] = 1; sum += a[j]; } keep.Add(a); }
    keep.Clear(); System.GC.Collect(); return sum;
  }
}
"@

$points = 'main', 'prefs', 'tray', 'backend', 'store', 'window', 'paint'

function Invoke-Once($exePath, $mode, $iter) {
  $psi = [Diagnostics.ProcessStartInfo]::new($exePath, "--measure --data-dir `"$data`"")
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $p = [Diagnostics.Process]::Start($psi)
  $outTask = $p.StandardOutput.ReadToEndAsync()
  $errTask = $p.StandardError.ReadToEndAsync()
  $exited = $p.WaitForExit($TimeoutMs)
  $wall = $sw.Elapsed.TotalMilliseconds
  $err = ''
  if (-not $exited) { & taskkill.exe /T /F /PID $p.Id | Out-Null; $err = "timeout: no exit within $TimeoutMs ms" }
  $out = $outTask.Result
  $row = [ordered]@{ iter = $iter; mode = $mode }
  foreach ($k in $points) { $row["${k}_ms"] = '' }
  $row.wall_ms = [math]::Round($wall, 1); $row.exit = ''; $row.error = $err
  if ($exited) { $row.exit = $p.ExitCode; if ($p.ExitCode -ne 0 -and -not $err) { $row.error = "exit $($p.ExitCode): $($errTask.Result.Trim())" } }
  if ($out -match 'MEASURE (.*)$') {
    foreach ($pair in ($Matches[1].Trim() -split ' ')) {
      $k, $v = $pair -split '='
      if ($row.Contains($k)) { $row[$k] = [double]$v }
    }
  } elseif (-not $row.error) { $row.error = 'no MEASURE line' }
  if ($row.error) { Write-Host "FAILED RUN: $mode iter $iter -> $($row.error)" -ForegroundColor Red }
  return [pscustomobject]$row
}

$load = (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average
Write-Host "start: cpu load $load%, N=$N, exe $exe ($([math]::Round((Get-Item $exe).Length / 1MB, 2)) MB)"
$prime = Invoke-Once $exe 'prime' 0
if ($prime.error) { throw "the priming launch failed: $($prime.error)" }

$rows = New-Object System.Collections.Generic.List[object]
for ($i = 1; $i -le $N; $i++) {
  [void][Hog]::Touch($HogGB)
  $dst = "$coldDir\$i"
  New-Item -ItemType Directory -Force $dst | Out-Null
  & cmd.exe /c "xcopy /J /Y /Q `"$exe`" `"$dst\`"" | Out-Null
  $rows.Add((Invoke-Once "$dst\tt-app.exe" 'cold' $i))
  [void](Invoke-Once $exe 'warmup' $i)
  $rows.Add((Invoke-Once $exe 'warm' $i))
  $last = $rows | Select-Object -Last 2
  Write-Host ("iter {0}/{1}: " -f $i, $N) (($last | ForEach-Object { "$($_.mode) tray=$($_.tray_ms) paint=$($_.paint_ms)" }) -join '  ')
}
Remove-Item -Recurse -Force $coldDir -ErrorAction SilentlyContinue
$rows | Export-Csv -NoTypeInformation "$Out\runs-$stamp.csv"

function Pct($xs, $q) { $s = @($xs | Sort-Object); $s[[math]::Max(0, [math]::Ceiling($q * $s.Count) - 1)] }
$lines = @("N=$N per mode, hog=${HogGB}GiB, cpu load at start $load%", '')
$lines += "{0,-5} {1,3} {2,3} | {3,-8} {4,8} {5,8} {6,8} {7,8} {8,8}" -f 'mode', 'ok', 'err', 'point', 'median', 'p90', 'p10', 'min', 'max'
$budget = @{ tray_ms = 100; paint_ms = 150 }
$verdict = @()
foreach ($m in 'cold', 'warm') {
  $set = @($rows | Where-Object mode -eq $m)
  $ok = @($set | Where-Object { $_.error -eq '' })
  foreach ($k in $points) {
    $xs = $ok | ForEach-Object { $_."${k}_ms" }
    $lines += "{0,-5} {1,3} {2,3} | {3,-8} {4,8:N1} {5,8:N1} {6,8:N1} {7,8:N1} {8,8:N1}" -f $m, $ok.Count, ($set.Count - $ok.Count), $k,
      (Pct $xs 0.5), (Pct $xs 0.9), (Pct $xs 0.1), ($xs | Measure-Object -Minimum).Minimum, ($xs | Measure-Object -Maximum).Maximum
    if ($budget.ContainsKey("${k}_ms")) {
      $p90 = Pct $xs 0.9
      $verdict += "{0} {1} p90 {2:N1} ms, budget {3} ms: {4}" -f $m, $k, $p90, $budget["${k}_ms"], $(if ($p90 -lt $budget["${k}_ms"]) { 'PASS' } else { 'FAIL' })
    }
  }
}
$lines += ''
$lines += $verdict
$failed = @($rows | Where-Object { $_.error })
$lines += "failed runs: $($failed.Count)"
$lines | Tee-Object "$Out\summary-$stamp.txt"
"left running: " + @(Get-Process tt-app -ErrorAction SilentlyContinue).Count
if ($failed.Count) { exit 1 }
