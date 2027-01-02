//! Managing Pythons, without a window.

mod common;

use std::fs;

use common::{World, library, minor, python};
use python_manager::{Installed, Offer, Problem};
use rs_setup::{Blocked, Decision, Error, Event, Observer, Silent};

fn offers(world: &World) -> Vec<Offer> {
    world.pythons().offers(&mut Silent).unwrap()
}

fn installed(world: &World) -> Vec<String> {
    let installed = world.pythons().installed().unwrap();
    installed.iter().map(|i| i.version.to_string()).collect()
}

fn install(world: &World, offer: &Offer) {
    world.pythons().install(offer, &mut Silent).unwrap();
}

/// What should be installed: the archive, and the changes that are listed.
fn expected(world: &World, version: &str) -> Vec<(String, String)> {
    let minor = minor(version);
    let mut files = python(minor, version);
    if !cfg!(windows) {
        let dir = world.home().pythons().join(minor.to_string());
        let moved = format!("build_time_vars = {{'prefix': '{}'}}", dir.display());
        files[2].1 = moved;
    }
    let managed = library(&minor.to_string()).join("EXTERNALLY-MANAGED");
    let managed = managed.to_str().unwrap().replace('\\', "/");
    let found = world.files(&minor.to_string());
    let contents = found.iter().find(|(name, _)| *name == managed);
    let (_, contents) = contents.expect("pip has to be told");
    assert!(contents.starts_with("[externally-managed]\nError="));
    files.push((managed, contents.clone()));
    files.sort();
    files
}

#[test]
fn versions_are_side_by_side() {
    let world = World::new();
    world.publish(&["3.14.1+2", "3.13.9+2"]);
    let all = offers(&world);
    let versions: Vec<_> = all.iter().map(|o| o.version.to_string()).collect();
    assert_eq!(versions, ["3.14.1+2", "3.13.9+2"]);
    let size = world.pythons().size(&all[0], &mut Silent).unwrap();
    let archive = world.path("server/python_3.14.1_2.tar.gz");
    assert_eq!(size, archive.metadata().unwrap().len());

    for offer in &all {
        install(&world, offer);
    }
    assert_eq!(installed(&world), ["3.14.1+2", "3.13.9+2"]);
    assert_eq!(world.files("3.14"), expected(&world, "3.14.1+2"));
    assert_eq!(world.files("3.13"), expected(&world, "3.13.9+2"));
    assert!(!world.home().downloads().exists());
    let python = &world.pythons().installed().unwrap()[0];
    assert!(python.program().exists());

    // A new patch version, and the same one built again.
    world.publish(&["3.14.2+3", "3.13.9+3"]);
    for offer in &offers(&world) {
        install(&world, offer);
    }
    assert_eq!(installed(&world), ["3.14.2+3", "3.13.9+3"]);
    assert_eq!(world.files("3.14"), expected(&world, "3.14.2+3"));
    // Virtual environments have this path in them.
    let dir = world.home().pythons().join("3.14");
    assert_eq!(world.pythons().installed().unwrap()[0].dir, dir);

    let pythons = world.pythons();
    pythons.uninstall(all[0].minor, &mut Silent).unwrap();
    assert_eq!(installed(&world), ["3.13.9+3"]);
    assert_eq!(world.files("3.13"), expected(&world, "3.13.9+3"));
    world.home().clean();
    assert!(world.home().pythons().join("3.13").exists());
    pythons.uninstall_all(&mut Silent).unwrap();
    world.home().clean();
    assert!(!world.home().dir().exists());
}

#[test]
fn packages_are_found_before_they_are_deleted() {
    let world = World::new();
    world.publish(&["3.14.1+1"]);
    install(&world, &offers(&world)[0]);
    let packages = |world: &World| -> Vec<Installed> { world.pythons().installed().unwrap() };
    assert!(packages(&world)[0].packages.is_empty());
    world.add_package("3.14", "six-1.17.0");
    assert_eq!(packages(&world)[0].packages, ["six 1.17.0"]);
    world.publish(&["3.14.2+2"]);
    install(&world, &offers(&world)[0]);
    assert!(packages(&world)[0].packages.is_empty());
}

