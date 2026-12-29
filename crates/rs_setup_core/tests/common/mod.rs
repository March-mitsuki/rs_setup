#![allow(dead_code)] // Not every test binary uses everything.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use rs_setup_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const ID: &str = "com.example.demo";

/// Files given as `(path, contents)`. A path ending in `/` is a directory, and
/// contents starting with `->` make a symlink.
#[derive(Clone, Debug)]
pub struct Files(pub Vec<(&'static str, &'static str)>);

impl Files {
    pub fn manifest(&self, version: &str) -> Manifest {
        let entry = |(path, contents): &(&str, &str)| {
            let kind = if path.ends_with('/') {
                EntryKind::Dir
            } else if let Some(target) = contents.strip_prefix("->") {
                EntryKind::Symlink {
                    target: target.into(),
                }
            } else {
                EntryKind::File {
                    size: contents.len() as u64,
                    sha256: hash(contents.as_bytes()),
                    executable: path.ends_with(".sh"),
                }
            };
            let path = RelPath::new(path.trim_end_matches('/')).unwrap();
            Entry { path, kind }
        };
        Manifest {
            app_id: ID.into(),
            version: version.parse().unwrap(),
            entries: self.0.iter().map(entry).collect(),
        }
    }
}

impl Source for Files {
    fn read(
        &self,
        manifest: &Manifest,
        visit: &mut dyn FnMut(&Entry, &mut dyn Read) -> Result<()>,
    ) -> Result<()> {
        for entry in &manifest.entries {
            let file = self.0.iter().find(|(path, _)| *path == entry.path.as_str());
            if let (EntryKind::File { .. }, Some((_, contents))) = (&entry.kind, file) {
                visit(entry, &mut contents.as_bytes())?;
            }
        }
        Ok(())
    }
}

pub fn hash(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Keeps `value` in a file outside the install directory, as a registry entry
/// would be.
#[derive(Debug)]
pub struct Register {
    pub id: &'static str,
    pub value: &'static str,
    pub dir: PathBuf,
}

impl Action for Register {
    fn id(&self) -> &str {
        self.id
    }

    fn apply(&self, cx: &ActionCx<'_>, _: Option<&Value>) -> Result<Value, ActionError> {
        assert!(cx.install_dir.is_dir(), "the files have to be in place");
        fs::write(self.dir.join(self.id), self.value)?;
        Ok(json!({ "value": self.value }))
    }

    fn revert(
        &self,
        _: &ActionCx<'_>,
        _: &Value,
        previous: Option<&Value>,
    ) -> Result<(), ActionError> {
        let path = self.dir.join(self.id);
        match previous {
            Some(previous) => fs::write(path, previous["value"].as_str().unwrap())?,
            None if path.exists() => fs::remove_file(path)?,
            None => {}
        }
        Ok(())
    }
}

/// A temporary system to install into.
pub struct Machine {
    pub root: PathBuf,
}

impl Machine {
    pub fn new(root: &Path) -> Self {
        fs::create_dir_all(root.join("registry")).unwrap();
        // Outside the install directory, so it must survive everything.
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("data/settings"), "mine").unwrap();
        Self { root: root.into() }
    }

    pub fn install_dir(&self) -> PathBuf {
        self.root.join("apps/deep/Demo")
    }

    pub fn definition(&self) -> Definition {
        Definition::new(ID, "Demo").default_install_dir(self.install_dir())
    }

    pub fn register(&self, id: &'static str, value: &'static str) -> Register {
        let dir = self.root.join("registry");
        Register { id, value, dir }
    }

    pub fn setup(&self, definition: Definition, version: &str, files: Files) -> Setup {
        let payload = Payload::new(files.manifest(version), files);
        let locations = Locations::new(self.root.join("apps"), self.root.join("state"));
        Setup::new(definition, payload, locations).unwrap()
    }

    pub fn v1(&self) -> Setup {
        let definition = self.definition();
        let definition = definition.action(self.register("kept", "1"));
        let definition = definition.action(self.register("dropped", "1"));
        self.setup(definition, "1.0.0", v1_files())
    }

    /// Changes `kept`, drops `dropped` and adds `added`.
    pub fn v2(&self) -> Setup {
        let definition = self.definition();
        let definition = definition.action(self.register("kept", "2"));
        let definition = definition.action(self.register("added", "2"));
        let definition = definition.retired_action(self.register("dropped", "1"));
        self.setup(definition, "2.0.0", v2_files())
    }

    /// Everything on the machine: contents, and executable bits and symlinks
    /// where the system has them.
    pub fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::new();
        scan(&self.root, &self.root, &mut snapshot);
        // Written anew by every run. It only matters whether it is there.
        for (path, contents) in &mut snapshot {
            if path.ends_with("receipt.json") {
                let mut receipt: Value = serde_json::from_str(contents).unwrap();
                receipt["run"] = Value::Null;
                *contents = receipt.to_string();
            }
        }
        snapshot
    }
}

