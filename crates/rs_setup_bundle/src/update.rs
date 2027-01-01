use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;

use rs_setup_core::chunk::{ChunkSize, chunks};
use rs_setup_core::release::{self, Chunk, FORMAT};
use rs_setup_core::{Entry, Manifest, PublicKey, RelPath, Release};
use sha2::{Digest, Sha256};

use crate::scan::{check_unchanged, hex};
use crate::{Artifact, Error, Result, Sign, io_error, sign, work_dir};

/// What to upload for a new version.
#[derive(Clone, Debug)]
pub struct Update {
    /// The files, as in the installer of this version.
    pub manifest: Manifest,
    /// The keys in the app's `Definition`. One of them has to match the
    /// signature.
    pub keys: Vec<PublicKey>,
    /// The `.manifest` of the version before, whose chunks are not packed
    /// again. Everything is packed if there is none.
    pub previous: Option<PathBuf>,
    /// Smaller chunks mean smaller downloads and a larger manifest. After a
    /// change almost everything is packed again.
    pub chunk_size: ChunkSize,
    /// For zstd, from 1 to 19. Higher is smaller but slower.
    pub level: i32,
    /// The directory to write to. Files of other versions in it are left alone.
    pub output: PathBuf,
}

impl Update {
    /// The `.manifest` that [`write_update`] writes.
    pub fn path(&self) -> PathBuf {
        self.output.join(self.name("manifest"))
    }

    fn name(&self, suffix: &str) -> String {
        let Manifest {
            app_id, version, ..
        } = &self.manifest;
        // `+` means a space to some servers.
        let version = version.to_string().replace('+', "_");
        format!("{app_id}_{version}.{suffix}")
    }
}

/// Writes `<app id>_<version>.manifest` and, if there are new chunks, a `.pack`
/// with the same name. `open` finds the contents of each file.
///
/// Upload the pack first. Packs of earlier versions have to stay for as long as
/// a manifest on the server lists them.
pub fn write_update(
    update: &Update,
    mut open: impl FnMut(&Entry) -> io::Result<File>,
    sign_with: Sign<'_>,
) -> Result<Release> {
    let manifest = &update.manifest;
    let app_id = &manifest.app_id;
    let previous = update.previous.as_ref();
    let previous = previous.map(|path| Release::open(path, app_id, &update.keys));
    let previous = previous.transpose()?;
    let pack_name = RelPath::new(update.name("pack")).map_err(rs_setup_core::Error::from)?;
    let pack_output = pack_name.under(&update.output);
    if previous
        .as_ref()
        .is_some_and(|p| p.packs.contains(&pack_name))
    {
        return Err(Error::AlreadyReleased(pack_output));
    }

    let output = update.path();
    let work = work_dir(&output)?;
    let pack_path = work.path().join("pack");
    let pack = File::create_new(&pack_path).map_err(io_error(&pack_path))?;
    let mut packer = Packer {
        known: previous.as_ref().map(known_chunks).unwrap_or_default(),
        pack_name: pack_name.clone(),
        pack: io::BufWriter::new(pack),
        pack_len: 0,
        compressor: zstd::bulk::Compressor::new(update.level).map_err(io_error(&pack_path))?,
        positions: HashMap::new(),
        release: Release {
            format: FORMAT,
            manifest: manifest.clone(),
            chunk_size: update.chunk_size,
            packs: Vec::new(),
            chunks: Vec::new(),
            files: Vec::new(),
        },
    };
    for entry in manifest.files() {
        let added = open(entry).and_then(|file| packer.add(entry, file));
        added.map_err(io_error(entry.path.as_str()))?;
    }
    let pack = packer.pack.into_inner().map_err(|e| e.into_error());
    pack.and_then(|pack| pack.sync_all())
        .map_err(io_error(&pack_path))?;
    let release = packer.release;

    let body_path = work.path().join(update.name("manifest"));
    let json = serde_json::to_vec(&release).map_err(|e| io_error(&body_path)(e.into()))?;
    let body = zstd::encode_all(&*json, update.level).map_err(io_error(&body_path))?;
    fs::write(&body_path, &body).map_err(io_error(&body_path))?;
    sign(sign_with, Artifact::Manifest, &body_path)?;
    let mut signature_path = OsString::from(&body_path);
    signature_path.push(".minisig2");
    let signature = fs::read_to_string(&signature_path).map_err(|source| Error::Sign {
        path: body_path.clone(),
        source,
    })?;
    let sealed = release::seal(&signature, &body);
    // Better now than on the user's computer.
    Release::parse(&sealed, app_id, &update.keys)?;

    let sealed_path = work.path().join("sealed");
    let written = File::create_new(&sealed_path).and_then(|mut file| {
        file.write_all(&sealed)?;
        file.sync_all()
    });
    written.map_err(io_error(&sealed_path))?;
    // In this order, so that there is never a manifest without its pack.
    if release.packs.contains(&pack_name) {
        fs::rename(&pack_path, &pack_output).map_err(io_error(&pack_output))?;
    }
    fs::rename(&sealed_path, &output).map_err(io_error(&output))?;
    Ok(release)
}

