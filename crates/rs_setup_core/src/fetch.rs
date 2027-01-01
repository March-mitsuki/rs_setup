//! Gets what a [`Release`](crate::Release) needs and is not there yet.
//!
//! Only the cache is written, so this can happen while the app is running and
//! be stopped at any time. What has arrived stays there.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cache::{Cache, unpack_chunk};
use crate::installed::Installed;
use crate::release::{Chunk, is_sha256};
use crate::setup::Contents;
use crate::{Error, Event, Observer, Plan, RelPath, Release, Result, files};

/// Asking for two chunks at once saves a round trip, which is worth this many
/// bytes between them that nobody needs.
const GAP: u64 = 64 * 1024;
/// Longer parts are split, so that several connections have something to do.
const LONGEST: u64 = 8 * 1024 * 1024;
const BUFFER: usize = 64 * 1024;

/// Downloads what is missing. `rs_setup_fetch` has one for HTTP.
pub trait Fetcher: fmt::Debug + Send + Sync {
    /// Gives every request of `fetch` what it asks for.
    ///
    /// It should return soon after [`Observer::cancelled`] says so, and stop
    /// downloading for as long as [`Observer::paused`] does.
    fn fetch(&self, fetch: Fetch, observer: &mut dyn Observer) -> Result<()>;
}

/// A file on a server that is downloaded as a whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    pub url: String,
    pub size: u64,
    /// Lowercase hex. It is only worth something if it comes from a place that
    /// can be trusted.
    pub sha256: String,
}

/// What has to be downloaded, for example before a plan can be executed.
///
/// Drop it, and every [`Request`] from it, before executing the plan. Until
/// then the cache is in use.
#[derive(Debug, Default)]
pub struct Fetch {
    requests: Vec<Request>,
    size: u64,
}

/// A part of a file on the server that has to be downloaded.
///
/// Each can be given to another thread. If [`receive`](Self::receive) fails, the
/// request becomes the part that is still missing, so it can be sent again.
#[derive(Debug)]
pub struct Request {
    source: RequestSource,
    offset: u64,
    end: u64,
    target: Target,
    progress: Arc<Progress>,
}

/// Where a [`Request`] has to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestSource {
    /// A file next to the release's own.
    Pack(RelPath),
    Url(String),
}

impl fmt::Display for RequestSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pack(pack) => pack.fmt(f),
            Self::Url(url) => url.fmt(f),
        }
    }
}

#[derive(Debug)]
enum Target {
    Chunks {
        /// In the order they are in the pack.
        chunks: VecDeque<Chunk>,
        cache: Arc<Cache>,
    },
    /// Written to a file next to it until it is complete.
    File {
        path: PathBuf,
        sha256: String,
        /// Set if the file is in it, which keeps it locked.
        _cache: Option<Arc<Cache>>,
    },
}

#[derive(Debug, Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
}

impl Progress {
    fn add(&self, bytes: u64, observer: &mut dyn Observer) {
        let done = self.done.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let total = self.total.load(Ordering::Relaxed);
        observer.on_event(Event::Fetching { done, total });
    }

    /// For what has to be downloaded again.
    fn take_back(&self, bytes: u64) {
        self.done.fetch_sub(bytes, Ordering::Relaxed);
    }
}

