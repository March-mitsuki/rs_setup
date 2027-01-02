//! The file format `rs_setup_bundle` writes and installers read.
//!
//! ```text
//! HEADER | compressed file contents | manifest as JSON | Footer
//! ```
//!
//! On Windows this is appended to the installer program. Signing the program
//! covers it, and puts the signature after it. On macOS it is a file of its own
//! inside the installer's `.app`.
//!
//! An online installer has no files. In place of the manifest there is the
//! signed `.manifest` of its [`Release`](crate::Release).

use std::fmt;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use ruzstd::decoding::StreamingDecoder;
use sha2::{Digest, Sha256};

use crate::{Entry, EntryKind, Error, Manifest, Result, Source};

/// Tells a cut off pack from none at all.
pub const HEADER: [u8; 8] = *b"rs_setup";
const MAGIC: [u8; 8] = *b"rs_setup";
const VERSION: u8 = 1;
/// Signatures start at a multiple of this, so a pack is padded to end at one.
pub const ALIGNMENT: u64 = 8;
/// Where the pack is inside `Contents` of a macOS installer.
pub const MACOS_PATH: &str = "Resources/payload.pack";
/// Where an `.app` that can update itself keeps its installer.
pub const MACOS_INSTALLER: &str = "Contents/Helpers/Installer.app";
/// The program inside [`MACOS_INSTALLER`].
pub const MACOS_INSTALLER_PROGRAM: &str = "Contents/MacOS/Installer";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Codec {
    /// The files, compressed with zstd.
    Zstd = 1,
    /// No files, but a release to download.
    Release = 2,
}

/// The last bytes of a pack. Everything else is found from here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footer {
    pub codec: Codec,
    /// Compressed.
    pub data_len: u64,
    pub manifest_len: u64,
    pub manifest_sha256: [u8; 32],
}

impl Footer {
    pub const LEN: usize = 64;

    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut bytes = [0; Self::LEN];
        bytes[..8].copy_from_slice(&self.data_len.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.manifest_len.to_le_bytes());
        bytes[16..48].copy_from_slice(&self.manifest_sha256);
        bytes[48] = self.codec as u8;
        bytes[49] = VERSION;
        bytes[56..].copy_from_slice(&MAGIC);
        bytes
    }

    /// Returns `None` if this is not a footer.
    fn decode(bytes: &[u8; Self::LEN]) -> Option<Result<Self>> {
        if bytes[56..] != MAGIC {
            return None;
        }
        let codec = match (bytes[48], bytes[49]) {
            (1, VERSION) => Codec::Zstd,
            (2, VERSION) => Codec::Release,
            _ => return Some(Err(damaged("its format is unknown"))),
        };
        let number = |at: usize| {
            let bytes = bytes[at..at + 8].iter().rev();
            bytes.fold(0, |number, byte| number << 8 | u64::from(*byte))
        };
        let mut manifest_sha256 = [0; 32];
        manifest_sha256.copy_from_slice(&bytes[16..48]);
        Some(Ok(Self {
            codec,
            data_len: number(0),
            manifest_len: number(8),
            manifest_sha256,
        }))
    }
}

/// The compressed files in a pack. Nothing is kept in memory but what is being
/// decompressed.
#[derive(Clone, Debug)]
pub struct Pack {
    path: PathBuf,
    data_start: u64,
    data_len: u64,
}

/// What an installer carries.
#[derive(Clone, Debug)]
pub enum Contents {
    Files(Box<Manifest>, Pack),
    /// The contents of a `.manifest`, whose signature was not checked yet.
    Release(Vec<u8>),
}

impl Contents {
    /// Opens a pack, or a program with one attached.
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(Error::io(path))?;
        let layout = Layout::read(&mut file).map_err(Error::io(path))?;
        let Some((footer, footer_start)) =
            find_footer(&mut file, layout.end).map_err(Error::io(path))?
        else {
            let mut starts = |at| has_header(&mut file, at).map_err(Error::io(path));
            return Err(match starts(layout.program_end)? {
                true => damaged("it is cut off"),
                false => Error::NoPayload,
            });
        };
        let footer = footer?;

        let start = footer_start.checked_sub(footer.manifest_len);
        let manifest_start = start.ok_or_else(|| damaged("it is cut off"))?;
        let start = manifest_start.checked_sub(footer.data_len);
        let data_start = start.ok_or_else(|| damaged("it is cut off"))?;
        let mut manifest = Vec::new();
        file.seek(SeekFrom::Start(manifest_start))
            .and_then(|_| file.take(footer.manifest_len).read_to_end(&mut manifest))
            .map_err(Error::io(path))?;
        if Sha256::digest(&manifest)[..] != footer.manifest_sha256 {
            return Err(damaged("its list of files was changed"));
        }
        if footer.codec == Codec::Release {
            return Ok(Self::Release(manifest));
        }
        let manifest = serde_json::from_slice(&manifest).map_err(|source| Error::Json {
            path: path.into(),
            source,
        })?;
        let pack = Pack {
            path: path.into(),
            data_start,
            data_len: footer.data_len,
        };
        Ok(Self::Files(Box::new(manifest), pack))
    }
}

