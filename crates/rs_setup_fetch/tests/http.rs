//! Downloads from a small server that can misbehave.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use minisign::{KeyAlgorithm, KeyPair};
use rs_setup_bundle::{Update, scan, write_update};
use rs_setup_core::chunk::ChunkSize;
use rs_setup_core::{
    Blocked, Decision, Definition, Download, Entry, Error, Event, Locations, Observer, Options,
    PublicKey, Result, Setup, Silent,
};
use rs_setup_fetch::{BoxError, Client, Downloader, Problem, Response, Start};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const ID: &str = "com.example.demo";

/// What the server does wrong.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    /// Answers with this status.
    Status(u16),
    /// Ignores `Range`, as simple servers do.
    WholeFile,
    /// Sends the start of the file, but says it is what was asked for.
    OtherRange,
    /// Closes the connection after this many bytes.
    Break(usize),
    /// Sends nothing more after this many bytes, but does not close it either.
    Stall(usize),
    /// Changes a byte.
    Damage,
}

#[derive(Default)]
struct Log {
    requests: AtomicUsize,
    sent: AtomicU64,
    active: AtomicUsize,
    most_active: AtomicUsize,
    stopped: AtomicBool,
}

struct Server {
    url: String,
    log: Arc<Log>,
    /// What to do with the next requests. The last one stays.
    faults: Arc<Mutex<Vec<Fault>>>,
}

impl Server {
    fn start(dir: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = Self {
            url,
            log: Arc::default(),
            faults: Arc::new(Mutex::new(vec![Fault::None])),
        };
        let (log, faults) = (server.log.clone(), server.faults.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                if log.stopped.load(Ordering::SeqCst) {
                    break;
                }
                let (dir, log, faults) = (dir.clone(), log.clone(), faults.clone());
                // Errors only mean that the client is gone.
                thread::spawn(move || serve(stream?, &dir, &log, &faults));
            }
        });
        server
    }

    fn set(&self, faults: &[Fault]) {
        *self.faults.lock().unwrap() = faults.to_vec();
        self.log.requests.store(0, Ordering::SeqCst);
        self.log.sent.store(0, Ordering::SeqCst);
    }

    fn requests(&self) -> usize {
        self.log.requests.load(Ordering::SeqCst)
    }

    fn sent(&self) -> u64 {
        self.log.sent.load(Ordering::SeqCst)
    }

    fn downloader(&self) -> Downloader {
        Downloader::new(&*self.url)
            .first_wait(Duration::from_millis(1))
            .timeout(Duration::from_millis(500))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.log.stopped.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.url["http://".len()..]);
    }
}

fn serve(
    mut stream: TcpStream,
    dir: &Path,
    log: &Log,
    faults: &Mutex<Vec<Fault>>,
) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let (mut path, mut range) = (None, None);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            if let Some(get) = line.strip_prefix("GET /") {
                path = get.split(' ').next().map(str::to_owned);
            }
            let lower = line.to_lowercase();
            if let Some(bytes) = lower.strip_prefix("range: bytes=") {
                let (start, last) = bytes.split_once('-').unwrap();
                range = Some(start.parse().unwrap()..last.parse::<usize>().unwrap() + 1);
            }
        }
        log.requests.fetch_add(1, Ordering::SeqCst);
        let fault = {
            let mut faults = faults.lock().unwrap();
            if faults.len() > 1 {
                faults.remove(0)
            } else {
                faults[0]
            }
        };
        let (status, contents) = match (fault, fs::read(dir.join(path.unwrap()))) {
            (Fault::Status(status), _) => (status, Vec::new()),
            (_, Err(_)) => (404, Vec::new()),
            (Fault::WholeFile, Ok(contents)) => (200, contents),
            (_, Ok(contents)) => (206, contents),
        };
        let range = range.unwrap();
        let (start, mut body) = match (status, fault) {
            (206, Fault::OtherRange) => (0, contents[..range.len()].to_vec()),
            (206, _) => {
                let end = range.end.min(contents.len());
                (range.start, contents[range.start..end].to_vec())
            }
            _ => (0, contents.clone()),
        };
        if fault == Fault::Damage {
            let middle = body.len() / 2;
            body[middle] ^= 1;
        }
        let len = body.len();
        write!(stream, "HTTP/1.1 {status} Some reason\r\n")?;
        write!(stream, "Content-Length: {len}\r\n")?;
        if status == 206 {
            let (last, all) = ((start + len).saturating_sub(1), contents.len());
            write!(stream, "Content-Range: bytes {start}-{last}/{all}\r\n")?;
        }
        write!(stream, "\r\n")?;

        let active = log.active.fetch_add(1, Ordering::SeqCst) + 1;
        log.most_active.fetch_max(active, Ordering::SeqCst);
        let limit = match fault {
            Fault::Break(limit) | Fault::Stall(limit) => limit.min(len),
            _ => len,
        };
        let mut result = Ok(());
        for part in body[..limit].chunks(16 * 1024) {
            result = result.and_then(|()| stream.write_all(part));
            if result.is_ok() {
                log.sent.fetch_add(part.len() as u64, Ordering::SeqCst);
            }
        }
        log.active.fetch_sub(1, Ordering::SeqCst);
        result?;
        match fault {
            Fault::Break(_) => return stream.shutdown(std::net::Shutdown::Both),
            Fault::Stall(_) => thread::sleep(Duration::from_secs(20)),
            _ => {}
        }
    }
}

