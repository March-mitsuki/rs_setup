//! Enough to compile and run the tests where nothing is supported yet.

use std::io;
use std::path::Path;
use std::time::Duration;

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

pub(crate) use super::launch_executable as launch;
