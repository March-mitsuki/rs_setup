//! Cuts files into chunks where their contents say so, so that a change only
//! affects the chunks around it.

use std::io::{self, Read};

use fastcdc::v2020::{Normalization, StreamCDC};
use serde::{Deserialize, Serialize};

/// The average size of a chunk, in bytes: a power of two from 64 KB to 4 MB.
///
/// It can differ between versions of an app. The installer takes it from the
/// release it installs, and cuts the installed files with that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct ChunkSize(u32);

impl ChunkSize {
    /// Returns `None` if the size is not supported.
    pub const fn new(average: u32) -> Option<Self> {
        let supported = 64 * 1024 <= average && average <= 4 * 1024 * 1024;
        if supported && average.is_power_of_two() {
            Some(Self(average))
        } else {
            None
        }
    }

    pub const fn average(self) -> u32 {
        self.0
    }

    /// Only the last chunk of a file can be smaller.
    pub const fn min(self) -> u32 {
        self.0 / 4
    }

    pub const fn max(self) -> u32 {
        self.0 * 4
    }
}

impl Default for ChunkSize {
    fn default() -> Self {
        Self(256 * 1024)
    }
}

impl TryFrom<u32> for ChunkSize {
    type Error = &'static str;

    fn try_from(average: u32) -> Result<Self, Self::Error> {
        Self::new(average).ok_or("the chunk size is not a power of two from 64 KB to 4 MB")
    }
}

impl From<ChunkSize> for u32 {
    fn from(size: ChunkSize) -> Self {
        size.0
    }
}

/// The chunks of a file, in order. An empty file has none.
///
/// Where the cuts are is part of the format. If they moved, updates would still
/// be correct, but almost everything would be downloaded again.
pub fn chunks(file: impl Read, size: ChunkSize) -> impl Iterator<Item = io::Result<Vec<u8>>> {
    let [min, average, max] = [size.min(), size.average(), size.max()].map(|n| n as usize);
    let chunks = StreamCDC::with_level(file, min, average, max, Normalization::Level1);
    chunks.map(|chunk| Ok(chunk?.data))
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;

    /// The same on every platform and in every version.
    fn noise(len: usize) -> Vec<u8> {
        let mut state = 1_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        };
        (0..len).map(|_| next()).collect()
    }

    fn lengths(data: &[u8], size: ChunkSize) -> Vec<usize> {
        let chunks = chunks(data, size).map(|chunk| chunk.unwrap().len());
        chunks.collect()
    }

    /// If this fails after updating `fastcdc`, do not change the numbers: the
    /// format changed.
    #[test]
    fn cuts_never_move() {
        let data = noise(32 * 1024 * 1024);
        let cuts = [16, 18, 20, 22].map(|bits| {
            let lengths = lengths(&data, ChunkSize::new(1 << bits).unwrap());
            assert_eq!(lengths.iter().sum::<usize>(), data.len());
            let mut hasher = Sha256::new();
            for length in &lengths {
                hasher.update((*length as u64).to_le_bytes());
            }
            let hash = hasher.finalize();
            (
                lengths.len(),
                lengths[0],
                [hash[0], hash[1], hash[2], hash[3]],
            )
        });
        let expected = [
            (416, 68749, [94, 7, 106, 39]),
            (102, 339035, [109, 221, 151, 43]),
            (30, 403710, [27, 251, 25, 141]),
            (8, 5685087, [2, 69, 149, 6]),
        ];
        assert_eq!(cuts, expected);
    }

    #[test]
    fn chunks_add_up_to_the_file() {
        let size = ChunkSize::new(64 * 1024).unwrap();
        for len in [0, 1, 16 * 1024, 16 * 1024 + 1, 1_000_001] {
            let data = noise(len);
            let chunks: Vec<_> = chunks(&*data, size).map(Result::unwrap).collect();
            assert!(chunks.concat() == data, "{len}");
            assert_eq!(chunks.is_empty(), len == 0);
            let (last, others) = chunks.split_last().unwrap_or((&data, &[]));
            assert!(last.len() <= size.max() as usize);
            let allowed = size.min() as usize..=size.max() as usize;
            assert!(others.iter().all(|chunk| allowed.contains(&chunk.len())));
        }
    }

    #[test]
    fn unsupported_sizes_are_refused() {
        for size in [0, 1, 32 * 1024, 100_000, 8 * 1024 * 1024, u32::MAX] {
            assert_eq!(ChunkSize::new(size), None);
            assert!(serde_json::from_str::<ChunkSize>(&size.to_string()).is_err());
        }
        assert_eq!(
            serde_json::to_string(&ChunkSize::default()).unwrap(),
            "262144"
        );
    }
}
