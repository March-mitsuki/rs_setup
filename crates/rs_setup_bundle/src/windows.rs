use std::fs::{self, File};
use std::io;
use std::path::Path;

use rs_setup_core::{Entry, Manifest};

use crate::pack::{append, write_release};
use crate::scan::scan_file;
use crate::{
    Artifact, Bundle, Result, Sign, add_components, attach, copy_dir, io_error, scan, sign,
    work_dir,
};

const UNINSTALLER: &str = "uninstall.exe";

/// Makes a single `setup.exe`, and another one if the bundle is also
/// [`online`](Bundle::online).
///
/// The uninstaller is the same program with a payload that has no files.
pub fn windows_setup(bundle: &Bundle, sign_with: Sign<'_>) -> Result<()> {
    let work = work_dir(&bundle.output)?;
    let app = work.path().join("app");
    copy_dir(&bundle.app, &app)?;
    sign(sign_with, Artifact::App, &app)?;
    let manifest = scan(&app, &*bundle.app_id, bundle.version.clone());
    let mut manifest = manifest.map_err(io_error(&app))?;
    add_components(&mut manifest, &bundle.components)?;

    let uninstaller = work.path().join(UNINSTALLER);
    fs::copy(&bundle.installer, &uninstaller).map_err(io_error(&bundle.installer))?;
    let nothing = Manifest {
        app_id: bundle.app_id.clone(),
        version: bundle.version.clone(),
        components: Vec::new(),
        entries: Vec::new(),
        uninstaller: None,
        uninstall_only: true,
    };
    let no_files = |_: &_| Err(io::ErrorKind::NotFound.into());
    attach(&uninstaller, &nothing, no_files, bundle.level)?;
    sign(sign_with, Artifact::Uninstaller, &uninstaller)?;
    let entry = scan_file(&uninstaller, UNINSTALLER).map_err(io_error(&uninstaller))?;
    manifest.uninstaller = Some(entry);

    let count = manifest.files().count();
    let open = || {
        // The app may have a file with the same path, so count them.
        let mut left = count;
        let (app, uninstaller) = (&app, &uninstaller);
        move |file: &Entry| {
            left -= 1;
            match left {
                0 => File::open(uninstaller),
                _ => File::open(file.path.under(app)),
            }
        }
    };
    let setup = work.path().join("setup.exe");
    fs::copy(&bundle.installer, &setup).map_err(io_error(&bundle.installer))?;
    attach(&setup, &manifest, open(), bundle.level)?;
    sign(sign_with, Artifact::Installer, &setup)?;

    if let Some(online) = &bundle.online {
        let release = online.write(bundle, &manifest, open(), sign_with)?;
        online_setup(bundle, &release, &online.output, sign_with)?;
    }
    fs::rename(&setup, &bundle.output).map_err(io_error(&bundle.output))
}

fn online_setup(bundle: &Bundle, release: &[u8], output: &Path, sign_with: Sign<'_>) -> Result<()> {
    let work = work_dir(output)?;
    let setup = work.path().join("setup.exe");
    fs::copy(&bundle.installer, &setup).map_err(io_error(&bundle.installer))?;
    append(&setup, |file| write_release(release, file))?;
    sign(sign_with, Artifact::OnlineInstaller, &setup)?;
    fs::rename(&setup, output).map_err(io_error(output))
}
