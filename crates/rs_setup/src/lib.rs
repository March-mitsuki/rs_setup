//! Build native installers in Rust.
//!
//! There are two ways to use this crate:
//!
//! - Bring your own UI, or none: drive [`Setup`] yourself.
//! - Enable the `shell` feature and use the ready-made window in `rs_setup::shell`.
//!
//! Packaging an installer is a build-time job and lives in `rs_setup_bundle`.

pub use rs_setup_core::*;

#[cfg(feature = "shell")]
pub use rs_setup_shell as shell;
