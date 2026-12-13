# Deployment Guide

How to build and ship the Time Tracker (the Rust app in `crates/tt-app`). The release workflow `.github/workflows/release.yml` does all of this on a `v<version>` tag and attaches the files to a GitHub release; build locally the same way with the scripts below.

## Prerequisites

- Rust from `rust-toolchain.toml` (rustup installs it on the first `cargo` call).
- Windows: `cargo install cargo-wix --locked`, the WiX 3 binaries zip unpacked anywhere (no install), and the Windows SDK for `rc.exe`.
- Linux: `cargo install cargo-deb --locked`, [appimagetool](https://github.com/AppImage/appimagetool) on `PATH` or in `APPIMAGETOOL`, and the development packages for X11 or Wayland, xkbcommon, fontconfig and D-Bus.
- macOS: the Xcode command line tools and both Rust targets, `aarch64-apple-darwin` and `x86_64-apple-darwin`.

## Building

All scripts write to `target/dist`.

| OS | Command | Files |
|---|---|---|
| Windows | `packaging\windows\build.ps1 -WixBin <dir>` | `TimeTracker-<version>-windows-x86_64.msi` (per user, no admin rights), `TimeTracker-<version>-windows-x86_64.zip` (portable) |
| Linux | `packaging/linux/build.sh` | `timetracker_<version>-1_amd64.deb`, `TimeTracker-<version>-x86_64.AppImage` |
| macOS | `packaging/macos/build.sh` | `TimeTracker-<version>-macos-universal.dmg` |

The version comes from `crates/tt-app/Cargo.toml`. Nothing is signed: the workflow's signing steps run only when the repository variable `SIGN_RELEASES` is `true` and the secrets listed at the top of the workflow exist.

`crates/tt-app/README.md` has the details of each package and the scripts that test them (`packaging\windows\test-install.ps1`, `crates\tt-app\scripts\measure-startup.ps1`, `crates\tt-app\scripts\first-run.ps1`).

## What users get

- The MSI installs to `%LOCALAPPDATA%\Programs\TimeTracker` with a Start menu entry; Settings > Apps removes it. The zip runs from any folder.
- The app keeps its data in `%APPDATA%\TimeTracker\rust` (Windows) or `~/.local/share/timetracker/rust` (Linux, macOS). Uninstalling leaves the data.
- A user of the Python app gets a copy of their data on the first start; the Python files stay as they were. The README's [Your data](../README.md#your-data) section explains it to users.

## The Python app (legacy)

The Python app's PyInstaller build (`uv run python build.py`, output in `dist/TimeTracker`) stays until plan PR 15 removes `app/`. It is no longer released.
