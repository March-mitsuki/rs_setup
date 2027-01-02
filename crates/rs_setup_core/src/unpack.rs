use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::cache::{Cache, is_chunk};
use crate::installed::Installed;
use crate::release::Chunk;
use crate::setup::Contents;
use crate::{
    Components, Entry, EntryKind, Error, Event, Observer, Payload, RelPath, Release, Result, files,
};

const CHUNK: usize = 256 * 1024;

/// Writes the files into the new directory `root` and the uninstaller to its
/// own place, checking every hash. A release takes what it can from the files
/// that are installed, and the rest from the cache.
pub(crate) fn unpack(
    contents: &Contents,
    components: &Components,
    cache: Option<&Cache>,
    install_dir: &Path,
    root: &Path,
    uninstaller: &Path,
    observer: &mut dyn Observer,
) -> Result<()> {
    let manifest = contents.manifest();
    fs::create_dir(root).map_err(Error::io(root))?;
    let entries = || {
        let entries = manifest.entries.iter();
        entries.filter(|entry| entry.is_wanted(components))
    };
    for entry in entries() {
        if entry.kind == EntryKind::Dir {
            let path = entry.path.under(root);
            fs::create_dir(&path).map_err(Error::io(path))?;
        }
    }

    let mut writer = Writer {
        observer,
        components,
        root,
        uninstaller,
        uninstaller_entry: manifest.uninstaller.as_ref(),
        done: 0,
        total: manifest.size_with(components),
    };
    match contents {
        Contents::Payload(payload) => from_payload(payload, &mut writer)?,
        Contents::Release(release) => {
            let cache = cache.ok_or(Error::NotFetched)?;
            from_release(release, cache, install_dir, &mut writer)?;
        }
    }

    // Last, so that no file can be written through a symlink.
    for entry in entries() {
        if let EntryKind::Symlink { target } = &entry.kind {
            if !entry.path.contains_link(target) {
                return Err(damaged(&entry.path, "links to something outside"));
            }
            let path = entry.path.under(root);
            symlink(target, &path).map_err(Error::io(path))?;
        }
    }
    Ok(())
}

/// Writes a part of a release into the new directory `root`. Its paths do not have
/// to be the ones it will have in the install directory.
pub(crate) fn unpack_part(
    part: Release,
    cache: &Cache,
    install_dir: &Path,
    root: &Path,
    observer: &mut dyn Observer,
) -> Result<()> {
    unpack(
        &Contents::Release(Box::new(part)),
        &Components::new(),
        Some(cache),
        install_dir,
        root,
        // There is none.
        root,
        observer,
    )
}

fn from_payload(payload: &Payload, writer: &mut Writer<'_>) -> Result<()> {
    let manifest = &payload.manifest;
    let mut expected = manifest.files();
    payload.source.read(manifest, &mut |entry, contents| {
        // From here on the manifest's own, which the source may have copied.
        let given = entry;
        let entry = expected.next().filter(|expected| *expected == given);
        let entry = entry.ok_or_else(|| damaged(&given.path, "is out of order"))?;
        if !entry.is_wanted(writer.components) {
            return Ok(());
        }
        writer.write(entry, &mut |data| {
            data.resize(CHUNK, 0);
            let read = contents.read(data);
            let read = read.map_err(|e| damaged(&entry.path, &e.to_string()))?;
            data.truncate(read);
            Ok(())
        })
    })?;
    match expected.next() {
        Some(entry) => Err(damaged(&entry.path, "is missing")),
        None => Ok(()),
    }
}