impl Plan<'_> {
    /// Finds out what has to be downloaded. For that it reads every installed
    /// file, which takes a while if there are many.
    ///
    /// An installer with a [`Payload`](crate::Payload) only needs the
    /// [`Runtime`](crate::Runtime)s that are missing.
    pub fn fetch(&self, observer: &mut dyn Observer) -> Result<Fetch> {
        if let Some(conflict) = self.conflicts.first() {
            return Err(Error::Conflict(conflict.clone()));
        }
        let setup = self.setup;
        let mut fetch = Fetch::default();
        let runtimes = setup.missing_runtimes();
        let release = match &setup.contents {
            Contents::Release(release) => Some(release),
            Contents::Payload(_) if runtimes.is_empty() => return Ok(fetch),
            Contents::Payload(_) => None,
        };
        let cache = Arc::new(Cache::open(setup.cache_dir())?);
        let progress = Arc::default();
        for runtime in runtimes {
            let path = cache.runtime_path(runtime);
            let cache = Some(cache.clone());
            fetch.add_file(runtime.download.clone(), path, cache, &progress, observer)?;
        }
        if let Some(release) = release {
            self.fetch_release(release, &cache, &progress, &mut fetch, observer)?;
        }
        fetch.announce(observer);
        Ok(fetch)
    }

    fn fetch_release(
        &self,
        release: &Release,
        cache: &Arc<Cache>,
        progress: &Arc<Progress>,
        fetch: &mut Fetch,
        observer: &mut dyn Observer,
    ) -> Result<()> {
        let setup = self.setup;
        let mut others = setup.uninstallers();
        others.extend(setup.program.clone());
        let installed = Installed::scan(&self.install_dir, others, release.chunk_size, observer)?;
        checkpoint(observer)?;
        cache.save_installed(&installed)?;
        checkpoint(observer)?;
        cache.keep_only(release)?;
        checkpoint(observer)?;

        let chunks = installed.files.iter().flat_map(|file| &file.chunks);
        let there: HashSet<_> = chunks.map(|(sha256, _)| &**sha256).collect();
        let wanted = release.manifest.files().zip(&release.files);
        let wanted = wanted.filter(|(entry, _)| entry.is_wanted(&self.components));
        // A set, because files can share chunks.
        let wanted: BTreeSet<_> = wanted.flat_map(|(_, chunks)| chunks).collect();
        let wanted = wanted.into_iter().map(|i| &release.chunks[*i as usize]);
        let missing = wanted.filter(|c| !there.contains(&*c.sha256) && !cache.has(c));
        for range in merge(missing.cloned().collect()) {
            fetch.add(Request {
                source: RequestSource::Pack(release.packs[range.pack as usize].clone()),
                offset: range.offset,
                end: range.end,
                target: Target::Chunks {
                    chunks: range.chunks,
                    cache: cache.clone(),
                },
                progress: progress.clone(),
            });
        }
        Ok(())
    }
}

impl Fetch {
    /// Downloads files to places of your own, for which no installer is needed.
    ///
    /// Until a file is complete and its hash is right, it has `.part` at the end
    /// of its name. Downloading goes on from there if it was stopped. A complete
    /// file that is already there is not downloaded again.
    pub fn files(
        files: impl IntoIterator<Item = (Download, PathBuf)>,
        observer: &mut dyn Observer,
    ) -> Result<Self> {
        let mut fetch = Self::default();
        let progress = Arc::default();
        for (download, path) in files {
            fetch.add_file(download, path, None, &progress, observer)?;
        }
        fetch.announce(observer);
        Ok(fetch)
    }

    fn add_file(
        &mut self,
        download: Download,
        path: PathBuf,
        cache: Option<Arc<Cache>>,
        progress: &Arc<Progress>,
        observer: &mut dyn Observer,
    ) -> Result<()> {
        let Download { url, size, sha256 } = download;
        if !is_sha256(&sha256) {
            return Err(Error::WrongContents(url));
        }
        checkpoint(observer)?;
        if has_hash(&path, size, &sha256, observer)? {
            return Ok(());
        }
        let part = part(&path);
        let offset = part.metadata().map_or(0, |m| m.len());
        let mut request = Request {
            source: RequestSource::Url(url),
            offset: offset.min(size),
            end: size,
            target: Target::File {
                path,
                sha256,
                _cache: cache,
            },
            progress: progress.clone(),
        };
        // It may have been stopped just before the end. If what is there turns
        // out to be wrong, it is removed. Empty files need no server.
        if request.size() == 0 {
            match request.receive(&mut io::empty(), observer) {
                Err(Error::WrongContents(_)) if size > 0 => {}
                result => return result,
            }
        }
        self.add(request);
        Ok(())
    }

    fn add(&mut self, request: Request) {
        self.size += request.size();
        request.progress.total.store(self.size, Ordering::Relaxed);
        self.requests.push(request);
    }

    /// It can take a while until the first bytes arrive.
    fn announce(&self, observer: &mut dyn Observer) {
        if self.size > 0 {
            let total = self.size;
            observer.on_event(Event::Fetching { done: 0, total });
        }
    }

