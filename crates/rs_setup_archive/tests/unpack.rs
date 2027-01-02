use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;
use rs_setup_archive::unpack_tar_gz;
use rs_setup_core::{
    Blocked, Decision, Definition, DirSource, Error, Event, Locations, Manifest, Observer, Options,
    Payload, RelPath, Setup, Silent,
};
use tar::{Builder, EntryType, Header};
use tempfile::TempDir;

struct Archive {
    dir: TempDir,
    tar: Builder<GzEncoder<fs::File>>,
}

impl Archive {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let file = fs::File::create(dir.path().join("a.tar.gz")).unwrap();
        let tar = Builder::new(GzEncoder::new(file, Compression::fast()));
        Self { dir, tar }
    }

    /// Writes the name as it is, which the library would not do.
    fn add(mut self, kind: EntryType, name: &str, contents: &str, mode: u32) -> Self {
        let mut header = Header::new_ustar();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(kind);
        header.set_mode(mode);
        let data = if kind.is_hard_link() || kind.is_symlink() {
            header.as_old_mut().linkname[..contents.len()].copy_from_slice(contents.as_bytes());
            ""
        } else {
            contents
        };
        header.set_size(data.len() as u64);
        header.set_cksum();
        self.tar.append(&header, data.as_bytes()).unwrap();
        self
    }

    fn file(self, name: &str, contents: &str) -> Self {
        self.add(EntryType::Regular, name, contents, 0o644)
    }

    fn link(self, name: &str, target: &str) -> Self {
        self.add(EntryType::Symlink, name, target, 0o777)
    }

    fn finish(self) -> Finished {
        self.tar.into_inner().unwrap().finish().unwrap();
        Finished { dir: self.dir }
    }
}

struct Finished {
    dir: TempDir,
}

impl Finished {
    fn path(&self) -> PathBuf {
        self.dir.path().join("a.tar.gz")
    }

    fn out(&self) -> PathBuf {
        self.dir.path().join("out")
    }

    fn unpack(&self, top: Option<&str>) -> Result<(), Error> {
        let top = top.map(|top| RelPath::new(top).unwrap());
        unpack_tar_gz(&self.path(), top.as_ref(), &self.out(), &mut Silent)
    }
}

