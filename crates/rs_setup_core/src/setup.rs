use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use semver::Version;

use crate::cache::Cache;
use crate::cli::{Args, Log, Logged};
use crate::locations::{JOURNAL, RECEIPT};
use crate::lock::Lock;
use crate::{
    Action, Component, Components, Conflict, Definition, DirSource, Error, Locations, Manifest,
    Observer, Payload, Plan, PlanKind, Receipt, Release, Result, Runtime, engine, files, os, pack,
    payload,
};

/// An app's installer: its [`Definition`] together with its [`Payload`], or with
/// a [`Release`] to download.
#[derive(Debug)]
pub struct Setup {
    pub(crate) definition: Definition,
    pub(crate) contents: Contents,
    pub(crate) locations: Locations,
    /// The running installer. The uninstaller is almost the same program, so it
    /// does not have to be downloaded.
    pub(crate) program: Option<PathBuf>,
    /// The signed release as it was given to [`from_release`](Self::from_release).
    pub(crate) sealed: Vec<u8>,
}

/// Where the files come from.
#[derive(Debug)]
pub(crate) enum Contents {
    Payload(Box<Payload>),
    Release(Box<Release>),
}

impl Contents {
    pub(crate) fn manifest(&self) -> &Manifest {
        match self {
            Self::Payload(payload) => &payload.manifest,
            Self::Release(release) => &release.manifest,
        }
    }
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
    /// Which components to add or remove. The others stay as they are. New ones
    /// are installed if [`Component::default`] says so.
    pub components: Components,
    /// Which of the shortcuts in the definition to create. `None` creates all of
    /// them, except those the user declined last time.
    #[cfg(windows)]
    pub shortcuts: Option<Vec<crate::os::windows::Shortcut>>,
}

impl Setup {
    /// Uses what `rs_setup_bundle` gave to the running installer: the app, or
    /// the release to download. If there is nothing, such as during development,
    /// the error is [`Error::NoPayload`].
    pub fn open(definition: Definition) -> Result<Self> {
        let pack = payload::own_pack()?;
        let mut setup = Self::open_file(definition, &pack, Locations::current_user()?)?;
        setup.program = std::env::current_exe().ok();
        Ok(setup)
    }

