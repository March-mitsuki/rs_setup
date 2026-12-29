//! The write-ahead log that makes a run undoable.
//!
//! Each record reaches the disk *before* the change it describes. A journal
//! found at startup therefore belongs to a run that crashed, and undoing its
//! records from last to first restores the previous state. Because the crash
//! may have come before the change itself, undoing has to tolerate a change
//! that never happened.
#![allow(dead_code)] // Used once `Plan::execute` is implemented.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::RelPath;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Record {
    /// First record of every journal.
    Begin { install_dir: PathBuf },
    /// A path that did not exist is about to be created.
    Create { path: RelPath },
    /// An existing path is about to be moved to `backup`, to be replaced or removed.
    Backup { path: RelPath, backup: PathBuf },
    /// An action is about to be applied.
    ApplyAction { id: String },
    /// The action succeeded and returned this value.
    ActionApplied {
        id: String,
        saved: serde_json::Value,
    },
    /// The receipt is written. From here on, finish cleaning up instead of undoing.
    Commit,
}
