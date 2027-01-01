//! Installing and upgrading from a directory that stands in for the server.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, io};

use minisign::{KeyAlgorithm, KeyPair};
use rs_setup_bundle::{Update, scan, write_pack, write_update};
use rs_setup_core::chunk::ChunkSize;
use rs_setup_core::{
    Blocked, Decision, Definition, Entry, Error, Event, Locations, Manifest, Observer, Options,
    Payload, PublicKey, Receipt, RequestSource, Result, Setup, Silent,
};
use tempfile::TempDir;

const ID: &str = "com.example.demo";
const VERSIONS: [&str; 3] = ["1.0.0", "2.0.0", "3.0.0"];

/// The files of each version, and what the developer uploaded for them.
struct Server {
    root: PathBuf,
    key: String,
    _owned: Option<TempDir>,
}

impl Server {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
        let server = Self {
            root,
            key: keys.pk.to_base64(),
            _owned: Some(dir),
        };
        for (i, version) in VERSIONS.iter().enumerate() {
            server.write_app(version);
            let app = server.app(version);
            let update = Update {
                manifest: server.manifest(version),
                keys: vec![server.key()],
                previous: i.checked_sub(1).map(|i| server.release(VERSIONS[i])),
                // The last version changes it.
                chunk_size: ChunkSize::new([64, 64, 128][i] * 1024).unwrap(),
                level: 1,
                output: server.packs(),
            };
            let open = |entry: &Entry| File::open(entry.path.under(&app));
            let release = write_update(&update, open, &mut |_, path| sign(&keys, path));
            release.unwrap();
        }
        server
    }

    fn borrow(root: PathBuf, key: String) -> Self {
        let _owned = None;
        Self { root, key, _owned }
    }

    fn write_app(&self, version: &str) {
        let app = self.app(version);
        fs::create_dir_all(app.join("lib/empty")).unwrap();
        let write = |path: &str, contents: &[u8]| fs::write(app.join(path), contents).unwrap();
        let mut big = noise(1, 2_000_000);
        match version {
            "1.0.0" => write("lib/old", b"only in the first"),
            "2.0.0" => big.insert(0, 7),
            _ => big.truncate(1_500_000),
        }
        write("big", &big);
        write("app.exe", version.as_bytes());
        write("lib/same", &noise(2, 300_000));
        write("lib/nothing", b"");
        write("run.sh", b"echo");
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(app.join("run.sh"), mode).unwrap();
            symlink("../big", app.join("lib/link")).unwrap();
        }
    }

    fn manifest(&self, version: &str) -> Manifest {
        scan(&self.app(version), ID, version.parse().unwrap()).unwrap()
    }

    fn app(&self, version: &str) -> PathBuf {
        self.root.join(version)
    }

    fn packs(&self) -> PathBuf {
        self.root.join("packs")
    }

    fn release(&self, version: &str) -> PathBuf {
        self.packs().join(format!("{ID}_{version}.manifest"))
    }

    fn pack(&self, version: &str) -> PathBuf {
        self.packs().join(format!("{ID}_{version}.pack"))
    }

    fn key(&self) -> PublicKey {
        PublicKey::new(&self.key).unwrap()
    }
}

/// Like `minisign -S -m path`.
fn sign(key: &KeyPair, path: &Path) -> io::Result<()> {
    let signature = minisign::sign(None, &key.sk, File::open(path)?, None, None);
    let mut output = OsString::from(path);
    output.push(".minisig2");
    fs::write(output, signature.unwrap().into_string())
}

/// Cannot be compressed, and no part of it repeats.
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as u8
    };
    (0..len).map(|_| next()).collect()
}

/// A user's computer.
struct Machine<'a> {
    server: &'a Server,
    root: PathBuf,
    _owned: Option<TempDir>,
}

type Snapshot = BTreeMap<String, Vec<u8>>;