pub fn v1_files() -> Files {
    let mut files = vec![
        ("app.txt", "one"),
        ("run.sh", "echo one"),
        ("lib/", ""),
        ("lib/old.txt", "only in one"),
        ("empty/", ""),
    ];
    if cfg!(unix) {
        files.push(("lib/link", "->../app.txt"));
    }
    Files(files)
}

pub fn v2_files() -> Files {
    Files(vec![
        ("app.txt", "two"),
        ("run.sh", "echo two"),
        ("lib/", ""),
        ("lib/new.txt", "only in two"),
    ])
}

pub type Snapshot = BTreeMap<String, String>;

pub fn snapshot_of(dir: &Path) -> Snapshot {
    let mut snapshot = Snapshot::new();
    scan(dir, dir, &mut snapshot);
    snapshot
}

fn scan(root: &Path, dir: &Path, snapshot: &mut Snapshot) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.strip_prefix(root).unwrap().to_str().unwrap();
        let name = name.replace('\\', "/");
        let metadata = path.symlink_metadata().unwrap();
        if metadata.is_symlink() {
            let target = fs::read_link(&path).unwrap();
            snapshot.insert(name, format!("->{}", target.display()));
        } else if metadata.is_dir() {
            snapshot.insert(format!("{name}/"), String::new());
            scan(root, &path, snapshot);
        } else if metadata.is_file() && !name.ends_with("/lock") {
            let mut contents = fs::read_to_string(&path).unwrap();
            if is_executable(&metadata) {
                contents.insert_str(0, "(executable) ");
            }
            snapshot.insert(name, contents);
        }
    }
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    false
}

/// What `snapshot_of` gives for exactly these files.
pub fn expected(files: &Files) -> Snapshot {
    let executable = |path: &str| cfg!(unix) && path.ends_with(".sh");
    let entry = |(path, contents): &(&str, &str)| {
        let mark = if executable(path) {
            "(executable) "
        } else {
            ""
        };
        (path.to_string(), format!("{mark}{contents}"))
    };
    files.0.iter().map(entry).collect()
}

/// Does something at the nth point where a run can be cancelled.
pub struct At<F> {
    pub n: usize,
    pub seen: usize,
    pub then: F,
    pub events: Vec<Event>,
}

impl<F: FnMut() -> bool> At<F> {
    pub fn new(n: usize, then: F) -> Self {
        Self {
            n,
            seen: 0,
            then,
            events: Vec::new(),
        }
    }
}

impl<F: FnMut() -> bool> Observer for At<F> {
    fn on_event(&mut self, event: Event) {
        self.events.push(event);
    }

    fn on_blocked(&mut self, _: &Blocked) -> Decision {
        Decision::Abort
    }

    fn cancelled(&mut self) -> bool {
        self.seen += 1;
        self.seen == self.n && (self.then)()
    }
}
