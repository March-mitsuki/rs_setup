//! Installing, upgrading, repairing and uninstalling.

mod common;

use std::fs;

use clap::Parser;
use common::*;
use rs_setup_core::*;
use serde_json::Value;

fn install(setup: &Setup) -> Receipt {
    let plan = setup.plan(&Options::default()).unwrap();
    plan.execute(&mut Silent).unwrap()
}

#[test]
fn installs_exactly_what_the_manifest_lists() {
    let machine = Machine::new();
    let setup = machine.v1();
    assert_eq!(setup.detect().unwrap(), Detected::NotInstalled);

    let plan = setup.plan(&Options::default()).unwrap();
    assert_eq!(plan.kind, PlanKind::Install);
    assert!(
        !machine.root.join("apps").exists(),
        "a plan changes nothing"
    );
    let receipt = plan.execute(&mut Silent).unwrap();

    assert_eq!(snapshot_of(&machine.install_dir()), expected(&v1_files()));
    assert_eq!(setup.detect().unwrap(), Detected::Same(receipt));
    let siblings = fs::read_dir(machine.root.join("apps/deep")).unwrap();
    assert_eq!(siblings.count(), 1, "nothing is left next to the app");
}

#[test]
fn upgrading_replaces_everything() {
    let machine = Machine::new();
    install(&machine.v1());
    fs::write(machine.install_dir().join("lib/extra.txt"), "stray").unwrap();

    let setup = machine.v2();
    assert!(matches!(setup.detect().unwrap(), Detected::Older(_)));
    let plan = setup.plan(&Options::default()).unwrap();
    assert_eq!(plan.kind, PlanKind::Upgrade);
    let receipt = plan.execute(&mut Silent).unwrap();

    assert_eq!(snapshot_of(&machine.install_dir()), expected(&v2_files()));
    let registry = snapshot_of(&machine.root.join("registry"));
    let pairs = [("added", "2"), ("kept", "2")];
    assert_eq!(registry, pairs.map(|(k, v)| (k.into(), v.into())).into());
    assert!(receipt.retired.is_empty());

    let state = snapshot_of(&machine.root.join("state").join(ID));
    let uninstallers = state
        .iter()
        .filter(|(name, _)| name.starts_with("uninstall_"));
    let contents: Vec<_> = uninstallers.map(|(_, contents)| contents).collect();
    assert_eq!(contents, ["uninstaller of two"]);
}

#[test]
fn repairing_restores_damaged_files() {
    let machine = Machine::new();
    install(&machine.v1());
    let before = machine.portable_snapshot();
    let dir = machine.install_dir();
    fs::write(dir.join("app.txt"), "damaged").unwrap();
    fs::remove_file(dir.join("lib/old.txt")).unwrap();
    fs::write(dir.join("stray"), "").unwrap();

    let setup = machine.v1();
    let plan = setup.plan(&Options::default()).unwrap();
    assert_eq!(plan.kind, PlanKind::Repair);
    plan.execute(&mut Silent).unwrap();
    assert_eq!(machine.portable_snapshot(), before);
}

#[test]
fn uninstalling_leaves_nothing() {
    let machine = Machine::new();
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
    let machine = Machine::new();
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
    let machine = Machine::new();
    fs::create_dir_all(machine.install_dir()).unwrap();
    install(&machine.v1());
}

#[test]
fn files_that_appear_after_the_plan_are_not_deleted() {
    let machine = Machine::new();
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
    let machine = Machine::new();
    let setup = machine.v1();
    let top = machine.root.ancestors().last().unwrap();
    // The last two hold the engine's own state.
    let state = machine.root.join("state");
    let ours = state.join(ID).join("app");
    for dir in ["relative".as_ref(), top, &machine.root, &state, &ours] {
        let mut options = Options::default();
        options.install_dir = Some(dir.into());
        options.replace_unknown = true;
        let plan = setup.plan(&options);
        assert!(matches!(plan, Err(Error::InvalidInstallDir(_))), "{dir:?}");
    }
}

#[test]
fn an_installed_app_cannot_be_moved() {
    let machine = Machine::new();
    let setup = machine.v1();
    install(&setup);
    let mut options = Options::default();
    options.install_dir = Some(machine.root.join("elsewhere"));
    let plan = setup.plan(&options);
    assert!(matches!(plan, Err(Error::InstalledElsewhere(_))));
}

