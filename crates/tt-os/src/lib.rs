//! OS integration for the time tracker: lock monitor, data paths, single instance, autostart.

mod paths;

pub use paths::{DataPaths, MissingEnv, Os};
