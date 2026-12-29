use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use semver::Version;

use crate::cli::Args;
use crate::lock::Lock;
use crate::{
    Action, Conflict, Definition, Error, Locations, Observer, Payload, Plan, PlanKind, Receipt,
    Result, engine, files,
};

/// An app's installer: its [`Definition`] together with its [`Payload`].
#[derive(Debug)]
pub struct Setup {
    pub(crate) definition: Definition,
    pub(crate) payload: Payload,
    pub(crate) locations: Locations,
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
    /// The directory to install into, all of which will be replaced. When users
    /// pick a location, pass it through [`Setup::install_dir_in`].
    ///
    /// `None` keeps the current directory if the app is installed, and uses the
    /// default otherwise.
    pub install_dir: Option<PathBuf>,
    /// Agree to delete what is in the install directory, even though this
    /// installer did not put it there.
    pub replace_unknown: bool,
    /// Agree to replace a newer version.
    pub allow_downgrade: bool,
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

    /// Where the app goes if the user picks nothing.
    pub fn default_install_dir(&self) -> PathBuf {
        let default = self.definition.default_install_dir.clone();
        default.unwrap_or_else(|| {
            let mut parent = self.locations.apps.clone();
            if !cfg!(target_os = "macos") {
                parent.extend(&self.definition.publisher);
            }
            self.install_dir_in(&parent)
        })
    }

    /// The app's own directory inside a location the user picked.
    pub fn install_dir_in(&self, parent: &Path) -> PathBuf {
        let name = &self.definition.name;
        if cfg!(target_os = "macos") {
            parent.join(format!("{name}.app"))
        } else {
            parent.join(name)
        }
    }

    /// Undoes or completes a run that was killed. Returns whether there was one.
    ///
    /// Call this first. Until then, [`plan`](Self::plan) and
    /// [`uninstall`](Self::uninstall) return [`Error::Interrupted`].
    pub fn recover(&self, observer: &mut dyn Observer) -> Result<bool> {
        engine::recover(self, observer)
    }

    pub fn detect(&self) -> Result<Detected> {
        let receipt = self.receipt()?;
        // The user may have deleted the app without the uninstaller.
        let Some(receipt) = receipt.filter(|r| files::exists(&r.install_dir)) else {
            return Ok(Detected::NotInstalled);
        };
        Ok(match receipt.version.cmp_precedence(self.version()) {
            Ordering::Less => Detected::Older(receipt),
            Ordering::Equal => Detected::Same(receipt),
            Ordering::Greater => Detected::Newer(receipt),
        })
    }

    pub fn plan(&self, options: &Options) -> Result<Plan<'_>> {
        let previous = self.receipt()?;
        if let Some(previous) = &previous {
            self.check_actions(previous)?;
        }
        let detected = self.detect()?;
        let install_dir = match (&options.install_dir, detected.receipt()) {
            (None, None) => self.default_install_dir(),
            (None, Some(receipt)) => receipt.install_dir.clone(),
            (Some(dir), None) => dir.clone(),
            (Some(dir), Some(receipt)) => {
                let installed = &receipt.install_dir;
                if dir != installed && !same_file::is_same_file(dir, installed).unwrap_or(false) {
                    return Err(Error::InstalledElsewhere(installed.clone()));
                }
                installed.clone()
            }
        };
        let state = &self.locations.state;
        if !install_dir.is_absolute()
            || install_dir.file_name().is_none()
            || state.starts_with(&install_dir)
            || install_dir.starts_with(self.state_dir())
        {
            return Err(Error::InvalidInstallDir(install_dir));
        }

        let mut conflicts = Vec::new();
        let kind = match &detected {
            Detected::NotInstalled => PlanKind::Install,
            Detected::Older(_) => PlanKind::Upgrade,
            Detected::Same(_) => PlanKind::Repair,
            Detected::Newer(receipt) => {
                if !options.allow_downgrade {
                    conflicts.push(Conflict::Downgrade(receipt.version.clone()));
                }
                PlanKind::Downgrade
            }
        };
        let existed = files::exists(&install_dir);
        let unknown = detected.receipt().is_none() && existed && !files::is_empty_dir(&install_dir);
        if unknown && !options.replace_unknown {
            conflicts.push(Conflict::UnknownDirectory(install_dir.clone()));
        }
        Ok(Plan {
            setup: self,
            options: options.clone(),
            previous,
            existed,
            kind,
            install_dir,
            size: self.payload.manifest.size(),
            conflicts,
        })
    }

    /// Deletes the install directory and reverts all actions. If anything
    /// fails, the previous state is restored before the error is returned.
    pub fn uninstall(&self, observer: &mut dyn Observer) -> Result<()> {
        engine::uninstall(self, observer)
    }

    /// Does what the command line asks for, without a window.
    pub fn run(&self, args: &Args, observer: &mut dyn Observer) -> Result<()> {
        if args.wait_pid.is_some() || args.relaunch || args.log.is_some() {
            return Err(Error::NotImplemented("--wait-pid, --relaunch and --log"));
        }
        self.recover(observer)?;
        if args.uninstall {
            return self.uninstall(observer);
        }
        self.plan(&args.options())?.execute(observer)?;
        Ok(())
    }

    /// The receipt, even if the install directory is gone. Its actions still
    /// have to be upgraded or reverted.
    pub(crate) fn receipt(&self) -> Result<Option<Receipt>> {
        if self.journal_path().exists() {
            return Err(Error::Interrupted);
        }
        Receipt::load(&self.receipt_path())
    }

    pub(crate) fn lock(&self) -> Result<Lock> {
        Lock::acquire(&self.state_dir())
    }

    fn state_dir(&self) -> PathBuf {
        self.locations.state.join(&self.definition.id)
    }

    pub(crate) fn receipt_path(&self) -> PathBuf {
        self.state_dir().join("receipt.json")
    }

    pub(crate) fn journal_path(&self) -> PathBuf {
        self.state_dir().join("journal.jsonl")
    }

    /// The actions to apply, in order.
    pub(crate) fn actions(&self) -> impl Iterator<Item = &dyn Action> {
        self.definition.actions.iter().map(|action| &**action)
    }

    pub(crate) fn action(&self, id: &str) -> Result<&dyn Action> {
        let retired = self.definition.retired.iter().map(|action| &**action);
        let action = self.actions().chain(retired).find(|a| a.id() == id);
        action.ok_or_else(|| Error::UnknownAction(id.into()))
    }

    /// Makes sure that everything the installed version did can be reverted.
    pub(crate) fn check_actions(&self, receipt: &Receipt) -> Result<()> {
        let mut records = receipt.actions.iter().chain(&receipt.retired);
        records.try_for_each(|record| self.action(&record.id).map(drop))
    }
}