impl<'a> Machine<'a> {
    fn new(server: &'a Server) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            server,
            root: dir.path().into(),
            _owned: Some(dir),
        }
    }

    /// With the first version, installed from an installer that contains it.
    fn with_v1(server: &'a Server) -> Self {
        let machine = Self::new(server);
        let pack = machine.root.join("v1.pack");
        let app = server.app("1.0.0");
        let open = |entry: &Entry| File::open(entry.path.under(&app));
        let mut file = File::create(&pack).unwrap();
        write_pack(&server.manifest("1.0.0"), open, 1, &mut file).unwrap();
        let payload = Payload::open(&pack).unwrap();
        let setup = Setup::new(machine.definition(), payload, machine.locations()).unwrap();
        let plan = setup.plan(&Options::default()).unwrap();
        plan.execute(&mut Silent).unwrap();
        fs::remove_file(pack).unwrap();
        machine.assert_has("1.0.0");
        machine
    }

    fn definition(&self) -> Definition {
        Definition::new(ID, "Demo")
            .default_install_dir(self.install_dir())
            .public_key(self.server.key())
    }

    fn locations(&self) -> Locations {
        let mut locations = Locations::new(self.root.join("apps"), self.root.join("state"));
        locations.cache = self.root.join("cache");
        locations
    }

    fn install_dir(&self) -> PathBuf {
        self.root.join("apps/Demo")
    }

    fn installed(&self, path: &str) -> PathBuf {
        self.install_dir().join(path)
    }

    fn setup(&self, version: &str) -> Setup {
        let release = fs::read(self.server.release(version)).unwrap();
        Setup::from_release(self.definition(), &release, self.locations()).unwrap()
    }

    /// Returns how much was downloaded.
    fn fetch(&self, version: &str) -> Result<u64> {
        let setup = self.setup(version);
        let plan = setup.plan(&Options::default())?;
        let fetch = plan.fetch(&mut Silent)?;
        let size = fetch.size();
        fetch.copy_from(&self.server.packs(), &mut Silent)?;
        Ok(size)
    }

    fn execute(&self, version: &str, observer: &mut dyn Observer) -> Result<Receipt> {
        let setup = self.setup(version);
        setup.plan(&Options::default())?.execute(observer)
    }

    /// Returns how much was downloaded.
    fn install(&self, version: &str) -> u64 {
        let size = self.fetch(version).unwrap();
        self.execute(version, &mut Silent).unwrap();
        self.assert_has(version);
        size
    }

    /// How much would be downloaded now.
    fn missing(&self, version: &str) -> u64 {
        let setup = self.setup(version);
        let plan = setup.plan(&Options::default()).unwrap();
        plan.fetch(&mut Silent).unwrap().size()
    }

    /// Everything except for the cache.
    fn snapshot(&self) -> Snapshot {
        let mut snapshot = snapshot(&self.root);
        snapshot.retain(|path, _| !path.starts_with("cache/"));
        snapshot
    }

    #[track_caller]
    fn assert_has(&self, version: &str) {
        let expected = snapshot(&self.server.app(version));
        assert!(snapshot(&self.install_dir()) == expected);
        let siblings = fs::read_dir(self.root.join("apps")).unwrap();
        assert_eq!(siblings.count(), 1);
        let detected = self.setup(version).detect().unwrap();
        let receipt = detected.receipt().unwrap();
        assert_eq!(receipt.version.to_string(), version);
        assert!(!self.root.join("cache").join(ID).exists());
    }

    /// The downloaded chunks.
    fn cached(&self) -> Vec<PathBuf> {
        let dir = self.root.join("cache").join(ID).join("cache/chunks");
        let entries = fs::read_dir(dir).into_iter().flatten();
        entries.map(|entry| entry.unwrap().path()).collect()
    }
}

