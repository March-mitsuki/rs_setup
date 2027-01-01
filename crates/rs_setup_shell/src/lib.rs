//! The default installer window.
//!
//! A [`Wizard`] is a list of pages. A page is any function that draws into an
//! [`egui::Ui`], so the ready-made ones in [`pages`] and your own mix freely.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use rs_setup_core::{Definition, Setup};
//! use rs_setup_shell::{PageCx, Wizard, egui, pages};
//!
//! #[derive(Default)]
//! struct Choices {
//!     send_reports: bool,
//! }
//!
//! let setup = Setup::open(Definition::new("com.example.app", "Example"))?;
//! Wizard::new(setup, Choices::default())
//!     .page(pages::welcome)
//!     .page(|ui: &mut egui::Ui, cx: &mut PageCx<'_, Choices>| {
//!         ui.checkbox(&mut cx.state.send_reports, "Send crash reports");
//!     })
//!     .page(pages::location)
//!     .page(pages::ready)
//!     .page(pages::progress)
//!     .page(pages::finish)
//!     .run()?;
//! # Ok(())
//! # }
//! ```

use std::io::IsTerminal;
use std::process::ExitCode;

pub mod pages;
mod run;
mod strings;
mod wizard;

pub use eframe;
pub use egui;
pub use egui_component;
pub use run::{Run, Step};
pub use strings::Strings;
pub use wizard::{Name, PageCx, Summary, Wizard};

/// Parses the command line into [`cli::Args`](rs_setup_core::cli::Args) or an
/// app's own type. Call it first thing in `main`.
///
/// If the arguments are wrong, this shows a native dialog, because an installer
/// on Windows usually has no terminal. `--help` is shown the same way unless
/// there is a terminal. Either way `main` should return the exit code.
pub fn parse_args<T: clap::Parser>(title: &str) -> Result<T, ExitCode> {
    T::try_parse().map_err(|error| {
        // Without a terminal this may fail, which is what the dialog is for.
        let _ = error.print();
        if error.use_stderr() {
            show_error(title, error);
            return ExitCode::FAILURE;
        }
        if !std::io::stdout().is_terminal() {
            show(rfd::MessageLevel::Info, title, error);
        }
        ExitCode::SUCCESS
    })
}

/// Shows an error in a native dialog, for when there is no window. Call it from
/// the main thread.
pub fn show_error(title: &str, error: impl std::fmt::Display) {
    show(rfd::MessageLevel::Error, title, error);
}

fn show(level: rfd::MessageLevel, title: &str, text: impl std::fmt::Display) {
    rfd::MessageDialog::new()
        .set_level(level)
        .set_title(title)
        .set_description(text.to_string())
        .show();
}
