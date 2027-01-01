#![allow(dead_code)] // Not every test binary uses everything.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use rs_setup_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

pub const ID: &str = "com.example.demo";
const UNINSTALLER: &str = "uninstall.exe";

/// Files given as `(path, contents)`. A path ending in `/` is a directory, and
/// contents starting with `->` make a symlink. `uninstall.exe` is the
/// uninstaller.
#[derive(Clone, Debug)]
pub struct Files(pub Vec<(&'static str, &'static str)>);

impl Files {
    /// Without the uninstaller.
    fn app(&self) -> impl Iterator<Item = &(&'static str, &'static str)> {
        self.0.iter().filter(|(path, _)| *path != UNINSTALLER)
    }

    /// Everything in `optional_<id>` belongs to the component `<id>`.
    fn component(&self, path: &str) -> Option<String> {
        let id = path.split('/').next()?.strip_prefix("optional_")?;
        Some(id.into())
    }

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
            let component = self.component(path.as_str());
            Entry {
                path,
                component,
                kind,
            }
        };
        Manifest {
            app_id: ID.into(),
            version: version.parse().unwrap(),
            components: Vec::new(),
            entries: self.app().map(entry).collect(),
            uninstaller: self
                .0
                .iter()
                .find(|(path, _)| *path == UNINSTALLER)
                .map(entry),
            uninstall_only: false,
        }
    }
}

