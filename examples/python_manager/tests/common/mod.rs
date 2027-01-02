//! A server with tiny stand-ins for Python, and a user's directory.
#![allow(dead_code)]

use std::fs::{self, File};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;

use flate2::{Compression, write::GzEncoder};
use python_manager::offers::PLATFORM;
use python_manager::{Home, Minor, Pythons, changes};
use rs_setup::fetch::Downloader;
use sha2::{Digest, Sha256};

pub struct World {
    dir: tempfile::TempDir,
    pub url: String,
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("server")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = dir.path().join("server");
        thread::spawn(move || example_tools::server::serve(listener, server));
        Self { dir, url }
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    pub fn home(&self) -> Home {
        Home::new(self.path("home"))
    }

    pub fn list_url(&self) -> String {
        format!("{}/list.ndjson", self.url)
    }

    pub fn pythons(&self) -> Pythons {
        // Nothing here gets better by waiting.
        let downloader = Downloader::new("").retries(0);
        Pythons::new(self.home(), downloader, self.list_url())
    }

    /// Makes this the newest release.
    pub fn publish(&self, versions: &[&str]) {
        let rows = versions.iter().map(|version| {
            let minor = minor(version);
            self.publish_archive(version, &python(minor, version))
        });
        let old = self.publish_row("3.8.1+20200101", "00");
        let list = rows.collect::<String>() + &old;
        fs::write(self.path("server/list.ndjson"), list).unwrap();
    }

    /// Returns its row in the list.
    pub fn publish_archive(&self, version: &str, files: &[(String, String)]) -> String {
        let path = self.path("server").join(archive_name(version));
        let mut tar = tar::Builder::new(GzEncoder::new(
            File::create(&path).unwrap(),
            Compression::fast(),
        ));
        for (name, contents) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o755);
            let name = format!("python/{name}");
            tar.append_data(&mut header, name, contents.as_bytes())
                .unwrap();
        }
        let mut file = tar.into_inner().unwrap().finish().unwrap();
        file.flush().unwrap();
        let hash = Sha256::digest(fs::read(path).unwrap());
        let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        self.publish_row(version, &hash)
    }

    pub fn publish_row(&self, version: &str, hash: &str) -> String {
        let url = format!("{}/{}", self.url, archive_name(version));
        let artifact = serde_json::json!({
            "platform": PLATFORM,
            "variant": "install_only_stripped",
            "archive_format": "tar.gz",
            "url": url,
            "sha256": hash,
        });
        let row = serde_json::json!({ "version": version, "artifacts": [artifact] });
        format!("{row}\n")
    }

    /// Pretends that the user ran pip with this Python itself.
    pub fn add_package(&self, minor: &str, name: &str) {
        let site = library(minor).join("site-packages");
        let site = self.home().pythons().join(minor).join(site);
        fs::create_dir_all(site.join(format!("{name}.dist-info"))).unwrap();
    }

    /// The files of an installed Python.
    pub fn files(&self, minor: &str) -> Vec<(String, String)> {
        let root = self.home().pythons().join(minor);
        let mut files = Vec::new();
        list(&root, &root, &mut files);
        files.sort();
        files
    }
}

fn archive_name(version: &str) -> String {
    format!("python_{}.tar.gz", version.replace('+', "_"))
}

pub fn minor(version: &str) -> Minor {
    Minor::of(&version.parse().unwrap()).unwrap()
}

pub fn library(minor: &str) -> PathBuf {
    match cfg!(windows) {
        true => "Lib".into(),
        false => format!("lib/python{minor}").into(),
    }
}

/// What is in the archive of this version.
pub fn python(minor: Minor, version: &str) -> Vec<(String, String)> {
    let library = library(&minor.to_string());
    let library = library.display();
    vec![
        (changes::program(minor), format!("Python {version}")),
        (format!("{library}/os.py"), "the same".repeat(1000)),
        (
            format!("{library}/_sysconfigdata__darwin_darwin.py"),
            "build_time_vars = {'prefix': '/install'}".into(),
        ),
        (format!("{library}/v{version}.py"), String::new()),
    ]
}

fn list(root: &Path, dir: &Path, files: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            list(root, &path, files);
        } else {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let contents = fs::read_to_string(&path).unwrap();
            files.push((name.replace('\\', "/"), contents));
        }
    }
}
