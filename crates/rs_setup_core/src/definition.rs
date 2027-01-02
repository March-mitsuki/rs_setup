use std::collections::HashSet;
use std::path::PathBuf;

use crate::{Action, Error, Fetcher, PublicKey, RelPath, Result, Runtime};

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
    pub(crate) default_install_dir: Option<PathBuf>,
    pub(crate) plain_directory: bool,
    pub(crate) public_keys: Vec<PublicKey>,
    pub(crate) fetcher: Option<Box<dyn Fetcher>>,
    pub(crate) runtimes: Vec<Runtime>,
    pub(crate) actions: Vec<Box<dyn Action>>,
    pub(crate) retired: Vec<Box<dyn Action>>,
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
            default_install_dir: None,
            plain_directory: false,
            public_keys: Vec::new(),
            fetcher: None,
            runtimes: Vec::new(),
            actions: Vec::new(),
            retired: Vec::new(),
            #[cfg(windows)]
            windows: Default::default(),
        }
    }

    pub fn publisher(mut self, publisher: impl Into<String>) -> Self {
        self.publisher = Some(publisher.into());
        self
    }

    /// What to start after installing, inside the install directory. On macOS
    /// the app is opened as a bundle instead.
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

    /// Changes where the app is installed if the user picks nothing. This is the
    /// app's own directory: all of it is replaced on every upgrade.
    pub fn default_install_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.default_install_dir = Some(dir.into());
        self
    }

    /// Installs a plain directory on macOS too, instead of an `.app`. Choose a
    /// [`default_install_dir`](Self::default_install_dir) for it, because it does
    /// not belong into `/Applications`.
    pub fn plain_directory(mut self) -> Self {
        self.plain_directory = true;
        self
    }

    /// Accepts updates that were signed with this key. Add a new key some
    /// versions before signing with it, so that installed apps know it.
    pub fn public_key(mut self, key: PublicKey) -> Self {
        self.public_keys.push(key);
        self
    }

    /// Downloads with this what an installer does not contain.
    pub fn fetcher(mut self, fetcher: impl Fetcher + 'static) -> Self {
        self.fetcher = Some(Box::new(fetcher));
        self
    }

    /// Installs this first if it is missing. It needs a
    /// [`fetcher`](Self::fetcher), even if the installer contains the app.
    pub fn runtime(mut self, runtime: Runtime) -> Self {
        self.runtimes.push(runtime);
        self
    }

    /// Adds a step of your own. Actions run in the order they were added, after
    /// the files are in place, and are reverted in the opposite order.
    pub fn action(mut self, action: impl Action + 'static) -> Self {
        self.actions.push(Box::new(action));
        self
    }

    /// Keeps the code of an action earlier versions applied and this one does
    /// not, so that upgrading can revert it.
    pub fn retired_action(mut self, action: impl Action + 'static) -> Self {
        self.retired.push(Box::new(action));
        self
    }

    /// Whether this is an `.app`, which macOS handles on its own.
    pub(crate) fn is_app_bundle(&self) -> bool {
        cfg!(target_os = "macos") && !self.plain_directory
    }

    pub(crate) fn validate(&self) -> Result<()> {
        let invalid = |problem: String| Err(Error::InvalidDefinition(problem));

        // The id names a directory, so it has to be safe as one.
        let label =
            |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let id = &self.id;
        if !id.contains('.') || !id.split('.').all(label) || RelPath::new(&**id).is_err() {
            return invalid(format!(
                "{id:?} is not a reverse-DNS name like com.example.app"
            ));
        }
        for name in [Some(&self.name), self.publisher.as_ref()]
            .into_iter()
            .flatten()
        {
            if name.contains('/') || RelPath::new(&**name).is_err() {
                return invalid(format!("{name:?} cannot be used as a directory name"));
            }
        }
        for scheme in &self.url_schemes {
            let mut chars = scheme.chars();
            let first = chars.next().is_some_and(|c| c.is_ascii_lowercase());
            let rest = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.".contains(c);
            if !first || !chars.all(rest) {
                return invalid(format!("{scheme:?} is not a lowercase URL scheme"));
            }
        }
        if cfg!(target_os = "macos") && self.plain_directory && !self.url_schemes.is_empty() {
            return invalid("on macOS only an .app can have URL schemes".into());
        }
        #[cfg(windows)]
        if self.executable.is_none()
            && !(self.url_schemes.is_empty() && self.windows.shortcuts.is_empty())
        {
            return invalid("shortcuts and URL schemes need an executable".into());
        }
        let mut ids = HashSet::new();
        for action in self.actions.iter().chain(&self.retired) {
            if !ids.insert(action.id()) {
                return invalid(format!("the action {:?} is there twice", action.id()));
            }
        }
        let mut ids = HashSet::new();
        for runtime in &self.runtimes {
            // It names a file.
            let id = &runtime.id;
            if id.contains('/') || RelPath::new(&**id).is_err() {
                return invalid(format!("{id:?} cannot be used as a file name"));
            }
            if !ids.insert(id) {
                return invalid(format!("the runtime {id:?} is there twice"));
            }
        }
        if !self.runtimes.is_empty() && self.fetcher.is_none() {
            return invalid("runtimes need a fetcher".into());
        }
        Ok(())
    }
}
