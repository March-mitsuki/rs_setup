use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::{EntryKind, Error, Event, Observer, Payload, RelPath, Result};

const CHUNK: usize = 256 * 1024;

/// Writes the payload into the new directory `root` and the uninstaller to its
/// own place, checking every hash.
pub(crate) fn unpack(
    payload: &Payload,
    root: &Path,
    uninstaller: &Path,
    observer: &mut dyn Observer,
) -> Result<()> {
    let manifest = &payload.manifest;
    fs::create_dir(root).map_err(Error::io(root))?;
    for entry in &manifest.entries {
        if entry.kind == EntryKind::Dir {
            let path = entry.path.under(root);
            fs::create_dir(&path).map_err(Error::io(path))?;
        }
    }

    let total = manifest.size();
    let mut done = 0;
    let mut buffer = vec![0; CHUNK];
    let mut expected = manifest.files().peekable();
    payload.source.read(manifest, &mut |entry, contents| {
        if expected.next() != Some(entry) {
            return Err(damaged(&entry.path, "is out of order"));
        }
        let last = expected.peek().is_none();
        let EntryKind::File {
            size,
            sha256,
            executable,
        } = &entry.kind
        else {
            return Err(damaged(&entry.path, "is not a file"));
        };
        let path = if last && manifest.uninstaller.is_some() {
            uninstaller.to_path_buf()
        } else {
            entry.path.under(root)
        };
        observer.on_event(Event::File(path.clone()));
        let mut file = create(&path, *executable).map_err(Error::io(&path))?;
        let mut hasher = Sha256::new();
        let mut written = 0;
        loop {
            if observer.cancelled() {
                return Err(Error::Cancelled);
            }
            let read = contents.read(&mut buffer);
            let read = read.map_err(|e| damaged(&entry.path, &e.to_string()))?;
            if read == 0 {
                break;
            }
            written += read as u64;
            // Checked early, so that a bad payload cannot fill the disk.
            if written > *size {
                return Err(damaged(&entry.path, "is too long"));
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read]).map_err(Error::io(&path))?;
            done += read as u64;
            observer.on_event(Event::Progress { done, total });
        }
        if written != *size || hex(&hasher.finalize()) != *sha256 {
            return Err(damaged(&entry.path, "has the wrong contents"));
        }
        Ok(())
    })?;
    if let Some(entry) = expected.next() {
        return Err(damaged(&entry.path, "is missing"));
    }

    // Last, so that no file can be written through a symlink.
    for entry in &manifest.entries {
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

fn damaged(path: &RelPath, problem: &str) -> Error {
    Error::DamagedPayload(format!("{path} {problem}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn create(path: &Path, executable: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if executable { 0o755 } else { 0o644 });
    }
    #[cfg(not(unix))]
    let _ = executable;
    options.open(path)
}

#[cfg(unix)]
fn symlink(target: &str, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_: &str, _: &Path) -> std::io::Result<()> {
    // Windows allows this only to administrators and in developer mode.
    Err(std::io::ErrorKind::Unsupported.into())
}
