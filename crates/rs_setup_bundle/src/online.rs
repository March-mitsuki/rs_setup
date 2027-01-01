use std::fs::{self, File};
use std::io;
use std::path::PathBuf;

use rs_setup_core::chunk::ChunkSize;
use rs_setup_core::{Entry, Manifest, PublicKey};

use crate::{Bundle, Result, Sign, Update, io_error, write_update};

/// What to make for installing and updating over the network.
#[derive(Clone, Debug)]
pub struct Online {
    /// Where to write the installer that downloads the app. It only installs
    /// this version. Publish it after [`upload`](Self::upload).
    pub output: PathBuf,
    /// The directory with the files for the server. What is there from earlier
    /// versions stays. See [`write_update`] for what to upload first.
    pub upload: PathBuf,
    /// See [`Update::keys`].
    pub keys: Vec<PublicKey>,
    /// See [`Update::previous`].
    pub previous: Option<PathBuf>,
    /// See [`Update::chunk_size`].
    pub chunk_size: ChunkSize,
}

impl Online {
    /// Writes the files for the server, and returns what the online installer
    /// has to carry.
    pub(crate) fn write(
        &self,
        bundle: &Bundle,
        manifest: &Manifest,
        open: impl FnMut(&Entry) -> io::Result<File>,
        sign_with: Sign<'_>,
    ) -> Result<Vec<u8>> {
        let update = Update {
            manifest: manifest.clone(),
            keys: self.keys.clone(),
            previous: self.previous.clone(),
            chunk_size: self.chunk_size,
            level: bundle.level,
            output: self.upload.clone(),
        };
        write_update(&update, open, sign_with)?;
        let path = update.path();
        fs::read(&path).map_err(io_error(path))
    }
}
