//! Which chunks are in the files that are installed now.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::chunk::{ChunkSize, chunks};
use crate::{Error, Event, Observer, Result, files};

/// The result of reading the installed files once. They can change afterwards,
/// so this only says where to look.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Installed {
    pub install_dir: PathBuf,
    pub chunk_size: ChunkSize,
    pub files: Vec<InstalledFile>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct InstalledFile {
    pub path: PathBuf,
    /// The hash and the size of each.
    pub chunks: Vec<(String, u32)>,
}

impl Installed {
    /// Reads everything in `install_dir`, and the files in `others`.
    ///
    /// Files that cannot be read are left out. What is in them is fetched
    /// instead, which is also how damaged disks are dealt with.
    pub(crate) fn scan(
        install_dir: &Path,
        others: Vec<PathBuf>,
        chunk_size: ChunkSize,
        observer: &mut dyn Observer,
    ) -> Result<Self> {
        let mut paths = others;
        list(install_dir, &mut paths);
        // Not for Windows to decide, so that every run does the same.
        paths.sort();
        let size = |path: &PathBuf| path.symlink_metadata().map_or(0, |m| m.len());
        let total = paths.iter().map(size).sum();
        let mut done = 0;
        let mut files = Vec::new();
        for path in paths {
            let end = done + size(&path);
            let mut read = || -> Result<io::Result<Vec<(String, u32)>>> {
                let file = match File::open(&path) {
                    Ok(file) => file,
                    Err(e) => return Ok(Err(e)),
                };
                let mut found = Vec::new();
                for chunk in chunks(file, chunk_size) {
                    if observer.cancelled() {
                        return Err(Error::Cancelled);
                    }
                    let chunk = match chunk {
                        Ok(chunk) => chunk,
                        Err(e) => return Ok(Err(e)),
                    };
                    let sha256 = files::hex(&Sha256::digest(&chunk));
                    found.push((sha256, chunk.len() as u32));
                    done = end.min(done + chunk.len() as u64);
                    observer.on_event(Event::Checking { done, total });
                }
                Ok(Ok(found))
            };
            if let Ok(chunks) = read()? {
                files.push(InstalledFile { path, chunks });
            }
            done = end;
        }
        Ok(Self {
            install_dir: install_dir.into(),
            chunk_size,
            files,
        })
    }
}

/// Adds the files in `dir`, without following symlinks.
fn list(dir: &Path, paths: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => list(&path, paths),
            // Others could not be written down.
            Ok(kind) if kind.is_file() && path.to_str().is_some() => paths.push(path),
            _ => {}
        }
    }
}
