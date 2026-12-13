use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Which folder a fixture's expected content comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// `expected/`: what the Python app produces.
    Python,
    /// `expected-rust/`: an intended change, listed in `DEVIATIONS.md`.
    Overlay,
}

impl Origin {
    pub fn dir(self) -> &'static str {
        match self {
            Origin::Python => "expected",
            Origin::Overlay => "expected-rust",
        }
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/", self.dir())
    }
}

/// One expected file, resolved through the overlay.
#[derive(Clone, Debug)]
pub struct Fixture {
    /// Path relative to `expected/`, with `/` separators, such as `i18n/en.json`.
    pub rel: String,
    pub origin: Origin,
    pub path: PathBuf,
}

impl Fixture {
    pub fn bytes(&self) -> Vec<u8> {
        fs::read(&self.path).unwrap_or_else(|e| panic!("read {}: {e}", self.path.display()))
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes())
            .unwrap_or_else(|e| panic!("parse {}: {e}", self.path.display()))
    }
}

/// The `tests/golden` folder: inputs, Python fixtures, and the Rust overlay.
#[derive(Clone, Debug)]
pub struct Golden {
    root: PathBuf,
}

impl Golden {
    pub fn repo() -> Golden {
        Golden::at(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden"))
    }

    pub fn at(root: impl Into<PathBuf>) -> Golden {
        Golden { root: root.into() }
    }

    pub fn input(&self, name: &str) -> PathBuf {
        self.root.join("inputs").join(name)
    }

    /// A file of the repository the fixtures belong to, such as a shipped configuration.
    pub fn repo_file(&self, rel: &str) -> PathBuf {
        self.root.join("../..").join(rel)
    }

    /// The overlay file when it exists, else the Python fixture, else `None`.
    pub fn fixture(&self, rel: &str) -> Option<Fixture> {
        [Origin::Overlay, Origin::Python]
            .into_iter()
            .find_map(|origin| {
                let path = self.root.join(origin.dir()).join(rel);
                path.is_file().then(|| Fixture {
                    rel: rel.to_owned(),
                    origin,
                    path,
                })
            })
    }

    /// The Python fixture at `rel`, even when an overlay replaces it.
    pub fn python_fixture(&self, rel: &str) -> Option<Fixture> {
        let path = self.root.join(Origin::Python.dir()).join(rel);
        path.is_file().then(|| Fixture {
            rel: rel.to_owned(),
            origin: Origin::Python,
            path,
        })
    }

    /// Every fixture under `dir` in either folder, resolved, sorted by path.
    pub fn fixtures(&self, dir: &str) -> Vec<Fixture> {
        let rels: BTreeSet<String> = [Origin::Python, Origin::Overlay]
            .into_iter()
            .flat_map(|origin| files_under(&self.root.join(origin.dir()), dir))
            .collect();
        rels.iter().filter_map(|rel| self.fixture(rel)).collect()
    }

    /// Top-level folders of `expected/` and `expected-rust/`, sorted.
    pub fn categories(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        for origin in [Origin::Python, Origin::Overlay] {
            for entry in fs::read_dir(self.root.join(origin.dir()))
                .into_iter()
                .flatten()
                .flatten()
            {
                if entry.path().is_dir() {
                    names.insert(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        names.into_iter().collect()
    }

    /// Overlay files missing from the `DEVIATIONS.md` decision table, and listed files that do not exist.
    pub fn overlay_problems(&self) -> Vec<String> {
        let overlay: BTreeSet<String> = files_under(&self.root.join(Origin::Overlay.dir()), "")
            .into_iter()
            .filter(|rel| !rel.ends_with(".gitkeep"))
            .map(|rel| format!("{}/{rel}", Origin::Overlay.dir()))
            .collect();
        let deviations = fs::read_to_string(self.root.join("DEVIATIONS.md")).unwrap_or_default();
        let listed = listed_overlay_files(&deviations);
        let unlisted = overlay
            .difference(&listed)
            .map(|path| format!("{path} is not listed in DEVIATIONS.md"));
        let stale = listed
            .difference(&overlay)
            .map(|path| format!("DEVIATIONS.md lists {path}, which does not exist"));
        unlisted.chain(stale).collect()
    }

    pub fn overlay_count(&self) -> usize {
        files_under(&self.root.join(Origin::Overlay.dir()), "")
            .iter()
            .filter(|rel| !rel.ends_with(".gitkeep"))
            .count()
    }
}

/// Paths in backticks in the last column of the table under `## Decisions`.
fn listed_overlay_files(deviations: &str) -> BTreeSet<String> {
    let table = deviations
        .split_once("## Decisions")
        .map_or("", |(_, rest)| rest);
    table
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix('|')?
                .strip_suffix('|')?
                .rsplit('|')
                .next()
        })
        .flat_map(|cell| cell.split('`').skip(1).step_by(2))
        .filter(|token| token.starts_with("expected-rust/"))
        .map(str::to_owned)
        .collect()
}

/// Files under `base/dir`, as `/`-separated paths relative to `base`.
fn files_under(base: &Path, dir: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![base.join(dir)];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if let Ok(rel) = path.strip_prefix(base) {
                let parts: Vec<_> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect();
                found.push(parts.join("/"));
            }
        }
    }
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A throwaway `tests/golden`-shaped folder, removed on drop.
    pub(crate) struct Tree(pub PathBuf);

    impl Tree {
        pub(crate) fn new(name: &str) -> Tree {
            let root =
                std::env::temp_dir().join(format!("tt-golden-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Tree(root)
        }

        pub(crate) fn write(&self, rel: &str, content: &str) -> &Tree {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
            self
        }

        pub(crate) fn golden(&self) -> Golden {
            Golden::at(&self.0)
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn overlay_file_wins_over_python_fixture() {
        let tree = Tree::new("overlay-wins");
        tree.write("expected/timer/a.json", "1")
            .write("expected-rust/timer/a.json", "2");
        let fixture = tree.golden().fixture("timer/a.json").unwrap();
        assert_eq!(fixture.origin, Origin::Overlay);
        assert_eq!(fixture.json(), Value::from(2));
    }

    #[test]
    fn python_fixture_is_used_without_overlay() {
        let tree = Tree::new("python-only");
        tree.write("expected/timer/a.json", "1");
        let golden = tree.golden();
        assert_eq!(
            golden.fixture("timer/a.json").unwrap().origin,
            Origin::Python
        );
        assert!(golden.fixture("timer/b.json").is_none());
    }

    #[test]
    fn fixtures_lists_both_folders_once() {
        let tree = Tree::new("listing");
        tree.write("expected/reports/matrix/a.csv", "")
            .write("expected/reports/b.csv", "")
            .write("expected-rust/reports/b.csv", "")
            .write("expected-rust/reports/new.csv", "")
            .write("expected/timer/t.json", "");
        let found: Vec<_> = tree
            .golden()
            .fixtures("reports")
            .into_iter()
            .map(|f| (f.rel, f.origin))
            .collect();
        assert_eq!(
            found,
            [
                ("reports/b.csv".to_owned(), Origin::Overlay),
                ("reports/matrix/a.csv".to_owned(), Origin::Python),
                ("reports/new.csv".to_owned(), Origin::Overlay),
            ]
        );
        assert_eq!(tree.golden().categories(), ["reports", "timer"]);
    }

    #[test]
    fn overlay_files_must_be_listed_in_deviations() {
        let tree = Tree::new("deviations");
        tree.write("expected-rust/.gitkeep", "")
            .write("expected-rust/timer/listed.json", "")
            .write("expected-rust/timer/unlisted.json", "")
            .write(
                "DEVIATIONS.md",
                "Rule: `expected-rust/timer/unlisted.json` in prose does not count.\n\n\
                 ## Decisions\n\n\
                 | # | Quirk | Overlay files |\n|---|---|---|\n\
                 | 15 | DST | `expected-rust/timer/listed.json`, `expected-rust/timer/gone.json` |\n",
            );
        assert_eq!(
            tree.golden().overlay_problems(),
            [
                "expected-rust/timer/unlisted.json is not listed in DEVIATIONS.md",
                "DEVIATIONS.md lists expected-rust/timer/gone.json, which does not exist",
            ]
        );
        assert_eq!(tree.golden().overlay_count(), 2);
    }
}
