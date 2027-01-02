//! Packs the manager twice and takes it through installing, updating itself, opening
//! a link and uninstalling, the way a user would.
//!
//! On Windows this uses the real registry and directories, so it only runs when asked
//! to. Uninstall the manager first if it is installed:
//!
//! ```sh
//! cargo test -p python_manager --test packaged -- --ignored
//! ```
#![cfg(any(windows, target_os = "macos"))]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::World;
use python_manager::{Home, Pythons};
use rs_setup::Silent;
use rs_setup::fetch::Downloader;

const LINK: &str = "rs-setup-python://version/3.14";

#[test]
#[ignore]
fn the_packaged_manager_installs_updates_itself_and_uninstalls() {
    let world = World::new();
    let system = platform::System::new(world.path(""));
    assert!(!system.app().exists(), "uninstall the manager first");
    assert!(!system.home().dir().exists(), "it has Pythons of its own");
    world.publish(&["3.14.1+1"]);
    package(&world, "1.0.0", None);
    package(&world, "2.0.0", Some("1.0.0"));

    let log = world.path("log");
    let install = |version: &str, kind: &str| {
        let setup = system.open(&format!("python_manager_{version}_{kind}"));
        let mut command = system.command(&setup);
        command.args(["--silent", "--log"]).arg(&log);
        assert!(command.status().unwrap().success(), "{}", read(&log));
        system.check_installed(version);
    };
    install("1.0.0", platform::ONLINE);

    // It has to be closed for the update, and is started again.
    let home = system.home();
    let mut update = system.command(&system.program());
    assert!(update.arg("--update").status().unwrap().success());
    wait_for(&home, |log| log.contains("started 2.0.0\n"));
    system.check_installed("2.0.0");

    // The window that is open gets the link.
    system.open_link(LINK);
    wait_for(&home, |log| log.contains(&format!("link {LINK:?}\n")));
    assert_eq!(read(&home.log()).matches("started").count(), 1);
    println!("{}", read(&home.log()));
    system.close_app();

    let list = world.list_url();
    let pythons = Pythons::new(home.clone(), Downloader::new(""), list);
    let offer = &pythons.offers(&mut Silent).unwrap()[0];
    pythons.install(offer, &mut Silent).unwrap();
    system.uninstall(&[]);
    assert!(!system.app().exists());
    system.check_clean();
    assert_eq!(pythons.installed().unwrap().len(), 1, "nobody asked");
    assert!(!home.log().exists());

    install("2.0.0", platform::OFFLINE);
    assert_eq!(pythons.installed().unwrap().len(), 1);
    system.uninstall(&["--delete-pythons"]);
    assert!(!system.app().exists());
    system.check_clean();
    assert!(!home.dir().exists());
}