fn from_release(
    release: &Release,
    cache: &Cache,
    install_dir: &Path,
    writer: &mut Writer<'_>,
) -> Result<()> {
    let installed = cache.installed();
    let installed =
        installed.filter(|i| i.install_dir == install_dir && i.chunk_size == release.chunk_size);
    let mut sources = Sources::new(cache, installed.as_ref());
    let files = release.manifest.files().zip(&release.files);
    for (entry, chunks) in files.filter(|(entry, _)| entry.is_wanted(writer.components)) {
        let mut chunks = chunks.iter().map(|i| &release.chunks[*i as usize]);
        let old = entry.path.under(install_dir);
        // The uninstaller is a copy, because it may be the program that is
        // running, and Windows does not delete one of those under any name.
        if !writer.is_uninstaller(entry) && sources.is_unchanged(&old, chunks.clone()) {
            writer.take_over(entry, &old)?;
            continue;
        }
        writer.write(entry, &mut |data| {
            data.clear();
            if let Some(chunk) = chunks.next() {
                *data = sources.load(chunk)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// Where the chunks of a release come from.
struct Sources<'a> {
    cache: &'a Cache,
    files: HashMap<&'a Path, &'a [(String, u32)]>,
    /// The file and the offset of every installed chunk.
    chunks: HashMap<&'a str, (&'a Path, u64)>,
    /// The chunks of a file mostly come from the same one.
    open: Option<(&'a Path, File)>,
}

impl<'a> Sources<'a> {
    fn new(cache: &'a Cache, installed: Option<&'a Installed>) -> Self {
        let mut files = HashMap::new();
        let mut chunks = HashMap::new();
        for file in installed.into_iter().flat_map(|i| &i.files) {
            files.insert(&*file.path, &*file.chunks);
            let mut offset = 0;
            for (sha256, size) in &file.chunks {
                chunks.insert(&**sha256, (&*file.path, offset));
                offset += u64::from(*size);
            }
        }
        Self {
            cache,
            files,
            chunks,
            open: None,
        }
    }

    fn is_unchanged<'c>(&self, old: &Path, new: impl Iterator<Item = &'c Chunk>) -> bool {
        let old = self.files.get(old);
        old.is_some_and(|old| {
            old.iter()
                .map(|(sha256, _)| sha256)
                .eq(new.map(|c| &c.sha256))
        })
    }

    fn load(&mut self, chunk: &Chunk) -> Result<Vec<u8>> {
        let Some(&(path, offset)) = self.chunks.get(&*chunk.sha256) else {
            return self.cache.load(chunk);
        };
        let mut read = || {
            let file = match &mut self.open {
                Some((open, file)) if *open == path => file,
                open => &mut open.insert((path, File::open(path)?)).1,
            };
            file.seek(SeekFrom::Start(offset))?;
            let mut data = vec![0; chunk.size as usize];
            file.read_exact(&mut data)?;
            Ok(data)
        };
        let data = read().map_err(|e| unreadable(path, e))?;
        if !is_chunk(chunk, &data) {
            return Err(Error::InstalledFileChanged(path.into()));
        }
        Ok(data)
    }
}

/// An error from a file that was readable when it was scanned.
fn unreadable(path: &Path, error: io::Error) -> Error {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::UnexpectedEof => Error::InstalledFileChanged(path.into()),
        _ => Error::io(path)(error),
    }
}

struct Writer<'a> {
    observer: &'a mut dyn Observer,
    components: &'a Components,
    root: &'a Path,
    uninstaller: &'a Path,
    uninstaller_entry: Option<&'a Entry>,
    done: u64,
    total: u64,
}

impl Writer<'_> {
    fn is_uninstaller(&self, entry: &Entry) -> bool {
        // Not by comparing them, because the app may have the same file.
        self.uninstaller_entry
            .is_some_and(|uninstaller| std::ptr::eq(uninstaller, entry))
    }

    fn path(&self, entry: &Entry) -> PathBuf {
        if self.is_uninstaller(entry) {
            self.uninstaller.into()
        } else {
            entry.path.under(self.root)
        }
    }

    /// Writes a file from what `next` gives out, until that is empty.
    fn write(
        &mut self,
        entry: &Entry,
        next: &mut dyn FnMut(&mut Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        let path = self.path(entry);
        let EntryKind::File { executable, .. } = entry.kind else {
            return Err(damaged(&entry.path, "is not a file"));
        };
        self.observer.on_event(Event::File(path.clone()));
        let mut file = create(&path, executable).map_err(Error::io(&path))?;
        let right = self.check(entry, next, &mut |data| {
            file.write_all(data).map_err(Error::io(&path))
        })?;
        if !right {
            return Err(damaged(&entry.path, "has the wrong contents"));
        }
        Ok(())
    }

    /// Uses an installed file that stays the same.
    fn take_over(&mut self, entry: &Entry, old: &Path) -> Result<()> {
        let path = self.path(entry);
        let EntryKind::File { executable, .. } = entry.kind else {
            return Err(damaged(&entry.path, "is not a file"));
        };
        self.observer.on_event(Event::File(path.clone()));
        link_or_copy(old, &path, executable).map_err(|e| unreadable(old, e))?;
        // Read at the new place, so that this also covers the copying.
        let mut file = File::open(&path).map_err(Error::io(&path))?;
        let next = &mut |data: &mut Vec<u8>| {
            data.resize(CHUNK, 0);
            let read = file.read(data).map_err(Error::io(&path))?;
            data.truncate(read);
            Ok(())
        };
        if !self.check(entry, next, &mut |_| Ok(()))? {
            return Err(Error::InstalledFileChanged(old.into()));
        }
        Ok(())
    }

    /// Returns whether what `next` gives out is what the manifest says.
    fn check(
        &mut self,
        entry: &Entry,
        next: &mut dyn FnMut(&mut Vec<u8>) -> Result<()>,
        write: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<bool> {
        let EntryKind::File { size, sha256, .. } = &entry.kind else {
            return Ok(false);
        };
        let mut hasher = Sha256::new();
        let mut written = 0;
        let mut data = Vec::new();
        loop {
            if self.observer.cancelled() {
                return Err(Error::Cancelled);
            }
            next(&mut data)?;
            if data.is_empty() {
                break;
            }
            written += data.len() as u64;
            // Checked early, so that a bad payload cannot fill the disk.
            if written > *size {
                return Ok(false);
            }
            hasher.update(&data);
            write(&data)?;
            self.done += data.len() as u64;
            self.observer.on_event(Event::Progress {
                done: self.done,
                total: self.total,
            });
        }
        Ok(written == *size && files::hex(&hasher.finalize()) == *sha256)
    }
}

fn damaged(path: &RelPath, problem: &str) -> Error {
    Error::DamagedPayload(format!("{path} {problem}"))
}

/// Gives the file a second name where that is possible. Otherwise it is copied,
/// which macOS and some Linux file systems do without copying the contents.
fn link_or_copy(old: &Path, new: &Path, executable: bool) -> io::Result<()> {
    if cfg!(windows) && fs::hard_link(old, new).is_ok() {
        return Ok(());
    }
    fs::copy(old, new)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(new, fs::Permissions::from_mode(mode(executable)))?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    Ok(())
}

#[cfg(unix)]
fn mode(executable: bool) -> u32 {
    if executable { 0o755 } else { 0o644 }
}

fn create(path: &Path, executable: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode(executable));
    }
    #[cfg(not(unix))]
    let _ = executable;
    options.open(path)
}

#[cfg(unix)]
fn symlink(target: &str, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_: &str, _: &Path) -> io::Result<()> {
    // Windows allows this only to administrators and in developer mode.
    Err(ErrorKind::Unsupported.into())
}