#[test]
fn deleting_the_app_by_hand_counts_as_not_installed() {
    let machine = Machine::new();
    install(&machine.v1());
    fs::remove_dir_all(machine.install_dir()).unwrap();

    // It can go somewhere else now, and the old actions are still taken care of.
    let setup = machine.v2();
    assert_eq!(setup.detect().unwrap(), Detected::NotInstalled);
    let mut options = Options::default();
    options.install_dir = Some(machine.root.join("elsewhere"));
    setup.plan(&options).unwrap().execute(&mut Silent).unwrap();
    assert!(!machine.root.join("registry/dropped").exists());

    fs::remove_dir_all(machine.root.join("elsewhere")).unwrap();
    setup.uninstall(&mut Silent).unwrap();
    assert!(snapshot_of(&machine.root.join("registry")).is_empty());
}

#[test]
fn downgrading_needs_permission() {
    let machine = Machine::new();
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
    let machine = Machine::new();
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
    let machine = Machine::new();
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
    let machine = Machine::new();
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
        let setup = Setup::new(definition, payload, machine.locations()).unwrap();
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
    let payload = Payload::new(v1_files().manifest("1.0.0"), v1_files());
    let definition = Definition::new("com.example.other", "Other");
    let locations = Locations::new("a", "b");
    let setup = Setup::new(definition, payload, locations);
    assert!(matches!(setup, Err(Error::WrongApp { .. })));
}

#[test]
fn bad_definitions_are_refused() {
    let machine = Machine::new();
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
    let machine = Machine::new();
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
    let machine = Machine::new();
    let deep = machine.root.join("apps/deep");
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
#[cfg(any(windows, target_os = "macos"))]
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

    let machine = Machine::new();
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

/// Not a test: the app that is still running.
#[test]
#[ignore]
fn app() {
    if std::env::var("RS_SETUP_TEST_APP").is_ok() {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn a_running_app_has_to_be_closed_first() {
    struct Close {
        app: std::process::Child,
        asked: usize,
        close: bool,
    }
    impl Observer for Close {
        fn on_event(&mut self, _: Event) {}
        fn on_blocked(&mut self, blocked: &Blocked) -> Decision {
            assert_eq!(blocked.used_by, [name()]);
            self.asked += 1;
            if !self.close {
                return Decision::Abort;
            }
            self.app.kill().unwrap();
            self.app.wait().unwrap();
            Decision::Retry
        }
    }
    fn name() -> String {
        format!("running{}", std::env::consts::EXE_SUFFIX)
    }

    let machine = Machine::new();
    install(&machine.v1());
    let program = machine.install_dir().join(name());
    fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let mut command = std::process::Command::new(program);
    command.args(["--exact", "app", "--ignored"]);
    command.env("RS_SETUP_TEST_APP", "1");
    let mut observer = Close {
        app: command.spawn().unwrap(),
        asked: 0,
        close: false,
    };

    let before = machine.snapshot();
    let setup = machine.v2();
    let plan = setup.plan(&Options::default()).unwrap();
    assert!(matches!(plan.execute(&mut observer), Err(Error::InUse(_))));
    assert!(matches!(
        setup.uninstall(&mut observer),
        Err(Error::InUse(_))
    ));
    assert_eq!((observer.asked, machine.snapshot() == before), (2, true));

    observer.close = true;
    plan.execute(&mut observer).unwrap();
    assert_eq!(observer.asked, 3);
    assert_eq!(snapshot_of(&machine.install_dir()), expected(&v2_files()));
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn waits_for_the_app_that_started_the_update() {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "app", "--ignored"]);
    command.env("RS_SETUP_TEST_APP", "1");
    let mut app = command.spawn().unwrap();
    let args = ["setup".into(), "--wait-pid".into(), app.id().to_string()];
    let args = cli::Args::try_parse_from(args).unwrap();

    let closing = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        app.kill().unwrap();
        app.wait().unwrap();
    });
    let start = std::time::Instant::now();
    args.wait().unwrap();
    assert!(start.elapsed().as_millis() >= 300);
    closing.join().unwrap();
    // It is gone now.
    args.wait().unwrap();
}

#[test]
fn a_log_tells_what_happened() {
    let machine = Machine::new();
    let path = machine.root.join("log");
    let log = ["setup", "--silent", "--log", path.to_str().unwrap()];
    machine
        .v1()
        .run(&cli::Args::try_parse_from(log).unwrap(), &mut Silent)
        .unwrap();
    let uninstall = cli::Args::try_parse_from(log.into_iter().chain(["--uninstall"])).unwrap();
    machine.v1().run(&uninstall, &mut Silent).unwrap();
    assert!(machine.v1().run(&uninstall, &mut Silent).is_err());

    let log = fs::read_to_string(path).unwrap();
    for part in [
        "Demo 1.0.0",
        "app.txt",
        "action kept",
        "failed: the app is not",
    ] {
        assert!(log.contains(part), "{part:?} is missing from {log}");
    }
    assert_eq!(log.matches("succeeded").count(), 2);
}

