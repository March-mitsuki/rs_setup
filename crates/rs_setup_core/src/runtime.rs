//! Installers of others that an app depends on.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus};

use crate::fetch::is_contents;
use crate::{Download, Error, Event, Observer, Result};

/// What Windows installers return if they succeeded but need a restart.
const RESTART_NEEDED: [i32; 2] = [3010, 1641];

/// Something an app needs that has an installer of its own, such as the
/// Visual C++ runtime.
///
/// It is downloaded and run if it is not there yet. Other programs may use it
/// too, so it stays when the app is uninstalled, and also when installing the
/// app fails.
pub struct Runtime {
    pub(crate) id: String,
    pub(crate) download: Download,
    pub(crate) args: Vec<String>,
    is_installed: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Runtime {
    /// `download` is a program, and its hash is the only thing that makes it
    /// safe to run. So the URL has to be one whose contents never change.
    ///
    /// `is_installed` may be called several times and has to be quick.
    pub fn new(
        id: impl Into<String>,
        download: Download,
        is_installed: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            download,
            args: Vec::new(),
            is_installed: Box::new(is_installed),
        }
    }

    /// Passes this to the program. It should not show a window of its own or
    /// restart the computer. Many take `/quiet` and `/norestart`.
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn is_installed(&self) -> bool {
        (self.is_installed)()
    }

    /// Runs the downloaded program.
    pub(crate) fn run(&self, program: &Path, observer: &mut dyn Observer) -> Result<()> {
        // Nobody can change the file between checking and running it.
        let mut file = match open_exclusively(program) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Error::NotFetched),
            Err(e) => return Err(Error::io(program)(e)),
        };
        let Download { size, sha256, .. } = &self.download;
        if !is_contents(&mut file, program, *size, sha256, observer)? {
            return Err(Error::NotFetched);
        }
        observer.on_event(Event::Runtime(self.id.clone()));
        let status = run(program, &self.args).map_err(Error::io(program))?;
        drop(file);
        let code = status.code();
        if code.is_some_and(|code| RESTART_NEEDED.contains(&code)) {
            observer.on_event(Event::RestartNeeded(self.id.clone()));
        } else if !status.success() && !self.is_installed() {
            // Some fail if a newer version is there, which is just as good.
            return Err(Error::Runtime {
                id: self.id.clone(),
                status,
            });
        }
        Ok(())
    }
}

impl fmt::Debug for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Runtime")
            .field("id", &self.id)
            .field("download", &self.download)
            .field("args", &self.args)
            .finish_non_exhaustive()
    }
}

#[cfg(windows)]
fn open_exclusively(program: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(program)
}

#[cfg(unix)]
fn open_exclusively(program: &Path) -> io::Result<File> {
    use std::os::unix::fs::PermissionsExt;
    let file = OpenOptions::new().read(true).open(program)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    Ok(file)
}

fn run(program: &Path, args: &[String]) -> io::Result<ExitStatus> {
    let result = Command::new(program).args(args).status();
    #[cfg(windows)]
    if let Err(e) = &result {
        const ERROR_ELEVATION_REQUIRED: i32 = 740;
        if e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) {
            return crate::os::windows::run_elevated(program, args);
        }
    }
    result
}
