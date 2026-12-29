//! Every run is stopped at every point, by cancelling it and by killing it.

mod common;

use std::env;
use std::path::Path;
use std::process::Command;

use common::*;
use rs_setup_core::*;

/// The runs that are interrupted, by the name of what they do.
const RUNS: [&str; 4] = ["install", "upgrade", "repair", "uninstall"];

/// Exiting runs no destructors, so to the engine it is the same as being killed.
/// Really crashing would make the system write a report every time.
const KILLED: i32 = 99;

fn prepare(run: &str, machine: &Machine) {
    if run != "install" {
        start("install", machine, &mut Silent).unwrap();
    }
    if run == "repair" {
        let dir = machine.install_dir();
        std::fs::write(dir.join("app.txt"), "damaged").unwrap();
        std::fs::write(dir.join("stray"), "").unwrap();
    }
}

fn setup_for(run: &str, machine: &Machine) -> Setup {
    if run == "upgrade" {
        machine.v2()
    } else {
        machine.v1()
    }
}

fn start(run: &str, machine: &Machine, observer: &mut dyn Observer) -> Result<()> {
    let setup = setup_for(run, machine);
    if run == "uninstall" {
        return setup.uninstall(observer);
    }
    setup.plan(&Options::default())?.execute(observer).map(drop)
}

/// Receipts hold absolute paths, which differ between temporary directories.
fn relative(snapshot: Snapshot, root: &Path) -> Snapshot {
    let root = root.to_str().unwrap().replace('\\', "\\\\");
    let clean = |(path, contents): (String, String)| (path, contents.replace(&root, ""));
    snapshot.into_iter().map(clean).collect()
}

#[test]
fn cancelling_at_any_point_restores_the_previous_state() {
    for run in RUNS {
        let mut cancelled = 0;
        for n in 1.. {
            let root = tempfile::tempdir().unwrap();
            let machine = Machine::new(root.path());
            prepare(run, &machine);
            let before = machine.snapshot();
            let mut observer = At::new(n, || true);
            let result = start(run, &machine, &mut observer);
            if observer.seen < n {
                break;
            }
            match result {
                Err(Error::Cancelled) => {
                    assert_eq!(machine.snapshot(), before, "{run} at {n}");
                    assert!(observer.events.contains(&Event::RollingBack));
                    cancelled += 1;
                }
                // Too late: it had already succeeded.
                Ok(()) => assert_ne!(machine.snapshot(), before, "{run} at {n}"),
                Err(e) => panic!("{run} at {n}: {e}"),
            }
        }
        assert!(cancelled > 5, "{run} was cancelled only {cancelled} times");
    }
}

/// Not a test: the process that gets killed. See `kill_at`.
#[test]
#[ignore]
fn child() {
    let Ok(root) = env::var("RS_SETUP_TEST_ROOT") else {
        return;
    };
    let run = env::var("RS_SETUP_TEST_RUN").unwrap();
    let n = env::var("RS_SETUP_TEST_KILL_AT").unwrap().parse().unwrap();
    let machine = Machine {
        root: root.clone().into(),
    };
    let mut observer = At::new(n, || std::process::exit(KILLED));
    match run.strip_prefix("recover ") {
        Some(run) => drop(setup_for(run, &machine).recover(&mut observer).unwrap()),
        None => start(&run, &machine, &mut observer).unwrap(),
    }
}

/// Kills a run at its nth point. Returns whether it got that far.
fn kill_at(run: &str, root: &Path, n: usize) -> bool {
    let child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "child", "--ignored"])
        .env("RS_SETUP_TEST_ROOT", root)
        .env("RS_SETUP_TEST_RUN", run)
        .env("RS_SETUP_TEST_KILL_AT", n.to_string())
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&child.stdout);
    // A failed assertion must not pass for having been killed.
    assert!(!output.contains("panicked"), "{run} at {n}: {output}");
    child.status.code() == Some(KILLED)
}

fn killing(run: &str) {
    let mut killed = 0;
    for n in 1.. {
        let root = tempfile::tempdir().unwrap();
        let machine = Machine::new(root.path());
        prepare(run, &machine);
        let before = machine.snapshot();
        if !kill_at(run, root.path(), n) {
            break;
        }
        killed += 1;

        let setup = setup_for(run, &machine);
        assert!(
            matches!(setup.detect(), Err(Error::Interrupted)),
            "{run} at {n}"
        );
        assert!(setup.recover(&mut Silent).unwrap());
        assert!(!setup.recover(&mut Silent).unwrap(), "once is enough");
        check(run, &machine, &before, &format!("{run} at {n}"));

        // Whatever happened, starting over has to work.
        if setup.detect().unwrap().receipt().is_some() || run != "uninstall" {
            start(run, &machine, &mut Silent).unwrap();
        }
    }
    assert!(killed > 8, "{run} was killed only {killed} times");
}

/// The machine must be exactly as before or exactly as after the run.
fn check(run: &str, machine: &Machine, before: &Snapshot, at: &str) {
    let now = machine.snapshot();
    if now == *before {
        return;
    }
    assert_eq!(relative(now, &machine.root), finished(run), "{at}");
}

/// The machine after an undisturbed run.
fn finished(run: &str) -> Snapshot {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    prepare(run, &machine);
    start(run, &machine, &mut Silent).unwrap();
    relative(machine.snapshot(), root.path())
}

#[test]
fn killing_an_install_is_recovered_from() {
    killing("install");
}

#[test]
fn killing_an_upgrade_is_recovered_from() {
    killing("upgrade");
}

#[test]
fn killing_a_repair_is_recovered_from() {
    killing("repair");
}

#[test]
fn killing_an_uninstall_is_recovered_from() {
    killing("uninstall");
}

#[test]
fn recovering_can_be_killed_too() {
    for run in ["upgrade", "uninstall"] {
        for n in 1.. {
            let mut reached = false;
            for m in 1.. {
                let root = tempfile::tempdir().unwrap();
                let machine = Machine::new(root.path());
                prepare(run, &machine);
                let before = machine.snapshot();
                reached = kill_at(run, root.path(), n);
                if !reached || !kill_at(&format!("recover {run}"), root.path(), m) {
                    break;
                }
                setup_for(run, &machine).recover(&mut Silent).unwrap();
                check(
                    run,
                    &machine,
                    &before,
                    &format!("{run} at {n}, then at {m}"),
                );
            }
            if !reached {
                break;
            }
        }
    }
}
