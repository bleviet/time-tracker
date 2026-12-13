//! Start at login: the HKCU `Run` key on Windows, an XDG autostart `.desktop` file on Linux, a
//! LaunchAgent plist on macOS. The Python app has no autostart, so nothing here needs to match it.

use crate::paths::{MissingEnv, Os, require};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "TimeTracker";
const LAUNCH_AGENT_LABEL: &str = "io.github.bleviet.timetracker";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Autostart {
    place: Place,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    File {
        path: PathBuf,
        contents: String,
    },
    RunKey {
        subkey: String,
        value: String,
        command: String,
    },
}

impl Autostart {
    /// The autostart entry for `os` that launches `exe`, resolved from environment lookups.
    pub fn resolve(
        os: Os,
        env: impl Fn(&str) -> Option<OsString>,
        exe: &Path,
    ) -> Result<Self, MissingEnv> {
        let place = match os {
            Os::Windows => Place::RunKey {
                subkey: RUN_KEY.into(),
                value: RUN_VALUE.into(),
                command: format!("\"{}\"", exe.display()),
            },
            Os::Linux => {
                // XDG base dir spec: a relative XDG_CONFIG_HOME is invalid and ignored.
                let config_home = match env("XDG_CONFIG_HOME").map(PathBuf::from) {
                    Some(p) if p.is_absolute() => p,
                    _ => require(&env, "HOME")?.join(".config"),
                };
                // Inside an AppImage, `exe` is a temporary mount path that is gone after
                // logout; the runtime sets APPIMAGE to the file the user actually keeps.
                // `has_root`, not `is_absolute`: a Linux path has no drive letter, and the
                // tests resolve Linux entries on Windows too.
                let appimage = env("APPIMAGE").map(PathBuf::from);
                let target = match &appimage {
                    Some(p) if p.has_root() => p.as_path(),
                    _ => exe,
                };
                Place::File {
                    path: config_home.join("autostart").join("timetracker.desktop"),
                    contents: desktop_entry(target),
                }
            }
            Os::MacOs => Place::File {
                path: require(&env, "HOME")?
                    .join("Library")
                    .join("LaunchAgents")
                    .join(format!("{LAUNCH_AGENT_LABEL}.plist")),
                contents: launch_agent(exe),
            },
        };
        Ok(Autostart { place })
    }

    /// The entry for this OS and environment that launches `exe`.
    pub fn current(exe: &Path) -> Result<Self, MissingEnv> {
        Self::resolve(Os::CURRENT, |k| std::env::var_os(k), exe)
    }

    /// Where the entry lives, for display: a file path or `HKCU\...\Run\TimeTracker`.
    pub fn location(&self) -> String {
        match &self.place {
            Place::File { path, .. } => path.display().to_string(),
            Place::RunKey { subkey, value, .. } => format!(r"HKCU\{subkey}\{value}"),
        }
    }

    /// Writes the entry, replacing an existing one.
    pub fn enable(&self) -> io::Result<()> {
        match &self.place {
            Place::File { path, contents } => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(path, contents)
            }
            Place::RunKey {
                subkey,
                value,
                command,
            } => registry::set(subkey, value, command),
        }
    }

    /// Removes the entry. Succeeds when there is none.
    pub fn disable(&self) -> io::Result<()> {
        match &self.place {
            Place::File { path, .. } => match std::fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                r => r,
            },
            Place::RunKey { subkey, value, .. } => registry::delete(subkey, value),
        }
    }

    pub fn is_enabled(&self) -> io::Result<bool> {
        match &self.place {
            Place::File { path, .. } => path.try_exists(),
            Place::RunKey { subkey, value, .. } => Ok(registry::get(subkey, value)?.is_some()),
        }
    }
}

fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=TimeTracker\nComment=Start TimeTracker at login\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        desktop_exec_arg(&exe.to_string_lossy())
    )
}

