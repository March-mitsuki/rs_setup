//! Clicks through both windows, without opening them.

mod common;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use common::World;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use python_manager::instance::{Request, Requests};
use python_manager::manager::definition;
use python_manager::manager_window::ManagerWindow;
use python_manager::setup_window::SetupWindow;
use python_manager::text::Text;
use python_manager::{ID, Manager};
use rs_setup::cli::Args;
use rs_setup::{DirSource, Locations, Manifest, Payload, Setup, Silent};

const TEXT: &Text = &Text::EN;

type Window = Harness<'static>;

/// Where the manager itself is installed.
fn locations(world: &World) -> Locations {
    Locations::new(world.path("apps"), world.path("state"))
}

fn open_manager(world: &World) -> (Window, Requests) {
    let (requests, receiver) = Requests::new();
    let manager = Manager::new(None, locations(world), world.home());
    let parts = (Arc::new(world.pythons()), Arc::new(manager));
    let mut start = Some((parts, receiver));
    let mut window = None;
    let harness = Harness::builder()
        .with_size([760.0, 900.0])
        .build_ui(move |ui| {
            let window = window.get_or_insert_with(|| {
                let ((pythons, manager), receiver) = start.take().unwrap();
                ManagerWindow::new(ui.ctx().clone(), pythons, manager, receiver, TEXT)
            });
            window.show(ui);
        });
    (harness, requests)
}

fn setup(world: &World, version: &str) -> Setup {
    let files = world.path("manager");
    fs::create_dir_all(&files).unwrap();
    let program = match cfg!(target_os = "macos") {
        true => "Contents/Info.plist",
        false => "python_manager.exe",
    };
    let program = files.join(program);
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    let info = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
        <key>CFBundleIdentifier</key><string>{ID}</string>
        <key>CFBundleURLTypes</key><array><dict><key>CFBundleURLSchemes</key>
        <array><string>{}</string></array></dict></array></dict></plist>"#,
        python_manager::SCHEME
    );
    fs::write(program, info).unwrap();
    let version = version.parse().unwrap();
    let manifest = Manifest::scan(&files, ID, version, &mut Silent).unwrap();
    let payload = Payload::new(manifest, DirSource(files));
    Setup::new(definition(None).unwrap(), payload, locations(world)).unwrap()
}

fn open_setup(world: &World, version: &str, args: &[&str]) -> Window {
    let args = Args::try_parse_from(["setup"].iter().chain(args)).unwrap();
    let setup = setup(world, version);
    let mut window = SetupWindow::new(setup, world.pythons(), args, false, TEXT);
    Harness::builder()
        .with_size([480.0, 380.0])
        .build_ui(move |ui| window.show(ui))
}

