use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use rs_setup_core::{Entry, EntryKind, Manifest, RelPath};
use semver::Version;
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

/// Lists everything in `root`, which becomes the install directory. On macOS
/// that is the `.app` itself.
pub fn scan(root: &Path, app_id: impl Into<String>, version: Version) -> io::Result<Manifest> {
    let mut entries = Vec::new();
    for item in WalkDir::new(root).min_depth(1).sort_by_file_name() {
        let item = item?;
        let path = item.path().strip_prefix(root).map_err(io::Error::other)?;
        entries.push(Entry {
            path: portable(path)?,
            component: None,
            kind: kind(item.path(), path)?,
        });
    }
    // Most Windows and macOS disks would take these for the same file.
    let mut names = HashSet::new();
    for entry in &entries {
        if !names.insert(entry.path.as_str().to_lowercase()) {
            let path = Path::new(entry.path.as_str());
            return Err(invalid(path, "differs from another path only in case"));
        }
    }
    Ok(Manifest {
        app_id: app_id.into(),
        version,
        components: Vec::new(),
        entries,
        uninstaller: None,
        uninstall_only: false,
    })
}

/// Like an entry from [`scan`], for a file that is not below the root.
pub(crate) fn scan_file(file: &Path, path: &str) -> io::Result<Entry> {
    let path = Path::new(path);
    Ok(Entry {
        path: portable(path)?,
        component: None,
        kind: kind(file, path)?,
    })
}

fn portable(path: &Path) -> io::Result<RelPath> {
    let parts: Option<Vec<_>> = path.iter().map(|part| part.to_str()).collect();
    let parts = parts.ok_or_else(|| invalid(path, "is not valid Unicode"))?;
    RelPath::new(parts.join("/")).map_err(|_| invalid(path, "has a name Windows cannot use"))
}

fn kind(full: &Path, path: &Path) -> io::Result<EntryKind> {
    let metadata = fs::symlink_metadata(full)?;
    if metadata.is_dir() {
        return Ok(EntryKind::Dir);
    }
    if metadata.is_symlink() {
        let target = fs::read_link(full)?.into_os_string().into_string();
        let target = target.map_err(|_| invalid(path, "links to a non-Unicode path"))?;
        if !portable(path)?.contains_link(&target) {
            return Err(invalid(path, "links to something outside the payload"));
        }
        return Ok(EntryKind::Symlink { target });
    }
    if !metadata.is_file() {
        return Err(invalid(path, "is not a file, directory or symlink"));
    }
    let (size, sha256) = hash_into(File::open(full)?, io::sink())?;
    Ok(EntryKind::File {
        size,
        sha256,
        executable: is_executable(&metadata),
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

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    false
}

fn invalid(path: &Path, problem: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{} {problem}", path.display()),
    )
}
