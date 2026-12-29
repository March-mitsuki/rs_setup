//! Packs files into installers. Runs on the developer's machine or in CI,
//! never on the user's.
//!
//! So far only [`scan`] exists. Still to come: compressing the payload,
//! attaching it to `setup.exe`, building the macOS installer app and `.dmg`,
//! and calling the project's own signing step in between.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path};

use rs_setup_core::{Entry, EntryKind, Manifest, RelPath};
use semver::Version;
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

/// Lists everything in `root`, which mirrors the install directory.
pub fn scan(root: &Path, app_id: impl Into<String>, version: Version) -> io::Result<Manifest> {
    let mut entries = Vec::new();
    for item in WalkDir::new(root).min_depth(1).sort_by_file_name() {
        let item = item?;
        let path = item.path().strip_prefix(root).map_err(io::Error::other)?;
        entries.push(Entry {
            path: portable(path)?,
            kind: kind(item.path(), path)?,
        });
    }
    Ok(Manifest {
        app_id: app_id.into(),
        version,
        entries,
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
        let target = fs::read_link(full)?;
        if escapes(path, &target) {
            return Err(invalid(path, "links to something outside the payload"));
        }
        let target = target.into_os_string().into_string();
        let target = target.map_err(|_| invalid(path, "links to a non-Unicode path"))?;
        return Ok(EntryKind::Symlink { target });
    }
    if !metadata.is_file() {
        return Err(invalid(path, "is not a file, directory or symlink"));
    }
    let (size, sha256) = hash(File::open(full)?)?;
    Ok(EntryKind::File {
        size,
        sha256,
        executable: is_executable(&metadata),
    })
}

/// Whether following `target` from `link` leaves the payload at any point.
fn escapes(link: &Path, target: &Path) -> bool {
    let mut depth = link.components().count() - 1;
    for part in target.components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return true,
        }
    }
    false
}

fn hash(mut file: impl Read) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut size = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    let hex = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((size, hex))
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
