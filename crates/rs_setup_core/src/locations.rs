use std::path::PathBuf;

use crate::{Definition, Error, Result};

/// Where the engine reads and writes. Tests point these at a temporary
/// directory so that they never touch the real system.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Locations {
    /// The directory apps are installed into.
    pub apps: PathBuf,
    /// Where receipts and journals are kept.
    pub state: PathBuf,
}

impl Locations {
    pub fn new(apps: impl Into<PathBuf>, state: impl Into<PathBuf>) -> Self {
        Self {
            apps: apps.into(),
            state: state.into(),
        }
    }

    pub fn current_user() -> Result<Self> {
        let dirs = directories::BaseDirs::new().ok_or(Error::NoHomeDirectory)?;
        let local = dirs.data_local_dir();
        let apps = if cfg!(target_os = "macos") {
            PathBuf::from("/Applications")
        } else {
            local.to_path_buf()
        };
        Ok(Self::new(apps, local.join("rs_setup")))
    }

    /// On macOS the payload holds the `.app` itself, so it goes straight into
    /// the applications directory. Elsewhere the app gets its own directory.
    pub(crate) fn default_install_dir(&self, definition: &Definition) -> PathBuf {
        if cfg!(target_os = "macos") {
            return self.apps.clone();
        }
        let mut dir = self.apps.clone();
        dir.extend(&definition.publisher);
        dir.join(&definition.name)
    }

    pub(crate) fn receipt(&self, app_id: &str) -> PathBuf {
        self.state.join(app_id).join("receipt.json")
    }
}
