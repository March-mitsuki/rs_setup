//! Small file system helpers.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Unlike `Path::exists`, also true for a broken symlink.
pub(crate) fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

pub(crate) fn is_empty_dir(path: &Path) -> bool {
    let is_dir = path.symlink_metadata().is_ok_and(|m| m.is_dir());
    is_dir && fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

/// Removes whatever is at `path`, without following a symlink there.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    let result = match path.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// The missing directories above `path`, outermost first.
pub(crate) fn missing_parents(path: &Path) -> Vec<PathBuf> {
    let missing = path.ancestors().skip(1).take_while(|dir| !exists(dir));
    let mut missing: Vec<_> = missing.map(Path::to_path_buf).collect();
    missing.reverse();
    missing
}

/// Removes directories listed outermost first, as long as they are empty.
pub(crate) fn remove_empty(dirs: &[PathBuf]) {
    for dir in dirs.iter().rev() {
        let _ = fs::remove_dir(dir);
    }
}

/// Makes a new or removed name in `dir` durable. Windows has no such call.
pub(crate) fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Whether the error means that something else is using the file.
pub(crate) fn is_blocked(error: &io::Error) -> bool {
    // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION
    let sharing = cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33));
    sharing
        || matches!(
            error.kind(),
            ErrorKind::PermissionDenied | ErrorKind::ResourceBusy
        )
}
