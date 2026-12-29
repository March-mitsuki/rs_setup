use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use rs_setup_core::pack::{ALIGNMENT, Codec, Footer, HEADER, Layout};
use rs_setup_core::{Entry, EntryKind, Manifest};
use sha2::{Digest, Sha256};

use crate::scan::hash_into;
use crate::{Error, Result, io_error};

/// Appends a pack to `out`, which has to be at its end. `open` finds the
/// contents of each file.
///
/// Fails if a file is not what the manifest says, for example because it was
/// changed in the meantime.
pub fn write_pack(
    manifest: &Manifest,
    mut open: impl FnMut(&Entry) -> io::Result<File>,
    level: i32,
    out: &mut File,
) -> io::Result<()> {
    let start = out.stream_position()?;
    let mut writer = BufWriter::new(&mut *out);
    let padding = |len: u64| vec![0; (len.next_multiple_of(ALIGNMENT) - len) as usize];
    writer.write_all(&padding(start))?;
    writer.write_all(&HEADER)?;
    writer.flush()?;
    let data_start = writer.stream_position()?;

    let mut encoder = zstd::Encoder::new(writer, level)?;
    for entry in manifest.files() {
        let (size, sha256) = hash_into(open(entry)?, &mut encoder)?;
        let same = matches!(&entry.kind, EntryKind::File { size: s, sha256: h, .. }
            if *s == size && *h == sha256);
        if !same {
            let message = format!("{} changed while it was packed", entry.path);
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        }
    }
    let mut writer = encoder.finish()?;
    let data_len = writer.stream_position()? - data_start;

    let mut json = serde_json::to_vec(manifest)?;
    // Spaces mean nothing to JSON, so they can fill up the end.
    let end = data_start + data_len + json.len() as u64 + Footer::LEN as u64;
    json.extend(padding(end).iter().map(|_| b' '));
    let footer = Footer {
        codec: Codec::Zstd,
        data_len,
        manifest_len: json.len() as u64,
        manifest_sha256: Sha256::digest(&json).into(),
    };
    writer.write_all(&json)?;
    writer.write_all(&footer.encode())?;
    writer.flush()
}

/// Appends a pack to a program. The program has to be signed afterwards, not
/// before.
pub fn attach(
    program: &Path,
    manifest: &Manifest,
    open: impl FnMut(&Entry) -> io::Result<File>,
    level: i32,
) -> Result<()> {
    let file = OpenOptions::new().read(true).write(true).open(program);
    let mut file = file.map_err(io_error(program))?;
    if Layout::read(&mut file).map_err(io_error(program))?.signed {
        return Err(Error::AlreadySigned(program.into()));
    }
    file.seek(SeekFrom::End(0)).map_err(io_error(program))?;
    write_pack(manifest, open, level, &mut file).map_err(io_error(program))?;
    file.sync_all().map_err(io_error(program))
}
