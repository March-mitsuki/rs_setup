use std::fs::{self, File};
use std::io;

use rs_setup_core::Manifest;

use crate::scan::scan_file;
use crate::{Artifact, Bundle, Result, Sign, attach, copy_dir, io_error, scan, sign, work_dir};

const UNINSTALLER: &str = "uninstall.exe";

/// Makes a single `setup.exe`.
///
/// The uninstaller is the same program with a payload that has no files.
pub fn windows_setup(bundle: &Bundle, sign_with: Sign<'_>) -> Result<()> {
    let work = work_dir(&bundle.output)?;
    let app = work.path().join("app");
    copy_dir(&bundle.app, &app)?;
    sign(sign_with, Artifact::App, &app)?;

    let uninstaller = work.path().join(UNINSTALLER);
    fs::copy(&bundle.installer, &uninstaller).map_err(io_error(&bundle.installer))?;
    let nothing = Manifest {
        app_id: bundle.app_id.clone(),
        version: bundle.version.clone(),
        entries: Vec::new(),
        uninstaller: None,
        uninstall_only: true,
    };
    let no_files = |_: &_| Err(io::ErrorKind::NotFound.into());
    attach(&uninstaller, &nothing, no_files, bundle.level)?;
    sign(sign_with, Artifact::Uninstaller, &uninstaller)?;

    let manifest = scan(&app, &*bundle.app_id, bundle.version.clone());
    let mut manifest = manifest.map_err(io_error(&app))?;
    let entry = scan_file(&uninstaller, UNINSTALLER).map_err(io_error(&uninstaller))?;
    manifest.uninstaller = Some(entry.clone());

    let setup = work.path().join("setup.exe");
    fs::copy(&bundle.installer, &setup).map_err(io_error(&bundle.installer))?;
    // The app may have a file with the same path, so compare the whole entry.
    let mut left = manifest.files().count();
    let open = |file: &rs_setup_core::Entry| {
        left -= 1;
        match left {
            0 => File::open(&uninstaller),
            _ => File::open(file.path.under(&app)),
        }
    };
    attach(&setup, &manifest, open, bundle.level)?;
    sign(sign_with, Artifact::Installer, &setup)?;
    fs::rename(&setup, &bundle.output).map_err(io_error(&bundle.output))
}
