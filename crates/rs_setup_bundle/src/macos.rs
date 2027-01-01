use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use plist::{Dictionary, Value};
use rs_setup_core::Entry;
use rs_setup_core::pack::MACOS_PATH;

use crate::pack::write_release;
use crate::{
    Artifact, Bundle, Error, Result, Sign, add_components, copy_dir, io_error, scan, sign,
    work_dir, write_pack,
};

/// How the installer itself looks.
#[derive(Clone, Debug)]
pub struct MacosInstaller {
    /// The file name of the installer without `.app`, which is also the title of
    /// the `.dmg`.
    pub name: String,
    /// An `.icns` file.
    pub icon: Option<PathBuf>,
    /// The oldest macOS the installer runs on, such as `11.0`.
    pub minimum_system_version: String,
}

/// Makes a `.dmg` with an installer `.app` inside, which holds the app. Makes
/// another one if the bundle is also [`online`](Bundle::online). Only available on
/// macOS.
pub fn macos_dmg(bundle: &Bundle, installer: &MacosInstaller, sign_with: Sign<'_>) -> Result<()> {
    let work = work_dir(&bundle.output)?;
    let name = bundle.app.file_name().unwrap_or("app".as_ref());
    let app = work.path().join(name);
    copy_dir(&bundle.app, &app)?;
    sign(sign_with, Artifact::App, &app)?;
    let manifest = scan(&app, &*bundle.app_id, bundle.version.clone());
    let mut manifest = manifest.map_err(io_error(&app))?;
    add_components(&mut manifest, &bundle.components)?;

    let open = |entry: &Entry| File::open(entry.path.under(&app));
    let dmg = Dmg {
        bundle,
        installer,
        artifact: Artifact::Installer,
        output: &bundle.output,
    };
    let write = |file: &mut File| write_pack(&manifest, open, bundle.level, file);
    dmg.write(write, sign_with)?;

    if let Some(online) = &bundle.online {
        let release = online.write(bundle, &manifest, open, sign_with)?;
        let dmg = Dmg {
            artifact: Artifact::OnlineInstaller,
            output: &online.output,
            ..dmg
        };
        dmg.write(|file| write_release(&release, file), sign_with)?;
    }
    Ok(())
}

struct Dmg<'a> {
    bundle: &'a Bundle,
    installer: &'a MacosInstaller,
    /// What the `.app` inside is.
    artifact: Artifact,
    output: &'a Path,
}

impl Dmg<'_> {
    /// Calls `pack` to write what the installer carries.
    fn write(
        &self,
        pack: impl FnOnce(&mut File) -> io::Result<()>,
        sign_with: Sign<'_>,
    ) -> Result<()> {
        let Self {
            bundle,
            installer,
            artifact,
            output,
        } = *self;
        let work = work_dir(output)?;
        // Everything in here ends up in the `.dmg`.
        let volume = work.path().join("volume");
        let installer_app = volume.join(format!("{}.app", installer.name));
        let contents = installer_app.join("Contents");
        for dir in ["MacOS", "Resources"] {
            let dir = contents.join(dir);
            fs::create_dir_all(&dir).map_err(io_error(&dir))?;
        }
        let program = contents.join("MacOS").join(&installer.name);
        fs::copy(&bundle.installer, &program).map_err(io_error(&bundle.installer))?;
        if let Some(icon) = &installer.icon {
            let target = contents.join("Resources/icon.icns");
            fs::copy(icon, target).map_err(io_error(icon))?;
        }
        write_info(bundle, installer, &contents.join("Info.plist"))?;

        let path = contents.join(MACOS_PATH);
        let mut file = File::create(&path).map_err(io_error(&path))?;
        pack(&mut file).map_err(io_error(&path))?;
        file.sync_all().map_err(io_error(&path))?;
        sign(sign_with, artifact, &installer_app)?;

        let dmg = work.path().join("installer.dmg");
        create_dmg(&installer.name, &volume, &dmg)?;
        sign(sign_with, Artifact::Dmg, &dmg)?;
        fs::rename(&dmg, output).map_err(io_error(output))
    }
}

fn write_info(bundle: &Bundle, installer: &MacosInstaller, path: &Path) -> Result<()> {
    let id = format!("{}.installer", bundle.app_id);
    let version = bundle.version.to_string();
    // This one may only have numbers.
    let v = &bundle.version;
    let short_version = format!("{}.{}.{}", v.major, v.minor, v.patch);
    let mut info = Dictionary::new();
    let mut set = |key: &str, value: &str| {
        info.insert(key.into(), Value::String(value.into()));
    };
    set("CFBundleExecutable", &installer.name);
    set("CFBundleIdentifier", &id);
    set("CFBundleInfoDictionaryVersion", "6.0");
    set("CFBundleName", &installer.name);
    set("CFBundlePackageType", "APPL");
    set("CFBundleShortVersionString", &short_version);
    set("CFBundleVersion", &version);
    set("LSMinimumSystemVersion", &installer.minimum_system_version);
    if installer.icon.is_some() {
        set("CFBundleIconFile", "icon");
    }
    info.insert("NSHighResolutionCapable".into(), Value::Boolean(true));
    let written = Value::Dictionary(info).to_file_xml(path);
    written.map_err(|e| io_error(path)(io::Error::other(e)))
}

fn create_dmg(name: &str, volume: &Path, output: &Path) -> Result<()> {
    let mut error = String::new();
    // The system sometimes keeps the new image busy for a moment.
    for _ in 0..5 {
        let result = Command::new("/usr/bin/hdiutil")
            .args(["create", "-quiet", "-ov", "-format", "UDZO"])
            .args(["-fs", "HFS+", "-volname", name, "-srcfolder"])
            .args([volume, output])
            .output()
            .map_err(io_error("/usr/bin/hdiutil"))?;
        if result.status.success() {
            return Ok(());
        }
        error = String::from_utf8_lossy(&result.stderr).trim().to_owned();
        thread::sleep(Duration::from_secs(1));
    }
    Err(Error::Command("hdiutil", error))
}
