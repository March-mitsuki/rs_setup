//! What was fetched for an installation that has not happened yet.
//!
//! Nothing in here is trusted. Chunks are checked when they are used, so
//! whatever happened to the cache, the worst case is fetching again.

use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use ruzstd::decoding::StreamingDecoder;
use sha2::{Digest, Sha256};

use crate::installed::Installed;
use crate::lock::Lock;
use crate::release::Chunk;
use crate::{Error, Release, Result, Runtime, files};

/// Nobody else uses the cache of this app while this exists.
#[derive(Debug)]
pub(crate) struct Cache {
    dir: PathBuf,
    /// Removes the directory with itself once it is empty.
    _lock: Lock,
}

impl Cache {
    pub(crate) fn open(dir: PathBuf) -> Result<Self> {
        let _lock = Lock::acquire(&dir)?;
        let chunks = dir.join("chunks");
        fs::create_dir_all(&chunks).map_err(Error::io(chunks))?;
        Ok(Self { dir, _lock })
    }

    /// Everything that is deleted after installing.
    pub(crate) fn contents(&self) -> [PathBuf; 5] {
        let [chunks, runtimes] = ["chunks", "runtimes"].map(|name| self.dir.join(name));
        let [installed, release] = [self.installed_path(), self.release_path()];
        [chunks, runtimes, installed, release, self.installer_dir()]
    }

    /// Only looks at the size, which is wrong if writing it was interrupted.
    pub(crate) fn has(&self, chunk: &Chunk) -> bool {
        let metadata = self.chunk_path(chunk).metadata();
        metadata.is_ok_and(|m| m.is_file() && m.len() == u64::from(chunk.packed_size))
    }

    /// Keeps a chunk as it is in the pack.
    pub(crate) fn add(&self, chunk: &Chunk, packed: &[u8]) -> Result<()> {
        let path = self.chunk_path(chunk);
        fs::write(&path, packed).map_err(Error::io(path))
    }

    pub(crate) fn load(&self, chunk: &Chunk) -> Result<Vec<u8>> {
        let path = self.chunk_path(chunk);
        let packed = match fs::read(&path) {
            Ok(packed) => packed,
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(Error::NotFetched),
            Err(e) => return Err(Error::io(path)(e)),
        };
        unpack_chunk(chunk, &packed).ok_or_else(|| {
            // Fetching again would take it for a good one.
            let _ = fs::remove_file(path);
            Error::NotFetched
        })
    }

    /// Deletes the chunks of other versions.
    pub(crate) fn keep_only(&self, release: &Release) -> Result<()> {
        let chunks = self.dir.join("chunks");
        let wanted: HashSet<_> = release.chunks.iter().map(|c| &*c.sha256).collect();
        for entry in fs::read_dir(&chunks).map_err(Error::io(&chunks))? {
            let entry = entry.map_err(Error::io(&chunks))?;
            let name = entry.file_name();
            if !name.to_str().is_some_and(|name| wanted.contains(name)) {
                files::remove(&entry.path()).map_err(Error::io(entry.path()))?;
            }
        }
        Ok(())
    }

    pub(crate) fn save_installed(&self, installed: &Installed) -> Result<()> {
        let path = self.installed_path();
        let json = serde_json::to_vec(installed).map_err(|source| Error::Json {
            path: path.clone(),
            source,
        })?;
        fs::write(&path, json).map_err(Error::io(path))
    }

    /// What [`save_installed`](Self::save_installed) was given, or nothing if it
    /// cannot be read.
    pub(crate) fn installed(&self) -> Option<Installed> {
        serde_json::from_slice(&fs::read(self.installed_path()).ok()?).ok()
    }

    /// Keeps a `.manifest` for the installer that is going to install it.
    pub(crate) fn save_release(&self, sealed: &[u8]) -> Result<()> {
        let path = self.release_path();
        fs::write(&path, sealed).map_err(Error::io(path))
    }

    /// What [`save_release`](Self::save_release) was given.
    pub(crate) fn release(&self) -> Result<Vec<u8>> {
        let path = self.release_path();
        fs::read(&path).map_err(|e| match e.kind() {
            ErrorKind::NotFound => Error::NotFetched,
            _ => Error::io(path)(e),
        })
    }

    /// Where the installer of an update goes.
    pub(crate) fn installer_dir(&self) -> PathBuf {
        self.dir.join("installer")
    }

    fn release_path(&self) -> PathBuf {
        self.dir.join("release.manifest")
    }

    /// Where the installer of a runtime goes.
    pub(crate) fn runtime_path(&self, runtime: &Runtime) -> PathBuf {
        let name = format!("{}{}", runtime.id, std::env::consts::EXE_SUFFIX);
        self.dir.join("runtimes").join(name)
    }

    fn installed_path(&self) -> PathBuf {
        self.dir.join("installed.json")
    }

    fn chunk_path(&self, chunk: &Chunk) -> PathBuf {
        self.dir.join("chunks").join(Path::new(&chunk.sha256))
    }
}

/// Returns `None` if it is not the right chunk.
pub(crate) fn unpack_chunk(chunk: &Chunk, packed: &[u8]) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity(chunk.size as usize);
    // One more than expected is enough to notice that there is too much.
    let limit = u64::from(chunk.size) + 1;
    let decoder = StreamingDecoder::new(packed).ok()?;
    decoder.take(limit).read_to_end(&mut data).ok()?;
    is_chunk(chunk, &data).then_some(data)
}

pub(crate) fn is_chunk(chunk: &Chunk, data: &[u8]) -> bool {
    data.len() == chunk.size as usize && files::hex(&Sha256::digest(data)) == chunk.sha256
}
