//! Installs, upgrades and uninstalls Pythons. Each minor version is an installation
//! of its own to the engine.

use std::fs;
use std::path::{Path, PathBuf};

use rs_setup::fetch::Downloader;
use rs_setup::{
    Blocked, Decision, Definition, DirSource, Download, Event, Locations, Manifest, Observer,
    Options, Payload, RelPath, Setup, Silent, archive,
};
use semver::Version;

use crate::{Home, Minor, Offer, Problem, Result, changes, offers};

/// How much of the list is read at first, and at most.
const LIST_START: u64 = 512 * 1024;
const LIST_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Debug)]
pub struct Pythons {
    home: Home,
    locations: Locations,
    downloader: Downloader,
    list: String,
}

/// A Python that is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub minor: Minor,
    pub version: Version,
    pub dir: PathBuf,
    /// See [`changes::packages`].
    pub packages: Vec<String>,
}

impl Installed {
    pub fn program(&self) -> PathBuf {
        self.dir.join(changes::program(self.minor))
    }

    /// For PowerShell on Windows, and any shell on macOS.
    pub fn venv_command(&self) -> String {
        let program = self.program().display().to_string();
        match cfg!(windows) {
            true => format!("& '{}' -m venv .venv", program.replace('\'', "''")),
            false => format!("'{}' -m venv .venv", program.replace('\'', r"'\''")),
        }
    }
}

