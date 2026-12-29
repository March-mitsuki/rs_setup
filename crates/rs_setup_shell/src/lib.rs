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
//!     .page(pages::progress)
//!     .page(pages::finish)
//!     .run()?;
//! # Ok(())
//! # }
//! ```

mod install;
pub mod pages;
mod strings;
mod wizard;

pub use eframe;
pub use egui;
pub use egui_component;
pub use install::Install;
pub use strings::Strings;
pub use wizard::{PageCx, Wizard};
