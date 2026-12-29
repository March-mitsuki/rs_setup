use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use same_file::Handle;

use crate::{Error, Result};

const NAME: &str = "lock";

/// Keeps a second installer for the same app out while this one works.
///
/// The system releases it when the process ends, however that happens.
#[derive(Debug)]
pub(crate) struct Lock {
    file: Option<File>,
    dir: PathBuf,
}

impl Lock {
    pub(crate) fn acquire(dir: &Path) -> Result<Self> {
        let path = dir.join(NAME);
        for _ in 0..100 {
            fs::create_dir_all(dir).map_err(Error::io(dir))?;
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path);
            let file = match file {
                Ok(file) => file,
                // The previous holder just removed the directory.
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(Error::io(path)(e)),
            };
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => return Err(Error::Busy),
                Err(TryLockError::Error(e)) => return Err(Error::io(path)(e)),
            }
            // The previous holder may have removed the file after we opened it.
            // Someone else could then lock a new one.
            if is_at(&file, &path).unwrap_or(false) {
                return Ok(Self {
                    file: Some(file),
                    dir: dir.into(),
                });
            }
        }
        Err(Error::Busy)
    }
}

fn is_at(file: &File, path: &Path) -> io::Result<bool> {
    Ok(Handle::from_file(file.try_clone()?)? == Handle::from_path(path)?)
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Leave nothing behind if the app is not installed.
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let only_lock = entries.flatten().all(|entry| entry.file_name() == NAME);
        if only_lock {
            let _ = fs::remove_file(self.dir.join(NAME));
        }
        if let Some(file) = self.file.take() {
            // Closing it is not enough while a process we just started still has
            // a copy of the handle.
            let _ = file.unlock();
        }
        if only_lock {
            let _ = fs::remove_dir(&self.dir);
            let _ = self.dir.parent().map(fs::remove_dir);
        }
    }
}
