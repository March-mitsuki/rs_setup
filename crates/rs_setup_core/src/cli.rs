//! The command line every installer understands. App updaters and CI use it to
//! run an installer unattended.
//!
//! [`Args`] is a [`clap::Parser`], so an app can add options of its own:
//!
//! ```
//! use clap::Parser;
//!
//! #[derive(Parser)]
//! struct MyArgs {
//!     #[command(flatten)]
//!     setup: rs_setup_core::cli::Args,
//!     /// Which updates to get
//!     #[arg(long)]
//!     channel: Option<String>,
//! }
//!
//! let args = MyArgs::try_parse_from(["setup", "--silent", "--channel", "beta"])?;
//! assert!(args.setup.silent);
//! # Ok::<(), clap::Error>(())
//! ```
//!
//! Use `try_parse`, not `parse`. The latter prints errors and exits, but an
//! installer on Windows usually has no terminal to print to. The shell's
//! `parse_args` shows them in a dialog.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::{Blocked, Decision, Error, Event, Observer, Options, Setup, os};

/// How long `--wait-pid` waits before it gives up.
const WAIT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq, Eq, clap::Parser)]
#[command(name = "setup", args_override_self = true)]
#[non_exhaustive]
pub struct Args {
    /// Show no window and ask no questions
    #[arg(long)]
    pub silent: bool,
    /// Uninstall the app
    #[arg(long)]
    pub uninstall: bool,
    /// Install the update the app has downloaded
    #[arg(long, conflicts_with = "uninstall")]
    pub update: bool,
    /// The app's own directory, all of which will be replaced
    #[arg(long, value_name = "PATH")]
    pub dir: Option<PathBuf>,
    /// Replace the directory even if it holds something else
    #[arg(long)]
    pub replace_unknown: bool,
    /// Replace a newer version
    #[arg(long)]
    pub allow_downgrade: bool,
    /// Add these components
    #[arg(long, value_name = "ID", value_delimiter = ',')]
    pub with: Vec<String>,
    /// Remove these components
    #[arg(long, value_name = "ID", value_delimiter = ',')]
    pub without: Vec<String>,
    /// Let this process exit before changing anything
    #[arg(long, value_name = "PID")]
    pub wait_pid: Option<u32>,
    /// Start the app when done, even if it could not be upgraded
    #[arg(long)]
    pub relaunch: bool,
    /// Append to this file what happens
    #[arg(long, value_name = "PATH")]
    pub log: Option<PathBuf>,
}

impl Args {
    pub fn options(&self) -> Options {
        let absolute = |dir: &PathBuf| std::path::absolute(dir).unwrap_or_else(|_| dir.clone());
        let with = self.with.iter().map(|id| (id.clone(), true));
        let without = self.without.iter().map(|id| (id.clone(), false));
        Options {
            components: BTreeMap::from_iter(with.chain(without)),
            install_dir: self.dir.as_ref().map(absolute),
            replace_unknown: self.replace_unknown,
            allow_downgrade: self.allow_downgrade,
            ..Default::default()
        }
    }

    /// Waits for the process `--wait-pid` names, if there is one.
    pub fn wait(&self) -> crate::Result<()> {
        let Some(pid) = self.wait_pid else {
            return Ok(());
        };
        let exited = os::current::wait_for_exit(pid, WAIT);
        match exited.map_err(Error::io(format!("process {pid}")))? {
            true => Ok(()),
            false => Err(Error::StillRunning(pid)),
        }
    }
}

/// The file `--log` names. Not being able to write to it stops nothing.
#[derive(Debug)]
pub struct Log {
    file: File,
    start: Instant,
    downloading: bool,
}

