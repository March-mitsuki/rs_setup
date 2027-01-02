use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use rs_setup_core::{Entry, EntryKind, Error, Manifest, RelPath, Silent};
use semver::Version;
use sha2::{Digest, Sha256};

/// Lists everything in `root`, which becomes the install directory. On macOS
/// that is the `.app` itself.
pub fn scan(root: &Path, app_id: impl Into<String>, version: Version) -> io::Result<Manifest> {
    Manifest::scan(root, app_id, version, &mut Silent).map_err(|error| match error {
        Error::Io { path, source } => {
            io::Error::new(source.kind(), format!("{}: {source}", path.display()))
        }
        error => io::Error::other(error),
    })
}

/// Like an entry from [`scan`], for a file that is not below the root.
pub(crate) fn scan_file(file: &Path, path: &str) -> io::Result<Entry> {
    let (size, sha256) = hash_into(File::open(file)?, io::sink())?;
    Ok(Entry {
        path: RelPath::new(path).map_err(io::Error::other)?,
        component: None,
        kind: EntryKind::File {
            size,
            sha256,
            executable: cfg!(unix),
        },
    })
}

/// Copies a file and returns its size and hash.
pub(crate) fn hash_into(mut file: impl Read, mut out: impl Write) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut size = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        out.write_all(&buffer[..read])?;
        size += read as u64;
    }
    Ok((size, hex(&hasher.finalize())))
}

/// Fails if what was read is not what the manifest says.
pub(crate) fn check_unchanged(entry: &Entry, size: u64, sha256: &str) -> io::Result<()> {
    match &entry.kind {
        EntryKind::File {
            size: s, sha256: h, ..
        } if *s == size && *h == sha256 => Ok(()),
        _ => {
            let message = format!("{} changed while it was packed", entry.path);
            Err(io::Error::new(io::ErrorKind::InvalidData, message))
        }
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
