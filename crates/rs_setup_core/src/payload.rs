use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{Error, RelPath, Result, pack};

/// Lists what a payload contains. Written by `rs_setup_bundle`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub app_id: String,
    pub version: Version,
    /// Relative to the install directory. Parents come before their children.
    pub entries: Vec<Entry>,
    /// The program that uninstalls the app. It is kept outside the install
    /// directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uninstaller: Option<Entry>,
    /// Set in the uninstaller's own payload, which has no files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uninstall_only: bool,
}

impl Manifest {
    /// Total size of the unpacked files, in bytes.
    pub fn size(&self) -> u64 {
        let size = |entry: &Entry| match entry.kind {
            EntryKind::File { size, .. } => size,
            _ => 0,
        };
        self.files().map(size).sum()
    }

    /// The files in the order a [`Source`] gives them out. The uninstaller is
    /// the last one.
    pub fn files(&self) -> impl Iterator<Item = &Entry> {
        let is_file = |entry: &&Entry| matches!(entry.kind, EntryKind::File { .. });
        self.entries.iter().filter(is_file).chain(&self.uninstaller)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: RelPath,
    #[serde(flatten)]
    pub kind: EntryKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EntryKind {
    Dir,
    File {
        size: u64,
        /// Lowercase hex.
        sha256: String,
        executable: bool,
    },
    /// macOS frameworks do not work without their symlinks.
    Symlink {
        target: String,
    },
}

/// Gives out the contents of a payload's files.
pub trait Source: fmt::Debug + Send + Sync {
    /// Calls `visit` for everything in [`Manifest::files`], in that order. Going through the files
    /// in one pass lets a source compress them together and stream them.
    fn read(
        &self,
        manifest: &Manifest,
        visit: &mut dyn FnMut(&Entry, &mut dyn Read) -> Result<()>,
    ) -> Result<()>;
}

/// An app's files. On macOS these are the contents of its `.app`.
#[derive(Debug)]
pub struct Payload {
    pub manifest: Manifest,
    pub source: Box<dyn Source>,
}

impl Payload {
    pub fn new(manifest: Manifest, source: impl Source + 'static) -> Self {
        Self {
            manifest,
            source: Box::new(source),
        }
    }

    /// Opens the payload `rs_setup_bundle` gave to the running installer. If
    /// there is none, such as during development, the error is
    /// [`Error::NoPayload`].
    pub fn from_current_exe() -> Result<Self> {
        let exe = std::env::current_exe().map_err(Error::io("the running program"))?;
        #[cfg(target_os = "macos")]
        {
            // <name>.app/Contents/MacOS/<exe>
            let contents = exe.parent().and_then(|dir| dir.parent());
            let path = contents.map(|dir| dir.join(pack::MACOS_PATH));
            let path = path.filter(|path| path.exists()).ok_or(Error::NoPayload)?;
            Self::open(&path)
        }
        #[cfg(not(target_os = "macos"))]
        Self::open(&exe)
    }

    /// Opens a pack, or a program with one attached.
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let (manifest, pack) = pack::Pack::open(path)?;
        Ok(Self::new(manifest, pack))
    }
}

/// Reads files from a directory instead of a packed payload, for development
/// and tests. There is no uninstaller.
#[derive(Clone, Debug)]
pub struct DirSource(pub PathBuf);

impl Source for DirSource {
    fn read(
        &self,
        manifest: &Manifest,
        visit: &mut dyn FnMut(&Entry, &mut dyn Read) -> Result<()>,
    ) -> Result<()> {
        for entry in manifest.files() {
            let path = entry.path.under(&self.0);
            let mut file = File::open(&path).map_err(Error::io(path))?;
            visit(entry, &mut file)?;
        }
        Ok(())
    }
}
