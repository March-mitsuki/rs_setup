use std::path::PathBuf;

use semver::Version;

use crate::Conflict;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{} is not valid: {source}", path.display())]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error(transparent)]
    InvalidPath(#[from] crate::InvalidPath),
    #[error("invalid definition: {0}")]
    InvalidDefinition(String),
    #[error("cannot install into {}", .0.display())]
    InvalidInstallDir(PathBuf),
    #[error("the payload is for {found}, but this installer is for {expected}")]
    WrongApp { expected: String, found: String },
    #[error("no payload is attached to this program")]
    NoPayload,
    #[error("the payload is damaged: {0}")]
    DamagedPayload(String),
    /// It was changed, or signed with a key this program does not know.
    #[error("the signature of the update is not valid")]
    BadSignature,
    #[error("the update is damaged: {0}")]
    DamagedRelease(String),
    #[error("{0:?} is not an SLH-DSA public key from minisign")]
    InvalidPublicKey(String),
    /// Call [`Plan::fetch`](crate::Plan::fetch) first. Also returned if the cache
    /// was damaged or deleted since.
    #[error("the update has not been downloaded completely")]
    NotFetched,
    /// What was downloaded does not match its hash.
    #[error("{0} on the server has the wrong contents")]
    WrongContents(String),
    /// Something has to be downloaded, but the definition has no
    /// [`Fetcher`](crate::Fetcher).
    #[error("there is nothing to download with")]
    NoFetcher,
    /// Only an installer of the same version has the right actions.
    #[error("the update is {found}, but its installer is for {expected}")]
    WrongVersion { expected: Version, found: Version },
    /// On macOS the app has to be packed with its installer inside.
    #[error("the update has no installer, so the app cannot start it")]
    NoInstaller,
    #[error("downloading {url} failed: {source}")]
    Download {
        url: String,
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// Fetching again downloads what is missing now.
    #[error("{} changed after the update was downloaded", .0.display())]
    InstalledFileChanged(PathBuf),
    #[error("the user's home directory could not be found")]
    NoHomeDirectory,
    #[error("this program can only uninstall the app")]
    UninstallOnly,
    #[error("the app is not installed")]
    NotInstalled,
    #[error("the app is already installed in {}", .0.display())]
    InstalledElsewhere(PathBuf),
    #[error("{0}")]
    Conflict(Conflict),
    #[error("another installer for this app is running")]
    Busy,
    /// Call [`Setup::recover`](crate::Setup::recover) first.
    #[error("an earlier installation was interrupted")]
    Interrupted,
    #[error("the system changed after the plan was made")]
    OutdatedPlan,
    #[error("{} is in use", .0.display())]
    InUse(PathBuf),
    #[error("there is no component {0:?}")]
    UnknownComponent(String),
    #[error("the installer of {id:?} failed: {status}")]
    Runtime {
        id: String,
        status: std::process::ExitStatus,
    },
    /// The installed version applied an action this installer knows nothing about.
    #[error("no code to revert the action {0:?}; declare it as retired")]
    UnknownAction(String),
    #[error("the action {id:?} failed: {source}")]
    Action {
        id: String,
        source: crate::ActionError,
    },
    /// macOS takes the schemes from `Info.plist`, so they have to match.
    #[error("the app's Info.plist does not declare the URL scheme {0:?}")]
    UndeclaredUrlScheme(String),
    #[error("process {0} did not exit in time")]
    StillRunning(u32),
    #[error("cancelled")]
    Cancelled,
    /// The system is in between. [`Setup::recover`](crate::Setup::recover) tries again.
    #[error("{cause}; undoing it failed too: {rollback}")]
    RollbackFailed {
        cause: Box<Error>,
        rollback: Box<Error>,
    },
    /// Part of the design that has no implementation yet.
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}
