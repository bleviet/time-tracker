# Builds the Windows release artifacts into target\dist:
#   TimeTracker-<version>-windows-x86_64.zip   portable: tt-app.exe, LICENSE.txt and the video tutorial
#   TimeTracker-<version>-windows-x86_64.msi   per-user installer (packaging\windows\main.wxs)
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File packaging\windows\build.ps1 -WixBin <dir> [-NoBuild]
#
# -WixBin is the folder holding candle.exe and light.exe (the WiX 3 binaries zip, no install
# needed). cargo-wix must be on PATH (`cargo install cargo-wix --locked`). -NoBuild packages the
# existing target\release\tt-app.exe, so CI can sign the exe between building and packaging.
param([Parameter(Mandatory)][string]$WixBin, [switch]$NoBuild)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $root

function Run($exe) {
  & $exe @args
  if ($LASTEXITCODE -ne 0) { throw "$exe $args failed with exit code $LASTEXITCODE" }
}

if (-not $NoBuild) { Run cargo build --release --locked -p tt-app }
$version = ((cargo pkgid -p tt-app) -split '[#@]')[-1]
$name = "TimeTracker-$version-windows-x86_64"
$dist = "$root\target\dist"
New-Item -ItemType Directory -Force $dist | Out-Null

$stage = "$root\target\dist-stage\TimeTracker"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item "$root\target\release\tt-app.exe" $stage
Copy-Item "$root\LICENSE" "$stage\LICENSE.txt"
Copy-Item "$root\docs\tutorial\video\TimeTracker_VideoTutorial.mp4" $stage
Remove-Item -Force "$dist\$name.zip" -ErrorAction SilentlyContinue
Compress-Archive -Path $stage -DestinationPath "$dist\$name.zip"

Run cargo wix -p tt-app --no-build --nocapture --bin-path $WixBin --output "$dist\$name.msi"

Get-ChildItem $dist | ForEach-Object { '{0}  {1:N1} MB' -f $_.Name, ($_.Length / 1MB) }