fn snapshot(root: &Path) -> Snapshot {
    fn add(root: &Path, dir: &Path, snapshot: &mut Snapshot) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/");
            let metadata = path.symlink_metadata().unwrap();
            if metadata.is_symlink() {
                let target = fs::read_link(&path).unwrap();
                snapshot.insert(name, target.to_str().unwrap().into());
            } else if metadata.is_dir() {
                snapshot.insert(format!("{name}/"), Vec::new());
                add(root, &path, snapshot);
            } else if !name.ends_with("/lock") {
                #[cfg(unix)]
                let name = {
                    use std::os::unix::fs::PermissionsExt;
                    format!("{name} {:o}", metadata.permissions().mode() & 0o111)
                };
                snapshot.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    let mut snapshot = Snapshot::new();
    add(root, root, &mut snapshot);
    snapshot
}

fn size(path: &Path) -> u64 {
    path.metadata().unwrap().len()
}

#[test]
fn a_first_installation_downloads_everything() {
    let server = Server::new();
    let machine = Machine::new(&server);
    let size_of_pack = size(&server.pack("1.0.0"));
    assert_eq!(machine.install("1.0.0"), size_of_pack);
}

#[test]
fn inserting_a_byte_downloads_only_the_chunks_around_it() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    let size = machine.install("2.0.0");
    // At most a few chunks of up to 256 KB each, out of more than 2 MB.
    assert!((1..600_000).contains(&size), "{size}");
}

#[test]
fn versions_can_be_skipped() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    // This one even has chunks of another size.
    let size = machine.install("3.0.0");
    assert!((1..600_000).contains(&size), "{size}");
}

#[test]
fn an_app_from_0_1_can_be_upgraded() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    let state = machine.root.join("state");
    fs::remove_dir_all(&state).unwrap();
    fs::create_dir_all(state.join(ID)).unwrap();
    // What 0.1 writes, field by field.
    let dir = serde_json::to_string(&machine.install_dir()).unwrap();
    let shortcuts = if cfg!(windows) {
        r#""declined_shortcuts": [],"#
    } else {
        ""
    };
    let receipt = format!(
        r#"{{ "app_id": "{ID}", "version": "1.0.0", "install_dir": {dir}, "actions": [],
        "retired": [], "system": [], {shortcuts} "parents": [], "run": "18a3f2c1b5e77d004d2" }}"#
    );
    fs::write(state.join(ID).join("receipt.json"), receipt).unwrap();
    let size = machine.install("2.0.0");
    assert!((1..600_000).contains(&size), "{size}");
}

#[test]
fn repairing_downloads_only_what_is_damaged() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    assert_eq!(machine.install("1.0.0"), 0);

    fs::remove_file(machine.installed("lib/old")).unwrap();
    fs::write(machine.installed("stray"), "not ours").unwrap();
    let small = machine.install("1.0.0");
    assert!((1..100).contains(&small), "{small}");

    let mut big = fs::read(machine.installed("big")).unwrap();
    big[1_000_000] ^= 1;
    fs::write(machine.installed("big"), big).unwrap();
    let one = machine.install("1.0.0");
    assert!((1..=300_000).contains(&one), "{one}");
}

/// Tells whether the file that is installed now is the one from before.
#[cfg(windows)]
#[test]
fn unchanged_files_are_not_copied() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    let [same, big] = ["lib/same", "big"].map(|path| {
        let link = machine.root.join(path.replace('/', "_"));
        fs::hard_link(machine.installed(path), &link).unwrap();
        link
    });
    machine.install("2.0.0");
    let is_same = |a: &Path, b: &Path| same_file::is_same_file(a, b).unwrap();
    assert!(is_same(&same, &machine.installed("lib/same")));
    assert!(!is_same(&big, &machine.installed("big")));
    assert!(fs::read(big).unwrap() == fs::read(server.app("1.0.0").join("big")).unwrap());
}

/// NTFS allows 1024 names for a file, so with that many it has to be copied.
#[cfg(windows)]
#[test]
fn files_that_cannot_be_linked_are_copied() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    let same = machine.installed("lib/same");
    let links = machine.root.join("links");
    fs::create_dir(&links).unwrap();
    let full = (0..2000).find(|n| fs::hard_link(&same, links.join(n.to_string())).is_err());
    assert_eq!(full, Some(1023));
    machine.install("2.0.0");
    assert!(!same_file::is_same_file(links.join("0"), same).unwrap());
}

