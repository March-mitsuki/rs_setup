//! Installing, upgrading, repairing and uninstalling.

mod common;

use std::fs;

use common::*;
use rs_setup_core::*;
use serde_json::Value;

fn install(setup: &Setup) -> Receipt {
    let plan = setup.plan(&Options::default()).unwrap();
    plan.execute(&mut Silent).unwrap()
}

#[test]
fn installs_exactly_what_the_manifest_lists() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let setup = machine.v1();
    assert_eq!(setup.detect().unwrap(), Detected::NotInstalled);

    let plan = setup.plan(&Options::default()).unwrap();
    assert_eq!(plan.kind, PlanKind::Install);
    assert!(!root.path().join("apps").exists(), "a plan changes nothing");
    let receipt = plan.execute(&mut Silent).unwrap();

    assert_eq!(snapshot_of(&machine.install_dir()), expected(&v1_files()));
    assert_eq!(setup.detect().unwrap(), Detected::Same(receipt));
    let siblings = fs::read_dir(root.path().join("apps/deep")).unwrap();
    assert_eq!(siblings.count(), 1, "nothing is left next to the app");
}

#[test]
fn upgrading_replaces_everything() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    install(&machine.v1());
    fs::write(machine.install_dir().join("lib/extra.txt"), "stray").unwrap();

    let setup = machine.v2();
    assert!(matches!(setup.detect().unwrap(), Detected::Older(_)));
    let plan = setup.plan(&Options::default()).unwrap();
    assert_eq!(plan.kind, PlanKind::Upgrade);
    let receipt = plan.execute(&mut Silent).unwrap();

    assert_eq!(snapshot_of(&machine.install_dir()), expected(&v2_files()));
    let registry = snapshot_of(&root.path().join("registry"));
    let pairs = [("added", "2"), ("kept", "2")];
    assert_eq!(registry, pairs.map(|(k, v)| (k.into(), v.into())).into());
    assert!(receipt.retired.is_empty());
}

#[test]
fn repairing_restores_damaged_files() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    install(&machine.v1());
    let before = machine.snapshot();
    let dir = machine.install_dir();
    fs::write(dir.join("app.txt"), "damaged").unwrap();
    fs::remove_file(dir.join("lib/old.txt")).unwrap();
    fs::write(dir.join("stray"), "").unwrap();

    let setup = machine.v1();
    let plan = setup.plan(&Options::default()).unwrap();
    assert_eq!(plan.kind, PlanKind::Repair);
    plan.execute(&mut Silent).unwrap();
    assert_eq!(machine.snapshot(), before);
}

#[test]
fn uninstalling_leaves_nothing() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let before = machine.snapshot();
    install(&machine.v1());
    install(&machine.v2());
    machine.v2().uninstall(&mut Silent).unwrap();
    // Including the parents and the state directory the installer created.
    assert_eq!(machine.snapshot(), before);

    let again = machine.v2().uninstall(&mut Silent);
    assert!(matches!(again, Err(Error::NotInstalled)));
    assert_eq!(machine.snapshot(), before);
}

#[test]
fn an_unknown_directory_is_replaced_only_on_request() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let dir = machine.install_dir();
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("precious"), "do not delete").unwrap();
    let before = machine.snapshot();

    let setup = machine.v1();
    let plan = setup.plan(&Options::default()).unwrap();
    assert_eq!(plan.conflicts, [Conflict::UnknownDirectory(dir.clone())]);
    assert!(matches!(plan.execute(&mut Silent), Err(Error::Conflict(_))));
    assert_eq!(machine.snapshot(), before);

    let mut options = Options::default();
    options.replace_unknown = true;
    setup.plan(&options).unwrap().execute(&mut Silent).unwrap();
    assert_eq!(snapshot_of(&dir), expected(&v1_files()));
}

#[test]
fn an_empty_directory_is_fine() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    fs::create_dir_all(machine.install_dir()).unwrap();
    install(&machine.v1());
}

#[test]
fn files_that_appear_after_the_plan_are_not_deleted() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let setup = machine.v1();
    let plan = setup.plan(&Options::default()).unwrap();
    let dir = machine.install_dir();
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("precious"), "").unwrap();
    assert!(matches!(
        plan.execute(&mut Silent),
        Err(Error::OutdatedPlan)
    ));
    assert!(dir.join("precious").exists());
}

#[test]
fn directories_that_cannot_be_ours_are_refused() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let setup = machine.v1();
    let top = root.path().ancestors().last().unwrap();
    // The last two hold the engine's own state.
    let state = root.path().join("state");
    let ours = state.join(ID).join("app");
    for dir in ["relative".as_ref(), top, root.path(), &state, &ours] {
        let mut options = Options::default();
        options.install_dir = Some(dir.into());
        options.replace_unknown = true;
        let plan = setup.plan(&options);
        assert!(matches!(plan, Err(Error::InvalidInstallDir(_))), "{dir:?}");
    }
}

