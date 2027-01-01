use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::system::SystemItem;
use crate::{Components, Error, Result, files};

/// What is installed. It is written last, so having one means the installation
/// succeeded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub app_id: String,
    pub version: Version,
    pub install_dir: PathBuf,
    /// In the order they were applied.
    pub actions: Vec<ActionRecord>,
    /// Actions of earlier versions that still have to be reverted.
    pub retired: Vec<ActionRecord>,
    /// What was written to the rest of the system, such as shortcuts.
    pub(crate) system: Vec<SystemItem>,
    /// Which components are installed and which are not.
    #[serde(default)]
    pub components: Components,
    /// The shortcuts the user did not want.
    #[cfg(windows)]
    #[serde(default)]
    pub declined_shortcuts: Vec<crate::os::windows::Shortcut>,
    /// Directories the installer created above `install_dir`, outermost first.
    pub parents: Vec<PathBuf>,
    /// Identifies the run that wrote this receipt.
    pub(crate) run: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRecord {
    pub id: String,
    /// What the action returned.
    pub saved: Value,
}

impl Receipt {
    /// What the action with this id returned.
    pub fn saved(&self, id: &str) -> Option<&Value> {
        let mut records = self.actions.iter().chain(&self.retired);
        records.find(|record| record.id == id).map(|r| &r.saved)
    }

    /// Returns `None` if there is no receipt at `path`.
    pub(crate) fn load(path: &Path) -> Result<Option<Self>> {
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

    /// Replaces the receipt at `path` in one step, so being killed leaves either
    /// the old one or the new one.
    pub(crate) fn save(&self, path: &Path) -> Result<()> {
        let dir = path.parent().unwrap_or(Path::new("."));
        let json = serde_json::to_vec_pretty(self).map_err(|source| Error::Json {
            path: path.into(),
            source,
        })?;
        // A fixed name, so that a killed run leaves at most one and it is reused.
        let temporary = path.with_extension("tmp");
        let mut file = fs::File::create(&temporary).map_err(Error::io(&temporary))?;
        let written = file.write_all(&json).and_then(|()| file.sync_all());
        written.map_err(Error::io(&temporary))?;
        drop(file);
        fs::rename(&temporary, path).map_err(Error::io(path))?;
        files::sync_dir(dir);
        Ok(())
    }
}
