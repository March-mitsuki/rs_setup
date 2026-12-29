use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{Error, RelPath, Result};

/// What an installation put on the system. Upgrades and uninstalls remove only
/// what is listed here, so files the app or its user created are safe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub app_id: String,
    pub version: Version,
    pub install_dir: PathBuf,
    /// Parents come before their children.
    pub paths: Vec<RelPath>,
    /// In the order they were applied.
    pub actions: Vec<ActionRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRecord {
    pub id: String,
    /// What the action returned, for reverting it.
    pub saved: serde_json::Value,
}

impl Receipt {
    /// Returns `None` if there is no receipt at `path`.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Error::io(path)(e)),
        };
        let receipt = serde_json::from_slice(&bytes).map_err(|source| Error::Json {
            path: path.into(),
            source,
        })?;
        Ok(Some(receipt))
    }

    /// Replaces the receipt at `path` in one step, so a crash leaves either the
    /// old one or the new one.
    pub fn save(&self, path: &Path) -> Result<()> {
        let dir = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir).map_err(Error::io(dir))?;
        let json = serde_json::to_vec_pretty(self).map_err(|source| Error::Json {
            path: path.into(),
            source,
        })?;
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(Error::io(dir))?;
        file.write_all(&json).map_err(Error::io(path))?;
        file.as_file().sync_all().map_err(Error::io(path))?;
        file.persist(path).map_err(|e| Error::io(path)(e.error))?;
        Ok(())
    }
}
