//! Downloads what an installer needs over HTTP.
//!
//! Give a [`Downloader`] to the app's definition, and everything that installs
//! uses it:
//!
//! ```no_run
//! use rs_setup_core::{Definition, Setup};
//! use rs_setup_fetch::Downloader;
//!
//! # fn main() -> rs_setup_core::Result<()> {
//! let definition = Definition::new("com.example.app", "Example")
//!     .fetcher(Downloader::new("https://example.com/updates"));
//! # Ok(())
//! # }
//! ```
//!
//! It also downloads single files, for which no installer is needed. See
//! [`Downloader::download`]. To look at something small first, such as what the
//! newest version is, use [`Downloader::start_of`].
//!
//! Everything blocks. What has arrived is kept, so being cancelled, losing the
//! connection or being killed only costs the last few hundred kilobytes.

mod client;
mod download;

pub use client::{BoxError, Client, Response};
pub use download::{Downloader, Problem, Start};
