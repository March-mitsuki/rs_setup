//! An app that installs many versions of Python side by side, and its installer.
//! See the readme for how to try it.
//!
//! Everything but the two windows' `main` functions is here.

pub mod changes;
pub mod home;
pub mod instance;
pub mod link;
pub mod manager;
pub mod manager_window;
pub mod offers;
pub mod pythons;
pub mod setup_window;
pub mod text;
pub mod widgets;
pub mod worker;

pub use home::Home;
pub use link::Minor;
pub use manager::Manager;
pub use offers::Offer;
pub use pythons::{Installed, Pythons};

pub const ID: &str = "com.example.python-manager";
pub const NAME: &str = "rs_setup Python Manager";
pub const SCHEME: &str = "rs-setup-python";
/// The program, without `.exe`.
pub const PROGRAM: &str = "python_manager";

/// `package_manager` sets these when it builds both programs: where updates come
/// from, the key they are signed with, and where the list of Pythons is.
pub const URL_VARIABLE: &str = "PYTHON_MANAGER_URL";
pub const KEY_VARIABLE: &str = "PYTHON_MANAGER_KEY";
pub const LIST_VARIABLE: &str = "PYTHON_MANAGER_LIST";

/// The list of Pythons. A test can build the programs with one of its own.
pub const LIST_URL: &str = match option_env!("PYTHON_MANAGER_LIST") {
    Some(url) => url,
    None => offers::LIST,
};

pub type Result<T, E = Problem> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Problem {
    #[error(transparent)]
    Setup(#[from] rs_setup::Error),
    #[error("the list of Python versions cannot be read: {0}")]
    List(String),
    #[error("the server does not say how large {0} is")]
    NoSize(String),
    #[error("the archive has no {0}")]
    NotPython(String),
    #[error("{0}: {1}")]
    Io(std::path::PathBuf, #[source] std::io::Error),
    #[error("it stopped unexpectedly")]
    Panicked,
}

impl Problem {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Setup(rs_setup::Error::Cancelled))
    }

    pub(crate) fn io(path: impl Into<std::path::PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |error| Self::Io(path, error)
    }
}
