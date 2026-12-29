//! The command line every installer understands. App updaters and CI use it to
//! run an installer unattended.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lexopt::{Arg, Parser, ValueExt};

use crate::{Blocked, Decision, Error, Event, Observer, Options, Setup, os};

/// How long `--wait-pid` waits before it gives up.
const WAIT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Args {
    /// `--silent`: show no window and ask no questions.
    pub silent: bool,
    /// `--uninstall`
    pub uninstall: bool,
    /// `--dir <path>`: the app's own directory, all of which will be replaced.
    pub dir: Option<PathBuf>,
    /// `--replace-unknown`: see [`Options::replace_unknown`].
    pub replace_unknown: bool,
    /// `--allow-downgrade`: see [`Options::allow_downgrade`].
    pub allow_downgrade: bool,
    /// `--wait-pid <pid>`: let this process exit before changing anything.
    pub wait_pid: Option<u32>,
    /// `--relaunch`: start the app when done, even if it could not be upgraded.
    pub relaunch: bool,
    /// `--log <path>`: append to this file what happens.
    pub log: Option<PathBuf>,
}

impl Args {
    pub fn from_env() -> Result<Self, lexopt::Error> {
        Self::parse(std::env::args_os().skip(1))
    }

    pub fn parse<I>(args: I) -> Result<Self, lexopt::Error>
    where
        I: IntoIterator,
        I::Item: Into<OsString>,
    {
        let mut parsed = Self::default();
        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let mut parser = Parser::from_args(args);
        while let Some(arg) = parser.next()? {
            match arg {
                Arg::Long("silent") => parsed.silent = true,
                Arg::Long("uninstall") => parsed.uninstall = true,
                Arg::Long("dir") => parsed.dir = Some(parser.value()?.into()),
                Arg::Long("replace-unknown") => parsed.replace_unknown = true,
                Arg::Long("allow-downgrade") => parsed.allow_downgrade = true,
                Arg::Long("wait-pid") => parsed.wait_pid = Some(parser.value()?.parse()?),
                Arg::Long("relaunch") => parsed.relaunch = true,
                Arg::Long("log") => parsed.log = Some(parser.value()?.into()),
                _ => return Err(arg.unexpected()),
            }
        }
        Ok(parsed)
    }

    pub fn options(&self) -> Options {
        let absolute = |dir: &PathBuf| std::path::absolute(dir).unwrap_or_else(|_| dir.clone());
        Options {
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
}

impl Log {
    pub fn open(path: &Path) -> crate::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path);
        Ok(Self {
            file: file.map_err(Error::io(path))?,
            start: Instant::now(),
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
            Event::Progress { .. } => {}
            Event::File(path) => self.line(format_args!("unpacking {}", path.display())),
            Event::Action(id) => self.line(format_args!("running action {id}")),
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_what_an_updater_passes() {
        let args = Args::parse(["--silent", "--wait-pid", "42", "--relaunch"]).unwrap();
        assert!(args.silent && args.relaunch && !args.uninstall);
        assert_eq!(args.wait_pid, Some(42));
    }

    #[test]
    fn rejects_unknown_arguments() {
        assert!(Args::parse(["--slient"]).is_err());
        assert!(Args::parse(["--dir"]).is_err());
    }
}