#[test]
fn an_installed_app_cannot_be_moved() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let setup = machine.v1();
    install(&setup);
    let mut options = Options::default();
    options.install_dir = Some(root.path().join("elsewhere"));
    let plan = setup.plan(&options);
    assert!(matches!(plan, Err(Error::InstalledElsewhere(_))));
}

#[test]
fn deleting_the_app_by_hand_counts_as_not_installed() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    install(&machine.v1());
    fs::remove_dir_all(machine.install_dir()).unwrap();

    // It can go somewhere else now, and the old actions are still taken care of.
    let setup = machine.v2();
    assert_eq!(setup.detect().unwrap(), Detected::NotInstalled);
    let mut options = Options::default();
    options.install_dir = Some(root.path().join("elsewhere"));
    setup.plan(&options).unwrap().execute(&mut Silent).unwrap();
    assert!(!root.path().join("registry/dropped").exists());

    fs::remove_dir_all(root.path().join("elsewhere")).unwrap();
    setup.uninstall(&mut Silent).unwrap();
    assert!(snapshot_of(&root.path().join("registry")).is_empty());
}

#[test]
fn downgrading_needs_permission() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    install(&machine.v2());
    let before = machine.snapshot();

    let old = machine.setup(
        machine
            .definition()
            .action(machine.register("kept", "1"))
            .retired_action(machine.register("added", "2")),
        "1.10.0",
        v1_files(),
    );
    let plan = old.plan(&Options::default()).unwrap();
    assert_eq!(plan.kind, PlanKind::Downgrade);
    assert!(matches!(plan.execute(&mut Silent), Err(Error::Conflict(_))));
    assert_eq!(machine.snapshot(), before);

    let mut options = Options::default();
    options.allow_downgrade = true;
    old.plan(&options).unwrap().execute(&mut Silent).unwrap();
    assert_eq!(snapshot_of(&machine.install_dir()), expected(&v1_files()));
}

#[test]
fn dropping_an_action_without_retiring_it_is_an_error() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    install(&machine.v1());
    let forgetful = machine.setup(machine.definition(), "2.0.0", v2_files());
    let plan = forgetful.plan(&Options::default());
    assert!(matches!(plan, Err(Error::UnknownAction(id)) if id == "kept"));
}

/// Fails after changing something, like a real registration might.
#[derive(Debug)]
struct Broken(Register);

impl Action for Broken {
    fn id(&self) -> &str {
        self.0.id()
    }

    fn apply(&self, cx: &ActionCx<'_>, previous: Option<&Value>) -> Result<Value, ActionError> {
        self.0.apply(cx, previous)?;
        Err("refused".into())
    }

    fn revert(
        &self,
        cx: &ActionCx<'_>,
        saved: &Value,
        previous: Option<&Value>,
    ) -> Result<(), ActionError> {
        assert!(saved.is_null());
        self.0.revert(cx, saved, previous)
    }
}

#[test]
fn a_failing_action_undoes_the_upgrade() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    install(&machine.v1());
    let before = machine.snapshot();
    let definition = machine
        .definition()
        .action(machine.register("dropped", "2"))
        .action(Broken(machine.register("kept", "2")));
    let setup = machine.setup(definition, "2.0.0", v2_files());
    let plan = setup.plan(&Options::default()).unwrap();
    let result = plan.execute(&mut Silent);
    assert!(matches!(result, Err(Error::Action { id, .. }) if id == "kept"));
    assert_eq!(machine.snapshot(), before);
}

#[test]
fn a_damaged_payload_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    install(&machine.v1());
    let before = machine.snapshot();

    let good = v2_files();
    let damaged = [
        // Different contents, too long, too short, missing.
        ("app.txt", "owt"),
        ("app.txt", "two and more"),
        ("app.txt", "t"),
        ("gone.txt", "two"),
    ];
    for file in damaged {
        let mut files = good.clone();
        files.0[0] = file;
        let payload = Payload::new(good.manifest("2.0.0"), files);
        let definition = machine
            .definition()
            .action(machine.register("kept", "2"))
            .retired_action(machine.register("dropped", "1"));
        let locations = Locations::new(root.path().join("apps"), root.path().join("state"));
        let setup = Setup::new(definition, payload, locations).unwrap();
        let result = setup
            .plan(&Options::default())
            .unwrap()
            .execute(&mut Silent);
        assert!(matches!(result, Err(Error::DamagedPayload(_))), "{file:?}");
        assert_eq!(machine.snapshot(), before, "{file:?}");
    }
}

