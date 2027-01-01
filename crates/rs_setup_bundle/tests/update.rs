//! Writing releases and putting the files together again.

mod common;

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use common::*;
use minisign::{KeyAlgorithm, KeyPair};
use rs_setup_bundle::{Artifact, Error, Update, scan, write_update};
use rs_setup_core::chunk::ChunkSize;
use rs_setup_core::{Entry, EntryKind, PublicKey, Release};
use sha2::{Digest, Sha256};

/// A developer with an app and a directory to upload.
struct Project {
    machine: Machine,
    key: KeyPair,
}

impl Project {
    fn new() -> Self {
        let project = Self {
            machine: Machine::new(),
            key: new_key(KeyAlgorithm::SlhDsa),
        };
        project.write("big", &noise(20 * 1024 * 1024));
        project
    }

    fn write(&self, path: &str, contents: &[u8]) {
        fs::write(self.machine.path("app").join(path), contents).unwrap();
    }

    fn update(&self, version: &str, previous: Option<&str>) -> Update {
        let app = self.machine.path("app");
        Update {
            manifest: scan(&app, ID, version.parse().unwrap()).unwrap(),
            keys: vec![public(&self.key)],
            previous: previous.map(|version| self.manifest(version)),
            chunk_size: ChunkSize::default(),
            level: 1,
            output: self.machine.path("server"),
        }
    }

    fn manifest(&self, version: &str) -> PathBuf {
        let name = format!("server/{ID}_{version}.manifest");
        self.machine.path(&name)
    }

    fn release_with(&self, update: &Update) -> Result<Release, Error> {
        let app = self.machine.path("app");
        let open = |entry: &Entry| File::open(entry.path.under(&app));
        write_update(update, open, &mut |artifact, path| {
            assert_eq!(artifact, Artifact::Manifest);
            sign(&self.key, path)
        })
    }

    fn release(&self, version: &str, previous: Option<&str>) -> Release {
        self.release_with(&self.update(version, previous)).unwrap()
    }

    /// Puts every file together from what was uploaded.
    fn check(&self, release: &Release) {
        let packs = release.packs.iter();
        let packs: Vec<_> = packs
            .map(|pack| fs::read(pack.under(&self.machine.path("server"))).unwrap())
            .collect();
        for (entry, chunks) in release.manifest.files().zip(&release.files) {
            let mut contents = Vec::new();
            for chunk in chunks {
                let chunk = &release.chunks[*chunk as usize];
                let pack = &packs[chunk.pack as usize][chunk.offset as usize..];
                let packed = &pack[..chunk.packed_size as usize];
                let data = zstd::bulk::decompress(packed, chunk.size as usize).unwrap();
                assert_eq!(hash(&data), chunk.sha256);
                contents.extend(data);
            }
            let app = entry.path.under(&self.machine.path("app"));
            assert!(contents == fs::read(app).unwrap(), "{}", entry.path);
        }
    }

    fn uploaded(&self) -> Vec<String> {
        let files = fs::read_dir(self.machine.path("server")).unwrap();
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    }
}

fn new_key(algorithm: KeyAlgorithm) -> KeyPair {
    KeyPair::generate_unencrypted_keypair(algorithm).unwrap()
}

fn public(key: &KeyPair) -> PublicKey {
    PublicKey::new(&key.pk.to_base64()).unwrap()
}

/// Like `minisign -S -m path`.
fn sign(key: &KeyPair, path: &Path) -> io::Result<()> {
    let signature = minisign::sign(None, &key.sk, File::open(path)?, None, None);
    let mut output = OsString::from(path);
    output.push(".minisig2");
    fs::write(output, signature.unwrap().into_string())
}

