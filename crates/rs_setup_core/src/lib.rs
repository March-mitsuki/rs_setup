//! The UI-free install engine behind `rs_setup`.
//!
//! A run goes through three steps:
//!
//! 1. [`Setup::detect`] finds out what is installed now.
//! 2. [`Setup::plan`] works out what would change. It does not touch the system.
//! 3. [`Plan::execute`] makes the changes, reporting to an [`Observer`].
//!
//! The engine blocks, never opens a window and never asks the user anything
//! itself. Callers choose the thread and answer questions through [`Observer`].

mod action;
pub mod cli;
mod definition;
mod error;
mod event;
mod journal;
mod locations;
pub mod os;
mod path;
mod payload;
mod plan;
mod receipt;
mod setup;

pub use action::{Action, ActionCx, ActionError};
pub use definition::Definition;
pub use error::{Error, Result};
pub use event::{Blocked, Decision, Event, Observer, Silent};
pub use locations::Locations;
pub use path::{InvalidPath, RelPath};
pub use payload::{DirSource, Entry, EntryKind, Manifest, Payload, Source};
pub use plan::{Plan, Step};
pub use receipt::{ActionRecord, Receipt};
pub use setup::{Detected, Options, Setup};