    /// How many bytes there are to download.
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }

    pub fn into_requests(self) -> Vec<Request> {
        self.requests
    }

    /// Takes everything from a directory with the files to upload, for example
    /// on a network drive.
    pub fn copy_from(self, dir: &Path, observer: &mut dyn Observer) -> Result<()> {
        for mut request in self.requests {
            checkpoint(observer)?;
            let RequestSource::Pack(pack) = &request.source else {
                return Err(Error::NoFetcher);
            };
            let path = pack.under(dir);
            let mut file = File::open(&path).map_err(Error::io(&path))?;
            let start = SeekFrom::Start(request.offset);
            file.seek(start).map_err(Error::io(path))?;
            request.receive(&mut file, observer)?;
        }
        Ok(())
    }
}

impl Request {
    pub fn source(&self) -> &RequestSource {
        &self.source
    }

    /// Where the part starts.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// How long the part is. It is 0 once everything has been received.
    pub fn size(&self) -> u64 {
        self.end - self.offset
    }

    /// Asks for the whole file instead of the rest, for servers that only give
    /// out whole files. Returns `false` if only a part of the file is wanted.
    pub fn restart(&mut self) -> bool {
        if let Target::File { .. } = self.target {
            self.progress
                .total
                .fetch_add(self.offset, Ordering::Relaxed);
            self.offset = 0;
        }
        self.offset == 0
    }

    /// Reads exactly the part this asks for. Everything is checked, and kept as
    /// soon as it has arrived.
    pub fn receive(&mut self, contents: &mut dyn Read, observer: &mut dyn Observer) -> Result<()> {
        match &self.target {
            Target::Chunks { .. } => self.receive_chunks(contents, observer),
            Target::File { .. } => self.receive_file(contents, observer),
        }
    }

    fn receive_chunks(
        &mut self,
        contents: &mut dyn Read,
        observer: &mut dyn Observer,
    ) -> Result<()> {
        let Target::Chunks { chunks, cache } = &mut self.target else {
            return Ok(());
        };
        let mut packed = Vec::new();
        while let Some(chunk) = chunks.front() {
            let end = chunk.offset + u64::from(chunk.packed_size);
            let gap = chunk.offset - self.offset;
            let wanted = end - self.offset;
            packed.clear();
            let mut receive = || {
                while (packed.len() as u64) < wanted {
                    checkpoint(observer)?;
                    let before = packed.len() as u64;
                    read_some(contents, wanted - before, &mut packed, &self.source)?;
                    self.progress.add(packed.len() as u64 - before, observer);
                }
                let packed = &packed[gap as usize..];
                if unpack_chunk(chunk, packed).is_none() {
                    return Err(Error::WrongContents(self.source.to_string()));
                }
                cache.add(chunk, packed)
            };
            if let Err(error) = receive() {
                self.progress.take_back(packed.len() as u64);
                return Err(error);
            }
            chunks.pop_front();
            self.offset = end;
            checkpoint(observer)?;
        }
        Ok(())
    }

    fn receive_file(&mut self, contents: &mut dyn Read, observer: &mut dyn Observer) -> Result<()> {
        let Target::File { path, .. } = &self.target else {
            return Ok(());
        };
        let part = part(path);
        if let Some(dir) = part.parent() {
            fs::create_dir_all(dir).map_err(Error::io(dir))?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&part);
        let mut file = file.map_err(Error::io(&part))?;
        let start = SeekFrom::Start(self.offset);
        file.set_len(self.offset)
            .and_then(|()| file.seek(start))
            .map_err(Error::io(&part))?;
        let mut data = Vec::new();
        while self.offset < self.end {
            checkpoint(observer)?;
            data.clear();
            read_some(contents, self.end - self.offset, &mut data, &self.source)?;
            file.write_all(&data).map_err(Error::io(&part))?;
            self.offset += data.len() as u64;
            self.progress.add(data.len() as u64, observer);
        }
        drop(file);
        self.complete(observer)
    }

    /// Checks a file that was received and gives it its name.
    fn complete(&mut self, observer: &mut dyn Observer) -> Result<()> {
        let Target::File { path, sha256, .. } = &self.target else {
            return Ok(());
        };
        let part = part(path);
        if !has_hash(&part, self.end, sha256, observer)? {
            files::remove(&part).map_err(Error::io(&part))?;
            self.progress
                .total
                .fetch_add(self.offset, Ordering::Relaxed);
            self.offset = 0;
            return Err(Error::WrongContents(self.source.to_string()));
        }
        checkpoint(observer)?;
        fs::rename(&part, path).map_err(Error::io(path))?;
        checkpoint(observer)
    }
}