/// Desktop Entry spec, "The Exec key": quote the argument and backslash-escape `"`, `` ` ``, `$`
/// and `\`; the string-value escape then doubles every backslash, and `%` becomes `%%`.
fn desktop_exec_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' => out.push_str(&format!("\\\\{c}")),
            '\\' => out.push_str(r"\\\\"),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn launch_agent(exe: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LAUNCH_AGENT_LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
</dict>
</plist>
"#,
        xml_escape(&exe.to_string_lossy())
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(windows)]
mod registry {
    use std::ffi::c_void;
    use std::io;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn check(status: u32) -> io::Result<()> {
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(status as i32))
        }
    }

    pub fn set(subkey: &str, value: &str, data: &str) -> io::Result<()> {
        let data = wide(data);
        let bytes = u32::try_from(data.len() * 2).map_err(io::Error::other)?;
        check(unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(subkey).as_ptr(),
                wide(value).as_ptr(),
                REG_SZ,
                data.as_ptr().cast::<c_void>(),
                bytes,
            )
        })
    }

    pub fn get(subkey: &str, value: &str) -> io::Result<Option<String>> {
        let (subkey, value) = (wide(subkey), wide(value));
        let read = |buf: *mut c_void, size: &mut u32| unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf,
                size,
            )
        };
        let mut size = 0u32;
        match read(std::ptr::null_mut(), &mut size) {
            ERROR_FILE_NOT_FOUND => return Ok(None),
            status => check(status)?,
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        check(read(buf.as_mut_ptr().cast(), &mut size))?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Ok(Some(String::from_utf16_lossy(&buf[..len])))
    }

    pub fn delete(subkey: &str, value: &str) -> io::Result<()> {
        match unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                wide(subkey).as_ptr(),
                wide(value).as_ptr(),
            )
        } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            status => check(status),
        }
    }
}

#[cfg(not(windows))]
mod registry {
    use std::io;

