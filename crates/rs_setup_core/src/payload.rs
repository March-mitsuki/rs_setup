use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{Error, RelPath, Result, pack};

/// Lists what a payload contains. Written by `rs_setup_bundle`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub app_id: String,
    pub version: Version,
    /// What users can leave out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Component>,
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

/// An optional part of an app, such as a language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    /// Identifies it across versions, so it has to stay the same.
    pub id: String,
    /// Whether it is installed if the user does not say anything about it.
    pub default: bool,
}

/// Which components are wanted, by their id.
pub type Components = BTreeMap<String, bool>;

impl Manifest {
    /// Total size of the unpacked files, in bytes. This includes every
    /// component.
    pub fn size(&self) -> u64 {
        self.files().map(Entry::size).sum()
    }

    /// The size with only some of the components.
    pub fn size_with(&self, components: &Components) -> u64 {
        let wanted = self.files().filter(|entry| entry.is_wanted(components));
        wanted.map(Entry::size).sum()
    }

    /// How much a component adds.
    pub fn component_size(&self, id: &str) -> u64 {
        let belongs = |entry: &&Entry| entry.component.as_deref() == Some(id);
        self.files().filter(belongs).map(Entry::size).sum()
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
    /// The id of the component this belongs to. Everything else is always
    /// installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    #[serde(flatten)]
    pub kind: EntryKind,
}

impl Entry {
    pub(crate) fn size(&self) -> u64 {
        match self.kind {
            EntryKind::File { size, .. } => size,
            _ => 0,
        }
    }

    pub(crate) fn is_wanted(&self, components: &Components) -> bool {
        let component = self.component.as_ref();
        component.is_none_or(|id| components.get(id) == Some(&true))
    }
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
    /// Calls `visit` for everything in [`Manifest::files`], in that order. Going
    /// through the files in one pass lets a source compress them together and
    /// stream them. `visit` does not read the files nobody wants.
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
        Self::open(&own_pack()?)
    }

    /// Opens a pack, or a program with one attached. An online installer has
    /// none, only what [`Setup::open_file`](crate::Setup::open_file) needs.
    pub fn open(path: &Path) -> Result<Self> {
        match pack::Contents::open(path)? {
            pack::Contents::Files(manifest, pack) => Ok(Self::new(*manifest, pack)),
            pack::Contents::Release(_) => Err(Error::NoPayload),
        }
    }
}

/// The file with the pack of the running installer.
pub(crate) fn own_pack() -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(Error::io("the running program"))?;
    if cfg!(target_os = "macos") {
        // <name>.app/Contents/MacOS/<exe>
        let contents = exe.parent().and_then(|dir| dir.parent());
        let path = contents.map(|dir| dir.join(pack::MACOS_PATH));
        path.filter(|path| path.exists()).ok_or(Error::NoPayload)
    } else {
        Ok(exe)
    }
}

/// Reads files from a directory instead of a packed payload: an archive that was
/// unpacked, or what a developer is working on. There is no uninstaller. See
/// [`Manifest::scan`].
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