impl Source for Files {
    fn read(
        &self,
        manifest: &Manifest,
        visit: &mut dyn FnMut(&Entry, &mut dyn Read) -> Result<()>,
    ) -> Result<()> {
        for entry in manifest.files() {
            let file = self.0.iter().find(|(path, _)| *path == entry.path.as_str());
            if let Some((_, contents)) = file {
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
    /// Removes everything when dropped. A child process only borrows the machine.
    owned: Option<TempDir>,
}

impl Machine {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        fs::create_dir(root.join("registry")).unwrap();
        fs::create_dir(root.join("shortcuts")).unwrap();
        // Outside the install directory, so it must survive everything.
        fs::create_dir(root.join("data")).unwrap();
        fs::write(root.join("data/settings"), "mine").unwrap();
        let machine = Self {
            root,
            owned: Some(dir),
        };
        #[cfg(windows)]
        for key in ["Classes", r"Microsoft\Windows\CurrentVersion\Uninstall"] {
            let key = format!(r"{}\{key}", machine.registry());
            windows_registry::CURRENT_USER.create(key).unwrap();
        }
        machine
    }

    pub fn borrow(root: PathBuf) -> Self {
        Self { root, owned: None }
    }

    pub fn locations(&self) -> Locations {
        #[allow(unused_mut)]
        let mut locations = Locations::new(self.root.join("apps"), self.root.join("state"));
        #[cfg(windows)]
        {
            locations.places = Some(os::windows::Places {
                start_menu: self.root.join("shortcuts"),
                desktop: self.root.clone(),
                registry: self.registry(),
            });
        }
        locations
    }

    /// Nothing else uses this key, and it is deleted with the machine.
    #[cfg(windows)]
    pub fn registry(&self) -> String {
        let name = self.root.file_name().unwrap().to_str().unwrap();
        format!(r"Software\rs_setup_test\{name}")
    }

    pub fn install_dir(&self) -> PathBuf {
        self.root.join("apps").join("deep").join("Demo")
    }

    pub fn definition(&self) -> Definition {
        let definition = Definition::new(ID, "Demo").default_install_dir(self.install_dir());
        #[cfg(windows)]
        let definition = {
            use os::windows::{DefinitionExt, Shortcut};
            definition
                .executable(RelPath::new("app.txt").unwrap())
                .publisher("Example")
                .shortcut(Shortcut::StartMenu)
                .shortcut(Shortcut::Desktop)
                .url_scheme("rs-setup-demo")
        };
        definition
    }

    pub fn register(&self, id: &'static str, value: &'static str) -> Register {
        let dir = self.root.join("registry");
        Register { id, value, dir }
    }

    pub fn setup(&self, definition: Definition, version: &str, files: Files) -> Setup {
        let payload = Payload::new(files.manifest(version), files);
        Setup::new(definition, payload, self.locations()).unwrap()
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

    /// Everything on the machine: contents, and executable bits, symlinks and
    /// registry keys where the system has them.
    pub fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::new();
        scan(&self.root, &self.root, &mut snapshot);
        #[cfg(windows)]
        if let Ok(key) = windows_registry::CURRENT_USER.open(self.registry()) {
            scan_key("HKCU", &key, &mut snapshot);
        }
        snapshot
    }

    /// Like `snapshot`, but the same for every machine and every run that led to
    /// the same state.
    pub fn portable_snapshot(&self) -> Snapshot {
        let mut snapshot = self.snapshot();
        let mut replace = vec![(self.root.to_str().unwrap().to_string(), "ROOT")];
        replace.push((replace[0].0.replace('\\', "\\\\"), "ROOT"));
        // Registry keys only have the last part.
        let name = self.root.file_name().unwrap().to_str().unwrap();
        replace.push((name.into(), "ROOT"));
        if let Some(receipt) = snapshot.get_mut(&format!("state/{ID}/receipt.json")) {
            let mut json: Value = serde_json::from_str(receipt).unwrap();
            replace.push((json["run"].as_str().unwrap().into(), "RUN"));
            for item in json["system"].as_array_mut().unwrap() {
                // Shortcuts contain times. The contents are in the snapshot anyway.
                item["content"] = Value::Null;
            }
            *receipt = json.to_string();
        }
        let clean = |mut text: String| {
            for (from, to) in &replace {
                text = text.replace(from, to);
            }
            text
        };
        let entries = snapshot.into_iter().map(|(path, contents)| {
            let shortcut = path.ends_with(".lnk");
            let contents = if shortcut { "" } else { &contents };
            (clean(path), clean(contents.into()))
        });
        entries.collect()
    }
}

#[cfg(windows)]
impl Drop for Machine {
    fn drop(&mut self) {
        if self.owned.is_some() {
            let _ = windows_registry::CURRENT_USER.remove_tree(self.registry());
        }
    }
}

#[cfg(windows)]
fn scan_key(path: &str, key: &windows_registry::Key, snapshot: &mut Snapshot) {
    snapshot.insert(format!("{path}/"), String::new());
    for (name, value) in key.values().unwrap() {
        let text = String::try_from(value.clone()).unwrap_or_else(|_| format!("{value:?}"));
        snapshot.insert(format!("{path}/{name}"), text);
    }
    for name in key.keys().unwrap() {
        scan_key(
            &format!("{path}/{name}"),
            &key.open(&name).unwrap(),
            snapshot,
        );
    }
}

pub fn v1_files() -> Files {
    let mut files = vec![
        ("app.txt", "one"),
        ("run.sh", "echo one"),
        ("lib/", ""),
        ("lib/old.txt", "only in one"),
        ("empty/", ""),
        (UNINSTALLER, "uninstaller of one"),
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
        (UNINSTALLER, "uninstaller of two"),
    ])
}

pub type Snapshot = BTreeMap<String, String>;

/// Shows only what differs.
#[track_caller]
pub fn assert_same(left: &Snapshot, right: &Snapshot, at: &str) {
    let missing = |a: &Snapshot, b: &Snapshot| -> Snapshot {
        let differs = |(path, contents): &(&String, &String)| b.get(*path) != Some(*contents);
        let entries = a.iter().filter(differs);
        entries
            .map(|(path, contents)| (path.clone(), contents.clone()))
            .collect()
    };
    let (left, right) = (missing(left, right), missing(right, left));
    assert!(left == right, "{at}\nleft: {left:#?}\nright: {right:#?}");
}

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
            let bytes = fs::read(&path).unwrap();
            let mut contents = String::from_utf8(bytes).unwrap_or_else(|e| format!("{e:?}"));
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
    files.app().map(entry).collect()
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
