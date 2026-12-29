//! What the installer writes outside its own directories, such as shortcuts and
//! registry keys.
//!
//! Whatever was there before goes into the journal first, so undoing a change
//! means writing that back.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::files;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SystemItem {
    pub place: Place,
    pub content: Content,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Place {
    File(PathBuf),
    /// Below `HKEY_CURRENT_USER`.
    RegistryKey(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Content {
    File(Vec<u8>),
    RegistryKey(Key),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Key {
    /// Each with its type number.
    pub values: BTreeMap<String, (u32, Vec<u8>)>,
    pub keys: BTreeMap<String, Key>,
}

impl SystemItem {
    /// Whether another program has replaced what was written. Apps can take a
    /// URL scheme over from each other.
    pub(crate) fn taken_over(&self, now: &Content) -> bool {
        match (&self.content, now) {
            (Content::RegistryKey(ours), Content::RegistryKey(now)) => {
                let command = |key: &Key| key.keys.get("shell").cloned();
                command(ours).is_some() && command(ours) != command(now)
            }
            _ => false,
        }
    }
}

impl Place {
    /// For error messages.
    pub(crate) fn path(&self) -> PathBuf {
        match self {
            Self::File(path) => path.clone(),
            Self::RegistryKey(key) => Path::new("HKEY_CURRENT_USER").join(key),
        }
    }

    pub(crate) fn read(&self) -> io::Result<Option<Content>> {
        match self {
            Self::File(path) => match fs::read(path) {
                Ok(bytes) => Ok(Some(Content::File(bytes))),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            },
            #[cfg(windows)]
            Self::RegistryKey(key) => {
                Ok(crate::os::windows::read_key(key)?.map(Content::RegistryKey))
            }
            #[cfg(not(windows))]
            Self::RegistryKey(_) => Err(ErrorKind::Unsupported.into()),
        }
    }

    /// Replaces whatever is there. `None` removes it.
    pub(crate) fn write(&self, content: Option<&Content>) -> io::Result<()> {
        match (self, content) {
            (Self::File(path), None) => files::remove(path),
            (Self::File(path), Some(Content::File(bytes))) => fs::write(path, bytes),
            #[cfg(windows)]
            (Self::RegistryKey(key), None) => crate::os::windows::remove_key(key),
            #[cfg(windows)]
            (Self::RegistryKey(key), Some(Content::RegistryKey(content))) => {
                crate::os::windows::write_key(key, content)
            }
            _ => Err(ErrorKind::Unsupported.into()),
        }
    }
}
