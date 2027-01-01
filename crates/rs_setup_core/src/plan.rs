use std::fmt;
use std::path::PathBuf;

use semver::Version;

use crate::{Components, Observer, Options, Receipt, Result, Setup, engine};

/// What a run would change. Making a plan does not touch the system, so a UI
/// can show it before asking the user to go ahead.
#[derive(Debug)]
pub struct Plan<'a> {
    pub(crate) setup: &'a Setup,
    pub(crate) options: Options,
    pub(crate) previous: Option<Receipt>,
    /// Whether there is anything at `install_dir`.
    pub(crate) existed: bool,
    pub kind: PlanKind,
    /// All of this directory will be replaced.
    pub install_dir: PathBuf,
    /// Every component, and whether it will be installed.
    pub components: Components,
    /// Total size of the new files, in bytes. An upgrade needs up to this
    /// much more space while it runs.
    pub size: u64,
    /// What the user has to agree to first, through [`Options`]. A plan with
    /// conflicts cannot be executed.
    pub conflicts: Vec<Conflict>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanKind {
    Install,
    Upgrade,
    /// Install the same version again.
    Repair,
    /// Install the same version with other components.
    Modify,
    Downgrade,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Conflict {
    /// There is something at the install directory that this installer did not
    /// put there, and all of it would be deleted. See
    /// [`Options::replace_unknown`].
    UnknownDirectory(PathBuf),
    /// This newer version is installed. See [`Options::allow_downgrade`].
    Downgrade(Version),
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownDirectory(path) => write!(
                f,
                "{} was not created by this installer and is not empty",
                path.display()
            ),
            Self::Downgrade(version) => write!(f, "the newer version {version} is installed"),
        }
    }
}

impl Plan<'_> {
    /// Makes the changes. If anything fails, the previous state is restored
    /// before the error is returned.
    pub fn execute(&self, observer: &mut dyn Observer) -> Result<Receipt> {
        engine::install(self, observer)
    }
}