/// Adds up to `left` bytes to `data`, but at least one.
fn read_some(
    contents: &mut dyn Read,
    left: u64,
    data: &mut Vec<u8>,
    source: &RequestSource,
) -> Result<()> {
    let part = contents.take(left.min(BUFFER as u64));
    let read = { part }.read_to_end(data);
    if read.map_err(Error::io(source.to_string()))? == 0 {
        let error = io::ErrorKind::UnexpectedEof.into();
        return Err(Error::io(source.to_string())(error));
    }
    Ok(())
}

fn part(path: &Path) -> PathBuf {
    let mut part = OsString::from(path);
    part.push(".part");
    part.into()
}

/// Returns `false` if there is no such file.
pub(crate) fn has_hash(
    path: &Path,
    size: u64,
    sha256: &str,
    observer: &mut dyn Observer,
) -> Result<bool> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(Error::io(path)(e)),
    };
    is_contents(&mut file, path, size, sha256, observer)
}

/// Like [`has_hash`], for a file that is open.
pub(crate) fn is_contents(
    file: &mut File,
    path: &Path,
    size: u64,
    sha256: &str,
    observer: &mut dyn Observer,
) -> Result<bool> {
    if file.metadata().map_err(Error::io(path))?.len() != size {
        return Ok(false);
    }
    let hash = files::hash(file, || checkpoint(observer));
    Ok(hash.map_err(Error::io(path))?? == sha256)
}

struct Range {
    pack: u32,
    offset: u64,
    end: u64,
    chunks: VecDeque<Chunk>,
}

/// Puts chunks that are close to each other into one range.
fn merge(mut chunks: Vec<Chunk>) -> Vec<Range> {
    chunks.sort_by_key(|chunk| (chunk.pack, chunk.offset));
    let mut ranges: Vec<Range> = Vec::new();
    for chunk in chunks {
        let end = chunk.offset + u64::from(chunk.packed_size);
        match ranges.last_mut() {
            Some(last)
                if last.pack == chunk.pack
                    && (last.end..=last.end + GAP).contains(&chunk.offset)
                    && end - last.offset <= LONGEST =>
            {
                last.end = end;
                last.chunks.push_back(chunk);
            }
            _ => ranges.push(Range {
                pack: chunk.pack,
                offset: chunk.offset,
                end,
                chunks: [chunk].into(),
            }),
        }
    }
    ranges
}

pub(crate) fn checkpoint(observer: &mut dyn Observer) -> Result<()> {
    if observer.cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_chunks_become_one_request() {
        let chunk = |pack, offset, packed_size| Chunk {
            sha256: String::new(),
            size: 1,
            pack,
            offset,
            packed_size,
        };
        let ranges = merge(vec![
            chunk(1, 0, 10),
            chunk(0, 100, 50),
            chunk(0, 0, 100),
            chunk(0, 150 + GAP, 10),
            chunk(0, 161 + 2 * GAP, 10),
            // Overlaps the one before, which a correct release never does.
            chunk(0, 165 + 2 * GAP, 10),
        ]);
        let ranges: Vec<_> = ranges
            .iter()
            .map(|r| (r.pack, r.offset, r.end, r.chunks.len()))
            .collect();
        let expected = [
            (0, 0, 160 + GAP, 3),
            (0, 161 + 2 * GAP, 171 + 2 * GAP, 1),
            (0, 165 + 2 * GAP, 175 + 2 * GAP, 1),
            (1, 0, 10, 1),
        ];
        assert_eq!(ranges, expected);

        let megabyte = 1024 * 1024;
        let chunks = (0..20).map(|n| chunk(0, n * megabyte, megabyte as u32));
        let sizes = merge(chunks.collect())
            .into_iter()
            .map(|r| r.end - r.offset);
        let sizes = sizes.collect::<Vec<_>>();
        assert_eq!(sizes, [8, 8, 4].map(|size| size * megabyte));
    }
}
