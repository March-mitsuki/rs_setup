//! What only one platform has, laid out like `std::os`.
//!
//! The rest of the API holds only what means the same everywhere.

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod windows;
