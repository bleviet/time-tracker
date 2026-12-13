//! Runs in its own test binary: spawning a child while other tests hold locks in the
//! same process lets the child inherit a locked descriptor between fork and exec,
//! which made `second_guard_fails_until_the_first_is_dropped` flaky.

use std::path::Path;
use tt_os::{InstanceError, InstanceGuard};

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
            .args(["--exact", "second_process_is_refused", "--nocapture"])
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
