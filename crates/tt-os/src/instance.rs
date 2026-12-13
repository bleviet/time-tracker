//! Single instance: an exclusive lock on a file in the data dir (`LockFileEx` on Windows, `flock`
//! elsewhere, via `std::fs::File::try_lock`). The OS drops the lock when the process dies.

use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

#[derive(Debug)]
pub enum InstanceError {
    /// Another process (or another guard in this one) holds the lock.
    AlreadyRunning,
    Io(io::Error),
}

impl fmt::Display for InstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstanceError::AlreadyRunning => f.write_str("another instance is already running"),
            InstanceError::Io(e) => write!(f, "single-instance lock failed: {e}"),
        }
    }
}

impl std::error::Error for InstanceError {}

/// Held for as long as this process is the running instance. Dropping it releases the lock.
#[derive(Debug)]
pub struct InstanceGuard {
    _file: File,
}

impl InstanceGuard {
    /// Takes the lock at `path` (usually [`crate::DataPaths::instance_lock`]), creating the file
    /// and its directory if needed.
    pub fn acquire(path: &Path) -> Result<Self, InstanceError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(InstanceError::Io)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .map_err(InstanceError::Io)?;
        match file.try_lock() {
            Ok(()) => Ok(InstanceGuard { _file: file }),
            Err(TryLockError::WouldBlock) => Err(InstanceError::AlreadyRunning),
            Err(TryLockError::Error(e)) => Err(InstanceError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_guard_fails_until_the_first_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("timetracker.lock");
        let first = InstanceGuard::acquire(&path).unwrap();
        assert!(matches!(
            InstanceGuard::acquire(&path),
            Err(InstanceError::AlreadyRunning)
        ));
        drop(first);
        let again = InstanceGuard::acquire(&path);
        assert!(again.is_ok(), "{again:?}");
    }

    #[test]
    fn locks_on_different_files_are_independent() {
        let dir = tempfile::tempdir().unwrap();
        let _a = InstanceGuard::acquire(&dir.path().join("a.lock")).unwrap();
        assert!(InstanceGuard::acquire(&dir.path().join("b.lock")).is_ok());
    }

    #[test]
    fn second_process_is_refused() {
        // Re-runs this test binary as a child that tries the lock and reports through its exit code.
        if let Some(path) = std::env::var_os("TT_OS_INSTANCE_CHILD") {
            let code = match InstanceGuard::acquire(Path::new(&path)) {
                Ok(_) => 0,
                Err(InstanceError::AlreadyRunning) => 3,
                Err(InstanceError::Io(_)) => 4,
            };
            std::process::exit(code);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("timetracker.lock");
        let child = |p: &Path| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "instance::tests::second_process_is_refused",
                    "--nocapture",
                ])
                .env("TT_OS_INSTANCE_CHILD", p)
                .status()
                .unwrap()
                .code()
        };
        let guard = InstanceGuard::acquire(&path).unwrap();
        assert_eq!(child(&path), Some(3));
        drop(guard);
        assert_eq!(child(&path), Some(0));
    }
}