/// A developer's server with an app on it, and a computer to install it on.
struct World {
    dir: TempDir,
    key: PublicKey,
    server: Server,
}

const APP_SIZE: usize = 20_000_000;

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        fs::create_dir(&app).unwrap();
        fs::write(app.join("big"), noise(APP_SIZE)).unwrap();
        fs::write(app.join("small"), "small").unwrap();
        let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
        let key = PublicKey::new(&keys.pk.to_base64()).unwrap();
        let update = Update {
            manifest: scan(&app, ID, "1.0.0".parse().unwrap()).unwrap(),
            keys: vec![key.clone()],
            previous: None,
            chunk_size: ChunkSize::default(),
            level: 1,
            output: dir.path().join("server"),
        };
        let open = |entry: &Entry| File::open(entry.path.under(&app));
        write_update(&update, open, &mut |_, path| {
            let signature = minisign::sign(None, &keys.sk, File::open(path)?, None, None);
            let mut output = OsString::from(path);
            output.push(".minisig2");
            fs::write(output, signature.unwrap().into_string())
        })
        .unwrap();
        let server = Server::start(dir.path().join("server"));
        Self { dir, key, server }
    }

    fn setup(&self, downloader: Downloader) -> Setup {
        let root = self.dir.path().join("computer");
        let definition = Definition::new(ID, "Demo")
            .default_install_dir(root.join("apps/Demo"))
            .public_key(self.key.clone())
            .fetcher(downloader);
        let locations = Locations::new(root.join("apps"), root.join("state"));
        let release = self.dir.path().join(format!("server/{ID}_1.0.0.manifest"));
        Setup::from_release(definition, &fs::read(release).unwrap(), locations).unwrap()
    }

    fn install(&self, observer: &mut dyn Observer) -> Result<()> {
        let setup = self.setup(self.server.downloader());
        setup.install(&Options::default(), observer).map(drop)
    }

    /// How much is not in the cache yet.
    fn missing(&self) -> u64 {
        let setup = self.setup(self.server.downloader());
        let plan = setup.plan(&Options::default()).unwrap();
        plan.fetch(&mut Silent).unwrap().size()
    }

    fn is_installed(&self) -> bool {
        let installed = self.dir.path().join("computer/apps/Demo/big");
        if !installed.exists() {
            return false;
        }
        assert!(fs::read(installed).unwrap() == fs::read(self.dir.path().join("app/big")).unwrap());
        true
    }
}

/// Cannot be compressed, and no part of it repeats.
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

fn problem(result: Result<()>) -> Problem {
    match result {
        Err(Error::Download { url, source }) => {
            assert!(url.starts_with("http://127.0.0.1:"), "{url}");
            *source.downcast().unwrap()
        }
        other => panic!("{other:?}"),
    }
}

/// Cancels or pauses, depending on what has arrived.
#[derive(Default)]
struct Watcher<F> {
    events: Vec<Event>,
    done: u64,
    cancel_at: Option<u64>,
    paused: F,
}

fn watch() -> Watcher<impl FnMut(u64) -> bool> {
    Watcher {
        events: Vec::new(),
        done: 0,
        cancel_at: None,
        paused: |_| false,
    }
}

impl<F: FnMut(u64) -> bool> Observer for Watcher<F> {
    fn on_event(&mut self, event: Event) {
        if let Event::Fetching { done, total } = event {
            assert!(done <= total, "{done} of {total}");
            self.done = self.done.max(done);
        }
        self.events.push(event);
    }

