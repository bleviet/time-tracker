//! OS integration for the time tracker: lock monitor, data paths, single instance, autostart.

mod autostart;
mod instance;
pub mod lock;
mod paths;

pub use autostart::Autostart;
pub use instance::{InstanceError, InstanceGuard};
pub use paths::{DataPaths, MissingEnv, Os, PREFERENCES_FILE, PythonFiles};