#[test]
fn a_failed_upgrade_leaves_the_old_version() {
    let world = World::new();
    world.publish(&["3.14.1+1"]);
    install(&world, &offers(&world)[0]);
    let before = world.files("3.14");
    let fails = |offer: &Offer| {
        let error = world.pythons().install(offer, &mut Silent).unwrap_err();
        assert_eq!(world.files("3.14"), before, "{error}");
        assert_eq!(installed(&world), ["3.14.1+1"]);
        error
    };

    world.publish(&["3.14.2+2"]);
    let good = offers(&world).remove(0);
    let other = Offer {
        sha256: "0".repeat(64),
        ..good.clone()
    };
    let error = fails(&other);
    assert!(matches!(error, Problem::Setup(Error::WrongContents(_))));
    let missing = Offer {
        url: format!("{}/missing.tar.gz", world.url),
        ..good.clone()
    };
    fails(&missing);
    let row = world.publish_archive("3.14.3+2", &[("readme".into(), "no Python".into())]);
    fs::write(world.path("server/list.ndjson"), row).unwrap();
    let error = fails(&offers(&world)[0]);
    assert!(matches!(error, Problem::NotPython(_)));

    // Cancelled at every point, until it gets through.
    let mut stop = Stop::default();
    let mut stopped = 0;
    while let Err(error) = world.pythons().install(&good, &mut stop) {
        assert!(error.is_cancelled(), "{error}");
        assert_eq!(world.files("3.14"), before);
        stopped += 1;
        stop = Stop {
            after: stopped,
            ..Stop::default()
        };
    }
    assert!(stopped > 10, "{stopped}");
    assert_eq!(installed(&world), ["3.14.2+2"]);
    assert_eq!(world.files("3.14"), expected(&world, "3.14.2+2"));
    assert!(!world.home().downloads().exists());
    assert!(!stop.went_back, "the progress went back");
}

/// Cancels when it is asked for the nth time, and watches the progress.
#[derive(Default)]
struct Stop {
    after: usize,
    asked: usize,
    last: f64,
    went_back: bool,
}

impl Observer for Stop {
    fn on_event(&mut self, event: Event) {
        if let Event::Progress { done, total } = event {
            let part = done as f64 / total as f64;
            self.went_back |= part < self.last || part > 1.0;
            self.last = part;
        }
    }

    fn on_blocked(&mut self, _: &Blocked) -> Decision {
        Decision::Abort
    }

    fn cancelled(&mut self) -> bool {
        self.asked += 1;
        self.asked > self.after
    }
}

/// Programs have to be closed first, as the files would change below them.
#[cfg(windows)]
#[test]
fn a_python_in_use_is_not_replaced() {
    struct Close(Option<fs::File>, bool);

    impl Observer for Close {
        fn on_event(&mut self, _: Event) {}

        fn on_blocked(&mut self, _: &Blocked) -> Decision {
            if !self.1 {
                return Decision::Abort;
            }
            self.0 = None;
            Decision::Retry
        }
    }

    use std::os::windows::fs::OpenOptionsExt;
    let world = World::new();
    world.publish(&["3.14.1+1"]);
    install(&world, &offers(&world)[0]);
    let program = world.pythons().installed().unwrap()[0].program();
    world.publish(&["3.14.2+2"]);
    let offer = offers(&world).remove(0);
    // Like a program that runs, it lets nobody delete it.
    let open = || {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&program)
    };
    let mut keep = Close(Some(open().unwrap()), false);
    let failed = world.pythons().install(&offer, &mut keep);
    assert!(failed.is_err());
    drop(keep);
    assert_eq!(installed(&world), ["3.14.1+1"]);
    let mut close = Close(Some(open().unwrap()), true);
    world.pythons().install(&offer, &mut close).unwrap();
    assert!(close.0.is_none(), "nobody asked");
    assert_eq!(installed(&world), ["3.14.2+2"]);
}