#[test]
fn a_payload_for_another_app_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let payload = Payload::new(v1_files().manifest("1.0.0"), v1_files());
    let definition = Definition::new("com.example.other", "Other");
    let locations = Locations::new(root.path(), root.path());
    let setup = Setup::new(definition, payload, locations);
    assert!(matches!(setup, Err(Error::WrongApp { .. })));
}

#[test]
fn bad_definitions_are_refused() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let twice = machine.definition().action(machine.register("a", ""));
    let bad = [
        Definition::new("demo", "Demo"),
        Definition::new("../com.example", "Demo"),
        Definition::new(ID, "../Demo"),
        Definition::new(ID, "Demo").publisher("a/b"),
        twice.retired_action(machine.register("a", "")),
    ];
    for definition in bad {
        let shown = format!("{definition:?}");
        let payload = Payload::new(v1_files().manifest("1.0.0"), v1_files());
        let setup = Setup::new(definition, payload, Locations::new("a", "b"));
        assert!(matches!(setup, Err(Error::InvalidDefinition(_))), "{shown}");
    }
}

#[test]
fn two_installers_cannot_run_at_once() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let (first, second) = (machine.v1(), machine.v1());
    let second = second.plan(&Options::default()).unwrap();
    let mut result = None;
    let mut observer = At::new(1, || {
        result = Some(second.execute(&mut Silent));
        false
    });
    let plan = first.plan(&Options::default()).unwrap();
    plan.execute(&mut observer).unwrap();
    assert!(matches!(result, Some(Err(Error::Busy))));
    assert_eq!(snapshot_of(&machine.install_dir()), expected(&v1_files()));
}

#[test]
fn leftovers_of_earlier_runs_are_swept() {
    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    let deep = root.path().join("apps/deep");
    let ours = deep.join(format!(".{ID}.1f.old"));
    let others = [format!(".{ID}.other.1f.old"), format!(".{ID}.notes.old")];
    let others = others.map(|name| deep.join(name));
    fs::create_dir_all(ours.join("lib")).unwrap();
    others.iter().for_each(|dir| fs::create_dir(dir).unwrap());
    install(&machine.v1());
    assert!(!ours.exists());
    assert!(others.iter().all(|dir| dir.exists()));
}

/// Something in the way, made in the way each system allows.
struct Obstacle {
    #[cfg(target_os = "macos")]
    dir: std::path::PathBuf,
    #[cfg(windows)]
    _file: fs::File,
}

#[cfg(target_os = "macos")]
fn chflags(flag: &str, dir: &std::path::Path) {
    let mut command = std::process::Command::new("chflags");
    assert!(command.arg(flag).arg(dir).status().unwrap().success());
}

#[cfg(any(windows, target_os = "macos"))]
impl Obstacle {
    #[cfg(target_os = "macos")]
    fn new(dir: &std::path::Path) -> Self {
        chflags("uchg", dir);
        Self { dir: dir.into() }
    }

    #[cfg(windows)]
    fn new(dir: &std::path::Path) -> Self {
        use std::os::windows::fs::OpenOptionsExt;
        let mut options = fs::OpenOptions::new();
        let file = options.read(true).share_mode(1).open(dir.join("app.txt"));
        Self {
            _file: file.unwrap(),
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Obstacle {
    fn drop(&mut self) {
        chflags("nouchg", &self.dir);
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn a_directory_in_use_can_be_retried_or_left_alone() {
    struct Ask {
        obstacle: Option<Obstacle>,
        retry: bool,
        asked: usize,
    }
    impl Observer for Ask {
        fn on_event(&mut self, _: Event) {}
        fn on_blocked(&mut self, blocked: &Blocked) -> Decision {
            assert!(blocked.path.ends_with("Demo"));
            self.asked += 1;
            self.obstacle = None;
            if self.retry {
                Decision::Retry
            } else {
                Decision::Abort
            }
        }
    }

    let root = tempfile::tempdir().unwrap();
    let machine = Machine::new(root.path());
    install(&machine.v1());
    let before = machine.snapshot();
    let ask = |retry| Ask {
        obstacle: Some(Obstacle::new(&machine.install_dir())),
        retry,
        asked: 0,
    };

    let setup = machine.v2();
    let mut abort = ask(false);
    let result = setup.plan(&Options::default()).unwrap().execute(&mut abort);
    assert!(matches!(result, Err(Error::InUse(_))), "{result:?}");
    assert_eq!(abort.asked, 1);
    assert_eq!(machine.snapshot(), before);

    let mut retry = ask(true);
    let plan = setup.plan(&Options::default()).unwrap();
    plan.execute(&mut retry).unwrap();
    assert_eq!(retry.asked, 1);
    assert_eq!(snapshot_of(&machine.install_dir()), expected(&v2_files()));
}