#[test]
fn an_uninstaller_cannot_install() {
    let machine = Machine::new();
    install(&machine.v1());
    let mut manifest = Files(Vec::new()).manifest("1.0.0");
    manifest.uninstall_only = true;
    let definition = machine
        .definition()
        .action(machine.register("kept", "1"))
        .action(machine.register("dropped", "1"));
    let payload = Payload::new(manifest, Files(Vec::new()));
    let setup = Setup::new(definition, payload, machine.locations()).unwrap();
    let plan = setup.plan(&Options::default());
    assert!(matches!(plan, Err(Error::UninstallOnly)));
    // Without `--uninstall`, as "Installed apps" would start it.
    setup.run(&cli::Args::default(), &mut Silent).unwrap();
    assert!(!machine.install_dir().exists());
}

#[cfg(target_os = "macos")]
#[test]
fn url_schemes_have_to_be_in_the_info_plist() {
    const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
        <plist version="1.0"><dict><key>CFBundleURLTypes</key><array><dict>
        <key>CFBundleURLSchemes</key><array><string>Declared</string></array>
        </dict></array></dict></plist>"#;
    let machine = Machine::new();
    let files = || Files(vec![("Contents/", ""), ("Contents/Info.plist", PLIST)]);
    let install = |scheme, files| {
        let definition = machine.definition().url_scheme(scheme);
        let setup = machine.setup(definition, "1.0.0", files);
        let plan = setup.plan(&Options::default())?;
        plan.execute(&mut Silent)
    };
    for (scheme, files) in [("other", files()), ("declared", v1_files())] {
        let result = install(scheme, files);
        assert!(matches!(result, Err(Error::UndeclaredUrlScheme(s)) if s == scheme));
        assert!(!machine.install_dir().exists());
    }
    install("declared", files()).unwrap();
}

#[test]
fn what_is_installed_can_be_managed_without_its_files() {
    let machine = Machine::new();
    let locations = machine.locations();
    assert_eq!(locations.app_ids().unwrap(), [""; 0]);
    let definition = || {
        let definition = machine.definition();
        let definition = definition.action(machine.register("kept", "1"));
        definition.action(machine.register("dropped", "1"))
    };
    let installed = || Setup::for_installed(definition(), machine.locations()).unwrap();
    let before = machine.snapshot();
    assert_eq!(installed().detect().unwrap(), Detected::NotInstalled);

    machine
        .v1()
        .install(&Options::default(), &mut Silent)
        .unwrap();
    assert_eq!(locations.app_ids().unwrap(), [ID]);
    let setup = installed();
    assert_eq!(setup.version().to_string(), "1.0.0");
    assert!(matches!(setup.detect().unwrap(), Detected::Same(_)));
    let kept = setup.kept_installer().unwrap().unwrap();
    assert_eq!(fs::read_to_string(kept).unwrap(), "uninstaller of one");
    let plan = setup.plan(&Options::default());
    assert!(matches!(plan, Err(Error::UninstallOnly)));

    setup.uninstall(&mut Silent).unwrap();
    assert_eq!(locations.app_ids().unwrap(), [""; 0]);
    assert_same(&machine.snapshot(), &before, "after uninstalling");
}

#[test]
fn an_update_that_is_not_there_never_uninstalls_the_app() {
    let machine = Machine::new();
    machine
        .v1()
        .install(&Options::default(), &mut Silent)
        .unwrap();
    let before = machine.snapshot();
    let setup = || {
        let definition = machine.definition();
        let definition = definition.action(machine.register("kept", "1"));
        let definition = definition.action(machine.register("dropped", "1"));
        Setup::for_installed(definition, machine.locations()).unwrap()
    };
    let mut args = cli::Args::default();
    args.silent = true;
    args.update = true;
    let result = setup().with_args(&args).map(drop);
    assert!(matches!(result, Err(Error::NotFetched)), "{result:?}");
    // The installer forgot to call it.
    let result = setup().run(&args, &mut Silent);
    assert!(matches!(result, Err(Error::UninstallOnly)), "{result:?}");
    assert_same(&machine.snapshot(), &before, "afterwards");
    let updating = setup().fetch_update(&mut Silent).map(drop);
    assert!(matches!(updating, Err(Error::NoInstaller)));
}

#[test]
fn a_plain_directory_has_the_same_name_everywhere() {
    let machine = Machine::new();
    let definition = Definition::new(ID, "Demo 1.0").plain_directory();
    let setup = machine.setup(definition, "1.0.0", v1_files());
    let parent = machine.root.join("elsewhere");
    assert_eq!(setup.install_dir_in(&parent), parent.join("Demo 1.0"));
    assert!(!setup.can_launch());
    let mut options = Options::default();
    options.install_dir = Some(parent.join("Demo 1.0"));
    setup.install(&options, &mut Silent).unwrap();
    assert!(parent.join("Demo 1.0/app.txt").exists());
}
