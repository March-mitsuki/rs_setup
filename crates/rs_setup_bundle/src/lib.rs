//! Packs files into installers. Runs on the developer's machine or in CI,
//! never on the user's.
//!
//! [`windows_setup`] makes a single `setup.exe` and [`macos_dmg`] a `.dmg`. Both
//! start from a program of your own that uses `rs_setup`, and call a function of
//! your own whenever something has to be signed.
//!
//! With [`Bundle::online`], the same run also makes an installer that downloads
//! the app, and the files to upload for it and for updates. [`write_update`] makes
//! only those files.

mod components;
// It only runs on macOS, but docs.rs should show it.
#[cfg(any(target_os = "macos", docsrs))]
mod macos;
mod online;
mod pack;
mod scan;
mod update;
mod windows;

use std::path::{Path, PathBuf};
use std::{fs, io};

use rs_setup_core::Manifest;
use semver::Version;
use walkdir::WalkDir;

pub use components::{Component, add_components};
#[cfg(any(target_os = "macos", docsrs))]
pub use macos::{MacosInstaller, macos_dmg};
pub use online::Online;
pub use pack::{attach, write_pack};
pub use scan::scan;
pub use update::{Update, write_update};
pub use windows::windows_setup;

/// What goes into an installer.
#[derive(Clone, Debug)]
pub struct Bundle {
    /// The same as in the installer's `Definition`.
    pub app_id: String,
    pub version: Version,
    /// The program that uses `rs_setup`, built in release mode. It must not be
    /// signed yet.
    pub installer: PathBuf,
    /// The app: a directory whose contents become the install directory, or an
    /// `.app` on macOS.
    pub app: PathBuf,
    /// What users can leave out. An `.app` cannot have any.
    pub components: Vec<Component>,
    /// For zstd, from 1 to 19. Higher is smaller but slower.
    pub level: i32,
    /// Where to write the installer that contains the app. It replaces what is
    /// there.
    pub output: PathBuf,
    /// Also makes an installer that downloads the app.
    pub online: Option<Online>,
}

/// What a signing function is asked to sign, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Artifact {
    /// A copy of the app, before it is packed. On Windows this is a directory
    /// and the function picks the files, on macOS it is the `.app`.
    App,
    /// The installer that stays on the user's computer, before it is packed. On
    /// macOS it is inside the app and comes before that, if there is one.
    Uninstaller,
    /// The `setup.exe`, or the `.app` in the macOS `.dmg`.
    Installer,
    /// Like [`Installer`](Self::Installer), for the one that downloads the app.
    OnlineInstaller,
    /// macOS only. Notarize this one: it covers everything inside.
    Dmg,
    /// The list of files and chunks of an [`Update`]. It is not signed in place:
    /// minisign 2 writes the signature to a file next to it that ends in
    /// `.minisig2`, and that is where it is expected.
    Manifest,
}

/// Signs what is at the path, in place unless the [`Artifact`] says otherwise.
pub type Sign<'a> = &'a mut dyn FnMut(Artifact, &Path) -> io::Result<()>;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("signing {} failed: {source}", path.display())]
    Sign { path: PathBuf, source: io::Error },
    /// Signatures cover the whole file, so the payload has to be there first.
    #[error("{} is already signed", .0.display())]
    AlreadySigned(PathBuf),
    #[error("the component {id:?} {problem}")]
    Component { id: String, problem: String },
    /// Its signature covers every file, so it breaks if one is missing. Install
    /// what is optional separately, outside the `.app`.
    #[error("an .app cannot have components")]
    ComponentsInApp,
    /// A pack with this name has chunks that users may still need.
    #[error("{} belongs to a version that was already released", .0.display())]
    AlreadyReleased(PathBuf),
    #[error(transparent)]
    Core(#[from] rs_setup_core::Error),
    #[error("{0} failed: {1}")]
    Command(&'static str, String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What the installer carries that stays on the user's computer.
fn no_files(bundle: &Bundle) -> Manifest {
    Manifest {
        app_id: bundle.app_id.clone(),
        version: bundle.version.clone(),
        components: Vec::new(),
        entries: Vec::new(),
        uninstaller: None,
        uninstall_only: true,
    }
}

fn io_error(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Error {
    let path = path.into();
    move |source| Error::Io { path, source }
}

/// A temporary directory next to the output, so that the finished file can be
/// moved into place.
fn work_dir(output: &Path) -> Result<tempfile::TempDir> {
    let parent = output.parent().filter(|dir| *dir != Path::new(""));
    let parent = parent.unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(io_error(parent))?;
    let dir = tempfile::Builder::new()
        .prefix(".rs_setup_")
        .tempdir_in(parent);
    dir.map_err(io_error(parent))
}

fn sign(sign: Sign<'_>, artifact: Artifact, path: &Path) -> Result<()> {
    sign(artifact, path).map_err(|source| Error::Sign {
        path: path.into(),
        source,
    })
}

/// Keeps symlinks and permissions.
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    for item in WalkDir::new(from) {
        let item = item.map_err(|e| io_error(from)(e.into()))?;
        let relative = item.path().strip_prefix(from).unwrap_or(item.path());
        let target = to.join(relative);
        let kind = item.file_type();
        let copied = if kind.is_dir() {
            fs::create_dir(&target)
        } else if kind.is_symlink() {
            copy_symlink(item.path(), &target)
        } else {
            fs::copy(item.path(), &target).map(drop)
        };
        copied.map_err(io_error(item.path()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn copy_symlink(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

#[cfg(not(unix))]
fn copy_symlink(_: &Path, _: &Path) -> io::Result<()> {
    // Installing would need permissions that users do not have.
    Err(io::ErrorKind::Unsupported.into())
}
