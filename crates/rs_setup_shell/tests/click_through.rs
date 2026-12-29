//! Clicks through the wizard without a window.

use std::fs;
use std::path::PathBuf;

use clap::Parser;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use rs_setup_core::cli::Args;
use rs_setup_core::{Definition, DirSource, Locations, Payload, Setup, Silent};
use rs_setup_shell::{Strings, Wizard, egui, pages};

const ID: &str = "com.example.demo";

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("payload")).unwrap();
        fs::write(dir.path().join("payload/file"), "contents").unwrap();
        Self { dir }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn setup(&self, version: &str) -> Setup {
        let files = self.path("payload");
        let manifest = rs_setup_bundle::scan(&files, ID, version.parse().unwrap()).unwrap();
        let payload = Payload::new(manifest, DirSource(files));
        let locations = Locations::new(self.path("apps"), self.path("state"));
        Setup::new(Definition::new(ID, "Demo"), payload, locations).unwrap()
    }

    fn installed_file(&self, parent: &str) -> PathBuf {
        let setup = self.setup("1.0.0");
        setup.install_dir_in(&self.path(parent)).join("file")
    }

    fn window(&self, version: &str, args: &[&str]) -> Harness<'static> {
        let mut wizard = Wizard::new(self.setup(version), ())
            .args(Args::try_parse_from(["setup"].iter().chain(args)).unwrap())
            .strings(Strings::EN)
            .page(pages::welcome)
            .page(pages::location)
            .page(pages::ready)
            .page(pages::progress)
            .page(
                |ui: &mut egui::Ui, cx: &mut rs_setup_shell::PageCx<'_, ()>| {
                    *cx.launch = false;
                    pages::finish(ui, cx);
                },
            );
        Harness::builder()
            .with_size([600.0, 420.0])
            .build_ui(move |ui| wizard.show(ui))
    }
}

fn click(window: &mut Harness<'_>, button: &str) {
    window.get_by_label(button).click();
    window.run_steps(3);
}

fn is_enabled(window: &Harness<'_>, button: &str) -> bool {
    !window.get_by_label(button).accesskit_node().is_disabled()
}

/// The engine runs on another thread.
fn wait_for(window: &mut Harness<'_>, text: &str) {
    for _ in 0..500 {
        window.run_steps(1);
        if window.query_by_label(text).is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{text:?} did not appear");
}

#[test]
fn installs_upgrades_and_uninstalls() {
    let machine = Machine::new();
    let mut window = machine.window("1.0.0", &[]);
    click(&mut window, "Next");
    click(&mut window, "Next");
    assert!(window.query_by_label("Ready to install into:").is_some());
    click(&mut window, "Install");
    wait_for(&mut window, "Installation complete.");
    assert!(machine.installed_file("apps").exists());

    let mut window = machine.window("2.0.0", &[]);
    click(&mut window, "Next");
    let fixed = Strings::EN.location_fixed;
    assert!(window.query_by_label(fixed).is_some());
    click(&mut window, "Next");
    click(&mut window, "Upgrade");
    wait_for(&mut window, "Installation complete.");
    let detected = machine.setup("2.0.0").detect().unwrap();
    assert_eq!(detected.receipt().unwrap().version.to_string(), "2.0.0");

    let mut window = machine.window("2.0.0", &["--uninstall"]);
    click(&mut window, "Uninstall");
    wait_for(&mut window, "The app was uninstalled.");
    assert!(!machine.path("apps").exists());
}

#[test]
fn a_location_can_be_typed() {
    let machine = Machine::new();
    let mut window = machine.window("1.0.0", &[]);
    click(&mut window, "Next");
    let mut type_location = |location: &str| {
        let edit = window.get_by_role(egui::accesskit::Role::TextInput);
        edit.focus();
        window.run_steps(2);
        window.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        window.run_steps(2);
        let edit = window.get_by_role(egui::accesskit::Role::TextInput);
        edit.type_text(location);
        window.run_steps(3);
        is_enabled(&window, "Next")
    };
    assert!(!type_location("relative"));
    assert!(type_location(machine.path("other").to_str().unwrap()));
    click(&mut window, "Next");
    click(&mut window, "Install");
    wait_for(&mut window, "Installation complete.");
    assert!(machine.installed_file("other").exists());
}

#[test]
fn conflicts_have_to_be_agreed_to() {
    let machine = Machine::new();
    let file = machine.installed_file("apps");
    let precious = file.with_file_name("precious");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&precious, "").unwrap();

    let mut window = machine.window("2.0.0", &[]);
    click(&mut window, "Next");
    click(&mut window, "Next");
    assert!(!is_enabled(&window, "Install"));
    click(&mut window, "Delete everything in it");
    assert!(precious.exists());
    click(&mut window, "Install");
    wait_for(&mut window, "Installation complete.");
    assert!(!precious.exists() && file.exists());

    let mut window = machine.window("1.0.0", &[]);
    click(&mut window, "Next");
    click(&mut window, "Next");
    assert!(!is_enabled(&window, "Install"));
    click(&mut window, "Install the older version anyway");
    click(&mut window, "Install");
    wait_for(&mut window, "Installation complete.");
}

#[test]
fn a_failure_is_shown_and_can_be_retried() {
    let machine = Machine::new();
    let setup = machine.setup("1.0.0");
    let mut window = machine.window("1.0.0", &[]);
    click(&mut window, "Next");
    click(&mut window, "Next");
    // The hashes do not match any more.
    fs::write(machine.path("payload/file"), "damaged!").unwrap();
    click(&mut window, "Install");
    wait_for(&mut window, Strings::EN.failed);
    assert!(!machine.path("apps").exists());

    fs::write(machine.path("payload/file"), "contents").unwrap();
    click(&mut window, "Back");
    click(&mut window, "Install");
    wait_for(&mut window, "Installation complete.");
    setup.uninstall(&mut Silent).unwrap();
}
