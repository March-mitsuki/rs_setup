//! The command line every installer understands. App updaters and CI use it to
//! run an installer unattended.

use std::ffi::OsString;
use std::path::PathBuf;

use lexopt::{Arg, Parser, ValueExt};

use crate::Options;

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
    /// `--relaunch`: start the app when done.
    pub relaunch: bool,
    /// `--log <path>`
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
        }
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
