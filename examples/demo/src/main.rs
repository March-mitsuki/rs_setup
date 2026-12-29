//! Installs `payload/` into `sandbox/` next to this crate, so it is safe to run.
//!
//! A real installer calls `Setup::open` and carries its payload. This one scans
//! the directory at startup, until `rs_setup_bundle` can pack it.

use std::error::Error;
use std::path::Path;

use rs_setup::cli::Args;
use rs_setup::shell::egui_component::components::checkbox::Checkbox;
use rs_setup::shell::{PageCx, Wizard, egui, pages};
use rs_setup::{Definition, DirSource, Locations, Payload, Setup, Silent};

const ID: &str = "com.example.demo";

#[derive(Default)]
struct Choices {
    checked: bool,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::from_env()?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = root.join("payload");
    let version = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
    let manifest = rs_setup_bundle::scan(&files, ID, version)?;
    let setup = Setup::new(
        Definition::new(ID, "Demo").publisher("rs_setup"),
        Payload::new(manifest, DirSource(files)),
        Locations::new(root.join("sandbox/apps"), root.join("sandbox/state")),
    )?;

    if args.silent {
        setup.run(&args, &mut Silent)?;
        return Ok(());
    }

    Wizard::new(setup, Choices::default())
        .args(args)
        .page(pages::welcome)
        .page(pages::location)
        .page(options_page)
        .page(pages::ready)
        .page(pages::progress)
        .page(pages::finish)
        .run()?;
    Ok(())
}

/// A page of its own, with a ready-made one inside.
fn options_page(ui: &mut egui::Ui, cx: &mut PageCx<'_, Choices>) {
    pages::shortcuts(ui, cx);
    ui.add(Checkbox::new(
        &mut cx.state.checked,
        "An option of the demo's own",
    ));
}
