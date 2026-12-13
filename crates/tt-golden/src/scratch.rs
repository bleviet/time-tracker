use std::fs;
use std::path::{Path, PathBuf};

/// A throwaway folder for a check's files, removed on drop.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("tt-golden-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
        Scratch(dir)
    }

    pub(crate) fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    /// Writes `content` to `rel`, creating folders.
    pub(crate) fn write(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().expect("a file in the folder")).unwrap();
        fs::write(&path, content).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        path
    }

    /// A copy of `source`, so the check never changes a fixture input.
    pub(crate) fn copy(&self, source: &Path) -> PathBuf {
        let copy = self.path(&source.file_name().expect("a file").to_string_lossy());
        fs::copy(source, &copy).unwrap_or_else(|e| panic!("copy {}: {e}", source.display()));
        copy
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
