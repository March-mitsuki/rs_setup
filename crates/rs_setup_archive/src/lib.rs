//! Unpacks archives that others published, so that `rs_setup` can install what is
//! in them. Only `.tar.gz` is supported for now.
//!
//! ```no_run
//! use rs_setup_core::{Definition, DirSource, Locations, Manifest, Options, Payload};
//! use rs_setup_core::{RelPath, Setup, Silent};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let locations = Locations::new("apps", "state");
//! # let (archive, work) = (std::path::Path::new("a"), std::path::Path::new("b"));
//! let top = RelPath::new("tool-1.0")?;
//! rs_setup_archive::unpack_tar_gz(archive, Some(&top), work, &mut Silent)?;
//! let version = semver::Version::new(1, 0, 0);
//! let manifest = Manifest::scan(work, "com.example.tool", version, &mut Silent)?;
//! let setup = Setup::new(
//!     Definition::new("com.example.tool", "Tool").plain_directory(),
//!     Payload::new(manifest, DirSource(work.into())),
//!     locations,
//! )?;
//! setup.install(&Options::default(), &mut Silent)?;
//! # Ok(())
//! # }
//! ```
//!
//! Nothing here says whether an archive can be trusted. Compare its hash with one
//! from a trusted place first, as downloading with `rs_setup_fetch` does.

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use flate2::read::MultiGzDecoder;
use rs_setup_core::{Error, Event, Observer, RelPath, Result};
use tar::EntryType;

const BUFFER: usize = 256 * 1024;

/// Unpacks a `.tar.gz` into the new directory `dir`. If this fails, what is there
/// so far stays.
///
/// With `top`, only the contents of this directory in the archive are unpacked.
/// Most archives have one that everything else is in.
///
/// An archive with something that would end up outside `dir` is refused, and so is
/// one with names that only work on some systems. Nothing but the files, whether
/// they are executable, directories and symlinks is kept.
pub fn unpack_tar_gz(
    archive: &Path,
    top: Option<&RelPath>,
    dir: &Path,
    observer: &mut dyn Observer,
) -> Result<()> {
    let file = File::open(archive).map_err(error(archive))?;
    let total = file.metadata().map_err(error(archive))?.len();
    let done = Cell::new(0);
    let counted = Counted {
        inner: file,
        done: &done,
    };
    let data = MultiGzDecoder::new(BufReader::with_capacity(BUFFER, counted));
    let mut tar = tar::Archive::new(data);
    fs::create_dir(dir).map_err(error(dir))?;

    let mut links = Vec::new();
    let mut found = false;
    for entry in tar.entries().map_err(error(archive))? {
        checkpoint(observer)?;
        let mut entry = entry.map_err(error(archive))?;
        let kind = entry.header().entry_type();
        if kind == EntryType::XGlobalHeader {
            continue;
        }
        let Some(path) = Name::of(&entry.path_bytes(), top).map_err(error(archive))? else {
            continue;
        };
        found = true;
        let Name::Inside(path) = path else {
            if kind.is_dir() {
                continue;
            }
            return Err(error(archive)(bad("is not a directory", top)));
        };
        let refuse = |problem: &str| error(archive)(bad(problem, Some(&path)));
        let full = path.under(dir);
        // There are no symlinks yet, so this stays inside.
        let parent = full.parent().unwrap_or(dir);
        fs::create_dir_all(parent).map_err(error(parent))?;
        match kind {
            EntryType::Directory => fs::create_dir_all(&full).map_err(error(&full))?,
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => {
                observer.on_event(Event::File(full.clone()));
                let mode = entry.header().mode().map_err(error(archive))?;
                let mut file = create(&full, mode & 0o111 != 0).map_err(error(&full))?;
                let size = entry.size();
                let mut data = vec![0; BUFFER];
                let mut written = 0;
                loop {
                    checkpoint(observer)?;
                    let read = entry.read(&mut data).map_err(error(archive))?;
                    if read == 0 {
                        break;
                    }
                    file.write_all(&data[..read]).map_err(error(&full))?;
                    written += read as u64;
                    let done = done.get();
                    observer.on_event(Event::Progress { done, total });
                }
                if written != size {
                    return Err(refuse("is cut off"));
                }
            }
            EntryType::Link => {
                let target = entry.link_name_bytes().unwrap_or_default();
                let target = Name::of(&target, top).map_err(error(archive))?;
                let Some(Name::Inside(target)) = target else {
                    return Err(refuse("links to something outside"));
                };
                // A copy, so that no file here changes with another one.
                let target = target.under(dir);
                if full.symlink_metadata().is_ok() {
                    return Err(refuse("is there twice"));
                }
                fs::copy(&target, &full).map_err(error(&target))?;
            }
            EntryType::Symlink => {
                let target = entry.link_name_bytes().unwrap_or_default();
                let target = str::from_utf8(&target).ok().map(ToOwned::to_owned);
                let target = target.filter(|target| path.contains_link(target));
                let target = target.ok_or_else(|| refuse("links to something outside"))?;
                links.push((path, target));
            }
            _ => return Err(refuse("is not a file, directory or symlink")),
        }
    }
    // Checks the end of the compressed data, which the last file may not reach.
    io::copy(&mut tar.into_inner(), &mut io::sink()).map_err(error(archive))?;
    if !found {
        return Err(error(archive)(bad("is not in it", top)));
    }

    // Last, so that nothing is written through them. Where one of them leads was
    // checked for the place it is at, so none may be inside another.
    let paths: HashSet<_> = links.iter().map(|(path, _)| path.clone()).collect();
    for (path, target) in links {
        checkpoint(observer)?;
        let above = path.as_str().match_indices('/');
        let mut above = above.map(|(end, _)| &path.as_str()[..end]);
        if above.any(|above| paths.iter().any(|link| link.as_str() == above)) {
            return Err(error(archive)(bad("is inside a symlink", Some(&path))));
        }
        let full = path.under(dir);
        symlink(&target, &full).map_err(error(&full))?;
    }
    Ok(())
}

