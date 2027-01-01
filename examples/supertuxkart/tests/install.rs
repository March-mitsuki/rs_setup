//! Goes from packing to uninstalling with a tiny stand-in for the game.

use std::ffi::OsString;
use std::fs::{self, File};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;

use minisign::{KeyAlgorithm, KeyPair};
use rs_setup::chunk::ChunkSize;
use rs_setup::fetch::Downloader;
use rs_setup::{Locations, Options, PlanKind, PublicKey, Setup, Silent};
use rs_setup_bundle::{Artifact, Bundle, Online, windows_setup};
use supertuxkart::{ID, definition, game, server::serve};

struct World {
    dir: tempfile::TempDir,
    keys: KeyPair,
    url: String,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = dir.path().join("server");
        thread::spawn(move || serve(listener, server));
        let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
        Self { dir, keys, url }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    /// Writes something like the game's release, and packs it.
    fn package(&self, version: &str, previous: Option<&str>) {
        let release = self.path(&format!("release_{version}"));
        let write = |path: &str, contents: &str| {
            let path = release.join("stk-code").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        };
        write("build-x86_64/bin/supertuxkart.exe", version);
        write("build-x86_64/bin/supertuxkart.pdb", "symbols");
        write("build-i686/bin/supertuxkart.exe", "for another processor");
        write("data/stk_config.xml", "the same in every version");
        // The real game moved its assets too.
        let assets = assets(version);
        let write = |path: &str, contents: &str| {
            let path = release.join(assets).join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        };
        write("music/licenses.txt", "licenses");
        write("music/theme.music", "about the theme");
        write("music/theme.ogg", "the theme");
        write("tracks/battleisland/track.xml", "always there");
        write("tracks/cave/track.xml", "an arena");
        write("tracks/hacienda/track.xml", "a track");

        let app = self.path(&format!("app_{version}"));
        game::prepare(&release, &app).unwrap();
        let installer = self.path("installer");
        fs::write(&installer, "not really a program").unwrap();
        let server = self.path("server");
        let bundle = Bundle {
            app_id: ID.into(),
            version: version.parse().unwrap(),
            installer,
            components: game::components(&app).unwrap(),
            app,
            level: 1,
            output: self.offline(version),
            online: Some(Online {
                output: self.online(version),
                previous: previous.map(|v| server.join(format!("{ID}_{v}.manifest"))),
                upload: server,
                keys: vec![PublicKey::new(&self.keys.pk.to_base64()).unwrap()],
                chunk_size: ChunkSize::default(),
            }),
        };
        windows_setup(&bundle, &mut |artifact, path| {
            if artifact != Artifact::Manifest {
                return Ok(());
            }
            let signature = minisign::sign(None, &self.keys.sk, File::open(path)?, None, None);
            let mut output = OsString::from(path);
            output.push(".minisig2");
            fs::write(output, signature.unwrap().into_string())
        })
        .unwrap();
    }

    fn offline(&self, version: &str) -> PathBuf {
        self.path(&format!("{version}_setup.exe"))
    }

    fn online(&self, version: &str) -> PathBuf {
        self.path(&format!("{version}_online_setup.exe"))
    }

    fn setup(&self, installer: &Path) -> Setup {
        let definition = definition(&self.keys.pk.to_base64()).unwrap();
        let definition = definition
            .default_install_dir(self.install_dir())
            .fetcher(Downloader::new(&*self.url));
        let locations = Locations::new(self.path("apps"), self.path("state"));
        Setup::open_file(definition, installer, locations).unwrap()
    }

    fn install_dir(&self) -> PathBuf {
        self.path("apps/SuperTuxKart")
    }

    fn installed(&self) -> Vec<String> {
        fn list(root: &Path, dir: &Path, files: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    list(root, &path, files);
                } else {
                    let path = path.strip_prefix(root).unwrap().to_str().unwrap();
                    files.push(path.replace('\\', "/"));
                }
            }
        }
        let root = self.install_dir();
        let mut files = Vec::new();
        list(&root, &root, &mut files);
        files.sort();
        files
    }

    fn assert_installed(&self, version: &str, music: bool, arenas: bool) {
        let program = fs::read_to_string(self.install_dir().join(game::PROGRAM));
        assert_eq!(program.unwrap(), version);
        let mut expected = vec![
            game::PROGRAM.to_owned(),
            "stk-code/data/stk_config.xml".into(),
        ];
        let mut assets = |path| expected.push(format!("{}/{path}", assets(version)));
        assets("music/licenses.txt");
        assets("tracks/battleisland/track.xml");
        assets("tracks/hacienda/track.xml");
        if music {
            assets("music/theme.music");
            assets("music/theme.ogg");
        }
        if arenas {
            assets("tracks/cave/track.xml");
        }
        expected.sort();
        assert_eq!(self.installed(), expected);
    }
}

fn assets(version: &str) -> &'static str {
    if version == "1.0.0" {
        "stk-assets"
    } else {
        "stk-code/data"
    }
}

fn change(id: &str, wanted: bool) -> Options {
    let mut options = Options::default();
    options.components.insert(id.into(), wanted);
    options
}

#[test]
fn installs_upgrades_and_changes_components_online() {
    let world = World::new();
    world.package("1.0.0", None);
    world.package("2.0.0", Some("1.0.0"));
    let mut silent = Silent;

    let old = world.setup(&world.online("1.0.0"));
    old.install(&change("music", false), &mut silent).unwrap();
    world.assert_installed("1.0.0", false, true);

    let new = world.setup(&world.online("2.0.0"));
    let kind = new.plan(&Options::default()).unwrap().kind;
    assert_eq!(kind, PlanKind::Upgrade);
    new.install(&Options::default(), &mut silent).unwrap();
    world.assert_installed("2.0.0", false, true);

    new.install(&change("music", true), &mut silent).unwrap();
    world.assert_installed("2.0.0", true, true);
    new.install(&change("arenas", false), &mut silent).unwrap();
    world.assert_installed("2.0.0", true, false);

    new.uninstall(&mut silent).unwrap();
    assert!(!world.install_dir().exists());
}

#[test]
fn the_offline_installer_needs_no_server() {
    let mut world = World::new();
    world.package("1.0.0", None);
    world.url = "http://127.0.0.1:1".into();
    let setup = world.setup(&world.offline("1.0.0"));
    setup.install(&Options::default(), &mut Silent).unwrap();
    world.assert_installed("1.0.0", true, true);
    setup.uninstall(&mut Silent).unwrap();
}