    fn on_blocked(&mut self, _: &Blocked) -> Decision {
        Decision::Abort
    }

    fn cancelled(&mut self) -> bool {
        self.cancel_at.is_some_and(|at| self.done >= at)
    }

    fn paused(&mut self) -> bool {
        (self.paused)(self.done)
    }
}

#[test]
fn the_start_of_a_file_can_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let contents = noise(300_000);
    fs::write(dir.path().join("list"), &contents).unwrap();
    let server = Server::start(dir.path().into());
    let url = format!("{}/list", server.url);
    let read = |limit| server.downloader().start_of(&url, limit, &mut Silent);
    let start = |length: usize, size| Start {
        contents: contents[..length].to_vec(),
        size,
    };
    let all = Some(300_000);

    assert_eq!(read(1).unwrap(), start(1, all));
    assert_eq!(read(200_000).unwrap(), start(200_000, all));
    assert_eq!(read(300_000).unwrap(), start(300_000, all));
    assert_eq!(read(1_000_000).unwrap(), start(300_000, all));
    server.set(&[Fault::WholeFile]);
    assert_eq!(read(1000).unwrap(), start(1000, None));
    assert_eq!(read(1_000_000).unwrap(), start(300_000, all));
    // These go away.
    for fault in [Fault::Status(503), Fault::Break(1000), Fault::Stall(1000)] {
        server.set(&[fault, Fault::None]);
        assert_eq!(read(200_000).unwrap(), start(200_000, all), "{fault:?}");
    }
    // These do not.
    server.set(&[Fault::Status(404)]);
    let missing = problem(read(1000).map(drop));
    assert!(matches!(missing, Problem::Status(404)), "{missing}");
    assert_eq!(server.requests(), 1);

    let mut watcher = watch();
    watcher.cancel_at = Some(0);
    let cancelled = server.downloader().start_of(&url, 1000, &mut watcher);
    assert!(matches!(cancelled, Err(Error::Cancelled)));
}

#[test]
fn downloads_over_several_connections() {
    let world = World::new();
    let total = world.missing();
    let mut watcher = watch();
    world.install(&mut watcher).unwrap();
    assert!(world.is_installed());
    assert_eq!(watcher.done, total);
    assert_eq!(world.server.sent(), total);
    assert!(world.server.requests() >= 3);
    assert!(world.server.log.most_active.load(Ordering::SeqCst) >= 2);
}

#[test]
fn goes_on_after_the_connection_breaks() {
    let world = World::new();
    let total = world.missing();
    world.server.set(&[Fault::Break(1_500_000)]);
    world.install(&mut watch()).unwrap();
    assert!(world.is_installed());
    let requests = world.server.requests();
    assert!(requests > 10, "{requests}");
    // At most one chunk is lost every time.
    let again = world.server.sent() - total;
    let most = requests as u64 * u64::from(ChunkSize::default().max());
    assert!(again < most, "{again}");
}

#[test]
fn problems_that_pass_are_waited_for() {
    let world = World::new();
    let faults = [
        Fault::Status(503),
        Fault::Status(429),
        Fault::Break(0),
        Fault::Stall(100_000),
        Fault::None,
    ];
    world.server.set(&faults);
    world.install(&mut watch()).unwrap();
    assert!(world.is_installed());
}

#[test]
fn other_problems_are_reported_and_keep_the_cache() {
    let world = World::new();
    let total = world.missing();
    world.server.set(&[Fault::None]);
    let mut watcher = watch();
    watcher.cancel_at = Some(1_000_000);
    // One after the other, so that the start of the pack is there.
    let setup = world.setup(world.server.downloader().connections(1));
    let result = setup.install(&Options::default(), &mut watcher);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    let missing = world.missing();
    assert!(missing < total);

    type Check = fn(&Problem) -> bool;
    let cases: [(Fault, usize, Check); 7] = [
        (Fault::Status(404), 1, |p| matches!(p, Problem::Status(404))),
        (Fault::Status(503), 6, |p| matches!(p, Problem::Status(503))),
        (Fault::WholeFile, 1, |p| matches!(p, Problem::NoRange)),
        (Fault::OtherRange, 1, |p| matches!(p, Problem::WrongRange)),
        (Fault::Break(0), 6, |p| matches!(p, Problem::Connection(_))),
        (Fault::Stall(0), 6, |p| matches!(p, Problem::TimedOut)),
        (Fault::Stall(1000), 6, |p| matches!(p, Problem::TimedOut)),
    ];
    for (fault, requests, expected) in cases {
        world.server.set(&[fault]);
        // One connection, so that the requests can be counted.
        let setup = world.setup(world.server.downloader().connections(1));
        let result = setup.install(&Options::default(), &mut Silent).map(drop);
        let problem = problem(result);
        assert!(expected(&problem), "{fault:?}: {problem:?}");
        assert_eq!(world.server.requests(), requests, "{fault:?}");
        assert_eq!(world.missing(), missing, "{fault:?}");
        assert!(!world.is_installed());
    }

    world.server.set(&[Fault::Damage]);
    let result = world.install(&mut Silent);
    assert!(matches!(result, Err(Error::WrongContents(_))), "{result:?}");
    assert!(world.missing() <= missing);
    assert!(!world.is_installed());

    world.server.set(&[Fault::None]);
    world.install(&mut Silent).unwrap();
    assert!(world.is_installed());
    assert!(world.server.sent() <= missing);
}