    fn unsupported() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "the Run key exists only on Windows",
        )
    }

    pub fn set(_: &str, _: &str, _: &str) -> io::Result<()> {
        Err(unsupported())
    }

    pub fn get(_: &str, _: &str) -> io::Result<Option<String>> {
        Err(unsupported())
    }

    pub fn delete(_: &str, _: &str) -> io::Result<()> {
        Err(unsupported())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<OsString> {
        move |k| {
            pairs
                .iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| OsString::from(v))
        }
    }

    fn home_env(home: &Path) -> impl Fn(&str) -> Option<OsString> {
        env(vec![("HOME", home.display().to_string())])
    }

    #[test]
    fn linux_desktop_entry_round_trip_in_a_fake_home() {
        let home = tempfile::tempdir().unwrap();
        let a = Autostart::resolve(
            Os::Linux,
            home_env(home.path()),
            Path::new("/opt/Time Tracker/tt-app"),
        )
        .unwrap();
        let file = home.path().join(".config/autostart/timetracker.desktop");
        assert_eq!(PathBuf::from(a.location()), file);
        assert!(!a.is_enabled().unwrap());

        a.enable().unwrap();
        assert!(a.is_enabled().unwrap());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("[Desktop Entry]\n"), "{text}");
        assert!(text.contains("\nType=Application\n"), "{text}");
        assert!(
            text.contains("\nExec=\"/opt/Time Tracker/tt-app\"\n"),
            "{text}"
        );
        assert!(
            text.contains("\nX-GNOME-Autostart-enabled=true\n"),
            "{text}"
        );

        a.disable().unwrap();
        assert!(!file.exists());
        assert!(!a.is_enabled().unwrap());
        a.disable().unwrap();
    }

    #[test]
    fn linux_appimage_launches_the_appimage_file_not_the_mount() {
        let mount = Path::new("/tmp/.mount_TimeTrXyz/usr/bin/tt-app");
        let a = Autostart::resolve(
            Os::Linux,
            env(vec![
                ("HOME", "/h".into()),
                ("APPIMAGE", "/home/u/Apps/Time Tracker.AppImage".into()),
            ]),
            mount,
        )
        .unwrap();
        let Place::File { contents, .. } = &a.place else {
            panic!("expected a file entry")
        };
        assert!(
            contents.contains("\nExec=\"/home/u/Apps/Time Tracker.AppImage\"\n"),
            "{contents}"
        );
        assert!(!contents.contains(".mount_"), "{contents}");
        let plain = Autostart::resolve(Os::Linux, env(vec![("HOME", "/h".into())]), mount).unwrap();
        let Place::File { contents, .. } = &plain.place else {
            panic!("expected a file entry")
        };
        assert!(contents.contains(".mount_TimeTrXyz"), "{contents}");
    }

    #[cfg(unix)]
    #[test]
    fn linux_honours_absolute_xdg_config_home_only() {
        let exe = Path::new("/usr/bin/tt-app");
        let abs = env(vec![
            ("HOME", "/h".into()),
            ("XDG_CONFIG_HOME", "/xdg".into()),
        ]);
        assert_eq!(
            Autostart::resolve(Os::Linux, abs, exe).unwrap().location(),
            "/xdg/autostart/timetracker.desktop"
        );
        let rel = env(vec![
            ("HOME", "/h".into()),
            ("XDG_CONFIG_HOME", "rel".into()),
        ]);
        assert_eq!(
            Autostart::resolve(Os::Linux, rel, exe).unwrap().location(),
            "/h/.config/autostart/timetracker.desktop"
        );
    }

    #[test]
    fn desktop_exec_escapes_reserved_characters() {
        // Spec: a literal backslash in a quoted argument takes four backslashes in the file.
        assert_eq!(
            desktop_exec_arg(r#"/a b/$x`y"z\w%"#),
            r#""/a b/\\$x\\`y\\"z\\\\w%%""#
        );
    }

    #[test]
    fn macos_launch_agent_in_a_fake_home() {
        let home = tempfile::tempdir().unwrap();
        let exe = Path::new("/Applications/Time & Tracker.app/Contents/MacOS/tt-app");
        let a = Autostart::resolve(Os::MacOs, home_env(home.path()), exe).unwrap();
        a.enable().unwrap();
        let file = home
            .path()
            .join("Library/LaunchAgents/io.github.bleviet.timetracker.plist");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("<key>Label</key>\n\t<string>io.github.bleviet.timetracker</string>"),
            "{text}"
        );
        assert!(
            text.contains(
                "<string>/Applications/Time &amp; Tracker.app/Contents/MacOS/tt-app</string>"
            ),
            "{text}"
        );
        assert!(text.contains("<key>RunAtLoad</key>\n\t<true/>"), "{text}");
        assert!(a.is_enabled().unwrap());
        a.disable().unwrap();
        assert!(!a.is_enabled().unwrap());
    }

    #[test]
    fn windows_entry_is_the_quoted_exe_in_the_hkcu_run_key() {
        let a = Autostart::resolve(
            Os::Windows,
            env(vec![]),
            Path::new(r"C:\Program Files\TT\tt-app.exe"),
        )
        .unwrap();
        assert_eq!(
            a.location(),
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run\TimeTracker"
        );
        match a.place {
            Place::RunKey { command, .. } => {
                assert_eq!(command, r#""C:\Program Files\TT\tt-app.exe""#)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn file_entries_need_home() {
        assert_eq!(
            Autostart::resolve(Os::MacOs, env(vec![]), Path::new("/x")),
            Err(MissingEnv("HOME"))
        );
    }

    #[cfg(windows)]
    fn run_key_entry(subkey: &str, value: &str, exe: &str) -> Autostart {
        Autostart {
            place: Place::RunKey {
                subkey: subkey.into(),
                value: value.into(),
                command: format!("\"{exe}\""),
            },
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_registry_round_trip_in_a_scratch_key() {
        let subkey = format!(r"Software\TimeTracker-tt-os-test-{}", std::process::id());
        let a = run_key_entry(&subkey, "TimeTracker", r"C:\Program Files\TT\tt-app.exe");
        assert!(!a.is_enabled().unwrap());
        a.enable().unwrap();
        assert!(a.is_enabled().unwrap());
        assert_eq!(
            registry::get(&subkey, "TimeTracker").unwrap().as_deref(),
            Some(r#""C:\Program Files\TT\tt-app.exe""#)
        );
        a.disable().unwrap();
        assert!(!a.is_enabled().unwrap());
        a.disable().unwrap();
        let key: Vec<u16> = subkey.encode_utf16().chain([0]).collect();
        unsafe {
            windows_sys::Win32::System::Registry::RegDeleteKeyW(
                windows_sys::Win32::System::Registry::HKEY_CURRENT_USER,
                key.as_ptr(),
            )
        };
    }

    /// Writes a test value (not `TimeTracker`) into the real Run key, checks it with `reg.exe`,
    /// and removes it. Run on purpose: `cargo test -p tt-os -- --ignored real_run_key`.
    #[cfg(windows)]
    #[test]
    #[ignore = "writes the real HKCU Run key"]
    fn real_run_key_create_then_delete() {
        let query = || {
            std::process::Command::new("reg.exe")
                .args([
                    "query",
                    &format!(r"HKCU\{RUN_KEY}"),
                    "/v",
                    "TimeTracker-tt-os-test",
                ])
                .output()
                .unwrap()
        };
        let a = run_key_entry(
            RUN_KEY,
            "TimeTracker-tt-os-test",
            r"C:\tt-os-test\tt-app.exe",
        );
        a.enable().unwrap();
        let out = query();
        let text = String::from_utf8_lossy(&out.stdout);
        println!("reg query after enable: {}", text.trim());
        assert!(
            out.status.success() && text.contains(r#""C:\tt-os-test\tt-app.exe""#),
            "{text}"
        );
        a.disable().unwrap();
        let after = query();
        println!("reg query after disable: exit={:?}", after.status.code());
        assert!(!after.status.success());
    }
}
