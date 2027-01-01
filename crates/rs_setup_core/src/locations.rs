use std::path::PathBuf;

use crate::{Error, Result};

/// Where the engine reads and writes. Tests point these at a temporary
/// directory so that they never touch the real system.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Locations {
    /// The directory apps are installed into.
    pub apps: PathBuf,
    /// Where receipts, journals and uninstallers are kept, in a directory per
    /// app. Must not be inside the install directory.
    ///
    /// Do not change this once an app has been released: a new installer would
    /// not find the old receipt, and would treat the app as not installed.
    pub state: PathBuf,
    /// Where downloads are kept until they are installed, in a directory per app.
    /// It can be deleted at any time.
    pub cache: PathBuf,
    /// Without it there are no shortcuts, URL schemes and no entry in
    /// "Installed apps".
    #[cfg(windows)]
    pub places: Option<crate::os::windows::Places>,
    /// Whether the system should be told about apps that were installed.
    pub(crate) notify: bool,
}

impl Locations {
    /// Keeps everything inside these two directories.
    pub fn new(apps: impl Into<PathBuf>, state: impl Into<PathBuf>) -> Self {
        let state = state.into();
        Self {
            apps: apps.into(),
            cache: state.clone(),
            state,
            #[cfg(windows)]
            places: None,
            notify: false,
        }
    }

    pub fn current_user() -> Result<Self> {
        let dirs = directories::BaseDirs::new().ok_or(Error::NoHomeDirectory)?;
        let local = dirs.data_local_dir();
        #[cfg(target_os = "macos")]
        let apps = crate::os::macos::applications(dirs.home_dir());
        #[cfg(not(target_os = "macos"))]
        let apps = local;
        let mut locations = Self::new(apps, local.join("rs_setup"));
        #[cfg(windows)]
        {
            locations.places = Some(crate::os::windows::Places::current_user()?);
        }
        #[cfg(target_os = "macos")]
        {
            locations.cache = dirs.cache_dir().join("rs_setup");
        }
        locations.notify = true;
        Ok(locations)
    }
}
