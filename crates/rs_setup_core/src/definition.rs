use crate::{Action, Error, RelPath, Result};

/// What is being installed, apart from its files.
///
/// Files, their hashes and the version come from the payload, so they are never
/// written down twice.
#[derive(Debug)]
pub struct Definition {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) publisher: Option<String>,
    pub(crate) executable: Option<RelPath>,
    pub(crate) url_schemes: Vec<String>,
    pub(crate) actions: Vec<Box<dyn Action>>,
    #[cfg(windows)]
    pub(crate) windows: crate::os::windows::Settings,
}

impl Definition {
    /// `id` is a reverse-DNS name. It identifies the app across versions, so it
    /// must never change.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            publisher: None,
            executable: None,
            url_schemes: Vec::new(),
            actions: Vec::new(),
            #[cfg(windows)]
            windows: Default::default(),
        }
    }

    pub fn publisher(mut self, publisher: impl Into<String>) -> Self {
        self.publisher = Some(publisher.into());
        self
    }

    /// What to start after installing: an executable, or an `.app` on macOS.
    pub fn executable(mut self, path: RelPath) -> Self {
        self.executable = Some(path);
        self
    }

    /// Opens `scheme://` links with the app. On macOS the app's `Info.plist`
    /// has to declare the scheme too.
    pub fn url_scheme(mut self, scheme: impl Into<String>) -> Self {
        self.url_schemes.push(scheme.into());
        self
    }

    /// Adds a step of your own. Actions run in the order they were added, after
    /// the files are in place, and are reverted in the opposite order.
    pub fn action(mut self, action: impl Action + 'static) -> Self {
        self.actions.push(Box::new(action));
        self
    }

    pub(crate) fn validate(&self) -> Result<()> {
        // The id names a directory, so it has to be safe as one.
        let label =
            |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if self.id.contains('.') && self.id.split('.').all(label) && RelPath::new(&*self.id).is_ok()
        {
            Ok(())
        } else {
            Err(Error::InvalidAppId(self.id.clone()))
        }
    }
}
