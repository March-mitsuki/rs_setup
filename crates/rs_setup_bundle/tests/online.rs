//! Everything one run of the bundler makes: the offline installer, the online
//! installer and the files on the server.

mod common;

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use common::*;
use minisign::{KeyAlgorithm, KeyPair};
use rs_setup_bundle::{
    Artifact, Bundle, Component, Error, Online, add_components, scan, windows_setup,
};
use rs_setup_core::chunk::ChunkSize;
use rs_setup_core::{
    Definition, Entry, Locations, Options, Payload, PlanKind, PublicKey, RelPath, Setup, Silent,
};

struct Project {
    machine: Machine,
    keys: KeyPair,
}

impl Project {
    fn new() -> Self {
        let machine = Machine::new();
        let app = machine.path("app");
        for dir in ["music", "tracks/hill", "tracks_index"] {
            fs::create_dir_all(app.join(dir)).unwrap();
        }
        fs::write(app.join("music/theme.ogg"), noise(1, 300_000)).unwrap();
        fs::write(app.join("tracks/hill/mesh"), noise(2, 400_000)).unwrap();
        fs::write(app.join("tracks/hill/theme.ogg"), noise(3, 100_000)).unwrap();
        fs::write(app.join("tracks_index/all"), "belongs to nothing").unwrap();
        // The uninstaller has the same path.
        fs::write(app.join("uninstall.exe"), "part of the app").unwrap();
        let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
        Self { machine, keys }
    }

    fn key(&self) -> PublicKey {
        PublicKey::new(&self.keys.pk.to_base64()).unwrap()
    }

    fn bundle(&self, version: &str, previous: Option<&str>) -> Bundle {
        let upload = self.machine.path("server");
        let previous = previous.map(|v| upload.join(format!("{ID}_{v}.manifest")));
        Bundle {
            version: version.parse().unwrap(),
            components: vec![
                component("music", true, &["music"]),
                component("tracks", false, &["tracks"]),
            ],
            output: self.machine.path(&format!("out/{version}.exe")),
            online: Some(Online {
                output: self.online(version),
                upload,
                keys: vec![self.key()],
                previous,
                chunk_size: ChunkSize::new(64 * 1024).unwrap(),
            }),
            ..self.machine.bundle()
        }
    }

    fn online(&self, version: &str) -> PathBuf {
        self.machine.path(&format!("online/{version}.exe"))
    }

    fn make(&self, version: &str, previous: Option<&str>) -> Vec<Artifact> {
        let mut signed = Vec::new();
        let bundle = self.bundle(version, previous);
        windows_setup(&bundle, &mut |artifact, path| {
            signed.push(artifact);
            self.sign(artifact, path)
        })
        .unwrap();
        signed
    }

    fn sign(&self, artifact: Artifact, path: &Path) -> io::Result<()> {
        match artifact {
            Artifact::App => Ok(()),
            Artifact::Manifest => {
                let file = File::open(path)?;
                let signature = minisign::sign(None, &self.keys.sk, file, None, None);
                let mut output = OsString::from(path);
                output.push(".minisig2");
                fs::write(output, signature.unwrap().into_string())
            }
            _ => fake_sign(path),
        }
    }

    fn setup(&self, installer: &Path) -> Setup {
        let definition = Definition::new(ID, "Demo")
            .default_install_dir(self.machine.path("system/apps/Demo"))
            .public_key(self.key());
        let locations = Locations::new(
            self.machine.path("system/apps"),
            self.machine.path("system/state"),
        );
        Setup::open_file(definition, installer, locations).unwrap()
    }

    /// Returns how much was downloaded.
    fn install(&self, installer: &Path, options: &Options) -> u64 {
        let setup = self.setup(installer);
        let plan = setup.plan(options).unwrap();
        let fetch = plan.fetch(&mut Silent).unwrap();
        let size = fetch.size();
        let server = self.machine.path("server");
        fetch.copy_from(&server, &mut Silent).unwrap();
        plan.execute(&mut Silent).unwrap();
        size
    }

    fn assert_installed(&self, music: bool, tracks: bool) {
        self.machine.assert_installed();
        let (app, dir) = (
            self.machine.path("app"),
            self.machine.path("system/apps/Demo"),
        );
        let compare = |path: &str, wanted: bool| {
            let installed = fs::read(dir.join(path)).ok();
            let expected = wanted.then(|| fs::read(app.join(path)).unwrap());
            assert!(installed == expected, "{path}");
        };
        compare("music/theme.ogg", music);
        compare("tracks/hill/mesh", tracks);
        compare("tracks/hill/theme.ogg", tracks);
        compare("tracks_index/all", true);
        compare("uninstall.exe", true);
        assert_eq!(dir.join("music").exists(), music);
        assert_eq!(dir.join("tracks").exists(), tracks);
    }
}

