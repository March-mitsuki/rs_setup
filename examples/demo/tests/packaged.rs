//! Packs the demo twice and takes it through installing, upgrading and
//! uninstalling, the way a user or an updater would.
//!
//! On Windows this uses the real registry and directories, so it only runs when
//! asked to:
//!
//! ```sh
//! cargo test -p demo --test packaged -- --ignored
//! ```
#![cfg(any(windows, target_os = "macos"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

#[test]
#[ignore]
fn the_packaged_demo_installs_upgrades_and_uninstalls() {
    let work = tempfile::tempdir().unwrap();
    let system = platform::System::new(work.path());
    let [old, new] = ["1.0.0", "2.0.0"].map(|version| system.package(version));
    let log = work.path().join("log");
    let logged = ["--silent", "--log", log.to_str().unwrap()];
    let run = |setup: &Path, args: &[&str]| {
        let status = system.command(setup).args(logged).args(args).status();
        status.unwrap().success()
    };

    // An app from somewhere else is in the way.
    let app = system.app();
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("precious"), "").unwrap();
    assert!(!run(&old, &[]));
    assert!(app.join("precious").exists());

    assert!(run(&old, &["--replace-unknown"]), "{}", read(&log));
    assert!(!app.join("precious").exists());
    system.check_installed("1.0.0");

    // The app downloads an update, starts it and exits.
    let mut running = system.start_app();
    system.wait_for_start("");
    let pid = running.id().to_string();
    let mut upgrade = system.command(&new);
    upgrade
        .args(logged)
        .args(["--relaunch", "--wait-pid", &pid]);
    let mut upgrade = upgrade.spawn().unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(upgrade.try_wait().unwrap().is_none(), "it has to wait");
    fs::remove_file(system.started()).unwrap();
    running.kill().unwrap();
    running.wait().unwrap();
    assert!(upgrade.wait().unwrap().success(), "{}", read(&log));
    system.check_installed("2.0.0");
    system.wait_for_start("");
    system.close_app();
    system.check_links();

    assert!(!run(&old, &[]), "a downgrade needs permission");
    system.check_installed("2.0.0");

    system.uninstall(&new);
    assert!(!app.exists());
    system.check_clean();
    // The app's data is not the installer's to delete.
    assert!(system.started().exists());
    fs::remove_dir_all(system.started().parent().unwrap()).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn wait_for(started: &Path, args: &str) {
    let start = Instant::now();
    while !started.exists() || read(started) != args {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the app was not started with {args:?} but with {:?}",
            fs::read_to_string(started)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The test created it, so the installer has to leave it there.
fn assert_empty(dir: &Path) {
    let left: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
    assert!(left.is_empty(), "{left:?}");
}

fn package(version: &str, output: &Path) {
    let status = Command::new(env!("CARGO_BIN_EXE_package"))
        .args(["--version", version, "--output"])
        .arg(output)
        .status();
    assert!(status.unwrap().success());
}

/// Everything goes into a temporary directory. `open` passes `HOME` on, so this
/// includes what the app writes.
#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    pub struct System {
        work: PathBuf,
        volumes: std::cell::RefCell<Vec<PathBuf>>,
    }

    impl System {
        pub fn new(work: &Path) -> Self {
            fs::create_dir(work.join("home")).unwrap();
            Self {
                work: work.canonicalize().unwrap(),
                volumes: Default::default(),
            }
        }

        pub fn package(&self, version: &str) -> PathBuf {
            let dmg = self.work.join(format!("{version}.dmg"));
            super::package(version, &dmg);
            let volume = self.work.join(format!("volume_{version}"));
            let mut attach = Command::new("hdiutil");
            attach.args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"]);
            assert!(attach.arg(&volume).arg(dmg).status().unwrap().success());
            self.volumes.borrow_mut().push(volume.clone());
            let app = volume.join("Install rs_setup Demo.app");
            verify(&app);
            app.join("Contents/MacOS/Install rs_setup Demo")
        }

        pub fn command(&self, setup: &Path) -> Command {
            let mut command = Command::new(setup);
            command.env("HOME", self.work.join("home"));
            command.arg("--dir").arg(self.app());
            command
        }

        pub fn start_app(&self) -> Child {
            let mut command = Command::new(self.program());
            command.env("HOME", self.work.join("home")).spawn().unwrap()
        }

        pub fn app(&self) -> PathBuf {
            self.work.join("apps/rs_setup Demo.app")
        }

        fn program(&self) -> PathBuf {
            self.app().join("Contents/MacOS/demo_app")
        }

        fn data(&self) -> PathBuf {
            self.work.join("home/Library/Application Support")
        }

        fn state(&self) -> PathBuf {
            self.data().join("rs_setup")
        }

        /// Where the demo app writes down how it was started.
        pub fn started(&self) -> PathBuf {
            self.data().join("rs_setup_demo_data/started")
        }

        pub fn wait_for_start(&self, args: &str) {
            super::wait_for(&self.started(), args);
        }

        pub fn check_installed(&self, version: &str) {
            verify(&self.app());
            let receipt = read(&self.state().join("com.example.demo/receipt.json"));
            assert!(receipt.contains(&format!("\"version\": \"{version}\"")));
        }

        pub fn close_app(&self) {
            let program = self.program();
            let status = Command::new("pkill").arg("-f").arg(program).status();
            assert!(status.unwrap().success());
        }

        pub fn check_links(&self) {
            fs::remove_file(self.started()).unwrap();
            // Only this copy, not one the user may have installed.
            let mut open = Command::new("open");
            open.env("HOME", self.work.join("home"));
            open.arg("-a")
                .arg(self.app())
                .arg("rs-setup-demo://open/hello");
            assert!(open.status().unwrap().success());
            self.wait_for_start("");
            self.close_app();
        }

        pub fn uninstall(&self, setup: &Path) {
            let mut command = self.command(setup);
            let status = command.args(["--silent", "--uninstall"]).status();
            assert!(status.unwrap().success());
        }

        pub fn check_clean(&self) {
            assert!(!self.state().exists());
            assert_empty(&self.work.join("apps"));
        }
    }

    impl Drop for System {
        fn drop(&mut self) {
            for volume in self.volumes.take() {
                let mut detach = Command::new("hdiutil");
                detach.args(["detach", "-quiet", "-force"]).arg(volume);
                let _ = detach.status();
            }
        }
    }

    fn verify(app: &Path) {
        let mut codesign = Command::new("codesign");
        codesign.args(["--verify", "--deep", "--strict"]).arg(app);
        assert!(codesign.status().unwrap().success());
    }
}