#[test]
fn a_changed_manifest_is_refused() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    let before = machine.snapshot();
    let release = fs::read(server.release("2.0.0")).unwrap();
    let setup = |release: &[u8], definition| {
        Setup::from_release(definition, release, machine.locations()).unwrap_err()
    };
    for at in [100, release.len() - 1] {
        let mut changed = release.clone();
        changed[at] ^= 1;
        let error = setup(&changed, machine.definition());
        assert!(matches!(error, Error::BadSignature), "{error}");
    }
    let without_keys = Definition::new(ID, "Demo");
    assert!(matches!(setup(&release, without_keys), Error::BadSignature));
    assert!(machine.snapshot() == before);
}

#[test]
fn a_damaged_pack_is_noticed_and_the_rest_is_kept() {
    let server = Server::new();
    let machine = Machine::new(&server);
    let before = machine.snapshot();
    let path = server.pack("1.0.0");
    let good = fs::read(&path).unwrap();

    let mut bad = good.clone();
    bad[1_500_000] ^= 1;
    fs::write(&path, bad).unwrap();
    let result = machine.fetch("1.0.0");
    assert!(matches!(result, Err(Error::WrongContents(_))), "{result:?}");
    let left = machine.missing("1.0.0");
    assert!(left < 1_000_000, "{left}");

    fs::write(&path, &good[..good.len() - 1]).unwrap();
    let result = machine.fetch("1.0.0");
    let cut_off = io::ErrorKind::UnexpectedEof;
    assert!(
        matches!(&result, Err(Error::Io { source, .. }) if source.kind() == cut_off),
        "{result:?}"
    );
    assert!(machine.missing("1.0.0") < left);

    // Executing it anyway changes nothing.
    let result = machine.execute("1.0.0", &mut Silent);
    assert!(matches!(result, Err(Error::NotFetched)), "{result:?}");
    assert!(machine.snapshot() == before);

    fs::write(&path, good).unwrap();
    assert!(machine.install("1.0.0") < left);
}

#[test]
fn a_damaged_cache_is_fetched_again() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    let before = machine.snapshot();
    machine.fetch("2.0.0").unwrap();
    let chunk = machine
        .cached()
        .into_iter()
        .max_by_key(|p| size(p))
        .unwrap();
    let mut packed = fs::read(&chunk).unwrap();
    let middle = packed.len() / 2;
    packed[middle] ^= 1;
    fs::write(&chunk, &packed).unwrap();
    let result = machine.execute("2.0.0", &mut Silent);
    assert!(matches!(result, Err(Error::NotFetched)), "{result:?}");
    assert!(machine.snapshot() == before);
    assert_eq!(machine.install("2.0.0"), packed.len() as u64);
}

#[test]
fn installed_files_that_changed_since_are_noticed() {
    let server = Server::new();
    type Change = fn(&Path);
    let changes: [(&str, Change); 5] = [
        ("big", |path| {
            let mut big = fs::read(path).unwrap();
            big[1_900_000] ^= 1;
            fs::write(path, big).unwrap();
        }),
        ("big", |path| fs::remove_file(path).unwrap()),
        ("lib/same", |path| {
            let file = File::options().write(true).open(path).unwrap();
            file.set_len(200_000).unwrap();
        }),
        ("lib/same", |path| {
            fs::write(path, noise(3, 300_000)).unwrap()
        }),
        ("lib/same", |path| fs::remove_file(path).unwrap()),
    ];
    for (path, change) in changes {
        let machine = Machine::with_v1(&server);
        machine.fetch("2.0.0").unwrap();
        change(&machine.installed(path));
        let before = machine.snapshot();
        let result = machine.execute("2.0.0", &mut Silent);
        let changed = machine.installed(path);
        assert!(
            matches!(&result, Err(Error::InstalledFileChanged(path)) if *path == changed),
            "{result:?}"
        );
        assert!(machine.snapshot() == before);
        assert!(machine.install("2.0.0") > 0);
    }
}

#[test]
fn nothing_is_installed_before_it_was_fetched() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    let before = machine.snapshot();
    let result = machine.execute("2.0.0", &mut Silent);
    assert!(matches!(result, Err(Error::NotFetched)), "{result:?}");
    assert!(machine.snapshot() == before);

    let setup = machine.setup("2.0.0");
    let plan = setup.plan(&Options::default()).unwrap();
    let requests = plan.fetch(&mut Silent).unwrap().into_requests();
    let result = plan.execute(&mut Silent);
    assert!(matches!(result, Err(Error::Busy)), "{result:?}");
    assert!(machine.snapshot() == before);
    drop(requests);
}

