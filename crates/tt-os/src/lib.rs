//! OS integration for the time tracker: lock monitor, data paths, single instance, autostart.

mod instance;
mod paths;

pub use instance::{InstanceError, InstanceGuard};
pub use paths::{DataPaths, MissingEnv, Os};
