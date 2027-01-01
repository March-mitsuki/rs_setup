//! The signed manifest of a version that is downloaded instead of packed into
//! an installer.
//!
//! ```text
//! MAGIC | length of the signature | signature | release as JSON, compressed
//! ```
//!
//! The chunks are in packs next to it. A pack is nothing but compressed chunks
//! one after another, and the release says where each one is.

use std::fs;
use std::io::Read;
use std::path::Path;

use ruzstd::decoding::StreamingDecoder;
use serde::{Deserialize, Serialize};

use crate::chunk::ChunkSize;
use crate::{EntryKind, Error, Manifest, RelPath, Result};

const MAGIC: [u8; 8] = *b"rsupdate";
/// The version of the JSON.
pub const FORMAT: u32 = 1;

/// A version of an app and where to get its chunks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub format: u32,
    pub manifest: Manifest,
    pub chunk_size: ChunkSize,
    /// The files with the chunks, next to this one. They include those of
    /// earlier versions that are still needed.
    pub packs: Vec<RelPath>,
    /// Every chunk once.
    pub chunks: Vec<Chunk>,
    /// For each of [`Manifest::files`], the positions of its chunks in
    /// [`chunks`](Self::chunks).
    pub files: Vec<Vec<u32>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    /// Lowercase hex, of the uncompressed chunk.
    pub sha256: String,
    /// Uncompressed.
    pub size: u32,
    /// The position in [`Release::packs`].
    pub pack: u32,
    pub offset: u64,
    /// The size in the pack, where each chunk is a zstd frame of its own.
    pub packed_size: u32,
}

/// Checks that releases come from the developer. Made by minisign 2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey(minisign_verify::PublicKey);

impl PublicKey {
    /// Takes the contents of a `.pub` file, or only the key in it.
    ///
    /// Only SLH-DSA keys are accepted. Ed25519 ones, which minisign also makes,
    /// are not safe from quantum computers.
    pub fn new(text: &str) -> Result<Self> {
        let mut lines = text.lines().map(str::trim);
        let key = lines.rfind(|line| !line.is_empty()).unwrap_or_default();
        // The key starts with the name of its algorithm, "SL", which is this in
        // base64. The library does not say which one it is.
        let slh_dsa = key.starts_with("U0");
        let parsed = minisign_verify::PublicKey::from_base64(key).ok();
        let parsed = parsed.filter(|_| slh_dsa);
        parsed
            .map(Self)
            .ok_or_else(|| Error::InvalidPublicKey(key.into()))
    }
}

impl Release {
    /// Reads a release of the app, as long as one of the keys signed it.
    pub fn open(path: &Path, app_id: &str, keys: &[PublicKey]) -> Result<Self> {
        let bytes = fs::read(path).map_err(Error::io(path))?;
        Self::parse(&bytes, app_id, keys)
    }

    /// Like [`open`](Self::open), for a release that is in memory.
    pub fn parse(bytes: &[u8], app_id: &str, keys: &[PublicKey]) -> Result<Self> {
        let (signature, body) = split(bytes).ok_or_else(|| damaged("it is cut off"))?;
        let signature = minisign_verify::Signature::decode(signature);
        let signature = signature.map_err(|_| Error::BadSignature)?;
        let signed = |key: &PublicKey| key.0.verify(body, &signature, false).is_ok();
        if !keys.iter().any(signed) {
            return Err(Error::BadSignature);
        }

        // From here on it is what the developer signed.
        let mut json = Vec::new();
        StreamingDecoder::new(body)
            .map_err(|e| damaged(&e.to_string()))?
            .read_to_end(&mut json)
            .map_err(|e| damaged(&e.to_string()))?;
        #[derive(Deserialize)]
        struct Format {
            format: u32,
        }
        let invalid = |e: serde_json::Error| damaged(&e.to_string());
        let Format { format } = serde_json::from_slice(&json).map_err(invalid)?;
        if format != FORMAT {
            return Err(damaged("its format is unknown"));
        }
        let release: Self = serde_json::from_slice(&json).map_err(invalid)?;
        if release.manifest.app_id != app_id {
            return Err(Error::WrongApp {
                expected: app_id.into(),
                found: release.manifest.app_id,
            });
        }
        release.validate().map_err(damaged)?;
        Ok(release)
    }

