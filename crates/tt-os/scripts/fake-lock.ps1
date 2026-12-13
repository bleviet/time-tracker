# Synthetic lock check without locking the screen: starts `tt-cli lockwatch`, posts the
# WM_WTSSESSION_CHANGE LOCK/UNLOCK messages Windows sends on Win+L to its hidden window from this
# separate process, and prints the post-to-print latency. Proves wndproc -> parser -> callback.
# It does NOT prove Windows delivers the message on a real Win+L; only a person locking does.
#
# usage: powershell -NoProfile -ExecutionPolicy Bypass -File fake-lock.ps1 -Cli <tt-cli.exe> [-Rounds 50]
param([Parameter(Mandatory)][string]$Cli, [int]$Rounds = 50, [int]$GapMs = 50)
$ErrorActionPreference = 'Stop'
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class U {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("kernel32.dll")] public static extern void GetSystemTimePreciseAsFileTime(out long ft);
  public static long UnixUs() { long ft; GetSystemTimePreciseAsFileTime(out ft); return (ft - 116444736000000000L) / 10; }
}
"@
$out = [IO.Path]::GetTempFileName()
$p = Start-Process -FilePath $Cli -ArgumentList 'lockwatch' -RedirectStandardOutput $out -PassThru -WindowStyle Hidden
try {
  while (-not (Select-String -Path $out -Pattern '^watching' -Quiet)) { Start-Sleep -Milliseconds 50 }
  Get-Content $out | Where-Object { $_ -like 'hooked*' }
  $hwnd = [IntPtr]::Zero; $h = [IntPtr]::Zero
  while (($h = [U]::FindWindowEx([IntPtr]::Zero, $h, 'TimeTrackerLockMonitor', [NullString]::Value)) -ne [IntPtr]::Zero) {
    $procId = 0; [void][U]::GetWindowThreadProcessId($h, [ref]$procId)
    if ($procId -eq $p.Id) { $hwnd = $h }
  }
  if ($hwnd -eq [IntPtr]::Zero) { throw "no TimeTrackerLockMonitor window in process $($p.Id)" }
  [void][U]::UnixUs()  # JIT the P/Invoke stubs before timing
  $sent = @()
  for ($i = 0; $i -lt $Rounds; $i++) {
    foreach ($s in @(@(7, 'Locked'), @(8, 'Unlocked'))) {
      $t = [U]::UnixUs()
      [void][U]::PostMessage($hwnd, 0x2B1, [IntPtr]$s[0], [IntPtr]::Zero)
      $sent += ,@($t, $s[1])
      Start-Sleep -Milliseconds $GapMs
    }
  }
  Start-Sleep -Milliseconds 300
} finally {
  Stop-Process -Id $p.Id -ErrorAction SilentlyContinue
  $p.WaitForExit()
}
$events = @(Get-Content $out | Where-Object { $_ -match '^\d\d:\d\d:\d\d\.\d+Z ' })
Remove-Item $out
$lat = @(); $bad = 0
for ($i = 0; $i -lt [Math]::Min($events.Count, $sent.Count); $i++) {
  $f = $events[$i] -split ' '
  if ($f[1] -ne $sent[$i][1]) { $bad++ }
  $lat += (([long]($f[3] -replace 'at_unix_us=', '')) - $sent[$i][0]) / 1000.0
  if ($i -lt 4) { $events[$i] }
}
$s = $lat | Sort-Object
$q = { param($x) $s[[Math]::Max(0, [Math]::Ceiling($s.Count * $x) - 1)] }
"sent=$($sent.Count) printed=$($events.Count) mismatched=$bad"
"latency ms: min {0:N3} median {1:N3} p90 {2:N3} max {3:N3} (event #{4})" -f $s[0], (& $q 0.5), (& $q 0.9), $s[-1], ([array]::IndexOf($lat, $s[-1]) + 1)
