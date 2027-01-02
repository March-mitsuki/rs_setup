//! What the examples need to pack themselves and to try that on one computer.

use std::error::Error;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use minisign::KeyPair;
use minisign::{KeyAlgorithm, SecretKeyBox};

pub mod server;

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The `target` directory of this repository.
pub fn target() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2);
    workspace.unwrap_or(Path::new(".")).join("target")
}

/// Makes a key in this directory the first time. A real project keeps its key in a
/// safe place, with a password.
pub fn keys(dir: &Path) -> Result<KeyPair> {
    let path = dir.join("secret.key");
    if path.exists() {
        let key = SecretKeyBox::from_string(&fs::read_to_string(&path)?)?;
        let sk = key.into_unencrypted_secret_key()?;
        let pk = minisign::PublicKey::from_secret_key(&sk)?;
        return Ok(KeyPair { pk, sk });
    }
    let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa)?;
    fs::write(&path, keys.sk.to_box(None)?.to_string())?;
    Ok(keys)
}

/// Like `minisign -S -m path`.
pub fn sign_manifest(keys: &KeyPair, path: &Path) -> io::Result<()> {
    let file = File::open(path)?;
    let signature = minisign::sign(Some(&keys.pk), &keys.sk, file, None, None);
    let mut output = OsString::from(path);
    output.push(".minisig2");
    fs::write(output, signature.map_err(io::Error::other)?.into_string())
}

/// Signs without a certificate, which is enough on the computer that did it. A real
/// project uses its certificate.
pub fn codesign(path: &Path) -> io::Result<()> {
    let mut codesign = Command::new("codesign");
    codesign.args(["--force", "--sign", "-"]).arg(path);
    run(&mut codesign).map_err(|e| io::Error::other(e.to_string()))
}

/// The cargo that started this program.
pub fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()))
}

pub fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{command:?}: {status}").into())
    }
}
