//! Gets what a [`Release`](crate::Release) needs and is not there yet.
//!
//! Only the cache is written, so this can happen while the app is running and
//! be stopped at any time. Chunks that have arrived stay there.

use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cache::{Cache, unpack_chunk};
use crate::installed::Installed;
use crate::release::Chunk;
use crate::setup::Contents;
use crate::{Error, Event, Observer, Plan, RelPath, Result};

/// Asking for two chunks at once saves a round trip, which is worth this many
/// bytes between them that nobody needs.
const GAP: u64 = 64 * 1024;
const BUFFER: usize = 64 * 1024;

/// What has to be downloaded before a plan can be executed.
///
/// Drop it, and every [`Request`] from it, before executing the plan. Until
/// then the cache is in use.
#[derive(Debug, Default)]
pub struct Fetch {
    requests: Vec<Request>,
    size: u64,
}

/// A part of a pack that has to be downloaded.
///
/// Each can be given to another thread. If [`receive`](Self::receive) fails, the
/// request becomes the part that is still missing, so it can be sent again.
#[derive(Debug)]
pub struct Request {
    pack: RelPath,
    offset: u64,
    end: u64,
    /// In the order they are in the pack.
    chunks: VecDeque<Chunk>,
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    cache: Cache,
    done: AtomicU64,
    total: u64,
}

impl Plan<'_> {
    /// Finds out what has to be downloaded. For that it reads every installed
    /// file, which takes a while if there are many.
    ///
    /// Nothing has to be if the installer has a [`Payload`](crate::Payload).
    pub fn fetch(&self, observer: &mut dyn Observer) -> Result<Fetch> {
        if let Some(conflict) = self.conflicts.first() {
            return Err(Error::Conflict(conflict.clone()));
        }
        let setup = self.setup;
        let Contents::Release(release) = &setup.contents else {
            return Ok(Fetch::default());
        };
        let cache = Cache::open(setup.cache_dir())?;
        let installed = Installed::scan(
            &self.install_dir,
            setup.uninstallers(),
            release.chunk_size,
            observer,
        )?;
        checkpoint(observer)?;
        cache.save_installed(&installed)?;
        checkpoint(observer)?;
        cache.keep_only(release)?;
        checkpoint(observer)?;

        let chunks = installed.files.iter().flat_map(|file| &file.chunks);
        let there: HashSet<_> = chunks.map(|(sha256, _)| &**sha256).collect();
        let missing = release.chunks.iter();
        let missing = missing.filter(|c| !there.contains(&*c.sha256) && !cache.has(c));
        let ranges = merge(missing.cloned().collect());
        let size = ranges.iter().map(|range| range.end - range.offset).sum();
        let shared = Arc::new(Shared {
            cache,
            done: AtomicU64::new(0),
            total: size,
        });
        let requests = ranges.into_iter().map(|range| Request {
            pack: release.packs[range.pack as usize].clone(),
            offset: range.offset,
            end: range.end,
            chunks: range.chunks,
            shared: shared.clone(),
        });
        Ok(Fetch {
            requests: requests.collect(),
            size,
        })
    }
}

impl Fetch {
    /// How many bytes there are to download.
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn into_requests(self) -> Vec<Request> {
        self.requests
    }

    /// Takes everything from a directory with the files to upload, for example
    /// on a network drive.
    pub fn copy_from(self, dir: &Path, observer: &mut dyn Observer) -> Result<()> {
        for mut request in self.requests {
            checkpoint(observer)?;
            let path = request.pack.under(dir);
            let mut file = File::open(&path).map_err(Error::io(&path))?;
            let start = SeekFrom::Start(request.offset);
            file.seek(start).map_err(Error::io(path))?;
            request.receive(&mut file, observer)?;
        }
        Ok(())
    }
}

impl Request {
    /// The name of the file, next to the release's own.
    pub fn pack(&self) -> &RelPath {
        &self.pack
    }

    /// Where the part starts.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// How long the part is. It is 0 once everything has been received.
    pub fn size(&self) -> u64 {
        self.end - self.offset
    }

    /// Reads exactly the part this asks for. Every chunk is checked and kept as
    /// soon as it is complete.
    pub fn receive(&mut self, contents: &mut dyn Read, observer: &mut dyn Observer) -> Result<()> {
        let mut packed = Vec::new();
        while let Some(chunk) = self.chunks.front() {
            let end = chunk.offset + u64::from(chunk.packed_size);
            let gap = chunk.offset - self.offset;
            let wanted = end - self.offset;
            packed.clear();
            while (packed.len() as u64) < wanted {
                checkpoint(observer)?;
                let left = wanted - packed.len() as u64;
                let part = contents.take(left.min(BUFFER as u64));
                let read = { part }.read_to_end(&mut packed);
                if read.map_err(Error::io(self.pack.as_str()))? == 0 {
                    let error = io::ErrorKind::UnexpectedEof.into();
                    return Err(Error::io(self.pack.as_str())(error));
                }
            }
            let packed = &packed[gap as usize..];
            if unpack_chunk(chunk, packed).is_none() {
                return Err(Error::WrongContents(self.pack.clone()));
            }
            self.shared.cache.add(chunk, packed)?;
            self.chunks.pop_front();
            self.offset = end;
            let done = self.shared.done.fetch_add(wanted, Ordering::Relaxed) + wanted;
            let total = self.shared.total;
            observer.on_event(Event::Fetching { done, total });
            checkpoint(observer)?;
        }
        Ok(())
    }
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
                    && (last.end..=last.end + GAP).contains(&chunk.offset) =>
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

fn checkpoint(observer: &mut dyn Observer) -> Result<()> {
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
    }
}
