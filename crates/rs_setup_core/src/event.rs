use std::path::PathBuf;

/// Follows a run and answers its questions.
pub trait Observer {
    fn on_event(&mut self, event: Event);

    /// Called when the install directory cannot be replaced or removed, or when
    /// the app is still running.
    fn on_blocked(&mut self, blocked: &Blocked) -> Decision;

    /// Called before and after every change. Returning `true` stops the run and
    /// undoes it, unless it has already succeeded.
    fn cancelled(&mut self) -> bool {
        false
    }

    /// Whether downloading should wait. Nothing else can be paused.
    fn paused(&mut self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// Bytes of the installed files read so far, to find out what to download.
    Checking { done: u64, total: u64 },
    /// Bytes downloaded so far, out of [`Fetch::size`](crate::Fetch::size). It
    /// can go down a little if the connection breaks.
    Fetching { done: u64, total: u64 },
    /// Bytes unpacked so far, out of the plan's total.
    Progress { done: u64, total: u64 },
    /// The engine started unpacking this file.
    File(PathBuf),
    /// The engine started applying or reverting this action.
    Action(String),
    /// The engine started installing this runtime.
    Runtime(String),
    /// This runtime only works after the computer was restarted. Nothing
    /// restarts it.
    RestartNeeded(String),
    /// The run failed and the changes made so far are being undone.
    RollingBack,
    /// The run succeeded, but something could not be cleaned up. The next run
    /// tries again.
    Warning(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Blocked {
    pub path: PathBuf,
    /// Names of the programs in the way, where the system can tell.
    pub used_by: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Retry,
    /// Stop and undo what was done.
    Abort,
}

/// Ignores events and aborts when blocked. Used for unattended runs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Silent;

impl Observer for Silent {
    fn on_event(&mut self, _event: Event) {}

    fn on_blocked(&mut self, _blocked: &Blocked) -> Decision {
        Decision::Abort
    }
}
