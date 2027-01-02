//! The manager's installer, online and offline, and its uninstaller.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::error::Error;
use std::process::ExitCode;

use python_manager::manager::{Origin, definition};
use python_manager::setup_window::{SetupWindow, uninstall};
use python_manager::text::Text;
use python_manager::widgets::{parse_args, show_error};
use python_manager::{Home, LIST_URL, NAME, Pythons};
use rs_setup::fetch::Downloader;
use rs_setup::{Setup, Silent, cli};

/// Installs rs_setup Python Manager
#[derive(clap::Parser)]
struct Args {
    #[command(flatten)]
    setup: cli::Args,
    /// When uninstalling, delete the Pythons too
    #[arg(long)]
    delete_pythons: bool,
}

fn main() -> ExitCode {
    let args: Args = match parse_args() {
        Ok(args) => args,
        Err(code) => return code,
    };
    let silent = args.setup.silent;
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            if !silent {
                show_error(error);
            }
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    let Args {
        setup: args,
        delete_pythons,
    } = args;
    let origin = Origin::built_in().ok_or("this was not built by `package_manager`")?;
    let setup = Setup::open(definition(Some(&origin))?)?.with_args(&args)?;
    let home = Home::current_user().ok_or("there is no home directory")?;
    let pythons = Pythons::new(home, Downloader::new(""), LIST_URL);
    if args.silent {
        if setup.uninstalls(&args) {
            uninstall(&setup, &pythons, &args, delete_pythons, &mut Silent)?;
        } else {
            setup.run(&args, &mut Silent)?;
        }
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([480.0, 380.0])
            .with_resizable(false)
            .with_maximize_button(false),
        centered: true,
        ..Default::default()
    };
    // Usually there is nothing to do. If this fails, starting tries again and shows
    // the error.
    let _ = setup.recover(&mut Silent);
    let window = SetupWindow::new(setup, pythons, args, delete_pythons, Text::system());
    eframe::run_native(NAME, options, Box::new(|_| Ok(Box::new(window))))?;
    Ok(())
}
