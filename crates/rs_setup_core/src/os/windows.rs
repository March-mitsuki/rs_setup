//! Windows only. Planned: writing shortcuts, the "Installed apps" entry and URL
//! schemes, finding who is using a file, and running a command elevated.

use crate::Definition;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    StartMenu,
    Desktop,
}

#[derive(Debug, Default)]
pub(crate) struct Settings {
    #[allow(dead_code)] // Used once shortcuts are implemented.
    pub(crate) shortcuts: Vec<Shortcut>,
}

pub trait DefinitionExt {
    /// Adds a shortcut to the app's executable.
    fn shortcut(self, shortcut: Shortcut) -> Self;
}

impl DefinitionExt for Definition {
    fn shortcut(mut self, shortcut: Shortcut) -> Self {
        self.windows.shortcuts.push(shortcut);
        self
    }
}
