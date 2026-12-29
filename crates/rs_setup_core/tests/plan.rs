use std::path::Path;

use rs_setup_core::*;
use serde_json::Value;

const ID: &str = "com.example.demo";

#[derive(Debug)]
struct Noop(&'static str);

impl Action for Noop {
    fn id(&self) -> &str {
        self.0
    }
    fn apply(&self, _: &mut ActionCx<'_>) -> Result<Value, ActionError> {
        Ok(Value::Null)
    }
    fn revert(&self, _: &mut ActionCx<'_>, _: &Value) -> Result<(), ActionError> {
        Ok(())
    }
}

fn path(path: &str) -> RelPath {
    RelPath::new(path).unwrap()
}

fn setup(root: &Path, app_id: &str, version: &str, dirs: &[&str]) -> Result<Setup> {
    let entry = |p: &&str| Entry {
        path: path(p),
        kind: EntryKind::Dir,
    };
    let manifest = Manifest {
        app_id: app_id.into(),
        version: version.parse().unwrap(),
        entries: dirs.iter().map(entry).collect(),
    };
    Setup::new(
        Definition::new(ID, "Demo").action(Noop("new")),
        Payload::new(manifest, DirSource(root.into())),
        Locations::new(root.join("apps"), root.join("state")),
    )
}

fn save_receipt(root: &Path, version: &str) -> Receipt {
    let record = |id: &str| ActionRecord {
        id: id.into(),
        saved: Value::Null,
    };
    let receipt = Receipt {
        app_id: ID.into(),
        version: version.parse().unwrap(),
        install_dir: root.join("chosen"),
        paths: ["lib", "lib/old", "bin"].map(path).into(),
        actions: vec![record("first"), record("second")],
    };
    receipt
        .save(&root.join("state").join(ID).join("receipt.json"))
        .unwrap();
    receipt
}

#[test]
fn a_fresh_install_writes_then_runs_actions() {
    let root = tempfile::tempdir().unwrap();
    let setup = setup(root.path(), ID, "1.0.0", &["bin"]).unwrap();
    assert_eq!(setup.detect().unwrap(), Detected::NotInstalled);

    let plan = setup.plan(&Options::default()).unwrap();
    assert!(plan.install_dir.starts_with(root.path().join("apps")));
    assert!(matches!(&plan.steps[..], [Step::Write(_), Step::ApplyAction(id)] if id == "new"));
    assert!(
        !root.path().join("apps").exists(),
        "planning must not touch the system"
    );
}

#[test]
fn an_upgrade_cleans_up_after_the_previous_version() {
    let root = tempfile::tempdir().unwrap();
    save_receipt(root.path(), "1.0.0");
    let setup = setup(root.path(), ID, "1.1.0", &["bin"]).unwrap();
    let plan = setup.plan(&Options::default()).unwrap();

    assert_eq!(plan.install_dir, root.path().join("chosen"));
    assert_eq!(
        plan.steps[1..],
        [
            Step::RevertAction("second".into()),
            Step::RevertAction("first".into()),
            Step::ApplyAction("new".into()),
            Step::Remove(path("lib/old")),
            Step::Remove(path("lib")),
        ]
    );
}

#[test]
fn detect_compares_versions() {
    let root = tempfile::tempdir().unwrap();
    let receipt = save_receipt(root.path(), "1.2.0");
    let detect = |v| setup(root.path(), ID, v, &[]).unwrap().detect().unwrap();
    assert_eq!(detect("1.10.0"), Detected::Older(receipt.clone()));
    assert_eq!(detect("1.2.0"), Detected::Same(receipt.clone()));
    assert_eq!(detect("1.1.9"), Detected::Newer(receipt));
}

#[test]
fn a_payload_for_another_app_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    let result = setup(root.path(), "com.example.other", "1.0.0", &[]);
    assert!(matches!(result, Err(Error::WrongApp { .. })));
}