/// The chunks of a release by their hash, with the names of their packs.
fn known_chunks(release: &Release) -> HashMap<String, (Chunk, RelPath)> {
    let chunks = release.chunks.iter().map(|chunk| {
        let pack = release.packs[chunk.pack as usize].clone();
        (chunk.sha256.clone(), (chunk.clone(), pack))
    });
    chunks.collect()
}

struct Packer {
    /// Chunks that are in an older pack.
    known: HashMap<String, (Chunk, RelPath)>,
    pack_name: RelPath,
    pack: io::BufWriter<File>,
    pack_len: u64,
    compressor: zstd::bulk::Compressor<'static>,
    /// Where each chunk is in the release.
    positions: HashMap<String, u32>,
    release: Release,
}

impl Packer {
    fn add(&mut self, entry: &Entry, file: File) -> io::Result<()> {
        let mut file = Hashed {
            inner: file,
            hasher: Sha256::new(),
            size: 0,
        };
        let mut positions = Vec::new();
        for chunk in chunks(&mut file, self.release.chunk_size) {
            positions.push(self.position(&chunk?)?);
        }
        check_unchanged(entry, file.size, &hex(&file.hasher.finalize()))?;
        self.release.files.push(positions);
        Ok(())
    }

    fn position(&mut self, data: &[u8]) -> io::Result<u32> {
        let sha256 = hex(&Sha256::digest(data));
        if let Some(position) = self.positions.get(&sha256) {
            return Ok(*position);
        }
        let chunk = match self.known.remove(&sha256) {
            Some((chunk, pack)) => Chunk {
                pack: self.pack(&pack),
                ..chunk
            },
            None => {
                let packed = self.compressor.compress(data)?;
                self.pack.write_all(&packed)?;
                let offset = self.pack_len;
                self.pack_len += packed.len() as u64;
                Chunk {
                    sha256: sha256.clone(),
                    size: data.len() as u32,
                    pack: self.pack(&self.pack_name.clone()),
                    offset,
                    packed_size: packed.len() as u32,
                }
            }
        };
        let position = self.release.chunks.len() as u32;
        self.release.chunks.push(chunk);
        self.positions.insert(sha256, position);
        Ok(position)
    }

    /// The position of a pack, which is listed once it is needed.
    fn pack(&mut self, name: &RelPath) -> u32 {
        let packs = &mut self.release.packs;
        let position = packs.iter().position(|pack| pack == name);
        let position = position.unwrap_or_else(|| {
            packs.push(name.clone());
            packs.len() - 1
        });
        position as u32
    }
}

/// Hashes a file while it is read.
struct Hashed {
    inner: File,
    hasher: Sha256,
    size: u64,
}

impl Read for Hashed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.hasher.update(&buffer[..read]);
        self.size += read as u64;
        Ok(read)
    }
}
