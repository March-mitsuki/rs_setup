//! What only one platform has, laid out like `std::os`.
//!
//! The rest of the API holds only what means the same everywhere.

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod windows;

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) mod other;

#[cfg(target_os = "macos")]
pub(crate) use macos as current;
#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) use other as current;
#[cfg(windows)]
pub(crate) use windows as current;

use std::io;
use std::path::Path;
use std::process::Command;

use crate::{Definition, Manifest, Options, Receipt};

/// Starts the definition's executable.
pub(crate) fn launch_executable(definition: &Definition, install_dir: &Path) -> io::Result<()> {
    let executable = definition.executable.as_ref();
    let executable = executable.ok_or(io::ErrorKind::Unsupported)?;
    let executable = executable.under(install_dir);
    // The same as in the shortcuts.
    let dir = executable.parent().unwrap_or(install_dir);
    Command::new(&executable).current_dir(dir).spawn().map(drop)
}

/// What the platform code needs to know about a run.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct Installation<'a> {
    pub definition: &'a Definition,
    pub manifest: &'a Manifest,
    pub options: &'a Options,
    /// Of the files, in bytes.
    pub size: u64,
    pub previous: Option<&'a Receipt>,
    pub install_dir: &'a Path,
    /// Set if the payload has one.
    pub uninstaller: Option<&'a Path>,
}