impl Log {
    pub fn open(path: &Path) -> crate::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path);
        Ok(Self {
            file: file.map_err(Error::io(path))?,
            start: Instant::now(),
            downloading: false,
        })
    }

    pub fn start(&mut self, setup: &Setup) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.unwrap_or_default().as_secs();
        let (name, version) = (setup.name(), setup.version());
        self.line(format_args!("{name} {version}, Unix time {now}"));
    }

    pub fn event(&mut self, event: &Event) {
        match event {
            Event::Fetching { total, .. } if !self.downloading => {
                self.downloading = true;
                self.line(format_args!("downloading {total} bytes"));
            }
            Event::Checking { .. } | Event::Fetching { .. } | Event::Progress { .. } => {}
            Event::File(path) => self.line(format_args!("unpacking {}", path.display())),
            Event::Action(id) => self.line(format_args!("running action {id}")),
            Event::Runtime(id) => self.line(format_args!("installing {id}")),
            Event::RestartNeeded(id) => {
                self.line(format_args!("{id} needs the computer to be restarted"));
            }
            Event::RollingBack => self.line("rolling back"),
            Event::Warning(warning) => self.line(format_args!("warning: {warning}")),
        }
    }

    pub fn blocked(&mut self, blocked: &Blocked) {
        let (path, by) = (blocked.path.display(), blocked.used_by.join(", "));
        self.line(format_args!("{path} is in use by [{by}]"));
    }

    pub fn finish<T>(&mut self, result: &crate::Result<T>) {
        match result {
            Ok(_) => self.line("succeeded"),
            Err(error) => self.line(format_args!("failed: {error}")),
        }
    }

    fn line(&mut self, text: impl Display) {
        let elapsed = self.start.elapsed().as_secs_f32();
        let _ = writeln!(self.file, "[{elapsed:8.3}] {text}");
    }
}

/// Writes down everything on its way to another observer.
pub(crate) struct Logged<'a> {
    pub(crate) log: Option<&'a mut Log>,
    pub(crate) inner: &'a mut dyn Observer,
}

impl Observer for Logged<'_> {
    fn on_event(&mut self, event: Event) {
        if let Some(log) = &mut self.log {
            log.event(&event);
        }
        self.inner.on_event(event);
    }

    fn on_blocked(&mut self, blocked: &Blocked) -> Decision {
        if let Some(log) = &mut self.log {
            log.blocked(blocked);
        }
        self.inner.on_blocked(blocked)
    }

    fn cancelled(&mut self) -> bool {
        self.inner.cancelled()
    }

    fn paused(&mut self) -> bool {
        self.inner.paused()
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;

    fn parse(args: &[&str]) -> Result<Args, clap::Error> {
        Args::try_parse_from(["setup"].iter().chain(args))
    }

    #[test]
    fn the_command_is_valid() {
        Args::command().debug_assert();
    }

    #[test]
    fn parses_what_an_updater_passes() {
        let args = parse(&["--silent", "--wait-pid", "42", "--relaunch"]).unwrap();
        assert!(args.silent && args.relaunch && !args.uninstall);
        assert_eq!(args.wait_pid, Some(42));
    }

    #[test]
    fn the_last_of_repeated_arguments_counts() {
        let args = parse(&["--silent", "--dir", "a", "--silent", "--dir=b"]).unwrap();
        assert!(args.silent);
        assert_eq!(args.dir, Some("b".into()));
    }

    #[test]
    fn components_can_be_listed_or_repeated() {
        let args = ["--with", "a,b", "--without", "c", "--with", "d"];
        let options = parse(&args).unwrap().options();
        let expected = [("a", true), ("b", true), ("c", false), ("d", true)];
        let expected = expected.map(|(id, wanted)| (id.to_owned(), wanted));
        assert_eq!(options.components, expected.into());
    }

    #[test]
    fn rejects_unknown_arguments() {
        for args in [&["--slient"][..], &["--dir"], &["file"]] {
            let error = parse(args).unwrap_err();
            assert!(error.use_stderr(), "{error}");
        }
    }

    #[test]
    fn an_app_can_add_its_own() {
        /// The app's own description
        #[derive(Parser)]
        #[command(name = "own")]
        struct Own {
            #[command(flatten)]
            setup: Args,
            #[arg(long)]
            channel: Option<String>,
        }
        let own = Own::try_parse_from(["own", "--channel", "beta", "--silent"]).unwrap();
        assert!(own.setup.silent);
        assert_eq!(own.channel.as_deref(), Some("beta"));

        let help = Own::try_parse_from(["own", "--help"]).err().unwrap();
        assert!(!help.use_stderr());
        let help = help.to_string();
        assert!(help.starts_with("The app's own description"), "{help}");
        assert!(help.contains("Usage: own"), "{help}");
        assert!(help.contains("--wait-pid <PID>"), "{help}");
    }
}