impl Pythons {
    /// `list` is the URL of the list of versions, normally [`offers::LIST`].
    pub fn new(home: Home, downloader: Downloader, list: impl Into<String>) -> Self {
        Self {
            locations: home.locations(),
            home,
            downloader,
            list: list.into(),
        }
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    /// What can be installed, newest first.
    pub fn offers(&self, observer: &mut dyn Observer) -> Result<Vec<Offer>> {
        let mut limit = LIST_START;
        loop {
            let start = self.downloader.start_of(&self.list, limit, observer)?;
            let whole = (start.contents.len() as u64) < limit;
            if let Some(offers) = offers::parse(&start.contents, whole)? {
                return Ok(offers);
            }
            limit *= 4;
            if limit > LIST_LIMIT {
                return Err(Problem::List("it is too long".into()));
            }
        }
    }

    /// The list does not say how large the archives are.
    pub fn size(&self, offer: &Offer, observer: &mut dyn Observer) -> Result<u64> {
        let start = self.downloader.start_of(&offer.url, 1, observer)?;
        start.size.ok_or_else(|| Problem::NoSize(offer.url.clone()))
    }

    /// What is installed, newest first. This also cleans up after an installation that
    /// was killed.
    pub fn installed(&self) -> Result<Vec<Installed>> {
        let mut installed = Vec::new();
        for id in self.locations.app_ids()? {
            let Some(minor) = Minor::from_id(&id) else {
                continue;
            };
            let setup = self.existing(minor)?;
            let setup = match setup.recover(&mut Silent)? {
                // That may have changed the version.
                true => self.existing(minor)?,
                false => setup,
            };
            // Somebody may have deleted the directory.
            if let Some(receipt) = setup.detect()?.receipt() {
                installed.push(Installed {
                    minor,
                    version: receipt.version.clone(),
                    dir: receipt.install_dir.clone(),
                    packages: changes::packages(&receipt.install_dir, minor),
                });
            }
        }
        installed.sort_by_key(|python| std::cmp::Reverse(python.minor));
        Ok(installed)
    }

    /// Installs this version, or replaces another one of the same minor version with
    /// it. Everything in its directory is replaced.
    ///
    /// If this is stopped, the next call goes on with the same download.
    pub fn install(&self, offer: &Offer, observer: &mut dyn Observer) -> Result<()> {
        let minor = offer.minor;
        let work = self.home.downloads().join(minor.to_string());
        // Named after its contents, so that one of another version is not continued.
        let archive = work.join(format!("{}.tar.gz", offer.sha256));
        let unpacked = work.join("unpacked");
        keep_only(&work, &archive)?;
        fs::create_dir_all(&work).map_err(Problem::io(&work))?;
        let download = Download {
            url: offer.url.clone(),
            size: self.size(offer, observer)?,
            sha256: offer.sha256.clone(),
        };
        self.downloader
            .download([(download, archive.clone())], observer)?;

        let target = self.dir(minor);
        let top = RelPath::new("python").map_err(rs_setup::Error::from)?;
        let mut first = Half::new(observer, false);
        archive::unpack_tar_gz(&archive, Some(&top), &unpacked, &mut first)?;
        let program = changes::program(minor);
        if !unpacked.join(&program).exists() {
            return Err(Problem::NotPython(program));
        }
        changes::apply(&unpacked, minor, &target)?;
        let version = offer.version.clone();
        let manifest = Manifest::scan(&unpacked, minor.id(), version, observer)?;
        let payload = Payload::new(manifest, DirSource(unpacked));
        let setup = Setup::new(self.definition(minor), payload, self.locations.clone())?;
        setup.recover(observer)?;
        setup.install(&Options::default(), &mut Half::new(observer, true))?;
        // What is left is removed before the next download.
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir(self.home.downloads());
        Ok(())
    }

    pub fn uninstall(&self, minor: Minor, observer: &mut dyn Observer) -> Result<()> {
        let setup = self.existing(minor)?;
        setup.recover(observer)?;
        Ok(setup.uninstall(observer)?)
    }

    /// One after the other. If one fails, the others stay.
    pub fn uninstall_all(&self, observer: &mut dyn Observer) -> Result<()> {
        for id in self.locations.app_ids()? {
            if let Some(minor) = Minor::from_id(&id) {
                self.uninstall(minor, observer)?;
            }
        }
        Ok(())
    }

    fn dir(&self, minor: Minor) -> PathBuf {
        self.locations.apps.join(minor.to_string())
    }

    fn definition(&self, minor: Minor) -> Definition {
        Definition::new(minor.id(), format!("Python {minor}"))
            .default_install_dir(self.dir(minor))
            .plain_directory()
    }

    fn existing(&self, minor: Minor) -> Result<Setup> {
        let locations = self.locations.clone();
        Ok(Setup::for_installed(self.definition(minor), locations)?)
    }
}

/// Removes everything in `dir` but a file and the part of it that was downloaded.
fn keep_only(dir: &Path, file: &Path) -> Result<()> {
    let keep = file.file_name().unwrap_or_default().to_string_lossy();
    for entry in fs::read_dir(dir).into_iter().flatten() {
        let entry = entry.map_err(Problem::io(dir))?;
        if entry.file_name().to_string_lossy().starts_with(&*keep) {
            continue;
        }
        let path = entry.path();
        let removed = match entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            true => fs::remove_dir_all(&path),
            false => fs::remove_file(&path),
        };
        removed.map_err(Problem::io(path))?;
    }
    Ok(())
}

/// Unpacking and installing each count as one half of the progress.
struct Half<'a> {
    inner: &'a mut dyn Observer,
    second: bool,
}

impl<'a> Half<'a> {
    fn new(inner: &'a mut dyn Observer, second: bool) -> Self {
        Self { inner, second }
    }
}

impl Observer for Half<'_> {
    fn on_event(&mut self, event: Event) {
        self.inner.on_event(match event {
            Event::Progress { done, total } => Event::Progress {
                done: if self.second { total + done } else { done },
                total: 2 * total,
            },
            event => event,
        });
    }

    fn on_blocked(&mut self, blocked: &Blocked) -> Decision {
        self.inner.on_blocked(blocked)
    }

    fn cancelled(&mut self) -> bool {
        self.inner.cancelled()
    }

    fn paused(&mut self) -> bool {
        self.inner.paused()
    }
}
