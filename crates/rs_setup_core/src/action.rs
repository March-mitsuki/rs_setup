use std::fmt;
use std::path::Path;

use serde_json::Value;

/// A step of the installer's own, such as registering a driver.
///
/// What [`apply`](Self::apply) returns is kept in the receipt and handed back
/// later, possibly to a newer version of the installer.
///
/// Both methods may run again after they were interrupted, so doing the same
/// thing twice must be safe.
pub trait Action: fmt::Debug + Send + Sync {
    /// Identifies the action in receipts, so it must stay the same across versions.
    fn id(&self) -> &str;

    /// Runs with the new version's files in place. `previous` is what the
    /// installed version returned, if it applied this action.
    fn apply(&self, cx: &ActionCx<'_>, previous: Option<&Value>) -> Result<Value, ActionError>;

    /// Goes back to the state `previous` describes, or to never having been
    /// applied if it is `None`.
    ///
    /// `saved` is what `apply` returned, or `Null` if it did not get to return.
    /// The install directory holds the version being installed or uninstalled.
    fn revert(
        &self,
        cx: &ActionCx<'_>,
        saved: &Value,
        previous: Option<&Value>,
    ) -> Result<(), ActionError>;
}

pub type ActionError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ActionCx<'a> {
    pub install_dir: &'a Path,
}
