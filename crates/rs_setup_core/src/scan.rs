//! Makes the manifest of a directory.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::Path;

use semver::Version;

use crate::fetch::checkpoint;
use crate::{Entry, EntryKind, Error, Manifest, Observer, RelPath, Result, files};

impl Manifest {
    /// Lists everything in `root`, which becomes the install directory. Together
    /// with [`DirSource`](crate::DirSource) this installs files that
    /// `rs_setup_bundle` did not pack.
    pub fn scan(
        root: &Path,
        app_id: impl Into<String>,
        version: Version,
        observer: &mut dyn Observer,
    ) -> Result<Self> {
        let mut entries = Vec::new();
        list(root, None, &mut entries, observer)?;
        // Most Windows and macOS disks would take these for the same file.
        let mut names = HashSet::new();
        for entry in &entries {
            if !names.insert(entry.path.as_str().to_lowercase()) {
                let path = Path::new(entry.path.as_str());
                return Err(invalid(path, "differs from another path only in case"));
            }
        }
        Ok(Self {
            app_id: app_id.into(),
            version,
            components: Vec::new(),
            entries,
            uninstaller: None,
            uninstall_only: false,
        })
    }
}

/// Parents come before their children.
fn list(
    root: &Path,
    dir: Option<&RelPath>,
    entries: &mut Vec<Entry>,
    observer: &mut dyn Observer,
) -> Result<()> {
    let full = dir.map_or(root.to_path_buf(), |dir| dir.under(root));
    let mut items = Vec::new();
    for item in fs::read_dir(&full).map_err(Error::io(&full))? {
        items.push(item.map_err(Error::io(&full))?.file_name());
    }
    items.sort();
    for name in items {
        checkpoint(observer)?;
        let shown = full.join(&name);
        let name = name.to_str();
        let name = name.ok_or_else(|| invalid(&shown, "is not valid Unicode"))?;
        let path = match dir {
            Some(dir) => format!("{dir}/{name}"),
            None => name.to_owned(),
        };
        let path = RelPath::new(path);
        let path = path.map_err(|_| invalid(&shown, "has a name Windows cannot use"))?;
        let kind = kind(&shown, &path, observer)?;
        let is_dir = kind == EntryKind::Dir;
        entries.push(Entry {
            path: path.clone(),
            component: None,
            kind,
        });
        if is_dir {
            list(root, Some(&path), entries, observer)?;
        }
    }
    Ok(())
}

fn kind(full: &Path, path: &RelPath, observer: &mut dyn Observer) -> Result<EntryKind> {
    let metadata = fs::symlink_metadata(full).map_err(Error::io(full))?;
    if metadata.is_dir() {
        return Ok(EntryKind::Dir);
    }
    if metadata.is_symlink() {
        let target = fs::read_link(full).map_err(Error::io(full))?;
        let target = target.into_os_string().into_string();
        let target = target.map_err(|_| invalid(full, "links to a non-Unicode path"))?;
        if !path.contains_link(&target) {
            return Err(invalid(full, "links to something outside"));
        }
        return Ok(EntryKind::Symlink { target });
    }
    if !metadata.is_file() {
        return Err(invalid(full, "is not a file, directory or symlink"));
    }
    let mut file = File::open(full).map_err(Error::io(full))?;
    let hash = files::hash(&mut file, || checkpoint(observer));
    Ok(EntryKind::File {
        size: metadata.len(),
        sha256: hash.map_err(Error::io(full))??,
        executable: is_executable(&metadata),
    })
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    false
}

fn invalid(path: &Path, problem: &str) -> Error {
    Error::io(path)(io::Error::new(ErrorKind::InvalidData, problem))
}