fn contents(dir: &Path) -> BTreeMap<String, String> {
    fn list(root: &Path, dir: &Path, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/");
            if path.is_dir() && !path.is_symlink() {
                found.insert(format!("{name}/"), String::new());
                list(root, &path, found);
            } else {
                found.insert(name, fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    list(dir, dir, &mut found);
    found
}

fn map<const N: usize>(entries: [(&str, &str); N]) -> BTreeMap<String, String> {
    entries.map(|(a, b)| (a.to_owned(), b.to_owned())).into()
}

#[test]
fn unpacks_what_is_in_the_top_directory() {
    let archive = Archive::new()
        .add(EntryType::Directory, "python/", "", 0o755)
        .file("python/README", "read me")
        // Its parent has no entry of its own.
        .add(EntryType::Regular, "./python/bin/tool", "run", 0o755)
        .add(EntryType::Link, "python/bin/same", "python/bin/tool", 0o755)
        .add(EntryType::Directory, "python/empty/", "", 0o755)
        .file("pythonic/other", "not in there")
        .file("LICENSE", "not in there")
        .finish();
    archive.unpack(Some("python")).unwrap();
    let expected = map([
        ("README", "read me"),
        ("bin/", ""),
        ("bin/same", "run"),
        ("bin/tool", "run"),
        ("empty/", ""),
    ]);
    assert_eq!(contents(&archive.out()), expected);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path| archive.out().join(path).metadata().unwrap().permissions();
        assert_eq!(mode("bin/tool").mode() & 0o777, 0o755);
        assert_eq!(mode("bin/same").mode() & 0o777, 0o755);
        assert_eq!(mode("README").mode() & 0o777, 0o644);
    }
}

#[test]
fn everything_is_unpacked_without_a_top_directory() {
    let archive = Archive::new()
        .add(EntryType::Directory, "./", "", 0o755)
        .file("./a", "1")
        .file("b/c", "2")
        .finish();
    archive.unpack(None).unwrap();
    let expected = map([("a", "1"), ("b/", ""), ("b/c", "2")]);
    assert_eq!(contents(&archive.out()), expected);
}

#[test]
fn what_leads_outside_is_refused() {
    let file = |name: &str| Archive::new().file(name, "evil");
    let hard = |target: &str| Archive::new().add(EntryType::Link, "top/a", target, 0o644);
    let bad = [
        file("../evil"),
        file("top/../../evil"),
        file("/evil"),
        file("C:/evil"),
        file("top\\..\\..\\evil"),
        file("top/NUL"),
        hard("../evil"),
        hard("/etc/hosts"),
        hard("elsewhere/a"),
        Archive::new().link("top/a", "../evil"),
        Archive::new().link("top/a", "/etc/hosts"),
        // Each would be fine where it seems to be.
        Archive::new()
            .link("top/a/b", "..")
            .link("top/a/b/c", "../../evil"),
        Archive::new().add(EntryType::Fifo, "top/a", "", 0o644),
        Archive::new().add(EntryType::Char, "top/a", "", 0o644),
        Archive::new().file("top/a", "1").file("top/a", "2"),
        // There is no such directory.
        Archive::new().file("other/a", "1"),
    ];
    for (i, archive) in bad.into_iter().enumerate() {
        let archive = archive.finish();
        let result = archive.unpack(Some("top"));
        assert!(matches!(result, Err(Error::Io { .. })), "{i}: {result:?}");
        let names = fs::read_dir(archive.dir.path()).unwrap();
        let mut names: Vec<_> = names.map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["a.tar.gz", "out"], "{i}");
    }
}

#[cfg(unix)]
#[test]
fn symlinks_are_kept() {
    let archive = Archive::new()
        // Before what it leads to, and nothing is written through it.
        .link("top/bin/python3", "python3.14")
        .file("top/bin/python3.14", "python")
        .link("top/lib", "bin")
        .finish();
    archive.unpack(Some("top")).unwrap();
    let link = |path| fs::read_link(archive.out().join(path)).unwrap();
    assert_eq!(link("bin/python3"), Path::new("python3.14"));
    assert_eq!(link("lib"), Path::new("bin"));

    let through = Archive::new()
        .link("top/lib", "bin")
        .file("top/lib/a", "1")
        .finish();
    assert!(through.unpack(Some("top")).is_err());
}

#[test]
fn damaged_archives_are_noticed() {
    let long: String = (0..40_000).map(|n| format!("{n} ")).collect();
    let archive = Archive::new().file("a", &long).finish();
    let good = fs::read(archive.path()).unwrap();
    let mut changed = good.clone();
    changed[good.len() / 2] ^= 1;
    // The checksum is in the last bytes.
    let mut end = good.clone();
    end[good.len() - 6] ^= 1;
    for (i, bad) in [
        &good[..good.len() / 2],
        &good[..good.len() - 3],
        &changed,
        &end,
        b"hello",
    ]
    .iter()
    .enumerate()
    {
        fs::write(archive.path(), bad).unwrap();
        assert!(archive.unpack(None).is_err(), "{i}");
        fs::remove_dir_all(archive.out()).unwrap();
    }
}

/// Cancels at the nth chance.
struct Cancel {
    left: usize,
    last: Option<(u64, u64)>,
}

impl Observer for Cancel {
    fn on_event(&mut self, event: Event) {
        if let Event::Progress { done, total } = event {
            assert!(done <= total && self.last.is_none_or(|(before, _)| before <= done));
            self.last = Some((done, total));
        }
    }

    fn on_blocked(&mut self, _: &Blocked) -> Decision {
        Decision::Abort
    }

    fn cancelled(&mut self) -> bool {
        self.left = self.left.saturating_sub(1);
        self.left == 0
    }
}

#[test]
fn can_be_cancelled_and_says_how_far_it_is() {
    let archive = Archive::new().file("a", "1").file("b/c", "2").finish();
    let mut times = 0;
    loop {
        times += 1;
        let mut observer = Cancel {
            left: times,
            last: None,
        };
        let result = unpack_tar_gz(&archive.path(), None, &archive.out(), &mut observer);
        fs::remove_dir_all(archive.out()).unwrap();
        match result {
            Err(Error::Cancelled) => continue,
            result => result.unwrap(),
        }
        let (done, total) = observer.last.unwrap();
        assert_eq!(done, total);
        break;
    }
    assert!(times > 4, "{times}");
}

#[test]
fn what_was_unpacked_can_be_installed() {
    let archive = Archive::new()
        .file("python/python.exe", "3.14.1")
        .file("python/lib/os.py", "import os")
        .finish();
    archive.unpack(Some("python")).unwrap();
    let id = "com.example.python_3.14".replace('_', "-");
    let version = semver::Version::new(3, 14, 1);
    let manifest = Manifest::scan(&archive.out(), &*id, version, &mut Silent).unwrap();
    let root = archive.dir.path().join("system");
    let setup = Setup::new(
        Definition::new(&*id, "Python 3.14").plain_directory(),
        Payload::new(manifest, DirSource(archive.out())),
        Locations::new(root.join("apps"), root.join("state")),
    )
    .unwrap();
    setup.install(&Options::default(), &mut Silent).unwrap();
    let installed = root.join("apps/Python 3.14");
    assert_eq!(contents(&installed), contents(&archive.out()));
}
