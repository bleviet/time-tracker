# Live check of the lock flow in the real app, without locking the screen: starts a dev-hooks
# build of tt-app on a scratch copy of a database, starts a task by name, posts the
# WM_WTSSESSION_CHANGE lock message Windows sends on Win+L to the app's lock window, moves the
# app's clock past the away threshold, posts the unlock, answers the interruption dialog, stops
# and quits. Prints the state after each step; the caller checks the database rows in
# <Work>\data\rust\timetracker.db. The seed goes there as the app's own database, so the first
# start's import of Python data does not run.
#
# usage: powershell -NoProfile -ExecutionPolicy Bypass -File live-lock.ps1 `
#          -App <tt-app.exe built with --features dev-hooks> -Seed <db> -Work <scratch dir> `
#          -Answer break|work [-Task <name>] [-AwaySeconds 360]
param(
  [Parameter(Mandatory)][string]$App,
  [Parameter(Mandatory)][string]$Seed,
  [Parameter(Mandatory)][string]$Work,
  [Parameter(Mandatory)][ValidateSet('break', 'work')][string]$Answer,
  [string]$Task = 'Software Development',
  [int]$AwaySeconds = 360
)
$ErrorActionPreference = 'Stop'
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class U {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
"@
if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
$data = New-Item -ItemType Directory -Path (Join-Path $Work 'data')
$own = New-Item -ItemType Directory -Path (Join-Path $data 'rust')
Copy-Item $Seed (Join-Path $own 'timetracker.db')
$control = Join-Path $Work 'control'
$state = "$control.state"
$env:TT_DEV_CONTROL = $control

function Send([string]$line) {
  Remove-Item $state -ErrorAction SilentlyContinue
  Set-Content -Path "$control.new" -Value $line -Encoding ascii
  Move-Item "$control.new" $control
  $deadline = (Get-Date).AddSeconds(10)
  while (-not (Test-Path $state)) {
    if ((Get-Date) -gt $deadline) { throw "no answer to '$line'" }
    Start-Sleep -Milliseconds 100
  }
  $s = (Get-Content $state -Raw).Trim()
  "{0,-28} {1}" -f $line, $s
  $s
}

function Expect([string]$line, [string]$want) {
  $out = @(Send $line)
  $out[0]
  if ($out[1] -notlike "*$want*") { throw "after '$line' expected '$want'" }
}

function Post([int]$kind) {
  [void][U]::PostMessage($script:lockWindow, 0x2B1, [IntPtr]$kind, [IntPtr]::Zero)
  Start-Sleep -Milliseconds 300
}

$p = Start-Process -FilePath $App -ArgumentList '--data-dir', $data -PassThru `
  -RedirectStandardError (Join-Path $Work 'stderr.txt')
try {
  Expect 'state' 'state=idle'
  $lockWindow = [IntPtr]::Zero; $h = [IntPtr]::Zero
  while (($h = [U]::FindWindowEx([IntPtr]::Zero, $h, 'TimeTrackerLockMonitor', [NullString]::Value)) -ne [IntPtr]::Zero) {
    $procId = 0; [void][U]::GetWindowThreadProcessId($h, [ref]$procId)
    if ($procId -eq $p.Id) { $lockWindow = $h }
  }
  if ($lockWindow -eq [IntPtr]::Zero) { throw "no TimeTrackerLockMonitor window in process $($p.Id)" }
  Expect "start $Task" 'state=running'
  Start-Sleep -Seconds 2
  Post 7   # WTS_SESSION_LOCK
  Expect 'state' 'state=paused'
  Expect "advance $AwaySeconds" 'state=paused'
  Post 8   # WTS_SESSION_UNLOCK
  Expect 'state' 'away_dialog=true'
  Expect "answer $Answer" 'away_dialog=false'
  Expect 'state' 'state=running'
  Start-Sleep -Seconds 2
  Expect 'stop' 'state=idle'
  Send 'quit' | Out-Null
} catch {
  "FAILED: $_"
} finally {
  if (-not $p.WaitForExit(10000)) {
    "app did not quit; stopping it"
    Stop-Process -Id $p.Id -Force
    $p.WaitForExit()
  }
  "exit code: $($p.ExitCode)"
  Remove-Item Env:\TT_DEV_CONTROL
}
"left running: " + @(Get-Process -Id $p.Id -ErrorAction SilentlyContinue).Count
"stderr:"
Get-Content (Join-Path $Work 'stderr.txt')
