//! Clicks through an online installer, whose server is a directory.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use clap::Parser;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use minisign::{KeyAlgorithm, KeyPair};
use rs_setup_bundle::{Component, Update, add_components, scan, write_update};
use rs_setup_core::chunk::ChunkSize;
use rs_setup_core::cli::Args;
use rs_setup_core::{
    Definition, Entry, Error, Fetch, Fetcher, Locations, Observer, PublicKey, RelPath,
    RequestSource, Result, Setup,
};
use rs_setup_shell::{Strings, Wizard, pages};

const ID: &str = "com.example.demo";

/// Gives out only as much as the test allows.
#[derive(Clone, Debug)]
struct Server {
    dir: PathBuf,
    allowed: Arc<AtomicU64>,
    broken: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
}

impl Fetcher for Server {
    fn fetch(&self, fetch: Fetch, observer: &mut dyn Observer) -> Result<()> {
        for mut request in fetch.into_requests() {
            let RequestSource::Pack(pack) = request.source().clone() else {
                panic!("{request:?}");
            };
            let mut file = File::open(pack.under(&self.dir)).unwrap();
            file.seek(SeekFrom::Start(request.offset())).unwrap();
            let mut contents = Vec::new();
            file.take(request.size())
                .read_to_end(&mut contents)
                .unwrap();
            let mut body = Body {
                contents: &contents,
                server: self,
            };
            let mut waiting = Waiting {
                inner: observer,
                server: self,
            };
            let result = request.receive(&mut body, &mut waiting);
            if self.broken.load(Ordering::SeqCst) {
                return Err(Error::Download {
                    url: "https://example.com".into(),
                    source: "the server is gone".into(),
                });
            }
            result?;
        }
        Ok(())
    }
}

struct Body<'a> {
    contents: &'a [u8],
    server: &'a Server,
}

impl Read for Body<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let allowed = self.server.allowed.load(Ordering::SeqCst) as usize;
        let len = buffer.len().min(allowed);
        let read = self.contents.read(&mut buffer[..len])?;
        let _ = self.server.allowed.fetch_sub(read as u64, Ordering::SeqCst);
        Ok(read)
    }
}

/// Waits until something may be downloaded, as a slow connection would.
struct Waiting<'a> {
    inner: &'a mut dyn Observer,
    server: &'a Server,
}

impl Observer for Waiting<'_> {
    fn on_event(&mut self, event: rs_setup_core::Event) {
        self.inner.on_event(event);
    }

    fn on_blocked(&mut self, blocked: &rs_setup_core::Blocked) -> rs_setup_core::Decision {
        self.inner.on_blocked(blocked)
    }

    fn cancelled(&mut self) -> bool {
        loop {
            let paused = self.inner.paused();
            self.server.paused.store(paused, Ordering::SeqCst);
            if self.inner.cancelled() || self.server.broken.load(Ordering::SeqCst) {
                return true;
            }
            if !paused && self.server.allowed.load(Ordering::SeqCst) > 0 {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

struct World {
    dir: tempfile::TempDir,
    key: PublicKey,
    server: Server,
}

/// Cannot be compressed.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 1_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as u8
    };
    (0..len).map(|_| next()).collect()
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        for dir in ["music", "maps"] {
            fs::create_dir_all(app.join(dir)).unwrap();
        }
        fs::write(app.join("file"), noise(3_000_000)).unwrap();
        fs::write(app.join("music/theme"), vec![1; 2_000_000]).unwrap();
        fs::write(app.join("maps/hill"), vec![2; 1_000_000]).unwrap();
        let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
        let key = PublicKey::new(&keys.pk.to_base64()).unwrap();
        let mut manifest = scan(&app, ID, "1.0.0".parse().unwrap()).unwrap();
        let component = |id: &str, default| Component {
            id: id.into(),
            default,
            paths: vec![RelPath::new(id).unwrap()],
        };
        let components = [component("music", true), component("maps", false)];
        add_components(&mut manifest, &components).unwrap();
        let server = dir.path().join("server");
        let update = Update {
            manifest,
            keys: vec![key.clone()],
            previous: None,
            chunk_size: ChunkSize::default(),
            level: 1,
            output: server.clone(),
        };
        let open = |entry: &Entry| File::open(entry.path.under(&app));
        write_update(&update, open, &mut |_, path| {
            let signature = minisign::sign(None, &keys.sk, File::open(path)?, None, None);
            let mut output = OsString::from(path);
            output.push(".minisig2");
            fs::write(output, signature.unwrap().into_string())
        })
        .unwrap();
        let server = Server {
            dir: server,
            allowed: Arc::new(AtomicU64::new(u64::MAX)),
            broken: Arc::default(),
            paused: Arc::default(),
        };
        Self { dir, key, server }
    }

    fn setup(&self) -> Setup {
        let root = self.dir.path().join("computer");
        let definition = Definition::new(ID, "Demo")
            .default_install_dir(root.join("apps/Demo"))
            .public_key(self.key.clone())
            .fetcher(self.server.clone());
        let locations = Locations::new(root.join("apps"), root.join("state"));
        let release = self.server.dir.join(format!("{ID}_1.0.0.manifest"));
        Setup::from_release(definition, &fs::read(release).unwrap(), locations).unwrap()
    }

    fn window(&self) -> Harness<'static> {
        let mut wizard = Wizard::new(self.setup(), ())
            .args(Args::try_parse_from(["setup"]).unwrap())
            .strings(Strings::EN)
            .name("music", "Music", "Plays in the background.")
            .page(pages::components)
            .page(pages::ready)
            .page(pages::progress)
            .page(pages::finish);
        Harness::builder()
            .with_size([600.0, 420.0])
            .build_ui(move |ui| wizard.show(ui))
    }

    fn allow(&self, bytes: u64) {
        self.server.allowed.store(bytes, Ordering::SeqCst);
    }

    fn installed(&self) -> [bool; 3] {
        let dir = self.dir.path().join("computer/apps/Demo");
        ["file", "music/theme", "maps/hill"].map(|path| dir.join(path).exists())
    }
}

