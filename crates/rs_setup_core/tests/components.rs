//! Parts of the app that users can leave out.

mod common;

use std::fs;

use common::*;
use rs_setup_core::*;

const MUSIC: (&str, &str) = ("optional_music/theme.ogg", "music");
const TRACKS: (&str, &str) = ("optional_tracks/hill.track", "tracks!");

/// Music is installed by default, tracks are not.
fn setup(machine: &Machine, version: &str, components: &[(&str, bool)]) -> Setup {
    let mut files = v1_files();
    for (file, dir) in [(MUSIC, "optional_music/"), (TRACKS, "optional_tracks/")] {
        files.0.insert(0, file);
        files.0.insert(0, (dir, ""));
    }
    let mut manifest = files.manifest(version);
    let component = |(id, default): &(&str, bool)| Component {
        id: (*id).into(),
        default: *default,
    };
    manifest.components = components.iter().map(component).collect();
    for entry in &mut manifest.entries {
        let component = entry.component.take();
        entry.component = component.filter(|id| components.iter().any(|(c, _)| c == id));
    }
    let payload = Payload::new(manifest, files);
    Setup::new(machine.definition(), payload, machine.locations()).unwrap()
}

const BOTH: [(&str, bool); 2] = [("music", true), ("tracks", false)];

fn change(changes: &[(&str, bool)]) -> Options {
    let mut options = Options::default();
    for (id, wanted) in changes {
        options.components.insert((*id).into(), *wanted);
    }
    options
}

/// Whether music and tracks are there.
fn installed(machine: &Machine) -> [bool; 2] {
    let dir = machine.install_dir();
    assert!(dir.join("app.txt").exists());
    [MUSIC, TRACKS].map(|(path, contents)| {
        let path = dir.join(path);
        let there = path.exists();
        assert_eq!(there, path.parent().unwrap().exists());
        assert!(!there || fs::read_to_string(path).unwrap() == contents);
        there
    })
}

#[test]
fn components_can_be_chosen_and_changed_later() {
    let machine = Machine::new();
    let setup = setup(&machine, "1.0.0", &BOTH);
    let all = setup.component_size("music") + setup.component_size("tracks");
    assert_eq!(all, 12);

    // (changes, what is installed then, kind, size compared to everything)
    let steps = [
        (change(&[]), [true, false], PlanKind::Install, 7),
        (change(&[]), [true, false], PlanKind::Repair, 7),
        (
            change(&[("tracks", true)]),
            [true, true],
            PlanKind::Modify,
            0,
        ),
        (
            change(&[("music", true)]),
            [true, true],
            PlanKind::Repair,
            0,
        ),
        (
            change(&[("music", false)]),
            [false, true],
            PlanKind::Modify,
            5,
        ),
        (change(&[]), [false, true], PlanKind::Repair, 5),
    ];
    let mut size = None;
    for (options, expected, kind, missing) in steps {
        let plan = setup.plan(&options).unwrap();
        assert_eq!(plan.kind, kind);
        let size = *size.get_or_insert(plan.size + missing);
        assert_eq!(plan.size, size - missing);
        let mut progress = At::new(0, || false);
        let receipt = plan.execute(&mut progress).unwrap();
        assert_eq!(installed(&machine), expected);
        assert_eq!(receipt.components, plan.components);
        for (id, expected) in ["music", "tracks"].iter().zip(expected) {
            assert_eq!(receipt.components[*id], expected);
            assert_eq!(setup.wants_component(&Options::default(), id), expected);
        }
        let last = progress.events.iter().rev().find_map(|event| match event {
            Event::Progress { done, total } => Some((*done, *total)),
            _ => None,
        });
        assert_eq!(last, Some((plan.size, plan.size)));
    }
    let unknown = setup.plan(&change(&[("maps", true)]));
    assert!(matches!(unknown, Err(Error::UnknownComponent(id)) if id == "maps"));
    setup.uninstall(&mut Silent).unwrap();
}

#[test]
fn upgrading_keeps_the_choice() {
    let machine = Machine::new();
    let old = setup(&machine, "1.0.0", &[("music", true)]);
    old.install(&change(&[("music", false)]), &mut Silent)
        .unwrap();
    // Without a component of their own, they are always installed.
    assert_eq!(installed(&machine), [false, true]);

    // Tracks are new, so their default counts.
    let new = setup(&machine, "2.0.0", &[("music", true), ("tracks", false)]);
    let receipt = new.install(&Options::default(), &mut Silent).unwrap();
    assert_eq!(installed(&machine), [false, false]);
    assert_eq!(receipt.components.len(), 2);
    new.uninstall(&mut Silent).unwrap();

    // The choice ends with the installation.
    new.install(&Options::default(), &mut Silent).unwrap();
    assert_eq!(installed(&machine), [true, false]);
}

/// 0.1 did not write down any components.
#[test]
fn a_receipt_without_components_is_fine() {
    let machine = Machine::new();
    setup(&machine, "1.0.0", &[])
        .install(&Options::default(), &mut Silent)
        .unwrap();
    let path = machine.root.join("state").join(ID).join("receipt.json");
    let mut receipt: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let removed = receipt.as_object_mut().unwrap().remove("components");
    assert!(removed.is_some());
    fs::write(&path, receipt.to_string()).unwrap();

    let new = setup(&machine, "2.0.0", &BOTH);
    new.install(&Options::default(), &mut Silent).unwrap();
    assert_eq!(installed(&machine), [true, false]);
}

#[test]
fn a_cancelled_change_is_undone() {
    let machine = Machine::new();
    let setup = setup(&machine, "1.0.0", &BOTH);
    setup.install(&Options::default(), &mut Silent).unwrap();
    let before = machine.snapshot();
    for n in 1.. {
        let options = change(&[("music", false), ("tracks", true)]);
        let result = setup.install(&options, &mut At::new(n, || true));
        if result.is_ok() {
            assert!(n > 10);
            break;
        }
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert_same(&machine.snapshot(), &before, &format!("point {n}"));
    }
    assert_eq!(installed(&machine), [false, true]);
}
