//! Shortcuts, registry entries and what else only Windows has.
#![cfg(windows)]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::*;
use rs_setup_core::os::windows::{Shortcut, run_elevated};
use rs_setup_core::*;
use windows_registry::{CURRENT_USER, Key};

fn install(setup: &Setup, options: &Options) -> Receipt {
    setup.plan(options).unwrap().execute(&mut Silent).unwrap()
}

fn key(machine: &Machine, path: &str) -> Key {
    let path = format!(r"{}\{path}", machine.registry());
    CURRENT_USER.open(path).unwrap()
}

/// Asks Windows itself where a shortcut leads.
fn target(shortcut: &Path) -> String {
    let script = format!(
        "(New-Object -ComObject WScript.Shell).CreateShortcut('{}').TargetPath",
        shortcut.display()
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().into()
}

#[test]
fn shortcuts_lead_to_the_app() {
    let machine = Machine::new();
    install(&machine.v1(), &Options::default());
    for shortcut in ["shortcuts/Demo.lnk", "Demo.lnk"] {
        let target = fs::canonicalize(target(&machine.root.join(shortcut))).unwrap();
        let app = machine.install_dir().join("app.txt").canonicalize();
        assert_eq!(target, app.unwrap());
    }
}

#[test]
fn a_declined_shortcut_stays_away() {
    let machine = Machine::new();
    let mut options = Options::default();
    options.shortcuts = Some(vec![Shortcut::StartMenu]);
    let receipt = install(&machine.v1(), &options);
    assert_eq!(receipt.declined_shortcuts, [Shortcut::Desktop]);
    let desktop = machine.root.join("Demo.lnk");
    assert!(!desktop.exists());

    install(&machine.v2(), &Options::default());
    assert!(!desktop.exists());
    assert!(machine.root.join("shortcuts/Demo.lnk").exists());

    options.shortcuts = Some(vec![Shortcut::Desktop]);
    install(&machine.v2(), &options);
    assert!(desktop.exists());
    assert!(!machine.root.join("shortcuts/Demo.lnk").exists());
}

#[test]
fn installed_apps_shows_the_app() {
    let machine = Machine::new();
    install(&machine.v1(), &Options::default());
    install(&machine.v2(), &Options::default());
    let entry = r"Microsoft\Windows\CurrentVersion\Uninstall\com.example.demo";
    let entry = key(&machine, entry);
    let text = |name| entry.get_string(name).unwrap();
    assert_eq!(text("DisplayName"), "Demo");
    assert_eq!(text("DisplayVersion"), "2.0.0");
    assert_eq!(text("Publisher"), "Example");
    assert_eq!(Path::new(&text("InstallLocation")), machine.install_dir());
    assert_eq!(entry.get_u32("EstimatedSize").unwrap(), 1);

    let uninstall = text("UninstallString");
    let program = uninstall.trim_matches('"');
    assert_eq!(fs::read_to_string(program).unwrap(), "uninstaller of two");
    assert_eq!(
        text("QuietUninstallString"),
        format!("{uninstall} --silent")
    );
}

#[test]
fn a_url_scheme_another_app_took_over_is_left_alone() {
    let machine = Machine::new();
    install(&machine.v1(), &Options::default());
    let command = r"Classes\rs-setup-demo\shell\open\command";
    let app = machine.install_dir().join("app.txt");
    let ours = format!("\"{}\" \"%1\"", app.display());
    assert_eq!(key(&machine, command).get_string("").unwrap(), ours);

    let path = format!(r"{}\{command}", machine.registry());
    CURRENT_USER
        .create(path)
        .unwrap()
        .set_string("", "other.exe")
        .unwrap();
    machine.v1().uninstall(&mut Silent).unwrap();
    assert_eq!(key(&machine, command).get_string("").unwrap(), "other.exe");
}

#[test]
fn the_program_using_a_file_is_named() {
    struct Ask(Vec<String>);
    impl Observer for Ask {
        fn on_event(&mut self, _: Event) {}
        fn on_blocked(&mut self, blocked: &Blocked) -> Decision {
            self.0 = blocked.used_by.clone();
            Decision::Abort
        }
    }

    let machine = Machine::new();
    install(&machine.v1(), &Options::default());
    let file = machine.install_dir().join("app.txt");
    let ready = machine.root.join("ready");
    let script = format!(
        "$f = [IO.File]::Open('{}', 'Open', 'Read', 'Read'); \
         New-Item '{}' | Out-Null; Start-Sleep 60",
        file.display(),
        ready.display()
    );
    let mut other = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .spawn()
        .unwrap();
    while !ready.exists() {
        assert!(
            other.try_wait().unwrap().is_none(),
            "could not open the file"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let mut observer = Ask(Vec::new());
    let setup = machine.v2();
    let result = setup
        .plan(&Options::default())
        .unwrap()
        .execute(&mut observer);
    other.kill().unwrap();
    other.wait().unwrap();
    assert!(matches!(result, Err(Error::InUse(_))), "{result:?}");
    assert!(
        observer.0.iter().any(|name| name.contains("PowerShell")),
        "{:?}",
        observer.0
    );
}

/// Asks for permission on a normal PC. CI runs as administrator already.
#[test]
#[ignore]
fn an_elevated_command_returns_its_exit_code() {
    let status = run_elevated("cmd.exe", ["/c", "exit 3"]).unwrap();
    assert_eq!(status.code(), Some(3));
}
