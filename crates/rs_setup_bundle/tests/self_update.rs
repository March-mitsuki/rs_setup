//! An app that updates itself, with real processes. This program is the test, the
//! app and its installer, depending on how it is started.

#[cfg(any(windows, target_os = "macos"))]
fn main() {
    test::main();
}

/// There is nothing to run on other systems yet.
#[cfg(not(any(windows, target_os = "macos")))]
fn main() {}

#[cfg(any(windows, target_os = "macos"))]
mod test {
    use std::fs::{self, File};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};
    use std::{env, io, thread};

    use minisign::{KeyAlgorithm, KeyPair};
    use rs_setup_bundle::{Artifact, Bundle, Online};
    use rs_setup_core::chunk::ChunkSize;
    use rs_setup_core::cli::Args;
    use rs_setup_core::{
        Action, ActionCx, ActionError, Definition, Detected, Error, Fetch, Fetcher, Locations,
        Observer, Options, PublicKey, Receipt, Setup, Silent,
    };
    use serde_json::Value;

    const ID: &str = "com.example.demo";
    /// The directory with everything in it.
    const ROOT: &str = "RS_SETUP_TEST_ROOT";
    /// What the app is going to do.
    const TASK: &str = "RS_SETUP_TEST_TASK";

    pub fn main() {
        let exe = env::current_exe().unwrap();
        if exe.file_stem().is_some_and(|name| name == "app") {
            app(&exe);
        } else if env::args().any(|arg| arg == "--silent") {
            installer();
        } else {
            tests();
        }
    }

    /// Where a macOS app keeps what it reads.
    fn resources(app: &Path) -> PathBuf {
        match cfg!(target_os = "macos") {
            true => app.join("Contents/Resources"),
            false => app.into(),
        }
    }

    /// The installed app. It writes down that it was started.
    // This ends long before the installer does.
    #[allow(clippy::zombie_processes)]
    fn app(exe: &Path) {
        // Not from the environment, which `open` does not pass on.
        let apps = exe.ancestors().find(|dir| dir.ends_with("apps")).unwrap();
        let root = apps.parent().unwrap();
        let installed = installed(root);
        let version = fs::read_to_string(resources(&installed).join("version")).unwrap();
        let task = env::var(TASK).unwrap_or_default();
        let Some(update) = task.strip_prefix("update to ") else {
            let mut started = fs::read_to_string(root.join("started")).unwrap_or_default();
            started.push_str(&version);
            fs::write(root.join("started.tmp"), started).unwrap();
            fs::rename(root.join("started.tmp"), root.join("started")).unwrap();
            return;
        };
        // As when it is started from a shortcut.
        env::set_current_dir(&installed).unwrap();
        let (update, damage) = match update.strip_suffix(" damaged") {
            Some(update) => (update, true),
            None => (update, false),
        };
        let release = fs::read(root.join(format!("server/{ID}_{update}.manifest"))).unwrap();
        let setup = Setup::from_release(definition(root), &release, locations(root)).unwrap();
        assert!(matches!(setup.detect().unwrap(), Detected::Older(_)));
        let update = setup.fetch_update(&mut Silent).unwrap();
        if damage {
            let release = root.join(format!("state/{ID}/cache/release.manifest"));
            let mut bytes = fs::read(&release).unwrap();
            *bytes.last_mut().unwrap() ^= 1;
            fs::write(release, bytes).unwrap();
        }
        let mut command = update.command();
        command.arg("--log").arg(root.join("log"));
        command.env(ROOT, root).env_remove(TASK).spawn().unwrap();
        // The installer has to wait for this.
        thread::sleep(Duration::from_millis(300));
    }

    fn installer() {
        use clap::Parser;
        let root = PathBuf::from(env::var_os(ROOT).unwrap());
        let args = Args::parse();
        let open = || {
            let setup = Setup::open_file(definition(&root), &own_pack(), locations(&root))?;
            setup.with_args(&args)?.run(&args, &mut Silent)
        };
        if let Err(error) = open() {
            fs::write(root.join("error"), error.to_string()).unwrap();
        }
    }

    fn own_pack() -> PathBuf {
        let exe = env::current_exe().unwrap();
        match cfg!(target_os = "macos") {
            true => exe.join("../../Resources/payload.pack"),
            false => exe,
        }
    }

    fn installed(root: &Path) -> PathBuf {
        let name = match cfg!(target_os = "macos") {
            true => "Demo.app",
            false => "Demo",
        };
        root.join("apps").join(name)
    }

    fn locations(root: &Path) -> Locations {
        Locations::new(root.join("apps"), root.join("state"))
    }

    fn definition(root: &Path) -> Definition {
        let definition = Definition::new(ID, "Demo")
            .public_key(PublicKey::new(&fs::read_to_string(root.join("key")).unwrap()).unwrap())
            .fetcher(Server(root.join("server")))
            .action(FailIfAsked(root.join("fail")));
        #[cfg(windows)]
        let definition = definition.executable(rs_setup_core::RelPath::new("app.exe").unwrap());
        definition
    }

    #[derive(Debug)]
    struct Server(PathBuf);

    impl Fetcher for Server {
        fn fetch(&self, fetch: Fetch, observer: &mut dyn Observer) -> Result<(), Error> {
            fetch.copy_from(&self.0, observer)
        }
    }

    /// Fails if there is such a file.
    #[derive(Debug)]
    struct FailIfAsked(PathBuf);

    impl Action for FailIfAsked {
        fn id(&self) -> &str {
            "fail_if_asked"
        }

        fn apply(&self, _: &ActionCx<'_>, _: Option<&Value>) -> Result<Value, ActionError> {
            match self.0.exists() {
                true => Err("asked to fail".into()),
                false => Ok(Value::Null),
            }
        }

        fn revert(
            &self,
            _: &ActionCx<'_>,
            _: &Value,
            _: Option<&Value>,
        ) -> Result<(), ActionError> {
            Ok(())
        }
    }

    /// A developer's server and a user's computer.
    struct World {
        dir: tempfile::TempDir,
    }

    impl World {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let world = Self { dir };
            let keys = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
            fs::write(world.path("key"), keys.pk.to_base64()).unwrap();
            world.release("1.0.0", None, &keys);
            world.release("2.0.0", Some("1.0.0"), &keys);
            world
        }

        /// Without the symlink that macOS has in it.
        fn path(&self, path: &str) -> PathBuf {
            self.dir.path().canonicalize().unwrap().join(path)
        }

        fn release(&self, version: &str, previous: Option<&str>, keys: &KeyPair) {
            let app = self.path(&format!("build/{version}/Demo.app"));
            let resources = resources(&app);
            fs::create_dir_all(&resources).unwrap();
            fs::write(resources.join("version"), format!("{version}\n")).unwrap();
            let program = match cfg!(target_os = "macos") {
                true => app.join("Contents/MacOS/app"),
                false => app.join("app.exe"),
            };
            fs::create_dir_all(program.parent().unwrap()).unwrap();
            fs::copy(env::current_exe().unwrap(), &program).unwrap();
            if cfg!(target_os = "macos") {
                let info = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
                    <key>CFBundleExecutable</key><string>app</string>
                    <key>CFBundlePackageType</key><string>APPL</string>
                    <key>CFBundleIdentifier</key><string>{ID}</string></dict></plist>"#
                );
                fs::write(app.join("Contents/Info.plist"), info).unwrap();
            }
            let server = self.path("server");
            let bundle = Bundle {
                app_id: ID.into(),
                version: version.parse().unwrap(),
                installer: env::current_exe().unwrap(),
                app,
                components: Vec::new(),
                level: 1,
                output: self.path(&format!("out/{version}")),
                online: Some(Online {
                    output: self.path(&format!("online/{version}")),
                    upload: server.clone(),
                    keys: vec![PublicKey::new(&keys.pk.to_base64()).unwrap()],
                    previous: previous.map(|v| server.join(format!("{ID}_{v}.manifest"))),
                    chunk_size: ChunkSize::default(),
                }),
            };
            pack(&bundle, &mut |artifact, path| {
                if artifact != Artifact::Manifest {
                    return sign(path);
                }
                let signature = minisign::sign(None, &keys.sk, File::open(path)?, None, None);
                let signature = signature.unwrap().into_string();
                fs::write(format!("{}.minisig2", path.display()), signature)
            });
        }

        fn install(&self, version: &str) {
            let root = self.path("");
            let release = self.path(&format!("server/{ID}_{version}.manifest"));
            let release = fs::read(release).unwrap();
            let setup = Setup::from_release(definition(&root), &release, locations(&root));
            let setup = setup.unwrap();
            setup.install(&Options::default(), &mut Silent).unwrap();
        }

        /// Starts the installed app, and waits until it was started again.
        fn run_app(&self, task: &str) -> String {
            let _ = fs::remove_file(self.path("started"));
            let program = match cfg!(target_os = "macos") {
                true => "Contents/MacOS/app",
                false => "app.exe",
            };
            let mut command = Command::new(installed(&self.path("")).join(program));
            assert!(command.env(TASK, task).status().unwrap().success());
            self.wait_for("started", |path| path.exists());
            // The installer cleans up before it starts the app, but ends after that.
            fs::read_to_string(self.path("started")).unwrap()
        }

        fn wait_for(&self, path: &str, done: impl Fn(&Path) -> bool) {
            let path = self.path(path);
            let start = Instant::now();
            while !done(&path) {
                let log = fs::read_to_string(self.path("log"));
                let error = fs::read_to_string(self.path("error"));
                assert!(start.elapsed().as_secs() < 30, "{log:?} {error:?}");
                thread::sleep(Duration::from_millis(50));
            }
        }

        fn receipt(&self) -> Receipt {
            let root = self.path("");
            let setup = Setup::for_installed(definition(&root), locations(&root)).unwrap();
            setup.detect().unwrap().receipt().unwrap().clone()
        }

        fn kept_installer(&self) -> Option<PathBuf> {
            let root = self.path("");
            let setup = Setup::for_installed(definition(&root), locations(&root)).unwrap();
            setup.kept_installer().unwrap()
        }

        /// Checks that exactly this version is there.
        fn assert_installed(&self, version: &str) {
            assert_eq!(self.receipt().version.to_string(), version);
            let installed = resources(&installed(&self.path("")));
            let found = fs::read_to_string(installed.join("version")).unwrap();
            assert_eq!(found, format!("{version}\n"));
            let apps = fs::read_dir(self.path("apps")).unwrap();
            assert_eq!(apps.count(), 1, "something was left behind");
            assert!(self.kept_installer().unwrap().exists());
        }

        fn error(&self) -> Option<String> {
            let error = fs::read_to_string(self.path("error")).ok();
            let _ = fs::remove_file(self.path("error"));
            error
        }
    }

    #[cfg(windows)]
    fn pack(bundle: &Bundle, sign: rs_setup_bundle::Sign<'_>) {
        rs_setup_bundle::windows_setup(bundle, sign).unwrap();
    }

    #[cfg(target_os = "macos")]
    fn pack(bundle: &Bundle, sign: rs_setup_bundle::Sign<'_>) {
        let installer = rs_setup_bundle::MacosInstaller {
            name: "Install Demo".into(),
            icon: None,
            minimum_system_version: "11.0".into(),
            keep: true,
        };
        rs_setup_bundle::macos_dmg(bundle, &installer, sign).unwrap();
    }

    fn sign(path: &Path) -> io::Result<()> {
        if cfg!(windows) {
            return Ok(());
        }
        // Not `--deep`: what is inside was signed before.
        codesign(&["--force", "--sign", "-"], path)
    }

    fn codesign(args: &[&str], path: &Path) -> io::Result<()> {
        let output = Command::new("codesign").args(args).arg(path).output()?;
        match output.status.success() {
            true => Ok(()),
            false => Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            )),
        }
    }

    fn tests() {
        let world = World::new();
        world.install("1.0.0");
        world.assert_installed("1.0.0");

        println!("the old version is started again if it cannot be updated");
        assert_eq!(world.run_app("update to 2.0.0 damaged"), "1.0.0\n");
        let error = world.error().unwrap();
        assert!(error.contains("signature"), "{error}");
        world.assert_installed("1.0.0");

        println!("or if updating fails halfway");
        fs::write(world.path("fail"), "").unwrap();
        assert_eq!(world.run_app("update to 2.0.0"), "1.0.0\n");
        world.wait_for("error", |path| path.exists());
        let error = world.error().unwrap();
        assert!(error.contains("asked to fail"), "{error}");
        world.assert_installed("1.0.0");
        fs::remove_file(world.path("fail")).unwrap();

        println!("an app can update itself");
        fs::remove_file(world.path("log")).unwrap();
        assert_eq!(world.run_app("update to 2.0.0"), "2.0.0\n");
        assert_eq!(world.error(), None);
        world.assert_installed("2.0.0");
        let log = fs::read_to_string(world.path("log")).unwrap();
        assert!(!log.contains("warning"), "{log}");
        if cfg!(target_os = "macos") {
            let installed = installed(&world.path(""));
            codesign(&["--verify", "--deep", "--strict"], &installed).unwrap();
        }

        println!("what was left behind can uninstall it");
        let mut command = Command::new(world.kept_installer().unwrap());
        command.args(["--silent", "--uninstall"]);
        command.env(ROOT, world.path("")).status().unwrap();
        assert_eq!(world.error(), None);
        for path in ["apps", "state"] {
            assert!(!world.path(path).join(ID).exists(), "{path}");
        }
        assert!(!installed(&world.path("")).exists());
        assert_eq!(locations(&world.path("")).app_ids().unwrap(), [""; 0]);
        println!("ok");
    }
}