fn component(id: &str, default: bool, paths: &[&str]) -> Component {
    let paths = paths.iter().map(|path| RelPath::new(*path).unwrap());
    Component {
        id: id.into(),
        default,
        paths: paths.collect(),
    }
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

fn change(id: &str, wanted: bool) -> Options {
    let mut options = Options::default();
    options.components.insert(id.into(), wanted);
    options
}

#[test]
fn one_run_makes_everything() {
    let project = Project::new();
    let order = [
        Artifact::App,
        Artifact::Uninstaller,
        Artifact::Installer,
        Artifact::Manifest,
        Artifact::OnlineInstaller,
    ];
    assert_eq!(project.make("1.0.0", None), order);
    let names = |dir: &str| -> Vec<_> {
        let entries = fs::read_dir(project.machine.path(dir)).unwrap();
        let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
    };
    assert_eq!(names("out"), ["1.0.0.exe"]);
    assert_eq!(names("online"), ["1.0.0.exe"]);
    let server = [format!("{ID}_1.0.0.manifest"), format!("{ID}_1.0.0.pack")];
    assert_eq!(names("server"), server.map(OsString::from));

    let size = |path: &Path| path.metadata().unwrap().len();
    let online = project.online("1.0.0");
    assert!(size(&online) < 50_000, "{}", size(&online));
    assert!(size(&project.machine.path("out/1.0.0.exe")) > 800_000);
    let payload = Payload::open(&online);
    assert!(matches!(payload, Err(rs_setup_core::Error::NoPayload)));
}

#[test]
fn an_online_installer_does_everything_an_offline_one_does() {
    let project = Project::new();
    project.make("1.0.0", None);
    let online = project.online("1.0.0");
    let setup = project.setup(&online);

    // Only what the user wants is downloaded.
    let first = project.install(&online, &Options::default());
    assert!((300_000..450_000).contains(&first), "{first}");
    project.assert_installed(true, false);

    let added = project.install(&online, &change("tracks", true));
    assert!((500_000..520_000).contains(&added), "{added}");
    project.assert_installed(true, true);

    assert_eq!(project.install(&online, &change("music", false)), 0);
    project.assert_installed(false, true);

    // The next version changes a byte of the tracks, and the user keeps them.
    let mesh = project.machine.path("app/tracks/hill/mesh");
    let mut contents = fs::read(&mesh).unwrap();
    contents[200_000] ^= 1;
    fs::write(&mesh, contents).unwrap();
    project.make("2.0.0", Some("1.0.0"));
    let online = project.online("2.0.0");
    let plan_kind = project
        .setup(&online)
        .plan(&Options::default())
        .unwrap()
        .kind;
    assert_eq!(plan_kind, PlanKind::Upgrade);
    let upgraded = project.install(&online, &Options::default());
    assert!((1..260_000).contains(&upgraded), "{upgraded}");
    project.assert_installed(false, true);

    // Repairing.
    fs::write(project.machine.path("system/apps/Demo/app.exe"), "broken").unwrap();
    assert!(project.install(&online, &Options::default()) < 1000);
    project.assert_installed(false, true);

    // The offline installer of the same version goes on from there.
    let offline = project.machine.path("out/2.0.0.exe");
    assert_eq!(project.install(&offline, &change("music", true)), 0);
    project.assert_installed(true, true);

    drop(setup);
    let setup = project.setup(&online);
    setup.uninstall(&mut Silent).unwrap();
    assert!(!project.machine.path("system/apps/Demo").exists());
}

#[test]
fn a_changed_online_installer_is_refused() {
    let project = Project::new();
    project.make("1.0.0", None);
    let online = project.online("1.0.0");
    let original = fs::read(&online).unwrap();
    let locations = || Locations::new("a", "b");
    // A key of someone else.
    let other = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
    let key = PublicKey::new(&other.pk.to_base64()).unwrap();
    let definition = Definition::new(ID, "Demo").public_key(key);
    let setup = Setup::open_file(definition, &online, locations());
    assert!(matches!(setup, Err(rs_setup_core::Error::BadSignature)));

    for at in [0x401 + 200, 0x401 + 10_000] {
        let mut changed = original.clone();
        changed[at] ^= 1;
        fs::write(&online, changed).unwrap();
        let definition = Definition::new(ID, "Demo").public_key(project.key());
        assert!(Setup::open_file(definition, &online, locations()).is_err());
    }
}

#[test]
fn mistakes_in_components_are_found() {
    let project = Project::new();
    let app = project.machine.path("app");
    let manifest = || scan(&app, ID, "1.0.0".parse().unwrap()).unwrap();
    let music = || component("music", true, &["music"]);
    let cases = [
        (vec![music(), music()], "twice"),
        (vec![component("a,b", true, &["music"])], "invalid id"),
        (vec![component("", true, &["music"])], "invalid id"),
        (vec![component("empty", true, &[])], "is empty"),
        (vec![component("a", true, &["musi"])], "not in the app"),
        (
            vec![music(), component("a", true, &["music/theme.ogg"])],
            "shares",
        ),
        (
            vec![component("a", true, &["music/theme.ogg"]), music()],
            "shares",
        ),
    ];
    for (components, expected) in cases {
        let error = add_components(&mut manifest(), &components).unwrap_err();
        assert!(matches!(error, Error::Component { .. }));
        assert!(error.to_string().contains(expected), "{error}");
    }

    let mut manifest = manifest();
    let both = [music(), component("tracks", false, &["tracks"])];
    add_components(&mut manifest, &both).unwrap();
    let of = |path: &str| {
        let entry = |entry: &&Entry| entry.path.as_str() == path;
        let entry = manifest.entries.iter().find(entry).unwrap();
        entry.component.as_deref()
    };
    assert_eq!(of("tracks"), Some("tracks"));
    assert_eq!(of("tracks/hill/mesh"), Some("tracks"));
    assert_eq!(of("tracks_index/all"), None);
}

#[test]
fn an_app_bundle_cannot_have_components() {
    let machine = Machine::new();
    let app = machine.path("Demo.app");
    fs::create_dir_all(app.join("Contents/Resources/music")).unwrap();
    fs::write(app.join("Contents/Info.plist"), "").unwrap();
    let mut manifest = scan(&app, ID, "1.0.0".parse().unwrap()).unwrap();
    let music = component("music", true, &["Contents/Resources/music"]);
    let result = add_components(&mut manifest, &[music]);
    assert!(matches!(result, Err(Error::ComponentsInApp)), "{result:?}");
    add_components(&mut manifest, &[]).unwrap();
}
