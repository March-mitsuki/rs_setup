//! The manager. A link such as `rs-setup-python://version/3.14` opens it there.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use python_manager::instance::{Request, Requests, run_window};
use python_manager::manager::Origin;
use python_manager::manager_window::ManagerWindow;
use python_manager::text::Text;
use python_manager::widgets::{parse_args, show_error};
use python_manager::{Home, LIST_URL, Manager, NAME, Pythons, SCHEME};
use rs_setup::fetch::Downloader;
use rs_setup::{Locations, Silent};

/// Installs many versions of Python side by side
#[derive(clap::Parser, Default)]
struct Args {
    /// Keep everything in this directory, instead of the user's own
    #[arg(long, value_name = "PATH")]
    data: Option<PathBuf>,
    /// If there is an update, install it and start again
    #[arg(long)]
    update: bool,
}

fn main() -> ExitCode {
    // Whoever made a link could put more arguments into it, so there are no others
    // next to one.
    let first = std::env::args().nth(1).unwrap_or_default();
    let (args, link) = if first.starts_with(&format!("{SCHEME}:")) {
        (Args::default(), first)
    } else {
        match parse_args() {
            Ok(args) => (args, String::new()),
            Err(code) => return code,
        }
    };
    match run(args, &link) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            show_error(error);
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args, link: &str) -> Result<(), Box<dyn Error>> {
    let home = match args.data {
        Some(dir) => Home::new(std::path::absolute(dir)?),
        None => Home::current_user().ok_or("there is no home directory")?,
    };
    std::fs::create_dir_all(home.dir())?;
    let (requests, receiver) = Requests::new();
    let on_link = {
        let (requests, home) = (requests.clone(), home.clone());
        move |link: &str| {
            home.note(&format!("link {link:?}"));
            requests.send(Request::of(link));
        }
    };
    #[cfg(windows)]
    if !python_manager::instance::listen(home.dir(), link, on_link.clone())? {
        return Ok(());
    }
    let manager = Manager::new(Origin::built_in(), Locations::current_user()?, home.clone());
    home.start_log();
    let version = manager.version().map(|version| version.to_string());
    let version = version.as_deref().unwrap_or("not installed");
    home.note(&format!("started {version}"));
    if !link.is_empty() {
        on_link(link);
    }
    if args.update {
        let updated = manager.check(&mut Silent).and_then(|update| {
            let update = update.as_ref();
            update.map(|u| manager.update(u, &mut Silent)).transpose()
        });
        match updated {
            // The installer waits for this process.
            Ok(Some(())) => return Ok(()),
            Ok(None) => home.note("no update"),
            Err(error) => home.note(&format!("no update: {error}")),
        }
    }

    let pythons = Pythons::new(home.clone(), Downloader::new(""), LIST_URL);
    let (pythons, manager) = (Arc::new(pythons), Arc::new(manager));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 600.0])
            .with_min_inner_size([560.0, 360.0]),
        centered: true,
        ..Default::default()
    };
    let create = Box::new(move |cx: &eframe::CreationContext<'_>| {
        let ctx = cx.egui_ctx.clone();
        requests.attach(&ctx);
        let window = ManagerWindow::new(ctx, pythons, manager, receiver, Text::system());
        Ok(Box::new(window) as Box<dyn eframe::App>)
    });
    let result = run_window(NAME, options, on_link, create);
    if let Err(error) = &result {
        home.note(&format!("no window: {error}"));
    }
    Ok(result?)
}