#[test]
fn installing_or_uninstalling_empties_the_cache() {
    let server = Server::new();
    let machine = Machine::with_v1(&server);
    machine.fetch("2.0.0").unwrap();
    assert!(!machine.cached().is_empty());
    // Chunks of a version that is not wanted any more do not pile up.
    let of_v2 = machine.cached();
    machine.fetch("3.0.0").unwrap();
    assert!(machine.cached().iter().all(|path| !of_v2.contains(path)));

    machine.setup("3.0.0").uninstall(&mut Silent).unwrap();
    let left: Vec<_> = snapshot(&machine.root).into_keys().collect();
    assert_eq!(left, ["cache/"]);
}

#[test]
fn a_request_can_go_on_where_it_stopped() {
    let server = Server::new();
    let machine = Machine::new(&server);
    let setup = machine.setup("1.0.0");
    let plan = setup.plan(&Options::default()).unwrap();
    let fetch = plan.fetch(&mut Silent).unwrap();
    let total = fetch.size();
    let [mut request] = <[_; 1]>::try_from(fetch.into_requests()).unwrap();
    let RequestSource::Pack(pack) = request.source() else {
        panic!("{request:?}");
    };
    let pack = fs::read(pack.under(&server.packs())).unwrap();
    let mut observer = At::new(usize::MAX, || false);
    // As if the connection broke after every 700 KB.
    let mut tries = 0;
    while request.size() > 0 {
        let start = request.offset() as usize;
        let end = pack.len().min(start + 700_000);
        let result = request.receive(&mut &pack[start..end], &mut observer);
        assert_eq!(result.is_ok(), end == pack.len());
        tries += 1;
    }
    assert!((4..10).contains(&tries), "{tries}");
    let last = observer.events.pop().unwrap();
    assert_eq!(last, Event::Fetching { done: total, total });
    drop(request);
    plan.execute(&mut Silent).unwrap();
    machine.assert_has("1.0.0");
}

/// Does something at the nth point where a run can be cancelled.
struct At<F> {
    n: usize,
    seen: usize,
    then: F,
    events: Vec<Event>,
}