#[test]
fn without_a_server_it_gives_up() {
    let world = World::new();
    // Nothing listens there any more.
    let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
    let downloader = Downloader::new(format!("http://{}", gone.unwrap()));
    let downloader = downloader.retries(1).first_wait(Duration::from_millis(1));
    let setup = world.setup(downloader);
    let result = setup.install(&Options::default(), &mut Silent).map(drop);
    let problem = problem(result);
    assert!(matches!(problem, Problem::Connection(_)), "{problem:?}");
}

#[test]
fn cancelling_does_not_wait_for_the_server() {
    let world = World::new();
    world.server.set(&[Fault::Stall(1_500_000)]);
    let mut watcher = watch();
    watcher.cancel_at = Some(1_000_000);
    let downloader = world.server.downloader().timeout(Duration::from_secs(60));
    let setup = world.setup(downloader);
    let start = Instant::now();
    let result = setup.install(&Options::default(), &mut watcher);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(start.elapsed() < Duration::from_secs(10));
    // The cache is free again at once.
    world.server.set(&[Fault::None]);
    world.install(&mut Silent).unwrap();
    assert!(world.is_installed());
}

#[test]
fn pausing_stops_the_download_until_it_goes_on() {
    let world = World::new();
    let pause = Duration::from_millis(700);
    let mut since: Option<(Instant, u64)> = None;
    let mut after_a_moment = None;
    let server = &world.server;
    let mut watcher = Watcher {
        events: Vec::new(),
        done: 0,
        cancel_at: None,
        paused: |done| {
            if done < 2_000_000 {
                return false;
            }
            let (start, _) = *since.get_or_insert_with(|| (Instant::now(), done));
            if start.elapsed() > pause / 2 && after_a_moment.is_none() {
                after_a_moment = Some(server.sent());
            }
            if start.elapsed() < pause {
                return true;
            }
            if let Some((_, sent)) = &mut since
                && *sent != 0
            {
                assert_eq!(after_a_moment, Some(server.sent()));
                *sent = 0;
            }
            false
        },
    };
    let start = Instant::now();
    world.install(&mut watcher).unwrap();
    assert!(start.elapsed() > pause);
    assert!(world.is_installed());
}

/// Downloads single files, without an installer.
struct Files {
    dir: TempDir,
    server: Server,
    contents: Vec<u8>,
}

impl Files {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("server")).unwrap();
        let contents = noise(3_000_000);
        fs::write(dir.path().join("server/file"), &contents).unwrap();
        fs::write(dir.path().join("server/empty"), "").unwrap();
        let server = Server::start(dir.path().join("server"));
        Self {
            dir,
            server,
            contents,
        }
    }

    fn target(&self) -> PathBuf {
        self.dir.path().join("new/file")
    }

    fn file(&self) -> Download {
        Download {
            url: format!("{}/file", self.server.url),
            size: self.contents.len() as u64,
            sha256: hash(&self.contents),
        }
    }

    fn download(&self, file: Download, observer: &mut dyn Observer) -> Result<()> {
        let files = [(file, self.target())];
        self.server.downloader().download(files, observer)
    }

    fn assert_done(&self) {
        assert!(fs::read(self.target()).unwrap() == self.contents);
        assert!(!self.target().with_file_name("file.part").exists());
    }
}