    /// Makes sure that nothing in it leads to a panic or a strange path later.
    fn validate(&self) -> Result<(), &'static str> {
        for chunk in &self.chunks {
            // The hash becomes a file name in the cache.
            if !is_sha256(&chunk.sha256) {
                return Err("a chunk has an invalid hash");
            }
            if chunk.size == 0 || chunk.size > self.chunk_size.max() {
                return Err("a chunk has an invalid size");
            }
            let end = chunk.offset.checked_add(chunk.packed_size.into());
            if chunk.pack as usize >= self.packs.len() || end.is_none() {
                return Err("a chunk is in no pack");
            }
        }
        if self.files.len() != self.manifest.files().count() {
            return Err("it does not list the chunks of every file");
        }
        for (entry, chunks) in self.manifest.files().zip(&self.files) {
            let mut sum = 0;
            for chunk in chunks {
                let chunk = self.chunks.get(*chunk as usize);
                sum += u64::from(chunk.ok_or("a file has an unknown chunk")?.size);
            }
            if !matches!(entry.kind, EntryKind::File { size, .. } if size == sum) {
                return Err("the chunks of a file do not add up");
            }
        }
        Ok(())
    }
}

/// Puts the signature and what it covers into one file.
pub fn seal(signature: &str, body: &[u8]) -> Vec<u8> {
    let len = (signature.len() as u32).to_le_bytes();
    [&MAGIC, &len[..], signature.as_bytes(), body].concat()
}

fn split(bytes: &[u8]) -> Option<(&str, &[u8])> {
    let bytes = bytes.strip_prefix(&MAGIC)?;
    let (len, bytes) = bytes.split_first_chunk()?;
    let (signature, body) = bytes.split_at_checked(u32::from_le_bytes(*len) as usize)?;
    Some((str::from_utf8(signature).ok()?, body))
}

/// Whether it is a hash the way this crate writes them.
pub(crate) fn is_sha256(text: &str) -> bool {
    let digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    text.len() == 64 && text.bytes().all(digit)
}

fn damaged(problem: &str) -> Error {
    Error::DamagedRelease(problem.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Entry;

    fn release() -> Release {
        let entry = |path, size| Entry {
            path: RelPath::new(path).unwrap(),
            component: None,
            kind: EntryKind::File {
                size,
                sha256: "0".repeat(64),
                executable: false,
            },
        };
        let chunk = |digit: &str, size| Chunk {
            sha256: digit.repeat(64),
            size,
            pack: 0,
            offset: 0,
            packed_size: 10,
        };
        Release {
            format: FORMAT,
            manifest: Manifest {
                app_id: "com.example.demo".into(),
                version: "1.0.0".parse().unwrap(),
                components: Vec::new(),
                entries: vec![entry("a", 30), entry("empty", 0)],
                uninstaller: None,
                uninstall_only: false,
            },
            chunk_size: ChunkSize::default(),
            packs: vec![RelPath::new("1.pack").unwrap()],
            chunks: vec![chunk("a", 10), chunk("b", 20)],
            files: vec![vec![0, 1], vec![]],
        }
    }

    #[test]
    fn inconsistent_releases_are_refused() {
        assert_eq!(release().validate(), Ok(()));
        let changes: [fn(&mut Release); 10] = [
            |r| r.chunks[0].sha256 = "../../../evil".into(),
            |r| r.chunks[0].sha256 = "A".repeat(64),
            |r| r.chunks[0].size = 0,
            |r| r.chunks[0].size = 1024 * 1024 + 1,
            |r| r.chunks[0].pack = 1,
            |r| r.chunks[0].offset = u64::MAX,
            |r| r.files[0][1] = 2,
            |r| r.files[0].push(0),
            |r| r.files.truncate(1),
            |r| r.files.push(vec![]),
        ];
        for (i, change) in changes.iter().enumerate() {
            let mut release = release();
            change(&mut release);
            assert!(release.validate().is_err(), "change {i}");
        }
    }

    #[test]
    fn only_slh_dsa_keys_are_accepted() {
        // From the release notes and the documentation of minisign.
        let slh_dsa = "U0ydTozIP3s57PgrY/1q9ZDA1h28+6Yg2Omth5KCXI18cSA/YcLZe3ks";
        let ed25519 = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        let key = PublicKey::new(slh_dsa).unwrap();
        let file = format!("untrusted comment: minisign public key\r\n{slh_dsa}\r\n");
        assert_eq!(PublicKey::new(&file).unwrap(), key);
        for bad in [ed25519, "", "U0", &slh_dsa[..40]] {
            assert!(matches!(
                PublicKey::new(bad),
                Err(Error::InvalidPublicKey(_))
            ));
        }
    }
}
