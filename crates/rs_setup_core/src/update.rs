//! Updating an app from the app itself.

use std::path::PathBuf;
use std::process::{self, Command};

use crate::cache::Cache;
use crate::fetch::checkpoint;
use crate::setup::Contents;
use crate::{
    Entry, EntryKind, Error, Manifest, Observer, Options, RelPath, Release, Result, Setup, files,
    pack, unpack,
};

/// An update that was downloaded, together with its installer. Only that one has
/// the actions of the new version, so the app starts it and quits.
#[derive(Debug)]
pub struct Update {
    program: PathBuf,
}

impl Update {
    /// Starts the new version's installer. It waits until the running program has
    /// quit, replaces the app and starts it again. If anything fails, it starts
    /// the old version.
    ///
    /// Quit only once it was spawned, and soon after that. Nobody sees what the
    /// installer does, so you may want to add `--log`.
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(["--silent", "--update", "--relaunch", "--wait-pid"]);
        command.arg(process::id().to_string());
        // The current one may be the install directory, which Windows could not
        // replace then.
        command.current_dir(self.program.parent().unwrap_or(&self.program));
        command
    }
}

impl Setup {
    /// Downloads this version for an app that updates itself. Use it on a setup
    /// from [`from_release`](Self::from_release), with the same definition as in
    /// the installer.
    ///
    /// This changes nothing but the cache, so the app can go on working. The
    /// components stay the same.
    pub fn fetch_update(&self, observer: &mut dyn Observer) -> Result<Update> {
        let Contents::Release(release) = &self.contents else {
            return Err(Error::NoInstaller);
        };
        if self.detect()?.receipt().is_none() {
            return Err(Error::NotInstalled);
        }
        let (installer, program) = installer_of(release).ok_or(Error::NoInstaller)?;
        let plan = self.plan(&Options::default())?;
        self.fetch_missing(&plan, observer)?;

        let cache = Cache::open(self.cache_dir())?;
        let dir = cache.installer_dir();
        // From an earlier update.
        files::remove(&dir).map_err(Error::io(&dir))?;
        checkpoint(observer)?;
        unpack::unpack_part(installer, &cache, &plan.install_dir, &dir, observer)?;
        checkpoint(observer)?;
        cache.save_release(&self.sealed)?;
        Ok(Update {
            program: program.under(&dir),
        })
    }
}

/// A release that has nothing but the installer, and where its program is.
fn installer_of(release: &Release) -> Option<(Release, RelPath)> {
    let manifest = &release.manifest;
    let mut part = Release {
        manifest: Manifest {
            components: Vec::new(),
            entries: Vec::new(),
            uninstaller: None,
            ..manifest.clone()
        },
        files: Vec::new(),
        ..release.clone()
    };
    if let Some(uninstaller) = &manifest.uninstaller {
        let name = format!("installer{}", std::env::consts::EXE_SUFFIX);
        let path = RelPath::new(name).ok()?;
        part.manifest.entries.push(Entry {
            path: path.clone(),
            ..uninstaller.clone()
        });
        part.files.extend(release.files.last().cloned());
        return Some((part, path));
    }

    let (above, name) = pack::MACOS_INSTALLER.rsplit_once('/')?;
    let program = RelPath::new(format!("{name}/{}", pack::MACOS_INSTALLER_PROGRAM)).ok()?;
    let inside = |path: &RelPath| {
        let path = path.as_str().strip_prefix(above)?.strip_prefix('/')?;
        let rest = path.strip_prefix(name)?;
        let inside = rest.is_empty() || rest.starts_with('/');
        inside.then(|| RelPath::new(path).ok()).flatten()
    };
    let mut chunks = release.files.iter();
    for entry in &manifest.entries {
        let is_file = matches!(entry.kind, EntryKind::File { .. });
        let chunks = is_file.then(|| chunks.next()).flatten();
        if let Some(path) = inside(&entry.path) {
            part.manifest.entries.push(Entry {
                path,
                ..entry.clone()
            });
            part.files.extend(chunks.cloned());
        }
    }
    let entries = &part.manifest.entries;
    let there = entries.iter().any(|entry| entry.path == program);
    there.then_some((part, program))
}
