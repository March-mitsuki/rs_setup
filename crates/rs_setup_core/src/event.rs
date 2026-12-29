use std::path::PathBuf;

/// Follows a run and answers its questions.
pub trait Observer {
    fn on_event(&mut self, event: Event);

    /// Called when a file cannot be replaced or removed.
    fn on_blocked(&mut self, blocked: &Blocked) -> Decision;
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// Bytes unpacked so far, out of the plan's total.
    Progress { done: u64, total: u64 },
    /// The engine started working on this path.
    File(PathBuf),
    /// The engine started running this action.
    Action(String),
    /// A step failed and the changes made so far are being undone.
    RollingBack,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Blocked {
    pub path: PathBuf,
    /// Names of the programs using the file, where the system can tell.
    pub used_by: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Retry,
    /// Leave an outdated file for the next run. A file that has to be replaced
    /// cannot be deferred; for those this is the same as `Abort`.
    Defer,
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
