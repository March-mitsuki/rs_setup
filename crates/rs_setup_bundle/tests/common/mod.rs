#![allow(dead_code)] // Not every test binary uses everything.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use rs_setup_bundle::Bundle;
use rs_setup_core::{Definition, Error, Locations, Options, Payload, Setup, Silent};

pub const ID: &str = "com.example.demo";

pub struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    pub fn new() -> Self {
        let machine = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        let app = machine.path("app");
        fs::create_dir_all(app.join("lib/empty")).unwrap();
        fs::write(app.join("app.exe"), "the app").unwrap();
        fs::write(app.join("lib/numbers"), numbers()).unwrap();
        fs::write(app.join("nothing"), "").unwrap();
        fs::write(machine.path("installer"), fake_program()).unwrap();
        machine
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    pub fn bundle(&self) -> Bundle {
        Bundle {
            app_id: ID.into(),
            version: "1.0.0".parse().unwrap(),
            installer: self.path("installer"),
            app: self.path("app"),
            components: Vec::new(),
            level: 3,
            output: self.path("out/setup.exe"),
            online: None,
        }
    }

    /// Opens the payload in `file` and installs it.
    pub fn install(&self, file: &Path) -> Result<(), Error> {
        let payload = Payload::open(file)?;
        let locations = Locations::new(self.path("system/apps"), self.path("system/state"));
        let setup = Setup::new(Definition::new(ID, "Demo"), payload, locations)?;
        let mut options = Options::default();
        options.install_dir = Some(self.path("system/apps/Demo"));
        setup.plan(&options)?.execute(&mut Silent).map(drop)
    }

    pub fn assert_installed(&self) {
        let dir = self.path("system/apps/Demo");
        assert_eq!(fs::read_to_string(dir.join("app.exe")).unwrap(), "the app");
        assert_eq!(
            fs::read_to_string(dir.join("lib/numbers")).unwrap(),
            numbers()
        );
        assert_eq!(fs::read(dir.join("nothing")).unwrap(), b"");
        assert!(dir.join("lib/empty").is_dir());
    }

    pub fn write_pack(&self, file: &Path) {
        let app = self.path("app");
        let manifest = rs_setup_bundle::scan(&app, ID, "1.0.0".parse().unwrap()).unwrap();
        let open = |entry: &rs_setup_core::Entry| File::open(entry.path.under(&app));
        let mut file = File::create(file).unwrap();
        rs_setup_bundle::write_pack(&manifest, open, 3, &mut file).unwrap();
    }
}

/// Long enough for more than one block.
pub fn numbers() -> String {
    (0..40_000).map(|n| format!("{n} ")).collect()
}

/// Just enough of a 64-bit Windows program to have a place for a signature.
pub fn fake_program() -> Vec<u8> {
    let mut program = vec![0; 0x400];
    program[..2].copy_from_slice(b"MZ");
    program[60] = 0x80;
    program[0x80..0x84].copy_from_slice(b"PE\0\0");
    program[0x86] = 1; // sections
    program[0x94] = 240; // size of the optional header
    program[0x98..0x9a].copy_from_slice(&[0x0b, 0x02]);
    let section = 0x98 + 240;
    program[section + 16..section + 20].copy_from_slice(&0x201_u32.to_le_bytes());
    program[section + 20..section + 24].copy_from_slice(&0x200_u32.to_le_bytes());
    // The program does not end at a multiple of 8.
    program.push(1);
    program
}

/// Does to the file what signing does, without the cryptography.
pub fn fake_sign(path: &Path) -> io::Result<()> {
    let mut program = fs::read(path)?;
    program.resize(program.len().next_multiple_of(8), 0);
    let start = program.len() as u32;
    let entry = 0x98 + 112 + 4 * 8;
    program[entry..entry + 4].copy_from_slice(&start.to_le_bytes());
    program[entry + 4..entry + 8].copy_from_slice(&1000_u32.to_le_bytes());
    program.extend([7; 1000]);
    fs::write(path, program)
}
