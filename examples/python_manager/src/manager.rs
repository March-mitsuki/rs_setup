//! The manager as an app of its own: updating and uninstalling itself.

use std::fs;
use std::process::{self, Command};

use rs_setup::fetch::Downloader;
use rs_setup::{Definition, Detected, Locations, Observer, PublicKey, Setup};
use semver::Version;

use crate::{Home, ID, NAME, Problem, Result, SCHEME};

/// The newest version's manifest has this name on the server.
pub const LATEST: &str = "latest.manifest";
/// Far more than a manifest has.
const MANIFEST_LIMIT: u64 = 16 * 1024 * 1024;

/// Where this program's updates come from.
#[derive(Clone, Debug)]
pub struct Origin {
    pub url: String,
    pub key: String,
}

impl Origin {
    /// Only programs that `package_manager` built have one.
    pub fn built_in() -> Option<Self> {
        Some(Self {
            url: option_env!("PYTHON_MANAGER_URL")?.into(),
            key: option_env!("PYTHON_MANAGER_KEY")?.into(),
        })
    }
}

/// The same in the manager and in its installer.
pub fn definition(origin: Option<&Origin>) -> Result<Definition> {
    let mut definition = Definition::new(ID, NAME)
        .publisher("Example")
        .url_scheme(SCHEME);
    if let Some(origin) = origin {
        definition = definition
            .public_key(PublicKey::new(&origin.key)?)
            .fetcher(Downloader::new(&origin.url));
    }
    #[cfg(windows)]
    {
        use rs_setup::RelPath;
        use rs_setup::os::windows::{DefinitionExt, Shortcut};
        let program = format!("{}.exe", crate::PROGRAM);
        definition = definition
            .executable(RelPath::new(program).map_err(rs_setup::Error::from)?)
            .shortcut(Shortcut::StartMenu);
    }
    Ok(definition)
}

#[derive(Debug)]
pub struct Manager {
    origin: Option<Origin>,
    locations: Locations,
    home: Home,
}

impl Manager {
    pub fn new(origin: Option<Origin>, locations: Locations, home: Home) -> Self {
        Self {
            origin,
            locations,
            home,
        }
    }

    fn installed(&self) -> Result<Setup> {
        let definition = definition(self.origin.as_ref())?;
        Ok(Setup::for_installed(definition, self.locations.clone())?)
    }

    /// `None` if this was started without having been installed.
    pub fn version(&self) -> Option<Version> {
        let detected = self.installed().ok()?.detect().ok()?;
        Some(detected.receipt()?.version.clone())
    }

    /// Looks whether there is a newer version.
    pub fn check(&self, observer: &mut dyn Observer) -> Result<Option<Setup>> {
        let Some(origin) = self.origin.as_ref().filter(|_| self.version().is_some()) else {
            return Ok(None);
        };
        let url = format!("{}/{LATEST}", origin.url);
        let start = Downloader::new(&origin.url).start_of(&url, MANIFEST_LIMIT, observer)?;
        let definition = definition(Some(origin))?;
        // This checks the signature.
        let setup = Setup::from_release(definition, &start.contents, self.locations.clone())?;
        let older = matches!(setup.detect()?, Detected::Older(_));
        Ok(older.then_some(setup))
    }

    /// Downloads the new version and starts its installer. The caller has to quit
    /// then, and the installer starts the new version, or this one if it fails.
    // This program ends before the installer does.
    #[allow(clippy::zombie_processes)]
    pub fn update(&self, update: &Setup, observer: &mut dyn Observer) -> Result<()> {
        let fetched = update.fetch_update(observer)?;
        let (updating, log) = (self.home.updating(), self.home.update_log());
        fs::create_dir_all(self.home.dir()).map_err(Problem::io(self.home.dir()))?;
        let _ = fs::remove_file(&log);
        let version = update.version().to_string();
        fs::write(&updating, version).map_err(Problem::io(updating))?;
        let mut command = fetched.command();
        command.arg("--log").arg(log);
        command
            .spawn()
            .map_err(Problem::io(command.get_program()))?;
        Ok(())
    }

    /// Why the last update failed, if it did. This only says so once.
    pub fn failed_update(&self) -> Option<String> {
        let updating = self.home.updating();
        let version = fs::read_to_string(&updating).ok()?;
        let _ = fs::remove_file(updating);
        if self.version().is_some_and(|v| v.to_string() == version) {
            return None;
        }
        let log = fs::read_to_string(self.home.update_log()).unwrap_or_default();
        let last = log.lines().last().unwrap_or_default();
        let reason = last.split_once("] ").map_or(last, |(_, text)| text);
        Some(reason.strip_prefix("failed: ").unwrap_or(reason).into())
    }

    /// Opens the installer that was left behind, which asks before it uninstalls.
    /// `None` if there is none. The caller has to quit once it was started.
    pub fn uninstaller(&self) -> Option<Command> {
        let program = self.installed().ok()?.kept_installer().ok()??;
        let mut command = Command::new(&program);
        command.args(["--uninstall", "--wait-pid"]);
        command.arg(process::id().to_string());
        // Not the one this program is in, which Windows could not delete then.
        command.current_dir(program.parent().unwrap_or(&program));
        Some(command)
    }
}
