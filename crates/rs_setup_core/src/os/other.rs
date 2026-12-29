//! Enough to compile and run the tests where nothing is supported yet.

use std::path::Path;
use std::time::Duration;
use std::{io, process};

use super::Installation;
use crate::system::SystemItem;
use crate::{Definition, Locations, Result};

pub(crate) fn check(_: &Definition, _: &Path) -> Result<()> {
    Ok(())
}

pub(crate) fn system_items(_: &Installation<'_>, _: &Locations) -> Result<Vec<SystemItem>> {
    Ok(Vec::new())
}

pub(crate) fn notify(_: &Path) {}

pub(crate) fn running_in(_: &Path) -> Vec<String> {
    Vec::new()
}

pub(crate) fn users_of(_: &Path) -> Vec<String> {
    Vec::new()
}

pub(crate) fn wait_for_exit(_: u32, _: Duration) -> io::Result<bool> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(crate) fn launch(definition: &Definition, install_dir: &Path) -> io::Result<()> {
    let executable = definition.executable.as_ref();
    let executable = executable.ok_or(io::ErrorKind::Unsupported)?;
    let mut command = process::Command::new(executable.under(install_dir));
    command.current_dir(install_dir).spawn().map(drop)
}
