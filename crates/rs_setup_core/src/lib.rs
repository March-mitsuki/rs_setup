//! The UI-free install engine behind `rs_setup`.
//!
//! A run goes through these steps:
//!
//! 1. [`Setup::recover`] deals with an earlier run that was killed.
//! 2. [`Setup::detect`] finds out what is installed now.
//! 3. [`Setup::plan`] works out what would change. It does not touch the system.
//! 4. [`Plan::fetch`] finds out what to download, which the caller then does. An
//!    installer that contains the app skips this.
//! 5. [`Plan::execute`] makes the changes, reporting to an [`Observer`].
//!
//! **The install directory is replaced as a whole.** Upgrading, repairing and
//! uninstalling delete everything in it, so apps have to keep their data
//! elsewhere.
//!
//! The engine blocks, never opens a window and never asks the user anything
//! itself. Callers choose the thread and answer questions through [`Observer`].

mod action;
mod cache;
pub mod chunk;
pub mod cli;
mod definition;
mod engine;
mod error;
mod event;
mod fetch;
mod files;
mod installed;
mod journal;
mod locations;
mod lock;
pub mod os;
pub mod pack;
mod path;
mod payload;
mod plan;
mod receipt;
pub mod release;
mod runtime;
mod scan;
mod setup;
mod system;
mod unpack;
mod update;

pub use action::{Action, ActionCx, ActionError};
pub use definition::Definition;
pub use error::{Error, Result};
pub use event::{Blocked, Decision, Event, Observer, Silent};
pub use fetch::{Download, Fetch, Fetcher, Request, RequestSource};
pub use locations::Locations;
pub use path::{InvalidPath, RelPath};
pub use payload::{Component, Components, DirSource, Entry, EntryKind, Manifest, Payload, Source};
pub use plan::{Conflict, Plan, PlanKind};
pub use receipt::{ActionRecord, Receipt};
pub use release::{PublicKey, Release};
pub use runtime::Runtime;
pub use setup::{Detected, Options, Setup};
pub use update::Update;
