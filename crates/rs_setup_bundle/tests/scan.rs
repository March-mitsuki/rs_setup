use std::fs;

use rs_setup_bundle::scan;
use rs_setup_core::{EntryKind, Manifest};
use semver::Version;

fn scan_dir(root: &std::path::Path) -> std::io::Result<Manifest> {
    scan(root, "com.example.demo", Version::new(1, 0, 0))
}

#[test]
fn lists_parents_before_children_with_hashes() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("lib/empty")).unwrap();
    fs::write(root.path().join("lib/a.txt"), "abc").unwrap();

    let manifest = scan_dir(root.path()).unwrap();
    let paths: Vec<_> = manifest.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, ["lib", "lib/a.txt", "lib/empty"]);
    assert_eq!(manifest.size(), 3);
    assert_eq!(
        manifest.entries[1].kind,
        EntryKind::File {
            size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            executable: false,
        }
    );
}

#[cfg(unix)]
#[test]
fn keeps_symlinks_and_executable_bits() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = tempfile::tempdir().unwrap();
    let tool = root.path().join("tool");
    fs::write(&tool, "").unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir(root.path().join("lib")).unwrap();
    symlink("../tool", root.path().join("lib/link")).unwrap();

    let entries = scan_dir(root.path()).unwrap().entries;
    let link = EntryKind::Symlink {
        target: "../tool".into(),
    };
    assert_eq!(entries[1].kind, link);
    assert!(matches!(
        entries[2].kind,
        EntryKind::File {
            executable: true,
            ..
        }
    ));
}

#[cfg(unix)]
#[test]
fn rejects_symlinks_out_of_the_payload() {
    for target in ["/etc/hosts", "../outside", "a/../../outside"] {
        let root = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(target, root.path().join("link")).unwrap();
        assert!(scan_dir(root.path()).is_err(), "{target}");
    }
}
