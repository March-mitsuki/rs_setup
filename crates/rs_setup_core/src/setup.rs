use std::cmp::Ordering;
use std::path::PathBuf;

use semver::Version;

use crate::{Definition, Error, Locations, Observer, Payload, Plan, Receipt, Result, plan};

/// An app's installer: its [`Definition`] together with its [`Payload`].
#[derive(Debug)]
pub struct Setup {
    definition: Definition,
    payload: Payload,
    locations: Locations,
}

/// What is installed now, compared to this installer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detected {
    NotInstalled,
    Older(Receipt),
    Same(Receipt),
    Newer(Receipt),
}

impl Detected {
    pub fn receipt(&self) -> Option<&Receipt> {
        match self {
            Self::NotInstalled => None,
            Self::Older(receipt) | Self::Same(receipt) | Self::Newer(receipt) => Some(receipt),
        }
    }
}

/// The user's choices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// Where to install. `None` keeps the current directory when the app is
    /// already installed, and uses the platform's default otherwise.
    pub install_dir: Option<PathBuf>,
}

impl Setup {
    /// Uses the payload attached to the running installer.
    pub fn open(definition: Definition) -> Result<Self> {
        Self::new(
            definition,
            Payload::from_current_exe()?,
            Locations::current_user()?,
        )
    }

    pub fn new(definition: Definition, payload: Payload, locations: Locations) -> Result<Self> {
        definition.validate()?;
        if payload.manifest.app_id != definition.id {
            return Err(Error::WrongApp {
                expected: definition.id,
                found: payload.manifest.app_id,
            });
        }
        Ok(Self {
            definition,
            payload,
            locations,
        })
    }

    pub fn name(&self) -> &str {
        &self.definition.name
    }

    pub fn version(&self) -> &Version {
        &self.payload.manifest.version
    }

    pub fn detect(&self) -> Result<Detected> {
        let path = self.locations.receipt(&self.definition.id);
        let Some(receipt) = Receipt::load(&path)? else {
            return Ok(Detected::NotInstalled);
        };
        Ok(match receipt.version.cmp_precedence(self.version()) {
            Ordering::Less => Detected::Older(receipt),
            Ordering::Equal => Detected::Same(receipt),
            Ordering::Greater => Detected::Newer(receipt),
        })
    }

    /// Plans an install, upgrade, repair or downgrade, whichever [`detect`]
    /// calls for. Whether to allow a downgrade is up to the caller.
    ///
    /// [`detect`]: Self::detect
    pub fn plan(&self, options: &Options) -> Result<Plan<'_>> {
        let detected = self.detect()?;
        let previous = detected.receipt();
        let install_dir = match (&options.install_dir, previous) {
            (Some(dir), _) => dir.clone(),
            (None, Some(receipt)) => receipt.install_dir.clone(),
            (None, None) => self.locations.default_install_dir(&self.definition),
        };
        if previous.is_some_and(|receipt| receipt.install_dir != install_dir) {
            return Err(Error::NotImplemented("moving an installation"));
        }
        let actions = self.definition.actions.iter();
        let actions: Vec<_> = actions.map(|action| action.id()).collect();
        let manifest = &self.payload.manifest;
        Ok(Plan {
            setup: self,
            install_dir,
            steps: plan::steps(manifest, &actions, previous),
            size: manifest.size(),
        })
    }

    /// Removes what the receipt lists, and nothing else.
    pub fn uninstall(&self, observer: &mut dyn Observer) -> Result<()> {
        let _ = observer;
        Err(Error::NotImplemented("uninstalling"))
    }
}