impl<F: FnMut() -> bool> At<F> {
    fn new(n: usize, then: F) -> Self {
        let (seen, events) = (0, Vec::new());
        Self {
            n,
            seen,
            then,
            events,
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

/// Fetches and executes, and says in between that fetching is done.
fn upgrade(machine: &Machine<'_>, observer: &mut dyn Observer, fetched: &mut bool) -> Result<()> {
    let setup = machine.setup("2.0.0");
    let plan = setup.plan(&Options::default())?;
    let fetch = plan.fetch(observer)?;
    fetch.copy_from(&machine.server.packs(), observer)?;
    *fetched = true;
    plan.execute(observer).map(drop)
}

/// A computer with a version to upgrade, or without the app.
fn prepare<'a>(run: &str, server: &'a Server) -> Machine<'a> {
    match run {
        "install" => Machine::new(server),
        _ => Machine::with_v1(server),
    }
}

/// After an interruption, what was downloaded must be good for another try.
/// `all` is how much there is to download without it.
fn try_again(machine: &Machine<'_>, all: u64, fetched: bool, at: &str) {
    let kept: u64 = machine.cached().iter().map(|path| size(path)).sum();
    let missing = machine.missing("2.0.0");
    assert!(
        missing <= all - kept,
        "{at}: {missing} of {all}, {kept} kept"
    );
    assert!(!fetched || missing == 0, "{at}");
    machine.install("2.0.0");
}

/// Tries every point of a run on several threads, until `interrupt` returns
/// `false` because the run was over before. Returns how many there were.
fn at_every_point(interrupt: impl Fn(usize) -> bool + Sync) -> usize {
    const THREADS: usize = 4;
    let interrupt = &interrupt;
    std::thread::scope(|scope| {
        let count = |first: usize| {
            let points = (first..).step_by(THREADS);
            scope.spawn(move || points.take_while(|n| interrupt(*n)).count())
        };
        let threads: Vec<_> = (1..=THREADS).map(count).collect();
        threads.into_iter().map(|t| t.join().unwrap()).sum()
    })
}

fn cancelling(run: &str) {
    let server = Server::new();
    let all = prepare(run, &server).missing("2.0.0");
    let (while_fetching, while_executing) = (AtomicUsize::new(0), AtomicUsize::new(0));
    at_every_point(|n| {
        let at = format!("{run} at {n}");
        let machine = prepare(run, &server);
        let before = machine.snapshot();
        let mut observer = At::new(n, || true);
        let mut fetched = false;
        let result = upgrade(&machine, &mut observer, &mut fetched);
        if observer.seen < n {
            return false;
        }
        match result {
            Err(Error::Cancelled) => {
                assert!(machine.snapshot() == before, "{at}");
                let count = if fetched {
                    &while_executing
                } else {
                    &while_fetching
                };
                count.fetch_add(1, Ordering::Relaxed);
                try_again(&machine, all, fetched, &at);
            }
            // Too late: it had already succeeded.
            Ok(()) => machine.assert_has("2.0.0"),
            Err(e) => panic!("{at}: {e}"),
        }
        true
    });
    let counts = [while_fetching, while_executing].map(AtomicUsize::into_inner);
    assert!(counts[0] > 10 && counts[1] > 20, "{counts:?}");
}

#[test]
fn cancelling_an_install_restores_the_previous_state() {
    cancelling("install");
}

#[test]
fn cancelling_an_upgrade_restores_the_previous_state() {
    cancelling("upgrade");
}

/// Exiting runs no destructors, so to the engine it is the same as being killed.
const KILLED: i32 = 99;

/// Not a test: the process that gets killed.
#[test]
#[ignore]
fn child() {
    let Ok(server) = env::var("RS_SETUP_TEST_SERVER") else {
        return;
    };
    let key = env::var("RS_SETUP_TEST_KEY").unwrap();
    let root = env::var("RS_SETUP_TEST_ROOT").unwrap();
    let n = env::var("RS_SETUP_TEST_KILL_AT").unwrap().parse().unwrap();
    let server = Server::borrow(server.into(), key);
    let machine = Machine {
        server: &server,
        root: root.into(),
        _owned: None,
    };
    let mut observer = At::new(n, || std::process::exit(KILLED));
    upgrade(&machine, &mut observer, &mut false).unwrap();
}

/// Returns whether the run got that far.
fn killing(run: &str, server: &Server, all: u64, n: usize) -> bool {
    let at = format!("{run} at {n}");
    let machine = prepare(run, server);
    let before = machine.snapshot();
    let child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "child", "--ignored"])
        .env("RS_SETUP_TEST_SERVER", &server.root)
        .env("RS_SETUP_TEST_KEY", &server.key)
        .env("RS_SETUP_TEST_ROOT", &machine.root)
        .env("RS_SETUP_TEST_KILL_AT", n.to_string())
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&child.stdout);
    // A failed assertion must not pass for having been killed.
    assert!(!output.contains("panicked"), "{at}: {output}");
    if child.status.code() != Some(KILLED) {
        return false;
    }

    let setup = machine.setup("2.0.0");
    setup.recover(&mut Silent).unwrap();
    let updated = setup.detect().unwrap().receipt().map(|r| r.version.major) == Some(2);
    if updated {
        machine.assert_has("2.0.0");
    } else {
        assert!(machine.snapshot() == before, "{at}");
        try_again(&machine, all, false, &at);
    }
    true
}

#[test]
fn killing_an_install_is_recovered_from() {
    let server = Server::new();
    let all = prepare("install", &server).missing("2.0.0");
    let killed = at_every_point(|n| killing("install", &server, all, n));
    assert!(killed > 40, "{killed}");
}

#[test]
fn killing_an_upgrade_is_recovered_from() {
    let server = Server::new();
    let all = prepare("upgrade", &server).missing("2.0.0");
    let killed = at_every_point(|n| killing("upgrade", &server, all, n));
    assert!(killed > 40, "{killed}");
}
