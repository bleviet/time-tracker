//! The video tutorial: where the packages put it, and playing it in the system's player.

use std::path::{Path, PathBuf};

/// The file name the packages ship, as in `docs/tutorial/video/`.
pub const FILE: &str = "TimeTracker_VideoTutorial.mp4";

/// Where the video may lie, relative to the folder of the running program, in the order
/// tried: next to the program (the Windows MSI and zip), in `share/timetracker` (the deb and
/// AppImage put the program in `usr/bin`), and in the bundle's `Resources` (macOS).
pub fn candidates(exe_dir: &Path) -> Vec<PathBuf> {
    vec![
        exe_dir.join(FILE),
        exe_dir.join("../share/timetracker").join(FILE),
        exe_dir.join("../Resources").join(FILE),
    ]
}

/// The first of `candidates` that exists, or else the first, to name in the error message.
pub fn find(exe_dir: &Path, exists: impl Fn(&Path) -> bool) -> Result<PathBuf, PathBuf> {
    let all = candidates(exe_dir);
    all.iter()
        .find(|p| exists(p))
        .cloned()
        .ok_or_else(|| all[0].clone())
}

/// The installed video, or in a development build the one in the repository. `Err` holds the
/// path where it was expected.
pub fn video() -> Result<PathBuf, PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let found = find(&exe_dir, Path::exists);
    if found.is_err() && cfg!(debug_assertions) {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/tutorial/video")
            .join(FILE);
        if repo.exists() {
            return Ok(repo);
        }
    }
    found
}

/// Opens `video` in the program the system plays such files with.
pub fn open(video: &Path) -> std::io::Result<()> {
    let mut command = if cfg!(windows) {
        // `start` hands the file to its associated program; its first quoted argument is the
        // window title, hence the empty one.
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.arg(video).spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{FILE, find};

    #[test]
    fn the_video_next_to_the_program_comes_first() {
        let dir = Path::new("/opt/tt");
        let next_to = dir.join(FILE);
        let found = find(dir, |p| {
            p == next_to || p.ends_with(Path::new("share/timetracker").join(FILE))
        });
        assert_eq!(found, Ok(next_to));
    }

    #[test]
    fn the_linux_and_macos_package_places_are_found() {
        let dir = Path::new("/usr/bin");
        let share = dir.join("../share/timetracker").join(FILE);
        assert_eq!(find(dir, |p| p == share), Ok(share.clone()));
        let mac = Path::new("/Applications/TimeTracker.app/Contents/MacOS");
        let resources = mac.join("../Resources").join(FILE);
        assert_eq!(find(mac, |p| p == resources), Ok(resources.clone()));
    }

    #[test]
    fn a_missing_video_names_the_path_next_to_the_program() {
        let dir = PathBuf::from("/opt/tt");
        assert_eq!(find(&dir, |_| false), Err(dir.join(FILE)));
    }
}
