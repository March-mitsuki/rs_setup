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

pub mod pages;
mod run;
mod strings;
mod wizard;

pub use eframe;
pub use egui;
pub use egui_component;
pub use run::Run;
pub use strings::Strings;
pub use wizard::{PageCx, Summary, Wizard};

/// Shows an error in a native dialog, for when there is no window. Call it from
/// the main thread.
pub fn show_error(title: &str, error: impl std::fmt::Display) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(error.to_string())
        .show();
}
