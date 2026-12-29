//! The demo's installer, and its uninstaller.
//!
//! `cargo run -p demo --bin package` packs it. Without a payload it installs
//! `payload/` into `sandbox/` next to this crate, so that the window can be tried
//! right away without touching the system.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use rs_setup::cli::Args;
use rs_setup::shell::egui_component::components::checkbox::Checkbox;
use rs_setup::shell::{PageCx, Wizard, egui, pages, parse_args, show_error};
use rs_setup::{Definition, DirSource, Locations, Payload, RelPath, Setup, Silent};

const ID: &str = "com.example.demo";
const NAME: &str = "rs_setup Demo";

#[derive(Default)]
struct Choices {
    checked: bool,
}

fn main() -> ExitCode {
    let args: Args = match parse_args(NAME) {
        Ok(args) => args,
        Err(code) => return code,
    };
    let silent = args.silent;
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            if !silent {
                show_error(NAME, error);
            }
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    let setup = match Payload::from_current_exe() {
        Ok(payload) => Setup::new(definition(), payload, Locations::current_user()?)?,
        Err(rs_setup::Error::NoPayload) => sandbox()?,
        Err(error) => return Err(error.into()),
    };
    if args.silent {
        setup.run(&args, &mut Silent)?;
        return Ok(());
    }
    // It shows its own errors, even if the window does not open.
    let _ = Wizard::new(setup, Choices::default())
        .args(args)
        .page(pages::welcome)
        .page(pages::location)
        .page(options_page)
        .page(pages::ready)
        .page(pages::progress)
        .page(pages::finish)
        .run();
    Ok(())
}

fn definition() -> Definition {
    let definition = Definition::new(ID, NAME)
        .publisher("Example")
        .url_scheme("rs-setup-demo");
    #[cfg(windows)]
    let definition = {
        use rs_setup::os::windows::{DefinitionExt, Shortcut};
        definition
            .shortcut(Shortcut::StartMenu)
            .shortcut(Shortcut::Desktop)
    };
    match RelPath::new("demo_app.exe") {
        Ok(path) => definition.executable(path),
        Err(_) => definition,
    }
}

fn sandbox() -> Result<Setup, Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = root.join("payload");
    let version = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
    let manifest = rs_setup_bundle::scan(&files, ID, version)?;
    Ok(Setup::new(
        Definition::new(ID, NAME).publisher("Example"),
        Payload::new(manifest, DirSource(files)),
        Locations::new(root.join("sandbox/apps"), root.join("sandbox/state")),
    )?)
}

/// A page of its own, with a ready-made one inside.
fn options_page(ui: &mut egui::Ui, cx: &mut PageCx<'_, Choices>) {
    pages::shortcuts(ui, cx);
    ui.add(Checkbox::new(
        &mut cx.state.checked,
        "An option of the demo's own",
    ));
}
