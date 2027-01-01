//! Small file system helpers.

use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Unlike `Path::exists`, also true for a broken symlink.
pub(crate) fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

pub(crate) fn is_empty_dir(path: &Path) -> bool {
    let is_dir = path.symlink_metadata().is_ok_and(|m| m.is_dir());
    is_dir && fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Calls `pause` between parts, which can stop it.
pub(crate) fn hash<E>(
    file: &mut impl Read,
    mut pause: impl FnMut() -> Result<(), E>,
) -> io::Result<Result<String, E>> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        if let Err(stop) = pause() {
            return Ok(Err(stop));
        }
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(Ok(hex(&hasher.finalize())));
        }
        hasher.update(&buffer[..read]);
    }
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

/// Swaps two directories in one step. Returns `false` if the disk cannot do it.
#[cfg(target_os = "macos")]
pub(crate) fn swap(a: &Path, b: &Path) -> io::Result<bool> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both are valid C strings that outlive the call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS) => Ok(false),
        _ => Err(error),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn inode(path: &Path) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(path.symlink_metadata()?.ino())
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
