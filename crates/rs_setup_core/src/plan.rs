use std::collections::HashSet;
use std::path::PathBuf;

use crate::{Entry, Error, Manifest, Observer, Receipt, RelPath, Result, Setup};

/// What a run would change. Making a plan does not touch the system, so a UI
/// can show it before asking the user to go ahead.
#[derive(Debug)]
pub struct Plan<'a> {
    #[allow(dead_code)] // Used once `execute` is implemented.
    pub(crate) setup: &'a Setup,
    pub install_dir: PathBuf,
    pub steps: Vec<Step>,
    /// Total size of the files to write, in bytes.
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// Create or replace this entry. A file that already has the right content
    /// is left alone, even if it is in use.
    Write(Entry),
    /// Revert an action the previous version applied and this one does not have.
    RevertAction(String),
    /// Run the action with this id.
    ApplyAction(String),
    /// Remove a path the previous version installed and this one does not have.
    /// Directories are removed only if they are empty.
    Remove(RelPath),
}

impl Plan<'_> {
    /// Makes the changes. If a step fails, everything done so far is undone
    /// before the error is returned.
    pub fn execute(&self, observer: &mut dyn Observer) -> Result<Receipt> {
        let _ = observer;
        Err(Error::NotImplemented("executing a plan"))
    }
}

pub(crate) fn steps(
    manifest: &Manifest,
    actions: &[&str],
    previous: Option<&Receipt>,
) -> Vec<Step> {
    let mut steps: Vec<_> = manifest.entries.iter().cloned().map(Step::Write).collect();

    if let Some(previous) = previous {
        let dropped = previous.actions.iter().rev();
        let dropped = dropped.filter(|record| !actions.contains(&record.id.as_str()));
        steps.extend(dropped.map(|record| Step::RevertAction(record.id.clone())));
    }

    steps.extend(actions.iter().map(|id| Step::ApplyAction(id.to_string())));

    // Last, once nothing uses the old files any more, and children before parents.
    if let Some(previous) = previous {
        let kept: HashSet<_> = manifest.entries.iter().map(|entry| &entry.path).collect();
        let stale = previous.paths.iter().rev();
        let stale = stale.filter(|path| !kept.contains(path));
        steps.extend(stale.cloned().map(Step::Remove));
    }
    steps
}