#[cfg(windows)]
mod platform {
    use windows_registry::{CURRENT_USER, Key};

    use super::*;

    const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\com.example.demo";
    const SCHEME: &str = r"Software\Classes\rs-setup-demo";

    pub struct System {
        work: PathBuf,
    }

    impl System {
        pub fn new(work: &Path) -> Self {
            Self { work: work.into() }
        }

        pub fn package(&self, version: &str) -> PathBuf {
            let setup = self.work.join(format!("demo_{version}_setup.exe"));
            super::package(version, &setup);
            setup
        }

        pub fn command(&self, setup: &Path) -> Command {
            Command::new(setup)
        }

        pub fn start_app(&self) -> Child {
            Command::new(self.program()).spawn().unwrap()
        }

        fn local(&self) -> PathBuf {
            let dirs = directories::BaseDirs::new().unwrap();
            dirs.data_local_dir().into()
        }

        /// Where the demo app writes down how it was started.
        pub fn started(&self) -> PathBuf {
            self.local().join("rs_setup_demo_data/started")
        }

        pub fn wait_for_start(&self, args: &str) {
            super::wait_for(&self.started(), args);
        }

        pub fn app(&self) -> PathBuf {
            self.local().join(r"Example\rs_setup Demo")
        }

        fn program(&self) -> PathBuf {
            self.app().join("demo_app.exe")
        }

        fn shortcuts(&self) -> [PathBuf; 2] {
            let dirs = directories::UserDirs::new().unwrap();
            let roaming = directories::BaseDirs::new().unwrap();
            let programs = r"Microsoft\Windows\Start Menu\Programs\rs_setup Demo.lnk";
            [
                roaming.data_dir().join(programs),
                dirs.desktop_dir().unwrap().join("rs_setup Demo.lnk"),
            ]
        }

        fn entry(&self) -> Key {
            CURRENT_USER.open(ENTRY).unwrap()
        }

        pub fn check_installed(&self, version: &str) {
            assert!(self.program().exists());
            assert!(self.app().join(r"docs\readme.txt").exists());
            assert!(self.shortcuts().iter().all(|path| path.exists()));
            let entry = self.entry();
            let text = |name| entry.get_string(name).unwrap();
            assert_eq!(text("DisplayVersion"), version);
            assert_eq!(text("DisplayName"), "rs_setup Demo");
            assert_eq!(PathBuf::from(text("InstallLocation")), self.app());
        }

        pub fn close_app(&self) {
            let mut kill = Command::new("taskkill");
            kill.args(["/F", "/IM", "demo_app.exe"]);
            assert!(kill.status().unwrap().success());
            // The files stay in use for a moment longer.
            std::thread::sleep(Duration::from_secs(1));
        }

        pub fn check_links(&self) {
            fs::remove_file(self.started()).unwrap();
            let mut start = Command::new("cmd");
            start.args(["/c", "start", "rs-setup-demo://open/hello"]);
            assert!(start.status().unwrap().success());
            self.wait_for_start("rs-setup-demo://open/hello");
            self.close_app();
        }

        /// The way "Installed apps" does it.
        pub fn uninstall(&self, _: &Path) {
            let command = self.entry().get_string("QuietUninstallString").unwrap();
            let (program, args) = command[1..].split_once('"').unwrap();
            assert_eq!(args, " --silent");
            // Explorer starts programs in their own directory.
            let dir = Path::new(program).parent().unwrap();
            let status = Command::new(program)
                .arg("--silent")
                .current_dir(dir)
                .status();
            assert!(status.unwrap().success());
        }

        pub fn check_clean(&self) {
            assert!(!self.local().join("rs_setup").exists());
            assert_empty(&self.local().join("Example"));
            assert!(self.shortcuts().iter().all(|path| !path.exists()));
            assert!(CURRENT_USER.open(ENTRY).is_err());
            assert!(CURRENT_USER.open(SCHEME).is_err());
        }
    }
}