enum Name {
    Top,
    Inside(RelPath),
}

impl Name {
    /// Returns `None` if it is not in `top`.
    fn of(path: &[u8], top: Option<&RelPath>) -> io::Result<Option<Self>> {
        let text = String::from_utf8_lossy(path);
        let invalid = || {
            let message = format!("{text:?} is not a path that can be used");
            io::Error::new(ErrorKind::InvalidData, message)
        };
        let path = str::from_utf8(path).map_err(|_| invalid())?;
        let mut path = path.strip_suffix('/').unwrap_or(path);
        while let Some(rest) = path.strip_prefix("./") {
            path = rest;
        }
        if path == "." {
            return Ok(top.is_none().then_some(Self::Top));
        }
        let path = RelPath::new(path).map_err(|_| invalid())?;
        let Some(top) = top else {
            return Ok(Some(Self::Inside(path)));
        };
        let Some(rest) = path.as_str().strip_prefix(top.as_str()) else {
            return Ok(None);
        };
        if rest.is_empty() {
            return Ok(Some(Self::Top));
        }
        let Some(rest) = rest.strip_prefix('/') else {
            return Ok(None);
        };
        RelPath::new(rest)
            .map(|path| Some(Self::Inside(path)))
            .map_err(|_| invalid())
    }
}

/// Counts what was read, to show how far this is.
struct Counted<'a> {
    inner: File,
    done: &'a Cell<u64>,
}

impl Read for Counted<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.done.set(self.done.get() + read as u64);
        Ok(read)
    }
}

fn checkpoint(observer: &mut dyn Observer) -> Result<()> {
    match observer.cancelled() {
        true => Err(Error::Cancelled),
        false => Ok(()),
    }
}

fn error(path: &Path) -> impl FnOnce(io::Error) -> Error {
    let path = PathBuf::from(path);
    move |source| Error::Io { path, source }
}

fn bad(problem: &str, path: Option<&RelPath>) -> io::Error {
    let path = path.map_or("the top", RelPath::as_str);
    io::Error::new(ErrorKind::InvalidData, format!("{path} {problem}"))
}

fn create(path: &Path, executable: bool) -> io::Result<File> {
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
fn symlink(target: &str, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_: &str, _: &Path) -> io::Result<()> {
    // Windows allows this only to administrators and in developer mode.
    Err(ErrorKind::Unsupported.into())
}
