//! Builds and packs the demo:
//!
//! ```sh
//! cargo run -p demo --bin package
//! ```
//!
//! This makes `target/package/rs_setup_demo_setup.exe` on Windows and
//! `target/package/rs_setup_demo.dmg` on macOS. `--version` and `--output`
//! change the version and the file.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lexopt::{Arg, Parser, ValueExt};
use rs_setup_bundle::Bundle;
use semver::Version;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
    let mut version = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let mut output = None;
    let mut parser = Parser::from_env();
    while let Some(arg) = parser.next()? {
        match arg {
            Arg::Long("version") => version = parser.value()?.parse()?,
            Arg::Long("output") => output = Some(PathBuf::from(parser.value()?)),
            _ => return Err(arg.unexpected().into()),
        }
    }

    let cargo = std::env::var_os("CARGO").unwrap_or("cargo".into());
    let mut build = Command::new(cargo);
    build.args(["build", "--release", "-p", "demo"]);
    build.args(["--bin", "demo", "--bin", "demo_app"]);
    run(&mut build)?;

    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2);
    let target = workspace.ok_or("no workspace")?.join("target");
    let program = |name: &str| {
        let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        target.join("release").join(name)
    };
    let package = target.join("package");
    let app = package.join("app");
    if app.exists() {
        fs::remove_dir_all(&app)?;
    }
    let bundle = Bundle {
        app_id: "com.example.demo".into(),
        version,
        installer: program("demo"),
        app: make_app(&app, &program("demo_app"))?,
        level: 19,
        output: output.unwrap_or_else(|| package.join(OUTPUT)),
    };
    make_installer(&bundle)?;
    let size = fs::metadata(&bundle.output)?.len() as f64 / 1_000_000.0;
    println!("{} ({size:.1} MB)", bundle.output.display());
    Ok(())
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{command:?}: {status}").into())
    }
}

#[cfg(target_os = "macos")]
const OUTPUT: &str = "rs_setup_demo.dmg";

#[cfg(target_os = "macos")]
fn make_app(dir: &Path, program: &Path) -> Result<PathBuf> {
    let app = dir.join("rs_setup Demo.app");
    let contents = app.join("Contents");
    fs::create_dir_all(contents.join("MacOS"))?;
    fs::copy(program, contents.join("MacOS/demo_app"))?;
    let info = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>demo_app</string>
    <key>CFBundleIdentifier</key><string>com.example.demo</string>
    <key>CFBundleName</key><string>rs_setup Demo</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>CFBundleURLTypes</key>
    <array><dict>
        <key>CFBundleURLName</key><string>com.example.demo</string>
        <key>CFBundleURLSchemes</key><array><string>rs-setup-demo</string></array>
    </dict></array>
</dict>
</plist>
"#;
    fs::write(contents.join("Info.plist"), info)?;
    Ok(app)
}

#[cfg(target_os = "macos")]
fn make_installer(bundle: &Bundle) -> Result<()> {
    let installer = rs_setup_bundle::MacosInstaller {
        name: "Install rs_setup Demo".into(),
        icon: None,
        minimum_system_version: "11.0".into(),
    };
    // A real project uses its certificate here, and notarizes the `.dmg`.
    rs_setup_bundle::macos_dmg(bundle, &installer, &mut |artifact, path| {
        println!("signing {artifact:?}");
        let mut codesign = Command::new("codesign");
        codesign.args(["--force", "--sign", "-"]).arg(path);
        run(&mut codesign).map_err(|e| std::io::Error::other(e.to_string()))
    })?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
const OUTPUT: &str = "rs_setup_demo_setup.exe";

#[cfg(not(target_os = "macos"))]
fn make_app(dir: &Path, program: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir.join("docs"))?;
    fs::copy(program, dir.join("demo_app.exe"))?;
    fs::write(dir.join("docs/readme.txt"), "This is the rs_setup demo.\n")?;
    Ok(dir.into())
}

#[cfg(not(target_os = "macos"))]
fn make_installer(bundle: &Bundle) -> Result<()> {
    // A real project runs signtool here.
    rs_setup_bundle::windows_setup(bundle, &mut |artifact, _| {
        println!("not signing {artifact:?}");
        Ok(())
    })?;
    Ok(())
}
