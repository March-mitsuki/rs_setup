//! Packs a release of the game that was downloaded and unpacked before:
//!
//! ```sh
//! cargo run -p supertuxkart --bin package_game -- --version 1.5.0 --game <path>
//! ```
//!
//! This makes an installer with the game, one that downloads it, and the files for
//! the server, all in `target/supertuxkart`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::Parser;
use example_tools::{KeyPair, Result, run, sign_manifest};
use rs_setup::PublicKey;
use rs_setup::chunk::ChunkSize;
use rs_setup_bundle::{Artifact, Bundle, Online};
use semver::Version;
use supertuxkart::{ID, KEY_VARIABLE, URL_VARIABLE};

/// Packs SuperTuxKart into installers
#[derive(Parser)]
struct Args {
    /// The directory with `stk-code` on Windows, `SuperTuxKart.app` on macOS
    #[arg(long, value_name = "PATH")]
    game: PathBuf,
    #[arg(long)]
    version: Version,
    /// The version packed before this one, whose chunks are used again
    #[arg(long, value_name = "VERSION")]
    previous: Option<Version>,
    /// Where the installer will find the files of the server
    #[arg(long, default_value = "http://127.0.0.1:8000")]
    url: String,
    /// From 1, which is fast, to 19, which is small
    #[arg(long, default_value_t = 9)]
    level: i32,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let target = example_tools::target();
    let output = target.join("supertuxkart");
    fs::create_dir_all(&output)?;
    let keys = example_tools::keys(&output)?;
    let key = keys.pk.to_base64();

    let mut build = example_tools::cargo();
    build.args(["build", "--release", "-p", "supertuxkart"]);
    build.args(["--bin", "supertuxkart_setup"]);
    build.env(URL_VARIABLE, &args.url).env(KEY_VARIABLE, &key);
    run(&mut build)?;
    let installer = format!("supertuxkart_setup{}", std::env::consts::EXE_SUFFIX);

    let version = &args.version;
    let upload = output.join("server");
    let previous = args.previous.as_ref();
    let bundle = Bundle {
        app_id: ID.into(),
        version: version.clone(),
        installer: target.join("release").join(installer),
        app: args.game.clone(),
        components: Vec::new(),
        level: args.level,
        output: output.join(format!("supertuxkart_{version}_{OFFLINE}")),
        online: Some(Online {
            output: output.join(format!("supertuxkart_{version}_{ONLINE}")),
            previous: previous.map(|v| upload.join(format!("{ID}_{v}.manifest"))),
            upload,
            keys: vec![PublicKey::new(&key)?],
            chunk_size: ChunkSize::default(),
        }),
    };
    let start = Instant::now();
    pack(bundle, &output, &keys)?;
    println!("packed in {:.0} s", start.elapsed().as_secs_f32());
    let mut files: Vec<_> = fs::read_dir(&output)?.collect::<io::Result<_>>()?;
    files.extend(fs::read_dir(output.join("server"))?.collect::<io::Result<Vec<_>>>()?);
    for file in files {
        let metadata = file.metadata()?;
        if metadata.is_file() {
            let size = metadata.len() as f64 / 1_000_000.0;
            println!("{size:8.1} MB  {}", file.path().display());
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
const OFFLINE: &str = "setup.exe";
#[cfg(not(target_os = "macos"))]
const ONLINE: &str = "online_setup.exe";

#[cfg(not(target_os = "macos"))]
fn pack(mut bundle: Bundle, output: &Path, keys: &KeyPair) -> Result<()> {
    let app = output.join("app");
    if app.exists() {
        fs::remove_dir_all(&app)?;
    }
    supertuxkart::game::prepare(&bundle.app, &app)?;
    bundle.components = supertuxkart::game::components(&app)?;
    bundle.app.clone_from(&app);
    // A real project runs signtool for everything but the manifest.
    rs_setup_bundle::windows_setup(&bundle, &mut |artifact, path| match artifact {
        Artifact::Manifest => sign_manifest(keys, path),
        _ => {
            println!("not signing {artifact:?}");
            Ok(())
        }
    })?;
    fs::remove_dir_all(app)?;
    Ok(())
}

#[cfg(target_os = "macos")]
const OFFLINE: &str = "setup.dmg";
#[cfg(target_os = "macos")]
const ONLINE: &str = "online_setup.dmg";

/// Everything in the `.app` is installed, because its signature covers all of it.
#[cfg(target_os = "macos")]
fn pack(bundle: Bundle, _: &Path, keys: &KeyPair) -> Result<()> {
    let installer = rs_setup_bundle::MacosInstaller {
        name: "Install SuperTuxKart".into(),
        icon: None,
        minimum_system_version: "11.0".into(),
        keep: false,
    };
    // A real project uses its certificate here, and notarizes the `.dmg`.
    rs_setup_bundle::macos_dmg(&bundle, &installer, &mut |artifact, path| match artifact {
        // It has the signature of the game's developers.
        Artifact::App => Ok(()),
        Artifact::Manifest => sign_manifest(keys, path),
        _ => {
            println!("signing {artifact:?}");
            example_tools::codesign(path)
        }
    })?;
    Ok(())
}
