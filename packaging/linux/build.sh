#!/usr/bin/env bash
# Builds the Linux release artifacts into target/dist:
#   timetracker_<version>-1_amd64.deb        cargo-deb, metadata in crates/tt-app/Cargo.toml
#   TimeTracker-<version>-x86_64.AppImage    one self-contained file, no install
#
#   packaging/linux/build.sh [--no-build]
#
# Needs cargo-deb (`cargo install cargo-deb --locked`) and appimagetool (the AppImage from
# github.com/AppImage/appimagetool; set APPIMAGETOOL to its path if it is not on PATH). Set
# APPIMAGE_RUNTIME to a downloaded type2 runtime to pin it; otherwise appimagetool fetches the
# latest. Where FUSE is missing (containers, WSL), set APPIMAGE_EXTRACT_AND_RUN=1.
# The binary links only glibc, fontconfig and freetype; the AppImage relies on the host for those
# and for the display libraries, so build on the oldest distribution it should run on (CI uses
# Ubuntu 22.04).
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
appimagetool=${APPIMAGETOOL:-appimagetool}
id=io.github.bleviet.timetracker

[[ ${1:-} == --no-build ]] || cargo build --release --locked -p tt-app
version=$(cargo pkgid -p tt-app | sed 's/.*[#@]//')
dist=$root/target/dist
mkdir -p "$dist"

cargo deb -p tt-app --no-build -o "$dist/"

appdir=$root/target/appimage/TimeTracker.AppDir
rm -rf "$appdir"
install -Dm755 target/release/tt-app "$appdir/usr/bin/tt-app"
install -Dm644 "packaging/linux/$id.desktop" "$appdir/usr/share/applications/$id.desktop"
install -Dm644 docs/tutorial/video/TimeTracker_VideoTutorial.mp4 "$appdir/usr/share/timetracker/TimeTracker_VideoTutorial.mp4"
for png in packaging/icons/linux/*.png; do
  size=$(basename "$png" .png)
  install -Dm644 "$png" "$appdir/usr/share/icons/hicolor/$size/apps/$id.png"
done
ln -s "usr/share/applications/$id.desktop" "$appdir/$id.desktop"
ln -s "usr/share/icons/hicolor/256x256/apps/$id.png" "$appdir/$id.png"
ln -s "$id.png" "$appdir/.DirIcon"
ln -s usr/bin/tt-app "$appdir/AppRun"

out=$dist/TimeTracker-$version-x86_64.AppImage
rm -f "$out"
ARCH=x86_64 "$appimagetool" ${APPIMAGE_RUNTIME:+--runtime-file "$APPIMAGE_RUNTIME"} "$appdir" "$out"
ls -l "$dist"
