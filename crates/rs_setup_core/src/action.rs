use std::fmt;
use std::path::Path;

use serde_json::Value;

/// A step of the installer's own, such as registering a driver.
///
/// What [`apply`](Self::apply) returns is kept in the receipt and handed to
/// [`revert`](Self::revert), possibly by a later version of the installer.
pub trait Action: fmt::Debug + Send + Sync {
    /// Identifies the action in receipts, so it must stay the same across versions.
    fn id(&self) -> &str;

    fn apply(&self, cx: &mut ActionCx<'_>) -> Result<Value, ActionError>;

    /// Undoes `apply`. It must succeed if there is nothing left to undo. After a
    /// crash inside `apply` there is no saved value, and `saved` is `Null`.
    fn revert(&self, cx: &mut ActionCx<'_>, saved: &Value) -> Result<(), ActionError>;
}

pub type ActionError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug)]
#[non_exhaustive]
pub struct ActionCx<'a> {
    pub install_dir: &'a Path,
}
