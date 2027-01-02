//! Builds the manager and its installer, and packs them:
//!
//! ```sh
//! cargo run -p python_manager --bin package_manager -- --version 1.0.0
//! ```
//!
//! This makes an installer with the manager, one that downloads it, and the files for
//! the server, all in `target/python_manager`.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use clap::Parser;
use example_tools::{KeyPair, Result, run, sign_manifest};
use python_manager::manager::LATEST;
use python_manager::{ID, KEY_VARIABLE, LIST_VARIABLE, PROGRAM, URL_VARIABLE, offers};
use rs_setup::PublicKey;
use rs_setup::chunk::ChunkSize;
use rs_setup_bundle::{Artifact, Bundle, Online};
use semver::Version;

/// Packs rs_setup Python Manager into installers
#[derive(Parser)]
struct Args {
    #[arg(long)]
    version: Version,
    /// The version packed before this one, whose chunks are used again
    #[arg(long, value_name = "VERSION")]
    previous: Option<Version>,
    /// Where the manager and its installer will find the files of the server
    #[arg(long, default_value = "http://127.0.0.1:8000")]
    url: String,
    /// Where the manager will find the list of Pythons
    #[arg(long, default_value = offers::LIST, value_name = "URL")]
    list: String,
    /// Where to write everything, instead of `target/python_manager`
    #[arg(long, value_name = "PATH")]
    output: Option<PathBuf>,
    /// From 1, which is fast, to 19, which is small
    #[arg(long, default_value_t = 19)]
    level: i32,
}

fn main() -> std::result::Result<(), Box<dyn Error>> {
    let args = Args::parse();
    let target = example_tools::target();
    let output = args.output.unwrap_or_else(|| target.join("python_manager"));
    fs::create_dir_all(&output)?;
    let keys = example_tools::keys(&output)?;
    let key = keys.pk.to_base64();

    let mut build = example_tools::cargo();
    build.args(["build", "--release", "-p", "python_manager"]);
    build.args(["--bin", PROGRAM, "--bin", INSTALLER]);
    build.env(URL_VARIABLE, &args.url).env(KEY_VARIABLE, &key);
    build.env(LIST_VARIABLE, &args.list);
    run(&mut build)?;
    let program = |name: &str| {
        let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        target.join("release").join(name)
    };

    let version = &args.version;
    let upload = output.join("server");
    let app = output.join("app");
    if app.exists() {
        fs::remove_dir_all(&app)?;
    }
    let previous = args.previous.as_ref();
    let bundle = Bundle {
        app_id: ID.into(),
        version: version.clone(),
        installer: program(INSTALLER),
        app: make_app(&app, &program(PROGRAM), version)?,
        components: Vec::new(),
        level: args.level,
        output: output.join(format!("{PROGRAM}_{version}_{OFFLINE}")),
        online: Some(Online {
            output: output.join(format!("{PROGRAM}_{version}_{ONLINE}")),
            previous: previous.map(|v| upload.join(format!("{ID}_{v}.manifest"))),
            upload: upload.clone(),
            keys: vec![PublicKey::new(&key)?],
            chunk_size: ChunkSize::default(),
        }),
    };
    pack(&bundle, &keys)?;
    fs::remove_dir_all(&app)?;
    // Running managers look at this one. On a real server it has to come last.
    let manifest = upload.join(format!("{ID}_{version}.manifest"));
    fs::copy(manifest, upload.join(LATEST))?;

    let online = bundle.online.iter().map(|online| &online.output);
    for file in [&bundle.output].into_iter().chain(online) {
        let size = file.metadata()?.len() as f64 / 1_000_000.0;
        println!("{size:8.1} MB  {}", file.display());
    }
    Ok(())
}

const INSTALLER: &str = "python_manager_setup";

#[cfg(not(target_os = "macos"))]
const OFFLINE: &str = "setup.exe";
#[cfg(not(target_os = "macos"))]
const ONLINE: &str = "online_setup.exe";

#[cfg(not(target_os = "macos"))]
fn make_app(dir: &Path, program: &Path, _: &Version) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    fs::copy(program, dir.join(format!("{PROGRAM}.exe")))?;
    Ok(dir.into())
}

#[cfg(not(target_os = "macos"))]
fn pack(bundle: &Bundle, keys: &KeyPair) -> Result<()> {
    // A real project runs signtool for everything but the manifest.
    rs_setup_bundle::windows_setup(bundle, &mut |artifact, path| match artifact {
        Artifact::Manifest => sign_manifest(keys, path),
        _ => {
            println!("not signing {artifact:?}");
            Ok(())
        }
    })?;
    Ok(())
}

#[cfg(target_os = "macos")]
const OFFLINE: &str = "setup.dmg";
#[cfg(target_os = "macos")]
const ONLINE: &str = "online_setup.dmg";

#[cfg(target_os = "macos")]
fn make_app(dir: &Path, program: &Path, version: &Version) -> Result<PathBuf> {
    use python_manager::{NAME, SCHEME};
    let app = dir.join(format!("{NAME}.app"));
    let contents = app.join("Contents");
    fs::create_dir_all(contents.join("MacOS"))?;
    fs::copy(program, contents.join("MacOS").join(PROGRAM))?;
    let info = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>{PROGRAM}</string>
    <key>CFBundleIdentifier</key><string>{ID}</string>
    <key>CFBundleName</key><string>{NAME}</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>{version}</string>
    <key>CFBundleVersion</key><string>{version}</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>CFBundleURLTypes</key>
    <array><dict>
        <key>CFBundleURLName</key><string>{ID}</string>
        <key>CFBundleURLSchemes</key><array><string>{SCHEME}</string></array>
    </dict></array>
</dict>
</plist>
"#
    );
    fs::write(contents.join("Info.plist"), info)?;
    Ok(app)
}

#[cfg(target_os = "macos")]
fn pack(bundle: &Bundle, keys: &KeyPair) -> Result<()> {
    let installer = rs_setup_bundle::MacosInstaller {
        name: "Install rs_setup Python Manager".into(),
        icon: None,
        minimum_system_version: "11.0".into(),
        // It updates and uninstalls the manager.
        keep: true,
    };
    // A real project uses its certificate here, and notarizes the `.dmg`.
    rs_setup_bundle::macos_dmg(bundle, &installer, &mut |artifact, path| match artifact {
        Artifact::Manifest => sign_manifest(keys, path),
        _ => {
            println!("signing {artifact:?}");
            example_tools::codesign(path)
        }
    })?;
    Ok(())
}