fn click(window: &mut Harness<'_>, button: &str) {
    window.get_by_label(button).click();
    window.run_steps(3);
}

fn wait_for(window: &mut Harness<'_>, text: &str) {
    for _ in 0..1000 {
        window.run_steps(1);
        if window.query_all_by_label_contains(text).next().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{text:?} did not appear");
}

#[test]
fn components_can_be_chosen() {
    let world = World::new();
    let mut window = world.window();
    assert!(window.query_by_label("Plays in the background.").is_some());
    // The id, if there is no name.
    click(&mut window, "maps (1.0 MB)");
    click(&mut window, "Music (2.0 MB)");
    click(&mut window, "Next");
    assert!(window.query_by_label("4.0 MB").is_some());
    click(&mut window, "Install");
    wait_for(&mut window, "Installation complete.");
    assert_eq!(world.installed(), [true, false, true]);

    // What is installed is the starting point now.
    let mut window = world.window();
    click(&mut window, "Next");
    assert!(window.query_by_label(Strings::EN.ready_to_repair).is_some());
    click(&mut window, "Back");
    click(&mut window, "Music (2.0 MB)");
    click(&mut window, "Next");
    assert!(window.query_by_label(Strings::EN.ready_to_modify).is_some());
    click(&mut window, "Change");
    wait_for(&mut window, "Installation complete.");
    assert_eq!(world.installed(), [true, true, true]);
}

#[test]
fn a_download_can_be_paused() {
    let world = World::new();
    world.allow(1_500_000);
    let mut window = world.window();
    click(&mut window, "Next");
    click(&mut window, "Install");
    wait_for(&mut window, "Downloading…");
    wait_for(&mut window, "MB/s)");
    assert!(window.query_by_label_contains("/ 3.0 MB").is_some());

    click(&mut window, "Pause");
    wait_for(&mut window, "Paused");
    assert!(window.query_by_label_contains("MB/s)").is_none());
    world.allow(u64::MAX);
    std::thread::sleep(Duration::from_millis(100));
    window.run_steps(3);
    assert!(world.server.paused.load(Ordering::SeqCst));
    assert!(window.query_by_label("Resume").is_some());
    click(&mut window, "Resume");
    wait_for(&mut window, "Installation complete.");
    assert_eq!(world.installed(), [true, true, false]);
}

#[test]
fn a_failed_or_cancelled_download_can_be_tried_again() {
    let world = World::new();
    world.allow(1_500_000);
    let mut window = world.window();
    click(&mut window, "Next");
    click(&mut window, "Install");
    wait_for(&mut window, "Downloading…");
    world.server.broken.store(true, Ordering::SeqCst);
    wait_for(&mut window, "the server is gone");
    assert_eq!(world.installed(), [false; 3]);

    world.server.broken.store(false, Ordering::SeqCst);
    world.allow(300_000);
    click(&mut window, "Retry");
    wait_for(&mut window, "Downloading…");
    click(&mut window, "Cancel");
    wait_for(&mut window, Strings::EN.cancelled);

    world.allow(u64::MAX);
    click(&mut window, "Retry");
    wait_for(&mut window, "Installation complete.");
    assert_eq!(world.installed(), [true, true, false]);
}