fn package(world: &World, version: &str, previous: Option<&str>) {
    let mut package = Command::new(env!("CARGO_BIN_EXE_package_manager"));
    package.args(["--level", "3", "--version", version]);
    package.args(["--url", &world.url, "--list", &world.list_url()]);
    package.arg("--output").arg(world.path(""));
    if let Some(previous) = previous {
        package.args(["--previous", previous]);
    }
    assert!(package.status().unwrap().success());
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn wait_for(home: &Home, done: impl Fn(&str) -> bool) {
    let start = Instant::now();
    while !done(&read(&home.log())) {
        let (log, update) = (read(&home.log()), read(&home.update_log()));
        assert!(start.elapsed().as_secs() < 60, "{log}\n{update}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Everything goes into a temporary directory. `open` passes `HOME` on, so this
/// includes what the manager writes.
#[cfg(target_os = "macos")]
mod platform {
    use std::cell::RefCell;

    use super::*;

    pub const OFFLINE: &str = "setup.dmg";
    pub const ONLINE: &str = "online_setup.dmg";

    pub struct System {
        work: PathBuf,
        volumes: RefCell<Vec<PathBuf>>,
    }

    impl System {
        pub fn new(work: PathBuf) -> Self {
            let user = work.join("user");
            fs::create_dir(&user).unwrap();
            Self {
                work: work.canonicalize().unwrap(),
                volumes: RefCell::default(),
            }
        }

        fn user(&self) -> PathBuf {
            self.work.join("user")
        }

        pub fn home(&self) -> Home {
            Home::new(self.user().join(".local/share/rs_setup_python_manager"))
        }

        pub fn app(&self) -> PathBuf {
            self.work.join("apps/rs_setup Python Manager.app")
        }

        pub fn program(&self) -> PathBuf {
            self.app().join("Contents/MacOS/python_manager")
        }

        /// Returns the installer in this `.dmg`.
        pub fn open(&self, name: &str) -> PathBuf {
            let volume = self.work.join(format!("volume_{name}"));
            let mut attach = Command::new("hdiutil");
            attach.args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"]);
            let attach = attach.arg(&volume).arg(self.work.join(name));
            assert!(attach.status().unwrap().success());
            self.volumes.borrow_mut().push(volume.clone());
            let name = "Install rs_setup Python Manager";
            let app = volume.join(format!("{name}.app"));
            verify(&app);
            app.join("Contents/MacOS").join(name)
        }

        pub fn command(&self, program: &Path) -> Command {
            let mut command = Command::new(program);
            command.env("HOME", self.user());
            if !program.starts_with(self.app()) {
                command.arg("--dir").arg(self.app());
            }
            command
        }

        pub fn check_installed(&self, version: &str) {
            verify(&self.app());
            let receipt = self.state().join(python_manager::ID).join("receipt.json");
            let receipt = read(&receipt);
            assert!(receipt.contains(&format!("\"version\": \"{version}\"")));
        }

        fn state(&self) -> PathBuf {
            self.user().join("Library/Application Support/rs_setup")
        }

        pub fn open_link(&self, link: &str) {
            // Only this copy, not one the user may have installed.
            let mut open = Command::new("open");
            open.env("HOME", self.user()).arg("-a").arg(self.app());
            assert!(open.arg(link).status().unwrap().success());
        }

        pub fn close_app(&self) {
            let mut kill = Command::new("pkill");
            let killed = kill.arg("-f").arg(self.program()).status();
            assert!(killed.unwrap().success());
            std::thread::sleep(Duration::from_secs(1));
        }

        /// With the installer that is inside the app.
        pub fn uninstall(&self, args: &[&str]) {
            let installer = "Contents/Helpers/Installer.app/Contents/MacOS/Installer";
            let mut command = self.command(&self.app().join(installer));
            command.args(["--silent", "--uninstall"]).args(args);
            assert!(command.status().unwrap().success());
        }

        pub fn check_clean(&self) {
            assert!(!self.state().exists());
            let apps = self.work.join("apps");
            assert!(!apps.exists() || fs::read_dir(apps).unwrap().next().is_none());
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

    pub const OFFLINE: &str = "setup.exe";
    pub const ONLINE: &str = "online_setup.exe";
    const ENTRY: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\com.example.python-manager";
    const SCHEME: &str = r"Software\Classes\rs-setup-python";

    pub struct System {
        work: PathBuf,
    }

    impl System {
        pub fn new(work: PathBuf) -> Self {
            Self { work }
        }

        fn local(&self) -> PathBuf {
            let dirs = directories::BaseDirs::new().unwrap();
            dirs.data_local_dir().into()
        }

        pub fn home(&self) -> Home {
            Home::current_user().unwrap()
        }

        pub fn app(&self) -> PathBuf {
            self.local().join(r"Example\rs_setup Python Manager")
        }

        pub fn program(&self) -> PathBuf {
            self.app().join("python_manager.exe")
        }

        pub fn open(&self, name: &str) -> PathBuf {
            self.work.join(name)
        }

        pub fn command(&self, program: &Path) -> Command {
            Command::new(program)
        }

        fn shortcut(&self) -> PathBuf {
            let dirs = directories::BaseDirs::new().unwrap();
            let programs = r"Microsoft\Windows\Start Menu\Programs";
            let name = "rs_setup Python Manager.lnk";
            dirs.data_dir().join(programs).join(name)
        }

        fn entry(&self) -> Key {
            CURRENT_USER.open(ENTRY).unwrap()
        }

        pub fn check_installed(&self, version: &str) {
            assert!(self.program().exists());
            assert!(self.shortcut().exists());
            let entry = self.entry();
            assert_eq!(entry.get_string("DisplayVersion").unwrap(), version);
        }

        pub fn open_link(&self, link: &str) {
            let mut start = Command::new("cmd");
            assert!(
                start
                    .args(["/c", "start", link])
                    .status()
                    .unwrap()
                    .success()
            );
        }

        /// Only the installed one.
        pub fn close_app(&self) {
            let program = self.program();
            let stop = format!(
                "Get-Process python_manager | Where-Object Path -eq '{}' | Stop-Process -Force",
                program.display()
            );
            let mut shell = Command::new("powershell");
            let stopped = shell.args(["-NoProfile", "-Command", &stop]).status();
            assert!(stopped.unwrap().success());
            // The files stay in use for a moment longer.
            std::thread::sleep(Duration::from_secs(1));
        }

        /// The way "Installed apps" does it.
        pub fn uninstall(&self, args: &[&str]) {
            let command = self.entry().get_string("QuietUninstallString").unwrap();
            let (program, _) = command[1..].split_once('"').unwrap();
            // Explorer starts programs in their own directory.
            let dir = Path::new(program).parent().unwrap();
            let mut command = Command::new(program);
            command.current_dir(dir).arg("--silent").args(args);
            assert!(command.status().unwrap().success());
        }

        pub fn check_clean(&self) {
            let state = self.local().join("rs_setup").join(python_manager::ID);
            assert!(!state.exists());
            assert!(!self.shortcut().exists());
            assert!(CURRENT_USER.open(ENTRY).is_err());
            assert!(CURRENT_USER.open(SCHEME).is_err());
        }
    }
}
