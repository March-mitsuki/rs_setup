//! The write-ahead log that makes a run undoable.
//!
//! Each record reaches the disk *before* the change it describes. A journal
//! found at startup therefore belongs to a run that was killed. The change the
//! last record describes may or may not have happened, so undoing has to cope
//! with both.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::system::{Content, Place};
use crate::{Error, Receipt, Result, files};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Record {
    /// First record of every journal.
    Begin(Box<Begin>),
    /// The old directory is about to be moved aside and the new one into its place.
    Move,
    /// The two directories are about to be swapped. `new` is the inode of the new
    /// one, which tells whether that happened.
    #[cfg(target_os = "macos")]
    Swap { new: u64 },
    /// Something elsewhere in the system is about to be changed.
    Change {
        place: Place,
        before: Option<Content>,
    },
    /// An action is about to be applied.
    Apply { id: String },
    /// The action was applied and returned this value.
    Applied { id: String, saved: Value },
    /// An action is about to be reverted, to uninstall.
    Revert { id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Begin {
    /// Unique to this run. The run has succeeded once the receipt has the same.
    pub run: String,
    pub kind: Kind,
    pub install_dir: PathBuf,
    /// Whether there was anything at `install_dir`.
    pub existed: bool,
    /// Directories to be created above `install_dir`, outermost first.
    pub parents: Vec<PathBuf>,
    /// The receipt from before the run.
    pub previous: Option<Receipt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Install,
    Uninstall,
}

#[derive(Debug)]
pub(crate) struct Journal {
    path: PathBuf,
    file: File,
    pub(crate) begin: Begin,
    /// Everything after `Begin`.
    pub(crate) records: Vec<Record>,
}

impl Journal {
    pub(crate) fn start(path: &Path, begin: Begin) -> Result<Self> {
        let file = OpenOptions::new().create_new(true).append(true).open(path);
        let mut journal = Self {
            path: path.into(),
            file: file.map_err(Error::io(path))?,
            begin,
            records: Vec::new(),
        };
        journal.append(&Record::Begin(Box::new(journal.begin.clone())))?;
        files::sync_dir(path.parent().unwrap_or(path));
        Ok(journal)
    }

    /// Returns `None` if there is no journal, or if the run was killed before
    /// it changed anything.
    pub(crate) fn load(path: &Path) -> Result<Option<Self>> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Error::io(path)(e)),
        };
        // A line without its end was cut short, so its change never happened.
        let complete = text.rfind('\n').map_or("", |end| &text[..end]);
        let mut records = Vec::new();
        for line in complete.lines() {
            let record = serde_json::from_str(line).map_err(|source| Error::Json {
                path: path.into(),
                source,
            })?;
            records.push(record);
        }
        if records.is_empty() {
            files::remove(path).map_err(Error::io(path))?;
            return Ok(None);
        }
        let Record::Begin(begin) = records.remove(0) else {
            let source = serde::de::Error::custom("the first record is not `begin`");
            return Err(Error::Json {
                path: path.into(),
                source,
            });
        };
        let file = OpenOptions::new().append(true).open(path);
        Ok(Some(Self {
            path: path.into(),
            file: file.map_err(Error::io(path))?,
            begin: *begin,
            records,
        }))
    }

    pub(crate) fn push(&mut self, record: Record) -> Result<()> {
        self.append(&record)?;
        self.records.push(record);
        Ok(())
    }

    fn append(&mut self, record: &Record) -> Result<()> {
        let mut line = serde_json::to_vec(record).map_err(|source| Error::Json {
            path: self.path.clone(),
            source,
        })?;
        line.push(b'\n');
        let written = self.file.write_all(&line);
        let written = written.and_then(|()| self.file.sync_data());
        written.map_err(Error::io(&self.path))
    }

    pub(crate) fn remove(self) -> Result<()> {
        files::remove(&self.path).map_err(Error::io(&self.path))?;
        files::sync_dir(self.path.parent().unwrap_or(&self.path));
        Ok(())
    }
}
