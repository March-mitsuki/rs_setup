//! Where the manager keeps what it manages, apart from itself.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use rs_setup::Locations;

/// A directory outside the manager's own, which every update replaces.
#[derive(Clone, Debug)]
pub struct Home(PathBuf);

impl Home {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self(dir.into())
    }

    pub fn current_user() -> Option<Self> {
        let dirs = directories::BaseDirs::new()?;
        #[cfg(not(target_os = "macos"))]
        let data = dirs.data_local_dir().to_owned();
        // Not "Application Support": compiling extensions fails with a space in the
        // path to Python. uv uses this directory too.
        #[cfg(target_os = "macos")]
        let data = dirs.home_dir().join(".local/share");
        Some(Self(data.join("rs_setup_python_manager")))
    }

    pub fn dir(&self) -> &Path {
        &self.0
    }

    /// Each Python is in a directory of its own in here, such as `3.14`.
    pub fn pythons(&self) -> PathBuf {
        self.0.join("pythons")
    }

    /// The receipts of the Pythons. Without the system's places, so that they do not
    /// show up in "Installed apps".
    pub fn locations(&self) -> Locations {
        Locations::new(self.pythons(), self.0.join("state"))
    }

    pub fn downloads(&self) -> PathBuf {
        self.0.join("downloads")
    }

    /// Names the version the manager is being updated to.
    pub fn updating(&self) -> PathBuf {
        self.0.join("updating")
    }

    /// What the installer did when the manager updated itself.
    pub fn update_log(&self) -> PathBuf {
        self.0.join("update.log")
    }

    /// What the manager did since it was started.
    pub fn log(&self) -> PathBuf {
        self.0.join("log")
    }

    pub fn start_log(&self) {
        let _ = fs::write(self.log(), "");
    }

    /// Adds a line to the log. Not being able to write to it stops nothing.
    pub fn note(&self, text: &str) {
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.log());
        let _ = log.and_then(|mut log| log.write_all(format!("{text}\n").as_bytes()));
    }

    /// Removes everything but the Pythons, and the directory too if none is left.
    /// Whatever else somebody put in there stays.
    pub fn clean(&self) {
        let _ = fs::remove_dir_all(self.downloads());
        for file in [self.updating(), self.update_log(), self.log()] {
            let _ = fs::remove_file(file);
        }
        let locations = self.locations();
        // These only work on empty directories.
        for dir in [&locations.apps, &locations.state, &self.0] {
            let _ = fs::remove_dir(dir);
        }
    }
}
