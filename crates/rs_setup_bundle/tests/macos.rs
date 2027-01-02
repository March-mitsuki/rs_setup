//! Makes a real `.dmg` and signs what is inside without a certificate.
#![cfg(target_os = "macos")]

mod common;

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::*;
use minisign::{KeyAlgorithm, KeyPair};
use rs_setup_bundle::{Artifact, Bundle, MacosInstaller, Online, macos_dmg};
use rs_setup_core::chunk::ChunkSize;
use rs_setup_core::{Definition, Locations, Options, PublicKey, Setup, Silent};

fn run(program: &str, args: &[&str]) -> io::Result<()> {
    let output = Command::new(program).args(args).output()?;
    if output.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&output.stderr).into_owned();
    Err(io::Error::other(format!("{program} {args:?}: {error}")))
}

fn verify(path: &Path) {
    let path = path.to_str().unwrap();
    run("codesign", &["--verify", "--deep", "--strict", path]).unwrap();
}

fn info(executable: &str, id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
        <key>CFBundleExecutable</key><string>{executable}</string>
        <key>CFBundleIdentifier</key><string>{id}</string></dict></plist>"#
    )
}

/// An app with a framework, which only works with its symlinks intact.
fn make_app(machine: &Machine) -> PathBuf {
    let app = machine.path("Demo.app");
    let program = std::env::current_exe().unwrap();
    let framework = app.join("Contents/Frameworks/Thing.framework");
    let version = framework.join("Versions/A");
    fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    fs::create_dir_all(version.join("Resources")).unwrap();
    fs::write(app.join("Contents/Info.plist"), info("demo", ID)).unwrap();
    fs::copy(&program, app.join("Contents/MacOS/demo")).unwrap();
    let id = "com.example.thing";
    fs::write(version.join("Resources/Info.plist"), info("Thing", id)).unwrap();
    fs::copy(&program, version.join("Thing")).unwrap();
    symlink("A", framework.join("Versions/Current")).unwrap();
    symlink("Versions/Current/Thing", framework.join("Thing")).unwrap();
    symlink("Versions/Current/Resources", framework.join("Resources")).unwrap();
    app
}

/// Mounts a `.dmg` and gives `then` what the installer in it carries.
fn with_pack(machine: &Machine, dmg: &Path, then: impl FnOnce(&Path)) {
    let volume = machine.path("volume");
    let (dmg, mount) = (dmg.to_str().unwrap(), volume.to_str().unwrap());
    let attach = [
        "attach",
        "-nobrowse",
        "-readonly",
        "-mountpoint",
        mount,
        dmg,
    ];
    run("hdiutil", &attach).unwrap();
    let app = volume.join("Install Demo.app");
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        verify(&app);
        then(&app.join("Contents/Resources/payload.pack"));
    }));
    run("hdiutil", &["detach", "-force", mount]).unwrap();
    result.unwrap();
}

#[test]
fn a_dmg_keeps_every_signature_valid() {
    let machine = Machine::new();
    let mut bundle = machine.bundle();
    bundle.app = make_app(&machine);
    bundle.installer = std::env::current_exe().unwrap();
    bundle.output = machine.path("out/Demo.dmg");
    let installer = MacosInstaller {
        name: "Install Demo".into(),
        icon: None,
        minimum_system_version: "11.0".into(),
        keep: false,
    };
    let mut signed = Vec::new();
    macos_dmg(&bundle, &installer, &mut |artifact, path| {
        signed.push(artifact);
        let path = path.to_str().unwrap();
        run("codesign", &["--force", "--deep", "--sign", "-", path])
    })
    .unwrap();
    let order = [Artifact::App, Artifact::Installer, Artifact::Dmg];
    assert_eq!(signed, order);
    verify(&bundle.output);

    with_pack(&machine, &bundle.output, |pack| {
        machine.install(pack).unwrap();
    });
    let installed = machine.path("system/apps/Demo");
    verify(&installed);
    let link = installed.join("Contents/Frameworks/Thing.framework/Thing");
    assert!(link.is_symlink());
}

#[test]
fn an_online_dmg_downloads_the_app() {
    let machine = Machine::new();
    let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
    let key = PublicKey::new(&keys.pk.to_base64()).unwrap();
    let online = machine.path("online/Demo.dmg");
    let bundle = Bundle {
        app: make_app(&machine),
        installer: std::env::current_exe().unwrap(),
        output: machine.path("out/Demo.dmg"),
        online: Some(Online {
            output: online.clone(),
            upload: machine.path("server"),
            keys: vec![key.clone()],
            previous: None,
            chunk_size: ChunkSize::default(),
        }),
        ..machine.bundle()
    };
    let installer = MacosInstaller {
        name: "Install Demo".into(),
        icon: None,
        minimum_system_version: "11.0".into(),
        keep: false,
    };
    let mut signed = Vec::new();
    macos_dmg(&bundle, &installer, &mut |artifact, path| {
        signed.push(artifact);
        if artifact == Artifact::Manifest {
            let signature = minisign::sign(None, &keys.sk, File::open(path)?, None, None);
            let signature = signature.unwrap().into_string();
            return fs::write(format!("{}.minisig2", path.display()), signature);
        }
        let path = path.to_str().unwrap();
        run("codesign", &["--force", "--deep", "--sign", "-", path])
    })
    .unwrap();
    let order = [
        Artifact::App,
        Artifact::Installer,
        Artifact::Dmg,
        Artifact::Manifest,
        Artifact::OnlineInstaller,
        Artifact::Dmg,
    ];
    assert_eq!(signed, order);

    let installed = machine.path("system/apps/Demo.app");
    let open = |pack: &Path| {
        let definition = Definition::new(ID, "Demo")
            .default_install_dir(&installed)
            .public_key(key.clone());
        let (apps, state) = (machine.path("system/apps"), machine.path("system/state"));
        Setup::open_file(definition, pack, Locations::new(apps, state)).unwrap()
    };
    let install = |setup: &Setup| {
        let plan = setup.plan(&Options::default()).unwrap();
        let fetch = plan.fetch(&mut Silent).unwrap();
        let size = fetch.size();
        fetch
            .copy_from(&machine.path("server"), &mut Silent)
            .unwrap();
        plan.execute(&mut Silent).unwrap();
        verify(&installed);
        size
    };
    with_pack(&machine, &online, |pack| {
        let setup = open(pack);
        assert!(install(&setup) > 0);
        // Nothing is missing, so repairing needs no download.
        assert_eq!(install(&setup), 0);
        setup.uninstall(&mut Silent).unwrap();
        assert!(!installed.exists());
    });
}