/// The engine runs on another thread.
fn wait_for(window: &mut Window, text: &str) {
    for _ in 0..1000 {
        window.run_steps(1);
        if window.query_all_by_label(text).next().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{text:?} did not appear in {:#?}", window.root());
}

fn click(window: &mut Window, button: &str) {
    wait_for(window, button);
    // The first one belongs to the newest version.
    let button = window.query_all_by_label(button).next().unwrap();
    assert!(!button.accesskit_node().is_disabled());
    button.click();
    window.run_steps(3);
}

fn shows(window: &Window, text: &str) -> bool {
    window.query_all_by_label(text).next().is_some()
}

/// The list is reloaded after every change, and buttons wait for that.
fn settle(window: &mut Window) {
    for _ in 0..20 {
        window.run_steps(1);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn pythons_are_installed_upgraded_and_uninstalled() {
    let world = World::new();
    world.publish(&["3.14.1+1", "3.13.9+1"]);
    let (mut window, _) = open_manager(&world);
    click(&mut window, TEXT.install);
    wait_for(&mut window, "Python 3.14.1 is installed.");
    settle(&mut window);
    assert!(shows(&window, TEXT.installed));
    click(&mut window, TEXT.install);
    wait_for(&mut window, "Python 3.13.9 is installed.");
    settle(&mut window);
    assert!(!shows(&window, TEXT.install));
    assert!(
        !shows(&window, TEXT.uninstall_manager),
        "it is not installed"
    );

    // With packages in it, upgrading needs permission.
    world.add_package("3.14", "six-1.17.0");
    world.publish(&["3.14.2+2", "3.13.9+2"]);
    click(&mut window, TEXT.refresh);
    wait_for(&mut window, "Upgrade to 3.13.9 (built on 2)");
    settle(&mut window);
    click(&mut window, "Upgrade to 3.14.2");
    wait_for(&mut window, "six 1.17.0");
    click(&mut window, TEXT.cancel);
    assert!(!shows(&window, "six 1.17.0"));
    assert!(world.files("3.14")[0].0.contains("EXTERNALLY"), "changed");
    click(&mut window, "Upgrade to 3.14.2");
    click(&mut window, TEXT.upgrade_anyway);
    wait_for(&mut window, "Python 3.14.2 is installed.");
    settle(&mut window);
    click(&mut window, "Upgrade to 3.13.9 (built on 2)");
    wait_for(&mut window, "Python 3.13.9 is installed.");
    settle(&mut window);

    click(&mut window, TEXT.uninstall);
    wait_for(&mut window, TEXT.uninstall_hint);
    let all = window.query_all_by_label(TEXT.uninstall);
    // The one in the question, which is drawn last.
    all.last().unwrap().click();
    wait_for(&mut window, "Python 3.14.2 was uninstalled.");
    assert!(!world.home().pythons().join("3.14").exists());
    assert!(world.home().pythons().join("3.13").exists());
}

#[test]
fn errors_are_shown_and_can_be_tried_again() {
    let world = World::new();
    let (mut window, _) = open_manager(&world);
    wait_for(&mut window, TEXT.no_list);
    wait_for(&mut window, TEXT.nothing_here);
    world.publish(&["3.14.1+1"]);
    let archive = world.path("server/python_3.14.1_1.tar.gz");
    let good = fs::read(&archive).unwrap();
    fs::write(&archive, vec![0; good.len()]).unwrap();
    click(&mut window, TEXT.retry);
    click(&mut window, TEXT.install);
    wait_for(&mut window, TEXT.failed);
    assert!(!world.home().pythons().join("3.14").exists());
    fs::write(&archive, good).unwrap();
    settle(&mut window);
    click(&mut window, TEXT.install);
    wait_for(&mut window, "Python 3.14.1 is installed.");

    // What is no longer in the list stays.
    world.publish(&["3.15.0+2"]);
    settle(&mut window);
    click(&mut window, TEXT.refresh);
    wait_for(&mut window, TEXT.retired);
}

#[test]
fn links_only_show_something() {
    let world = World::new();
    world.publish(&["3.14.1+1", "3.13.9+1"]);
    let (mut window, requests) = open_manager(&world);
    // Before anything was loaded.
    requests.send(Request::of("rs-setup-python://version/3.13"));
    wait_for(&mut window, "Python 3.13");
    settle(&mut window);
    requests.send(Request::of("rs-setup-python://version/3.7"));
    wait_for(&mut window, "Python 3.7 is not available here.");
    requests.send(Request::of("rs-setup-python://install/3.14"));
    wait_for(&mut window, TEXT.unknown_link);
    requests.send(Request::of("rs-setup-python://version/3.14"));
    settle(&mut window);
    assert!(!world.home().pythons().exists());
}

#[test]
fn the_installer_asks_about_the_pythons() {
    let world = World::new();
    world.publish(&["3.14.1+1"]);
    let offer = &world.pythons().offers(&mut Silent).unwrap()[0];
    world.pythons().install(offer, &mut Silent).unwrap();
    let installed = || setup(&world, "1.0.0").detect().unwrap().receipt().is_some();
    let python = world.home().pythons().join("3.14");

    let mut window = open_setup(&world, "1.0.0", &[]);
    click(&mut window, TEXT.install);
    wait_for(&mut window, TEXT.setup_done);
    assert!(installed());
    let mut window = open_setup(&world, "2.0.0", &[]);
    click(&mut window, "Upgrade from 1.0.0");
    wait_for(&mut window, TEXT.setup_done);
    let mut window = open_setup(&world, "1.0.0", &[]);
    wait_for(&mut window, TEXT.install);
    let button = window.get_by_label(TEXT.install);
    assert!(button.accesskit_node().is_disabled(), "a downgrade");

    let mut window = open_setup(&world, "2.0.0", &["--uninstall"]);
    wait_for(&mut window, "3.14.1");
    click(&mut window, TEXT.uninstall);
    wait_for(&mut window, TEXT.setup_removed);
    assert!(!installed());
    assert!(python.exists(), "nobody agreed to this");

    let mut window = open_setup(&world, "1.0.0", &[]);
    click(&mut window, TEXT.install);
    wait_for(&mut window, TEXT.setup_done);
    let mut window = open_setup(&world, "1.0.0", &["--uninstall"]);
    click(&mut window, TEXT.setup_remove_pythons);
    click(&mut window, TEXT.uninstall);
    wait_for(&mut window, TEXT.setup_removed);
    assert!(!installed());
    assert!(!python.exists());
    assert!(!world.home().dir().exists());
}