fn hash(data: &[u8]) -> String {
    let hash = Sha256::digest(data);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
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

fn packed_in(release: &Release, version: &str) -> u64 {
    let name = format!("{ID}_{version}.pack");
    let pack = release.packs.iter().position(|p| p.as_str() == name);
    let chunks = release.chunks.iter();
    let chunks = chunks.filter(|chunk| Some(chunk.pack as usize) == pack);
    chunks.map(|chunk| u64::from(chunk.size)).sum()
}

#[test]
fn a_second_version_only_packs_new_chunks() {
    let project = Project::new();
    let first = project.release("1.0.0", None);
    project.check(&first);
    assert_eq!(first.packs.len(), 1);
    let pack = project.machine.path(&format!("server/{ID}_1.0.0.pack"));
    let first_pack = fs::read(&pack).unwrap();

    // One byte at the start moves everything else in the file.
    let mut big = noise(20 * 1024 * 1024);
    big.insert(0, 7);
    project.write("big", &big);
    project.write("new", b"only in the second version");
    fs::remove_file(project.machine.path("app/app.exe")).unwrap();
    let second = project.release("2.0.0", Some("1.0.0"));
    project.check(&second);
    assert_eq!(second.packs.len(), 2);
    let new = packed_in(&second, "2.0.0");
    assert!(new <= 2 * u64::from(ChunkSize::default().max()), "{new}");
    assert_eq!(fs::read(&pack).unwrap(), first_pack);

    // What the file was before is not in the second version, so it is packed again.
    project.write("big", &noise(20 * 1024 * 1024));
    let third = project.release("3.0.0", Some("2.0.0"));
    project.check(&third);
    assert!(packed_in(&third, "3.0.0") > 0);
    let names: HashSet<_> = third.chunks.iter().map(|chunk| &chunk.sha256).collect();
    assert_eq!(names.len(), third.chunks.len());
}

#[test]
fn a_version_without_new_chunks_has_no_pack() {
    let project = Project::new();
    project.release("1.0.0", None);
    let release = project.release("1.0.1+build.5", Some("1.0.0"));
    project.check(&release);
    let manifests = ["1.0.0.manifest", "1.0.0.pack", "1.0.1_build.5.manifest"];
    let expected = manifests.map(|name| format!("{ID}_{name}"));
    assert_eq!(project.uploaded(), expected);
}

#[test]
fn the_chunk_size_can_change() {
    let project = Project::new();
    let first = project.release("1.0.0", None);
    let mut update = project.update("2.0.0", Some("1.0.0"));
    update.chunk_size = ChunkSize::new(64 * 1024).unwrap();
    let second = project.release_with(&update).unwrap();
    project.check(&second);
    assert!(second.chunks.len() > 2 * first.chunks.len());
    let opened = Release::open(&project.manifest("2.0.0"), ID, &update.keys).unwrap();
    assert_eq!(opened, second);
}

#[test]
fn only_what_the_developer_signed_is_read() {
    let project = Project::new();
    project.release("1.0.0", None);
    let good = fs::read(project.manifest("1.0.0")).unwrap();
    let keys = [public(&project.key)];
    Release::parse(&good, ID, &keys).unwrap();

    // Any of the keys will do, so that they can be replaced.
    let other = public(&new_key(KeyAlgorithm::SlhDsa));
    Release::parse(&good, ID, &[other.clone(), keys[0].clone()]).unwrap();
    for keys in [&[other][..], &[]] {
        let result = Release::parse(&good, ID, keys);
        assert!(matches!(result, Err(rs_setup_core::Error::BadSignature)));
    }
    let result = Release::parse(&good, "com.example.other", &keys);
    assert!(matches!(result, Err(rs_setup_core::Error::WrongApp { .. })));

    // The comment in the first line of the signature means nothing.
    let comment = 12..12 + good[12..].iter().position(|byte| *byte == b'\n').unwrap();
    for at in (0..good.len()).step_by(good.len() / 200) {
        let mut bad = good.clone();
        bad[at] ^= 1;
        let accepted = Release::parse(&bad, ID, &keys).is_ok();
        assert_eq!(accepted, comment.contains(&at), "changed at {at}");
        assert!(Release::parse(&good[..at], ID, &keys).is_err());
    }
}

/// Two implementations that agree are unlikely to have the same mistake.
#[test]
fn another_implementation_accepts_the_signature() {
    use slh_dsa::{Sha2_128s, Signature, VerifyingKey};

    let key = new_key(KeyAlgorithm::SlhDsa);
    let data = b"what is signed";
    let signature = minisign::sign(None, &key.sk, &data[..], Some("comment"), None).unwrap();
    let signature = signature.into_string();
    let line = signature.lines().nth(1).unwrap();
    // Both start with the algorithm and a key id.
    let signature = &base64(line)[10..];
    let public = &base64(&key.pk.to_base64())[10..];

    let public = VerifyingKey::<Sha2_128s>::try_from(public).unwrap();
    let signature = Signature::try_from(signature).unwrap();
    let message = |data: &[u8]| [&Sha256::digest(data)[..], b"comment"].concat();
    let verify =
        |data: &[u8]| public.try_verify_with_context(&message(data), b"minisign", &signature);
    verify(data).unwrap();
    verify(b"something else").unwrap_err();
}

fn base64(text: &str) -> Vec<u8> {
    let digits = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let value = |c| digits.iter().position(|digit| *digit == c).unwrap() as u32;
    let text = text.trim_end_matches('=').as_bytes();
    let groups = text.chunks(4).flat_map(|group| {
        let bits = group.iter().fold(0, |bits, c| bits << 6 | value(*c));
        let bits = bits << (6 * (4 - group.len()));
        bits.to_be_bytes()[1..group.len()].to_vec()
    });
    groups.collect()
}

#[test]
fn mistakes_when_packing_leave_nothing_behind() {
    let project = Project::new();
    let app = project.machine.path("app");
    let open = |entry: &Entry| File::open(entry.path.under(&app));
    let update = project.update("1.0.0", None);

    let result = write_update(&update, open, &mut |_, _| Ok(()));
    assert!(matches!(result, Err(Error::Sign { .. })), "not signed");
    for algorithm in [KeyAlgorithm::SlhDsa, KeyAlgorithm::Ed25519] {
        let other = new_key(algorithm);
        let result = write_update(&update, open, &mut |_, path| sign(&other, path));
        let error = result.unwrap_err();
        let expected = matches!(error, Error::Core(rs_setup_core::Error::BadSignature));
        assert!(expected, "signed with another key: {error}");
    }
    project.write("nothing", b"not any more");
    let error = project.release_with(&update).unwrap_err();
    assert!(error.to_string().contains("changed while it was packed"));
    assert!(project.uploaded().is_empty());
}

#[test]
fn a_released_pack_is_never_replaced() {
    let project = Project::new();
    project.release("1.0.0", None);
    let before = project.uploaded();
    project.write("nothing", b"not any more");
    let result = project.release_with(&project.update("1.0.0", Some("1.0.0")));
    assert!(matches!(result, Err(Error::AlreadyReleased(_))));
    assert_eq!(project.uploaded(), before);
}

#[test]
fn an_uninstaller_is_included() {
    let project = Project::new();
    let uninstaller = project.machine.path("installer");
    let mut update = project.update("1.0.0", None);
    let contents = fs::read(&uninstaller).unwrap();
    let mut entry = update.manifest.entries[0].clone();
    entry.kind = EntryKind::File {
        size: contents.len() as u64,
        sha256: hash(&contents),
        executable: false,
    };
    update.manifest.uninstaller = Some(entry.clone());
    let app = project.machine.path("app");
    let open = |file: &Entry| match *file == entry {
        true => File::open(&uninstaller),
        false => File::open(file.path.under(&app)),
    };
    let release = write_update(&update, open, &mut |_, path| sign(&project.key, path)).unwrap();
    let chunk = &release.chunks[release.files.last().unwrap()[0] as usize];
    assert_eq!(chunk.sha256, hash(&contents));
}
