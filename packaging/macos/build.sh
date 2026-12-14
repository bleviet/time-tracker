#!/usr/bin/env bash
# Builds the macOS release artifact into target/dist (macOS only: lipo, iconutil, codesign, hdiutil):
#   TimeTracker-<version>-macos-universal.dmg   "Time Tracker.app" (Apple silicon and Intel) and
#                                               an Applications link to drag it onto
#
#   packaging/macos/build.sh [--no-build]
#
# The app is a menu bar app (LSUIElement): no Dock icon. It is signed ad hoc only, so Gatekeeper
# asks before the first start (right-click > Open, or System Settings > Privacy & Security >
# Open Anyway). With SIGN_IDENTITY set to a "Developer ID Application: ..." identity from the
# keychain, the bundle is signed with it and the hardened runtime instead; notarizing is a separate
# step (see .github/workflows/release.yml).
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
targets=(aarch64-apple-darwin x86_64-apple-darwin)
export MACOSX_DEPLOYMENT_TARGET=12.0

if [[ ${1:-} != --no-build ]]; then
  for t in "${targets[@]}"; do cargo build --release --locked -p tt-app --target "$t"; done
fi
version=$(cargo pkgid -p tt-app | sed 's/.*[#@]//')
dist=$root/target/dist
stage=$root/target/macos
app="$stage/Time Tracker.app"
rm -rf "$stage"
mkdir -p "$dist" "$app/Contents/MacOS" "$app/Contents/Resources"

lipo -create -output "$app/Contents/MacOS/tt-app" \
  target/aarch64-apple-darwin/release/tt-app target/x86_64-apple-darwin/release/tt-app
iconutil -c icns -o "$app/Contents/Resources/TimeTracker.icns" packaging/icons/macos.iconset
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
cp docs/tutorial/video/TimeTracker_VideoTutorial.mp4 "$app/Contents/Resources/"

if [[ -n ${SIGN_IDENTITY:-} ]]; then
  codesign --force --timestamp --options runtime --sign "$SIGN_IDENTITY" "$app"
else
  codesign --force --sign - "$app"
fi
codesign --verify --strict --verbose=2 "$app"

ln -s /Applications "$stage/Applications"
out=$dist/TimeTracker-$version-macos-universal.dmg
rm -f "$out"
hdiutil create -volname "Time Tracker" -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$out"
ls -l "$dist"
