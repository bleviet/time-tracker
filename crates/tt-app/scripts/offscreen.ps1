# Live check that the timer window comes back when the monitor it was on is gone, as after
# unplugging a USB-C dock: the window has no frame and no taskbar button, so a window left
# there cannot be found or dragged back. Starts a dev-hooks build of tt-app on a scratch copy
# of a database, puts the timer window at a position no monitor covers, and checks that the
# app moves it onto a connected monitor: at once while it is visible, and on the next show
# while it is hidden. A window on a connected monitor must stay where the user put it.
#
# usage: powershell -NoProfile -ExecutionPolicy Bypass -File offscreen.ps1 `
#          -App <tt-app.exe built with --features dev-hooks> -Seed <db> -Work <scratch dir>
param(
  [Parameter(Mandatory)][string]$App,
  [Parameter(Mandatory)][string]$Seed,
  [Parameter(Mandatory)][string]$Work
)
$ErrorActionPreference = 'Stop'
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class M {
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int x; public int y; }
  [DllImport("user32.dll")] public static extern IntPtr MonitorFromPoint(POINT p, uint flags);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
}
"@
# Per-monitor aware, so this script sees the same physical pixels as the app.
[void][M]::SetProcessDpiAwarenessContext([IntPtr](-4))

function OnAMonitor([int]$x, [int]$y) {
  # The window's top-left corner area, where the user would grab it.
  $p = New-Object M+POINT; $p.x = $x + 30; $p.y = $y + 10
  [M]::MonitorFromPoint($p, 0) -ne [IntPtr]::Zero   # MONITOR_DEFAULTTONULL
}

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
  (Get-Content $state -Raw).Trim()
}

function Pos([string]$s) {
  if ($s -notmatch 'timer_pos=(-?\d+),(-?\d+)') { throw "no timer_pos in '$s'" }
  @([int]$Matches[1], [int]$Matches[2])
}

$failures = 0
function Check([string]$what, [bool]$ok, [string]$detail) {
  "{0} {1} ({2})" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $what, $detail
  if (-not $ok) { $script:failures++ }
}

$p = Start-Process -FilePath $App -ArgumentList '--data-dir', $data -PassThru `
  -RedirectStandardError (Join-Path $Work 'stderr.txt')
try {
  [void](Send 'state')
  $s = Send 'open show'
  $xy = Pos $s
  Check 'first show places the window on a monitor' ((OnAMonitor $xy[0] $xy[1]) -and $s -like '*timer_visible=true*') "$($xy -join ',')"

  # A position on a connected monitor stays where the user put it.
  [void](Send 'move 200 200'); Start-Sleep -Seconds 2
  $xy = Pos (Send 'state')
  Check 'a reachable position is kept' ($xy[0] -eq 200 -and $xy[1] -eq 200) "$($xy -join ',')"

  # Visible window, monitor gone: the next tick brings it back.
  [void](Send 'move -30000 -30000'); Start-Sleep -Seconds 2
  $xy = Pos (Send 'state')
  Check 'a visible window off every monitor comes back within a tick' (OnAMonitor $xy[0] $xy[1]) "$($xy -join ',')"

  # Hidden window, monitor gone (the reported bug): it must come back when shown.
  $s = Send 'open hide'
  Check 'hide hides the window' ($s -like '*timer_visible=false*') ''
  [void](Send 'move -30000 -30000'); Start-Sleep -Seconds 2
  $xy = Pos (Send 'state')
  Check 'while hidden it keeps the stale position (the bug''s starting point)' ($xy[0] -eq -30000) "$($xy -join ',')"
  $s = Send 'open show'
  $xy = Pos $s
  Check 'showing it again puts it on a monitor' ((OnAMonitor $xy[0] $xy[1]) -and $s -like '*timer_visible=true*') "$($xy -join ',')"

  [void](Send 'quit')
} catch {
  "FAILED: $_"; $failures++
} finally {
  if (-not $p.WaitForExit(10000)) {
    "app did not quit; stopping it"
    Stop-Process -Id $p.Id -Force
    $p.WaitForExit()
  }
  Remove-Item Env:\TT_DEV_CONTROL
}
"left running: " + @(Get-Process -Id $p.Id -ErrorAction SilentlyContinue).Count
"failures: $failures"
exit $failures