    /// Like [`open`](Self::open), for another installer.
    pub fn open_file(definition: Definition, path: &Path, locations: Locations) -> Result<Self> {
        match pack::Contents::open(path)? {
            pack::Contents::Files(manifest, pack) => {
                Self::new(definition, Payload::new(*manifest, pack), locations)
            }
            pack::Contents::Release(release) => Self::from_release(definition, &release, locations),
        }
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
            contents: Contents::Payload(Box::new(payload)),
            locations,
            program: None,
            sealed: Vec::new(),
        })
    }

    /// Uses a version that is downloaded. `release` is the contents of its
    /// `.manifest`, which one of the definition's public keys has to have signed.
    ///
    /// Before executing a plan, download what [`Plan::fetch`] asks for.
    pub fn from_release(
        definition: Definition,
        release: &[u8],
        locations: Locations,
    ) -> Result<Self> {
        definition.validate()?;
        let sealed = release.to_vec();
        let release = Release::parse(release, &definition.id, &definition.public_keys)?;
        Ok(Self {
            definition,
            contents: Contents::Release(Box::new(release)),
            locations,
            program: None,
            sealed,
        })
    }

    /// For what is installed already, without the files to install it. This can
    /// recover, detect, uninstall and launch, but not install.
    ///
    /// The version is the one that is installed now, or 0.0.0 if none is.
    pub fn for_installed(definition: Definition, locations: Locations) -> Result<Self> {
        definition.validate()?;
        let receipt = Receipt::load(&locations.state.join(&definition.id).join(RECEIPT))?;
        let manifest = Manifest {
            app_id: definition.id.clone(),
            version: receipt.map_or(Version::new(0, 0, 0), |receipt| receipt.version),
            components: Vec::new(),
            entries: Vec::new(),
            uninstaller: None,
            uninstall_only: true,
        };
        let payload = Payload::new(manifest, DirSource(PathBuf::new()));
        Self::new(definition, payload, locations)
    }

    /// Switches to the update that [`fetch_update`](Self::fetch_update)
    /// downloaded, if the command line asks for that. Every installer of an app
    /// that updates itself has to call this before it does anything else:
    ///
    /// ```no_run
    /// # fn main() -> rs_setup_core::Result<()> {
    /// # use rs_setup_core::{Definition, Setup, Silent, cli::Args};
    /// # let args = Args::default();
    /// # let definition = Definition::new("com.example.app", "Example");
    /// let setup = Setup::open(definition)?.with_args(&args)?;
    /// setup.run(&args, &mut Silent)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn with_args(mut self, args: &Args) -> Result<Self> {
        if !args.update {
            return Ok(self);
        }
        match self.fetched_release() {
            Ok((release, sealed)) => {
                self.contents = Contents::Release(Box::new(release));
                self.sealed = sealed;
                Ok(self)
            }
            Err(error) => {
                if args.relaunch && args.wait().is_ok() {
                    self.relaunch();
                }
                Err(error)
            }
        }
    }

    fn fetched_release(&self) -> Result<(Release, Vec<u8>)> {
        // Opening it would create it.
        if !self.cache_dir().exists() {
            return Err(Error::NotFetched);
        }
        let sealed = Cache::open(self.cache_dir())?.release()?;
        let Definition {
            id, public_keys, ..
        } = &self.definition;
        let release = Release::parse(&sealed, id, public_keys)?;
        if release.manifest.version != *self.version() {
            return Err(Error::WrongVersion {
                expected: self.version().clone(),
                found: release.manifest.version,
            });
        }
        Ok((release, sealed))
    }

    pub(crate) fn manifest(&self) -> &Manifest {
        self.contents.manifest()
    }

    /// Whether there are no files to install, as in the installer that an
    /// installation leaves behind.
    pub fn uninstall_only(&self) -> bool {
        self.manifest().uninstall_only
    }

    /// What users can leave out.
    pub fn components(&self) -> &[Component] {
        &self.manifest().components
    }

    /// How many bytes a component adds.
    pub fn component_size(&self, id: &str) -> u64 {
        self.manifest().component_size(id)
    }

    /// Whether installing with these options installs the component.
    pub fn wants_component(&self, options: &Options, id: &str) -> bool {
        let previous = self.receipt().ok().flatten();
        let wanted = self.wanted_components(options, previous.as_ref());
        wanted.is_ok_and(|wanted| wanted.get(id) == Some(&true))
    }

    fn wanted_components(
        &self,
        options: &Options,
        previous: Option<&Receipt>,
    ) -> Result<Components> {
        let known = |id: &&String| self.components().iter().any(|c| c.id == **id);
        if let Some(unknown) = options.components.keys().find(|id| !known(id)) {
            return Err(Error::UnknownComponent(unknown.clone()));
        }
        let wanted = self.components().iter().map(|component| {
            let id = &component.id;
            let previous = || previous.and_then(|p| p.components.get(id));
            let wanted = options.components.get(id).or_else(previous);
            (id.clone(), wanted.copied().unwrap_or(component.default))
        });
        Ok(wanted.collect())
    }

    /// The runtimes that are missing.
    pub(crate) fn missing_runtimes(&self) -> Vec<&Runtime> {
        let runtimes = self.definition.runtimes.iter();
        runtimes.filter(|runtime| !runtime.is_installed()).collect()
    }

    /// The shortcuts in the definition.
    #[cfg(windows)]
    pub fn shortcuts(&self) -> &[crate::os::windows::Shortcut] {
        &self.definition.windows.shortcuts
    }

    /// Whether installing with these options creates the shortcut.
    #[cfg(windows)]
    pub fn wants_shortcut(
        &self,
        options: &Options,
        shortcut: crate::os::windows::Shortcut,
    ) -> bool {
        match &options.shortcuts {
            Some(wanted) => wanted.contains(&shortcut),
            None => {
                let previous = self.receipt().ok().flatten();
                previous.is_none_or(|p| !p.declined_shortcuts.contains(&shortcut))
            }
        }
    }

    pub fn name(&self) -> &str {
        &self.definition.name
    }

    pub fn version(&self) -> &Version {
        &self.manifest().version
    }

    /// Where the app goes if the user picks nothing.
    pub fn default_install_dir(&self) -> PathBuf {
        let default = self.definition.default_install_dir.clone();
        default.unwrap_or_else(|| {
            let mut parent = self.locations.apps.clone();
            if !self.definition.is_app_bundle() {
                parent.extend(&self.definition.publisher);
            }
            self.install_dir_in(&parent)
        })
    }

    /// The app's own directory inside a location the user picked.
    pub fn install_dir_in(&self, parent: &Path) -> PathBuf {
        let name = &self.definition.name;
        if self.definition.is_app_bundle() {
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
        if self.uninstall_only() {
            return Err(Error::UninstallOnly);
        }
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
        // Shortcuts and registry entries want plain backslashes on Windows.
        let install_dir = std::path::absolute(&install_dir).map_err(Error::io(&install_dir))?;

        let components = self.wanted_components(options, previous.as_ref())?;
        let mut conflicts = Vec::new();
        let kind = match &detected {
            Detected::NotInstalled => PlanKind::Install,
            Detected::Older(_) => PlanKind::Upgrade,
            Detected::Same(receipt) if receipt.components != components => PlanKind::Modify,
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
            size: self.manifest().size_with(&components),
            components,
            conflicts,
        })
    }

    /// Makes a plan, downloads what it needs and executes it.
    pub fn install(&self, options: &Options, observer: &mut dyn Observer) -> Result<Receipt> {
        let plan = self.plan(options)?;
        self.fetch_missing(&plan, observer)?;
        plan.execute(observer)
    }

    pub(crate) fn fetch_missing(&self, plan: &Plan<'_>, observer: &mut dyn Observer) -> Result<()> {
        let fetch = plan.fetch(observer)?;
        if fetch.is_empty() {
            return Ok(());
        }
        let fetcher = self.definition.fetcher.as_ref();
        fetcher.ok_or(Error::NoFetcher)?.fetch(fetch, observer)
    }

    /// Deletes the install directory and reverts all actions. If anything
    /// fails, the previous state is restored before the error is returned.
    pub fn uninstall(&self, observer: &mut dyn Observer) -> Result<()> {
        engine::uninstall(self, observer)
    }

    /// Does what the command line asks for, without a window.
    pub fn run(&self, args: &Args, observer: &mut dyn Observer) -> Result<()> {
        let mut log = args.log.as_deref().map(Log::open).transpose()?;
        if let Some(log) = &mut log {
            log.start(self);
        }
        let mut observer = Logged {
            log: log.as_mut(),
            inner: observer,
        };
        let result = self.run_with(args, &mut observer);
        if let Some(log) = &mut log {
            log.finish(&result);
        }
        result
    }

    fn run_with(&self, args: &Args, observer: &mut dyn Observer) -> Result<()> {
        let result = self.change(args, observer);
        match &result {
            // It never quit.
            Err(Error::StillRunning(_)) => {}
            // It may have quit to be updated, so bring it back.
            Err(_) if args.relaunch => self.relaunch(),
            Ok(()) if args.relaunch && !self.uninstalls(args) => return self.launch(),
            _ => {}
        }
        result
    }

    fn change(&self, args: &Args, observer: &mut dyn Observer) -> Result<()> {
        args.wait()?;
        self.recover(observer)?;
        if self.uninstalls(args) {
            return self.uninstall(observer);
        }
        self.install(&args.options(), observer).map(drop)
    }

    /// Whether the command line asks for uninstalling, or this can do nothing
    /// else.
    pub fn uninstalls(&self, args: &Args) -> bool {
        // Without `with_args` there is nothing to install, but the user must not
        // lose the app because of that.
        args.uninstall || self.uninstall_only() && !args.update
    }

    /// Whether [`launch`](Self::launch) knows what to start.
    pub fn can_launch(&self) -> bool {
        self.definition.is_app_bundle() || self.definition.executable.is_some()
    }

    /// Starts the installed app.
    pub fn launch(&self) -> Result<()> {
        let receipt = self.receipt()?.ok_or(Error::NotInstalled)?;
        let dir = &receipt.install_dir;
        os::current::launch(&self.definition, dir).map_err(Error::io(dir))
    }

    /// Starts whatever is there after something went wrong, if possible.
    fn relaunch(&self) {
        // Not `receipt`, because there may be a journal.
        if let Ok(Some(receipt)) = Receipt::load(&self.receipt_path()) {
            let _ = os::current::launch(&self.definition, &receipt.install_dir);
        }
    }

    /// The installer that the installed version left behind, which can uninstall
    /// it with `--uninstall`. On macOS only some apps have one.
    pub fn kept_installer(&self) -> Result<Option<PathBuf>> {
        let Some(receipt) = self.receipt()? else {
            return Ok(None);
        };
        let inside = receipt.install_dir.join(pack::MACOS_INSTALLER);
        let paths = [
            self.uninstaller_path(&receipt.run),
            inside.join(pack::MACOS_INSTALLER_PROGRAM),
        ];
        Ok(paths.into_iter().find(|path| path.exists()))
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

    pub(crate) fn state_dir(&self) -> PathBuf {
        self.locations.state.join(&self.definition.id)
    }

    /// Its own directory, because on Windows the one above is also `state_dir`.
    pub(crate) fn cache_dir(&self) -> PathBuf {
        self.locations.cache.join(&self.definition.id).join("cache")
    }

    /// Every run has its own, so that an upgrade does not have to replace one.
    pub(crate) fn uninstaller_path(&self, run: &str) -> PathBuf {
        let suffix = std::env::consts::EXE_SUFFIX;
        self.state_dir().join(format!("uninstall_{run}{suffix}"))
    }

    pub(crate) fn uninstallers(&self) -> Vec<PathBuf> {
        let entries = fs::read_dir(self.state_dir()).into_iter().flatten();
        let paths = entries.flatten().map(|entry| entry.path());
        let ours = |path: &PathBuf| {
            let name = path.file_name().and_then(|name| name.to_str());
            name.is_some_and(|name| name.starts_with("uninstall_"))
        };
        paths.filter(ours).collect()
    }

    pub(crate) fn receipt_path(&self) -> PathBuf {
        self.state_dir().join(RECEIPT)
    }

    pub(crate) fn journal_path(&self) -> PathBuf {
        self.state_dir().join(JOURNAL)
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