fn hash(data: &[u8]) -> String {
    let hash = Sha256::digest(data);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn files_can_be_downloaded_without_an_installer() {
    let files = Files::new();
    let empty = Download {
        url: format!("{}/empty", files.server.url),
        size: 0,
        sha256: hash(b""),
    };
    let empty_target = files.dir.path().join("new/empty");
    let all = || {
        [
            (files.file(), files.target()),
            (empty.clone(), empty_target.clone()),
        ]
    };
    let downloader = files.server.downloader();
    downloader.download(all(), &mut watch()).unwrap();
    files.assert_done();
    assert_eq!(fs::read(&empty_target).unwrap(), b"");

    files.server.set(&[Fault::None]);
    downloader.download(all(), &mut watch()).unwrap();
    assert_eq!(files.server.requests(), 0);
    // Something else with the same name is replaced.
    fs::write(files.target(), "other").unwrap();
    downloader.download(all(), &mut watch()).unwrap();
    files.assert_done();
}

#[test]
fn a_stopped_file_goes_on_where_it_was() {
    let files = Files::new();
    let mut watcher = watch();
    watcher.cancel_at = Some(1_000_000);
    files
        .server
        .set(&[Fault::Break(1_500_000), Fault::Stall(0)]);
    let result = files.download(files.file(), &mut watcher);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    let part = files.target().with_file_name("file.part");
    let there = part.metadata().unwrap().len();
    assert!(there >= 1_000_000 && !files.target().exists());

    files.server.set(&[Fault::None]);
    files.download(files.file(), &mut watch()).unwrap();
    files.assert_done();
    assert_eq!(files.server.sent(), files.contents.len() as u64 - there);

    // Complete, but not renamed yet.
    fs::rename(files.target(), &part).unwrap();
    files.server.set(&[Fault::None]);
    files.download(files.file(), &mut watch()).unwrap();
    files.assert_done();
    assert_eq!(files.server.requests(), 0);
}

#[test]
fn a_file_with_other_contents_is_not_kept() {
    let files = Files::new();
    files.server.set(&[Fault::Damage]);
    let result = files.download(files.file(), &mut watch());
    assert!(matches!(result, Err(Error::WrongContents(_))), "{result:?}");
    let left = fs::read_dir(files.dir.path().join("new")).unwrap();
    assert_eq!(left.count(), 0);

    // What is there is from another file, which only shows at the end.
    files.server.set(&[Fault::None]);
    fs::write(
        files.target().with_file_name("file.part"),
        noise(9)[1..].repeat(9),
    )
    .unwrap();
    let result = files.download(files.file(), &mut watch());
    assert!(matches!(result, Err(Error::WrongContents(_))), "{result:?}");
    files.download(files.file(), &mut watch()).unwrap();
    files.assert_done();

    let invalid = Download {
        sha256: "../evil".into(),
        ..files.file()
    };
    let result = files.download(invalid, &mut watch());
    assert!(matches!(result, Err(Error::WrongContents(_))), "{result:?}");
}

/// Whole files do not need `Range`. They only cannot be resumed.
#[test]
fn a_simple_server_is_enough_for_files() {
    let files = Files::new();
    files
        .server
        .set(&[Fault::Break(1_000_000), Fault::WholeFile]);
    files.download(files.file(), &mut watch()).unwrap();
    files.assert_done();
    assert_eq!(files.server.requests(), 2);
}

/// Keeps the "server" in memory.
#[derive(Debug)]
struct InMemory(BTreeMap<String, Vec<u8>>);

impl Client for InMemory {
    fn get(
        &self,
        url: &str,
        range: std::ops::Range<u64>,
    ) -> std::result::Result<Response, BoxError> {
        let contents = self.0.get(url).ok_or("no such file")?;
        let part = contents[range.start as usize..range.end as usize].to_vec();
        Ok(Response {
            status: 206,
            content_range: Some(format!("bytes {}-{}/*", range.start, range.end - 1)),
            body: Box::new(io::Cursor::new(part)),
        })
    }
}

#[test]
fn the_client_can_be_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let contents = noise(100_000);
    let client = InMemory([("memory:file".into(), contents.clone())].into());
    let downloader = Downloader::with_client("", client);
    let file = Download {
        url: "memory:file".into(),
        size: contents.len() as u64,
        sha256: hash(&contents),
    };
    let target = dir.path().join("file");
    let files = [(file, target.clone())];
    downloader.download(files, &mut Silent).unwrap();
    assert!(fs::read(target).unwrap() == contents);
}
