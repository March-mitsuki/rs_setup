//! Build native installers in Rust.
//!
//! There are two ways to use this crate:
//!
//! - Bring your own UI, or none: drive [`Setup`] yourself.
//! - Enable the `shell` feature and use the ready-made window in `rs_setup::shell`.
//!
//! The `fetch` feature adds downloading over HTTP in `rs_setup::fetch`, for online
//! installers and updates. The `archive` feature adds unpacking what others
//! published in `rs_setup::archive`.
//!
//! Packaging an installer is a build-time job and lives in `rs_setup_bundle`.

pub use rs_setup_core::*;

#[cfg(feature = "archive")]
pub use rs_setup_archive as archive;
#[cfg(feature = "fetch")]
pub use rs_setup_fetch as fetch;
#[cfg(feature = "shell")]
pub use rs_setup_shell as shell;
