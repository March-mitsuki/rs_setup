//! The installer, online and offline, and its uninstaller.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::error::Error;
use std::process::ExitCode;

use rs_setup::cli::Args;
use rs_setup::fetch::Downloader;
use rs_setup::shell::{PageCx, Wizard, egui, pages, parse_args, show_error};
use rs_setup::{Setup, Silent};
use supertuxkart::{NAME, definition};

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
    // `package_game` sets both.
    let url = option_env!("SUPERTUXKART_URL").ok_or("this was not built by `package_game`")?;
    let key = option_env!("SUPERTUXKART_KEY").ok_or("this was not built by `package_game`")?;
    let setup = Setup::open(definition(key)?.fetcher(Downloader::new(url)))?;
    if args.silent {
        setup.run(&args, &mut Silent)?;
        return Ok(());
    }
    let has_components = !setup.components().is_empty();
    // Only in English, unlike what the ready-made pages say.
    let mut wizard = Wizard::new(setup, ())
        .args(args)
        .name(
            "music",
            "Music",
            "Without it, races only have sound effects.",
        )
        .name(
            "arenas",
            "More arenas",
            "Places for battles and soccer. Some are always installed.",
        )
        .page(pages::welcome)
        .page(pages::location);
    if has_components {
        wizard = wizard.page(components_page);
    }
    // It shows its own errors, even if the window does not open.
    let _ = wizard
        .page(pages::ready)
        .page(pages::progress)
        .page(pages::finish)
        .run();
    Ok(())
}

fn components_page(ui: &mut egui::Ui, cx: &mut PageCx<'_, ()>) {
    pages::components(ui, cx);
    ui.add_space(12.0);
    pages::shortcuts(ui, cx);
}
