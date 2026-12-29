//! Writing packs and reading them back.

mod common;

use std::fs;

use common::*;
use rs_setup_bundle::{Artifact, windows_setup};
use rs_setup_core::{Error, Payload};

#[test]
fn a_pack_can_be_installed() {
    let machine = Machine::new();
    let pack = machine.path("pack");
    machine.write_pack(&pack);
    machine.install(&pack).unwrap();
    machine.assert_installed();
    let packed = fs::metadata(&pack).unwrap().len();
    assert!(packed < numbers().len() as u64 / 2, "{packed} bytes");
}

#[test]
fn damage_is_found_before_anything_changes() {
    let machine = Machine::new();
    let path = machine.path("pack");
    machine.write_pack(&path);
    let good = fs::read(&path).unwrap();
    let check = |bytes: &[u8], what: &str| {
        fs::write(&path, bytes).unwrap();
        match machine.install(&path) {
            // Some bits, such as those of the header, do not matter.
            Ok(()) => {
                machine.assert_installed();
                fs::remove_dir_all(machine.path("system")).unwrap();
                return false;
            }
            Err(Error::DamagedPayload(_)) => {}
            Err(error) => panic!("{what}: {error}"),
        }
        assert!(!machine.path("system/apps").exists(), "{what}");
        true
    };

    let mut found = 0;
    let places: Vec<_> = (0..good.len()).step_by(good.len() / 60).collect();
    for at in &places {
        let mut bad = good.clone();
        bad[*at] ^= 0x10;
        found += usize::from(check(&bad, &format!("changed at {at}")));
    }
    assert!(found + 2 >= places.len(), "{found} of {}", places.len());
    // Everything from the first few bytes on is recognized as a payload.
    for len in (16..good.len()).step_by(good.len() / 20) {
        assert!(check(&good[..len], &format!("cut off at {len}")));
    }
}

#[test]
fn a_program_without_a_payload_says_so() {
    let machine = Machine::new();
    let payload = Payload::open(&machine.path("installer"));
    assert!(matches!(payload, Err(Error::NoPayload)));
    let payload = Payload::open(&machine.path("app/app.exe"));
    assert!(matches!(payload, Err(Error::NoPayload)));
}

#[test]
fn a_cut_off_setup_says_so() {
    let machine = Machine::new();
    let bundle = machine.bundle();
    windows_setup(&bundle, &mut |_, _| Ok(())).unwrap();
    let setup = fs::read(&bundle.output).unwrap();
    fs::write(&bundle.output, &setup[..setup.len() - 5000]).unwrap();
    let payload = Payload::open(&bundle.output);
    assert!(matches!(payload, Err(Error::DamagedPayload(_))));
}

#[test]
fn everything_is_signed_in_order() {
    let machine = Machine::new();
    let bundle = machine.bundle();
    let mut signed = Vec::new();
    let mut uninstaller = Vec::new();
    windows_setup(&bundle, &mut |artifact, path| {
        signed.push(artifact);
        if artifact == Artifact::App {
            // Only the copy is signed.
            assert_ne!(path, bundle.app);
            return fs::write(path.join("signature"), "signed");
        }
        // The payload is there already, so the signature covers it.
        Payload::open(path).unwrap();
        fake_sign(path)?;
        if artifact == Artifact::Uninstaller {
            uninstaller = fs::read(path)?;
        }
        Ok(())
    })
    .unwrap();
    let order = [Artifact::App, Artifact::Uninstaller, Artifact::Installer];
    assert_eq!(signed, order);
    assert!(!machine.path("app/signature").exists());

    machine.install(&bundle.output).unwrap();
    machine.assert_installed();
    assert!(machine.path("system/apps/Demo/signature").exists());
    let state = fs::read_dir(machine.path("system/state").join(ID)).unwrap();
    let mut paths = state.map(|entry| entry.unwrap().path());
    let installed = paths.find(|p| p.to_str().unwrap().contains("uninstall_"));
    let installed = installed.unwrap();
    assert_eq!(fs::read(&installed).unwrap(), uninstaller);
    let payload = Payload::open(&installed).unwrap();
    assert!(payload.manifest.uninstall_only);
    assert_eq!(payload.manifest.version, bundle.version);
}

#[test]
fn a_signed_program_is_refused() {
    let machine = Machine::new();
    fake_sign(&machine.path("installer")).unwrap();
    let result = windows_setup(&machine.bundle(), &mut |_, _| Ok(()));
    let error = result.unwrap_err();
    assert!(matches!(error, rs_setup_bundle::Error::AlreadySigned(_)));
}

#[test]
fn a_failed_signature_leaves_no_output() {
    let machine = Machine::new();
    let bundle = machine.bundle();
    let result = windows_setup(&bundle, &mut |artifact, _| match artifact {
        Artifact::Installer => Err(std::io::Error::other("no certificate")),
        _ => Ok(()),
    });
    assert!(matches!(result, Err(rs_setup_bundle::Error::Sign { .. })));
    let left = fs::read_dir(bundle.output.parent().unwrap()).unwrap();
    assert_eq!(left.count(), 0);
}
