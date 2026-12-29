use std::path::PathBuf;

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
    #[error("invalid app id {0:?}: use a reverse-DNS name such as com.example.app")]
    InvalidAppId(String),
    #[error("the payload is for {found}, but this installer is for {expected}")]
    WrongApp { expected: String, found: String },
    #[error("the user's home directory could not be found")]
    NoHomeDirectory,
    #[error("the action {id:?} failed: {message}")]
    Action { id: String, message: String },
    #[error("cancelled")]
    Cancelled,
    /// Part of the agreed design that has no implementation yet.
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}
