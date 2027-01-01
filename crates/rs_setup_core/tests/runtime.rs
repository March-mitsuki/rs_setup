//! Installers of others. This test program is also the one that is downloaded.

mod common;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;
use rs_setup_core::*;

/// What the downloaded program does: adds a line to a file, and exits with a
/// code.
#[test]
#[ignore = "is run by the other tests"]
fn child() {
    let args: Vec<_> = std::env::args().collect();
    let arg = |name: &str| args.iter().find_map(|arg| arg.strip_prefix(name));
    let Some(mark) = arg("mark=") else { return };
    let before = fs::read_to_string(mark).unwrap_or_default();
    fs::write(mark, before + "ran\n").unwrap();
    std::process::exit(arg("code=").unwrap().parse().unwrap());
}

/// "Downloads" from this computer.
#[derive(Clone, Debug, Default)]
struct Copier(Arc<AtomicUsize>);

impl Fetcher for Copier {
    fn fetch(&self, fetch: Fetch, observer: &mut dyn Observer) -> Result<()> {
        for mut request in fetch.into_requests() {
            let RequestSource::Url(url) = request.source() else {
                panic!("{request:?}");
            };
            let mut file = File::open(url).unwrap();
            request.receive(&mut file, observer)?;
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

struct Runtimes {
    machine: Machine,
    mark: PathBuf,
    copier: Copier,
}

impl Runtimes {
    fn new() -> Self {
        let machine = Machine::new();
        // Outside the install directory, like a real runtime.
        let mark = machine.root.join("data/runtime");
        Self {
            machine,
            mark,
            copier: Copier::default(),
        }
    }

    fn setup(&self, code: i32) -> Setup {
        let program = std::env::current_exe().unwrap();
        let contents = fs::read(&program).unwrap();
        let download = Download {
            url: program.to_str().unwrap().into(),
            size: contents.len() as u64,
            sha256: hash(&contents),
        };
        let mark = self.mark.clone();
        let runtime = Runtime::new("library", download, move || mark.exists())
            .arg("child")
            .arg("--exact")
            .arg("--ignored")
            .arg(format!("mark={}", self.mark.display()))
            .arg(format!("code={code}"));
        let definition = self.machine.definition();
        let definition = definition.fetcher(self.copier.clone()).runtime(runtime);
        let definition = definition.action(self.machine.register("kept", "1"));
        self.machine.setup(definition, "1.0.0", v1_files())
    }

    fn runs(&self) -> usize {
        fs::read_to_string(&self.mark).map_or(0, |text| text.lines().count())
    }

    fn downloads(&self) -> usize {
        self.copier.0.load(Ordering::SeqCst)
    }

    fn cache(&self) -> PathBuf {
        self.machine.locations().cache.join(ID).join("cache")
    }
}

fn is_empty(dir: &Path) -> bool {
    !dir.join("runtimes").exists()
}

#[test]
fn a_missing_runtime_is_installed_and_kept() {
    let runtimes = Runtimes::new();
    let setup = runtimes.setup(0);
    let mut events = At::new(0, || false);
    setup.install(&Options::default(), &mut events).unwrap();
    assert_eq!((runtimes.runs(), runtimes.downloads()), (1, 1));
    assert!(events.events.contains(&Event::Runtime("library".into())));
    assert!(
        !events
            .events
            .contains(&Event::RestartNeeded("library".into()))
    );
    assert!(is_empty(&runtimes.cache()));

    // It is there now.
    setup.install(&Options::default(), &mut Silent).unwrap();
    setup.uninstall(&mut Silent).unwrap();
    assert_eq!((runtimes.runs(), runtimes.downloads()), (1, 1));
    setup.install(&Options::default(), &mut Silent).unwrap();
    assert_eq!((runtimes.runs(), runtimes.downloads()), (1, 1));
}

#[test]
fn a_restart_is_only_reported() {
    // Only Windows has codes this large.
    if !cfg!(windows) {
        return;
    }
    let runtimes = Runtimes::new();
    let mut events = At::new(0, || false);
    let setup = runtimes.setup(3010);
    setup.install(&Options::default(), &mut events).unwrap();
    assert!(
        events
            .events
            .contains(&Event::RestartNeeded("library".into()))
    );
}

#[test]
fn what_counts_is_whether_it_is_there() {
    let runtimes = Runtimes::new();
    // Fails, but leaves the runtime behind.
    let setup = runtimes.setup(5);
    setup.install(&Options::default(), &mut Silent).unwrap();
    assert_eq!(runtimes.runs(), 1);
}

#[test]
fn if_it_fails_the_app_stays_as_it_was() {
    let runtimes = Runtimes::new();
    let machine = &runtimes.machine;
    machine
        .v1()
        .install(&Options::default(), &mut Silent)
        .unwrap();
    let before = machine.snapshot();

    let program = std::env::current_exe().unwrap();
    let contents = fs::read(&program).unwrap();
    let download = Download {
        url: program.to_str().unwrap().into(),
        size: contents.len() as u64,
        sha256: hash(&contents),
    };
    // An unknown option makes the test program fail.
    let runtime = Runtime::new("library", download, || false).arg("--no-such-option");
    let definition = machine.definition();
    let definition = definition.fetcher(runtimes.copier.clone()).runtime(runtime);
    let definition = definition.action(machine.register("kept", "2"));
    let definition = definition.action(machine.register("dropped", "2"));
    let setup = machine.setup(definition, "2.0.0", v2_files());
    let result = setup.install(&Options::default(), &mut Silent);
    assert!(matches!(result, Err(Error::Runtime { ref id, .. }) if id == "library"));

    let _ = fs::remove_dir_all(runtimes.cache());
    assert_same(&machine.snapshot(), &before, "after failing");
}

#[test]
fn it_is_checked_right_before_it_runs() {
    let runtimes = Runtimes::new();
    let setup = runtimes.setup(0);
    let plan = setup.plan(&Options::default()).unwrap();
    // Nothing was downloaded yet.
    assert!(matches!(plan.execute(&mut Silent), Err(Error::NotFetched)));

    let fetch = plan.fetch(&mut Silent).unwrap();
    assert!(fetch.size() > 0);
    runtimes.copier.fetch(fetch, &mut Silent).unwrap();
    let program = fs::read_dir(runtimes.cache().join("runtimes")).unwrap();
    let program = program.map(|entry| entry.unwrap().path()).next().unwrap();
    let mut contents = fs::read(&program).unwrap();
    contents.push(0);
    fs::write(&program, contents).unwrap();
    assert!(matches!(plan.execute(&mut Silent), Err(Error::NotFetched)));
    assert_eq!(runtimes.runs(), 0);

    setup.install(&Options::default(), &mut Silent).unwrap();
    assert_eq!(runtimes.runs(), 1);
}

#[test]
fn definitions_with_runtimes_are_checked() {
    let machine = Machine::new();
    let runtime = |id: &str| {
        let download = Download {
            url: "https://example.com/setup.exe".into(),
            size: 1,
            sha256: hash(b"x"),
        };
        Runtime::new(id, download, || true)
    };
    let fetching = || machine.definition().fetcher(Copier::default());
    for definition in [
        machine.definition().runtime(runtime("a")),
        fetching().runtime(runtime("a")).runtime(runtime("a")),
        fetching().runtime(runtime("../a")),
        fetching().runtime(runtime("a/b")),
    ] {
        let payload = Payload::new(v1_files().manifest("1.0.0"), v1_files());
        let setup = Setup::new(definition, payload, machine.locations());
        assert!(matches!(setup, Err(Error::InvalidDefinition(_))));
    }
}