impl Source for Pack {
    fn read(
        &self,
        manifest: &Manifest,
        visit: &mut dyn FnMut(&Entry, &mut dyn Read) -> Result<()>,
    ) -> Result<()> {
        let mut file = File::open(&self.path).map_err(Error::io(&self.path))?;
        let start = SeekFrom::Start(self.data_start);
        file.seek(start).map_err(Error::io(&self.path))?;
        let data = io::BufReader::new(file.take(self.data_len));
        let mut data = StreamingDecoder::new(data).map_err(damaged)?;
        for entry in manifest.files() {
            let EntryKind::File { size, .. } = entry.kind else {
                continue;
            };
            let mut contents = Read::take(&mut data, size);
            visit(entry, &mut contents)?;
            // The next file starts after this one, whether or not it was read.
            io::copy(&mut contents, &mut io::sink()).map_err(damaged)?;
        }
        Ok(())
    }
}

fn damaged(problem: impl fmt::Display) -> Error {
    Error::DamagedPayload(problem.to_string())
}

/// Looks for the footer in front of `end`. Signing may have put padding there.
fn find_footer(file: &mut File, end: u64) -> io::Result<Option<(Result<Footer>, u64)>> {
    for padding in 0..ALIGNMENT {
        let Some(start) = end.checked_sub(padding + Footer::LEN as u64) else {
            break;
        };
        let mut bytes = [0; Footer::LEN];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut bytes)?;
        if let Some(footer) = Footer::decode(&bytes) {
            return Ok(Some((footer, start)));
        }
    }
    Ok(None)
}

fn has_header(file: &mut File, at: u64) -> io::Result<bool> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(at))?;
    let longest = ALIGNMENT + HEADER.len() as u64;
    file.take(longest).read_to_end(&mut bytes)?;
    Ok(bytes.windows(HEADER.len()).any(|bytes| bytes == HEADER))
}

/// Where the parts of a file are, if it is a Windows program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The end of the program itself, or 0 for any other file.
    pub program_end: u64,
    /// The end of the file, not counting a signature.
    pub end: u64,
    pub signed: bool,
}

impl Layout {
    pub fn read(file: &mut File) -> io::Result<Self> {
        let len = file.seek(SeekFrom::End(0))?;
        let other = Self {
            program_end: 0,
            end: len,
            signed: false,
        };
        match Self::of_program(file, len) {
            Ok(layout) => Ok(layout.unwrap_or(other)),
            // Too short for what its headers say.
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => Ok(other),
            Err(e) => Err(e),
        }
    }

    fn of_program(file: &mut File, len: u64) -> io::Result<Option<Self>> {
        let mut dos = [0; 64];
        read_at(file, 0, &mut dos)?;
        if !dos.starts_with(b"MZ") {
            return Ok(None);
        }
        let pe = u64::from(u32_at(&dos, 60));
        let mut coff = [0; 24];
        read_at(file, pe, &mut coff)?;
        if !coff.starts_with(b"PE\0\0") {
            return Ok(None);
        }
        let sections = u16_at(&coff, 6);
        let mut optional = vec![0; u16_at(&coff, 20).into()];
        read_at(file, pe + 24, &mut optional)?;
        // The entry for the signature is the fifth of the data directories,
        // which start later in 64-bit programs.
        let is_64_bit = optional.starts_with(&[0x0b, 0x02]);
        let entry = if is_64_bit { 112 } else { 96 } + 4 * 8;
        let Some(entry) = optional.get(entry..entry + 8) else {
            return Ok(None);
        };
        let signature = u64::from(u32_at(entry, 0));

        let mut program_end = 0;
        for section in 0..u64::from(sections) {
            let mut header = [0; 40];
            let at = pe + 24 + optional.len() as u64 + section * 40;
            read_at(file, at, &mut header)?;
            let end = u64::from(u32_at(&header, 20)) + u64::from(u32_at(&header, 16));
            program_end = program_end.max(end);
        }
        let signed = signature != 0;
        Ok(Some(Self {
            program_end,
            end: if signed { signature.min(len) } else { len },
            signed,
        }))
    }
}

fn read_at(file: &mut File, at: u64, bytes: &mut [u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from(u16_at(bytes, at)) | u32::from(u16_at(bytes, at + 2)) << 16
}
