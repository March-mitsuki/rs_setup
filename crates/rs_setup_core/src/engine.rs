//! Carries out a run and undoes it.
//!
//! Failing and being killed are undone by the same code, which only looks at
//! the journal and at which directories exist. It can itself be killed and run
//! again.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs, io, thread};

use serde_json::Value;

use crate::cache::Cache;
use crate::journal::{Begin, Journal, Kind, Record};
use crate::os::{self, Installation};
use crate::setup::Contents;
use crate::system::{Content, Place, SystemItem};
use crate::unpack::unpack;
use crate::{
    Action, ActionCx, ActionRecord, Blocked, Decision, Error, Event, Observer, Plan, Receipt,
    Result, Setup, files,
};

pub(crate) fn install(plan: &Plan<'_>, observer: &mut dyn Observer) -> Result<Receipt> {
    if let Some(conflict) = plan.conflicts.first() {
        return Err(Error::Conflict(conflict.clone()));
    }
    let setup = plan.setup;
    let _lock = setup.lock()?;
    let now = setup.plan(&plan.options)?;
    if (&now.previous, now.existed, &now.conflicts)
        != (&plan.previous, plan.existed, &plan.conflicts)
    {
        return Err(Error::OutdatedPlan);
    }
    let cache = match setup.contents {
        Contents::Release(_) => Some(Cache::open(setup.cache_dir())?),
        Contents::Payload(_) => old_cache(setup),
    };

    let begin = Begin {
        run: new_run(),
        kind: Kind::Install,
        install_dir: plan.install_dir.clone(),
        existed: plan.existed,
        parents: files::missing_parents(&plan.install_dir),
        previous: plan.previous.clone(),
    };
    leave(&[&plan.install_dir]);
    sweep(setup, &plan.install_dir);
    let mut run = Run {
        journal: Journal::start(&setup.journal_path(), begin)?,
        setup,
        observer,
        cache,
    };
    match run.install(plan) {
        Ok(receipt) => run.finish_install(receipt),
        Err(cause) => Err(run.fail(cause)),
    }
}

pub(crate) fn uninstall(setup: &Setup, observer: &mut dyn Observer) -> Result<()> {
    let _lock = setup.lock()?;
    let previous = setup.receipt()?.ok_or(Error::NotInstalled)?;
    setup.check_actions(&previous)?;
    leave(&[&previous.install_dir, &setup.state_dir()]);

    let begin = Begin {
        run: new_run(),
        kind: Kind::Uninstall,
        install_dir: previous.install_dir.clone(),
        existed: files::exists(&previous.install_dir),
        parents: Vec::new(),
        previous: Some(previous.clone()),
    };
    sweep(setup, &previous.install_dir);
    let mut run = Run {
        journal: Journal::start(&setup.journal_path(), begin)?,
        setup,
        observer,
        cache: old_cache(setup),
    };
    match run.uninstall(&previous) {
        Ok(()) => run.finish_uninstall(),
        Err(cause) => Err(run.fail(cause)),
    }
}

/// Returns whether there was anything to recover from.
pub(crate) fn recover(setup: &Setup, observer: &mut dyn Observer) -> Result<bool> {
    if !setup.journal_path().exists() {
        return Ok(false);
    }
    let _lock = setup.lock()?;
    let Some(journal) = Journal::load(&setup.journal_path())? else {
        return Ok(true);
    };
    let receipt = Receipt::load(&setup.receipt_path())?;
    let mut run = Run {
        journal,
        setup,
        observer,
        cache: old_cache(setup),
    };
    match (run.journal.begin.kind, receipt) {
        (Kind::Install, Some(receipt)) if receipt.run == run.journal.begin.run => {
            run.finish_install(receipt)?;
        }
        (Kind::Uninstall, None) => run.finish_uninstall()?,
        _ => {
            run.undo()?;
            run.journal.remove()?;
        }
    }
    Ok(true)
}

struct Run<'a> {
    setup: &'a Setup,
    observer: &'a mut dyn Observer,
    journal: Journal,
    cache: Option<Cache>,
}

impl Run<'_> {
    fn install(&mut self, plan: &Plan<'_>) -> Result<Receipt> {
        self.checkpoint()?;
        let begin = self.journal.begin.clone();
        let staging = self.staging();
        for dir in &begin.parents {
            fs::create_dir(dir).map_err(Error::io(dir))?;
            self.checkpoint()?;
        }
        let setup = self.setup;
        let manifest = setup.manifest();
        let uninstaller = setup.uninstaller_path(&begin.run);
        unpack(
            &setup.contents,
            &plan.components,
            self.cache.as_ref(),
            &begin.install_dir,
            &staging,
            &uninstaller,
            self.observer,
        )?;
        os::current::check(&setup.definition, &staging)?;
        self.checkpoint()?;
        for runtime in setup.missing_runtimes() {
            let cache = self.cache.as_ref().ok_or(Error::NotFetched)?;
            runtime.run(&cache.runtime_path(runtime), self.observer)?;
            self.checkpoint()?;
        }

        if begin.existed {
            self.wait_until_closed()?;
        }
        self.replace(&staging)?;

        let previous = begin.previous.as_ref();
        let installation = Installation {
            definition: &setup.definition,
            manifest,
            options: &plan.options,
            size: plan.size,
            previous,
            install_dir: &begin.install_dir,
            uninstaller: manifest.uninstaller.as_ref().map(|_| &*uninstaller),
        };
        let system = os::current::system_items(&installation, &setup.locations)?;
        let old = previous.into_iter().flat_map(|p| &p.system);
        for old in old.filter(|old| system.iter().all(|new| new.place != old.place)) {
            self.remove_item(old)?;
        }
        for item in &system {
            let before = self.read(&item.place)?;
            self.change(&item.place, before, Some(&item.content))?;
        }

        let mut actions = Vec::new();
        for action in setup.actions() {
            let id = action.id().to_owned();
            self.journal.push(Record::Apply { id: id.clone() })?;
            self.checkpoint()?;
            let saved = self.apply(action, previous.and_then(|p| p.saved(&id)))?;
            self.checkpoint()?;
            self.journal.push(Record::Applied {
                id: id.clone(),
                saved: saved.clone(),
            })?;
            self.checkpoint()?;
            actions.push(ActionRecord { id, saved });
        }

        let mut parents = previous.map(|p| p.parents.clone()).unwrap_or_default();
        // Not those of a directory that is gone, unless they lead here too.
        parents.retain(|dir| begin.install_dir.starts_with(dir) && !begin.parents.contains(dir));
        parents.extend(begin.parents);
        let old = previous
            .into_iter()
            .flat_map(|p| p.actions.iter().chain(&p.retired));
        let retired = old.filter(|old| actions.iter().all(|new| new.id != old.id));
        #[cfg(windows)]
        let declined_shortcuts = os::windows::shortcuts(&installation).1;
        let receipt = Receipt {
            app_id: setup.definition.id.clone(),
            version: setup.version().clone(),
            install_dir: begin.install_dir,
            retired: retired.cloned().collect(),
            actions,
            system,
            components: plan.components.clone(),
            #[cfg(windows)]
            declined_shortcuts,
            parents,
            run: begin.run,
        };
        receipt.save(&setup.receipt_path())?;
        Ok(receipt)
    }

    /// The installation has succeeded. Nothing that fails here can change that.
    fn finish_install(mut self, mut receipt: Receipt) -> Result<Receipt> {
        self.pass();
        for old in receipt.retired.clone().into_iter().rev() {
            let result = self.setup.action(&old.id);
            let result = result.and_then(|action| self.revert(action, &old.saved, None));
            let result = result.and_then(|()| {
                receipt.retired.retain(|record| record.id != old.id);
                receipt.save(&self.setup.receipt_path())
            });
            self.warn(result);
            self.pass();
        }
        self.clean_up(&self.staging());
        self.clean_up(&self.backup());
        self.remove_uninstallers(Some(&receipt.run));
        self.clear_cache();
        self.notify(&receipt.install_dir);
        let removed = self.journal.remove();
        if let Err(error) = removed {
            self.observer.on_event(Event::Warning(error.to_string()));
        }
        Ok(receipt)
    }

    fn uninstall(&mut self, previous: &Receipt) -> Result<()> {
        self.checkpoint()?;
        self.wait_until_closed()?;
        for old in previous.actions.iter().chain(&previous.retired).rev() {
            self.journal.push(Record::Revert { id: old.id.clone() })?;
            self.checkpoint()?;
            self.revert(self.setup.action(&old.id)?, &old.saved, None)?;
            self.checkpoint()?;
        }
        for item in &previous.system {
            self.remove_item(item)?;
        }
        self.journal.push(Record::Move)?;
        self.checkpoint()?;
        if self.journal.begin.existed {
            self.rename(&previous.install_dir, &self.backup())?;
            self.checkpoint()?;
        }
        let path = self.setup.receipt_path();
        fs::remove_file(&path).map_err(Error::io(&path))?;
        files::sync_dir(path.parent().unwrap_or(&path));
        Ok(())
    }

    fn finish_uninstall(mut self) -> Result<()> {
        self.pass();
        self.clean_up(&self.backup());
        self.remove_uninstallers(None);
        self.clear_cache();
        if let Some(previous) = &self.journal.begin.previous {
            files::remove_empty(&previous.parents);
            self.notify(&previous.install_dir);
        }
        self.journal.remove()
    }

    fn fail(mut self, cause: Error) -> Error {
        self.observer.on_event(Event::RollingBack);
        match self.undo().and_then(|()| self.journal.remove()) {
            Ok(()) => cause,
            Err(rollback) => Error::RollbackFailed {
                cause: Box::new(cause),
                rollback: Box::new(rollback),
            },
        }
    }

    /// Restores the state from before the run. Leaves the journal in place, so
    /// that it can be repeated if it fails or is killed.
    fn undo(&mut self) -> Result<()> {
        self.pass();
        match self.journal.begin.kind {
            Kind::Install => self.undo_install(),
            Kind::Uninstall => self.undo_uninstall(),
        }
    }

    fn undo_install(&mut self) -> Result<()> {
        let begin = self.journal.begin.clone();
        let records = self.journal.records.clone();
        for record in records.iter().rev() {
            if let Record::Change { place, before } = record {
                self.write(place, before.as_ref())?;
            }
            let Record::Apply { id } = record else {
                continue;
            };
            let saved = records.iter().find_map(|record| match record {
                Record::Applied { id: applied, saved } if applied == id => Some(saved),
                _ => None,
            });
            let previous = begin.previous.as_ref().and_then(|p| p.saved(id));
            let action = self.setup.action(id)?;
            self.revert(action, saved.unwrap_or(&Value::Null), previous)?;
            self.pass();
        }

        let (staging, backup) = (self.staging(), self.backup());
        if records.contains(&Record::Move) {
            // The new directory was in place if the staging directory is gone.
            // With an old one, only its backup tells that it was not restored yet.
            let undone = begin.existed && !files::exists(&backup);
            if !undone && !files::exists(&staging) && files::exists(&begin.install_dir) {
                self.rename(&begin.install_dir, &staging)?;
                self.pass();
            }
            if files::exists(&backup) {
                self.rename(&backup, &begin.install_dir)?;
                self.pass();
            }
        } else {
            #[cfg(target_os = "macos")]
            self.undo_swap(&records, &staging)?;
        }
        self.clean_up(&staging);
        self.clean_up(&self.setup.uninstaller_path(&begin.run));
        files::remove_empty(&begin.parents);
        self.pass();
        Ok(())
    }

    fn undo_uninstall(&mut self) -> Result<()> {
        let begin = self.journal.begin.clone();
        if files::exists(&self.backup()) {
            self.rename(&self.backup(), &begin.install_dir)?;
            self.pass();
        }
        let path = self.setup.receipt_path();
        let Some(mut receipt) = Receipt::load(&path)? else {
            return Err(Error::NotInstalled);
        };
        for record in self.journal.records.clone().iter().rev() {
            if let Record::Change { place, before } = record {
                self.write(place, before.as_ref())?;
            }
            let Record::Revert { id } = record else {
                continue;
            };
            let saved = self.apply(self.setup.action(id)?, receipt.saved(id))?;
            let mut records = receipt.actions.iter_mut().chain(&mut receipt.retired);
            if let Some(record) = records.find(|record| record.id == *id) {
                record.saved = saved;
            }
            receipt.save(&path)?;
            self.pass();
        }
        Ok(())
    }

    fn staging(&self) -> PathBuf {
        self.sibling("new")
    }

    fn backup(&self) -> PathBuf {
        self.sibling("old")
    }

    /// Next to the install directory, so that moving it is a rename.
    fn sibling(&self, suffix: &str) -> PathBuf {
        let Begin {
            install_dir, run, ..
        } = &self.journal.begin;
        let id = &self.setup.definition.id;
        install_dir.with_file_name(format!(".{id}.{run}.{suffix}"))
    }

    fn apply(&mut self, action: &dyn Action, previous: Option<&Value>) -> Result<Value> {
        self.observer.on_event(Event::Action(action.id().into()));
        let install_dir = &self.journal.begin.install_dir;
        let result = action.apply(&ActionCx { install_dir }, previous);
        result.map_err(|source| Error::Action {
            id: action.id().into(),
            source,
        })
    }

    fn revert(
        &mut self,
        action: &dyn Action,
        saved: &Value,
        previous: Option<&Value>,
    ) -> Result<()> {
        self.observer.on_event(Event::Action(action.id().into()));
        let install_dir = &self.journal.begin.install_dir;
        let result = action.revert(&ActionCx { install_dir }, saved, previous);
        result.map_err(|source| Error::Action {
            id: action.id().into(),
            source,
        })
    }

    /// Puts the new directory into place.
    fn replace(&mut self, staging: &Path) -> Result<()> {
        let install_dir = self.journal.begin.install_dir.clone();
        #[cfg(target_os = "macos")]
        if self.journal.begin.existed {
            let new = files::inode(staging).map_err(Error::io(staging))?;
            self.journal.push(Record::Swap { new })?;
            self.checkpoint()?;
            let mut swapped = false;
            self.unblock(|| {
                swapped = files::swap(staging, &install_dir)?;
                Ok(())
            })?;
            self.checkpoint()?;
            if swapped {
                return Ok(());
            }
        }
        self.journal.push(Record::Move)?;
        self.checkpoint()?;
        if self.journal.begin.existed {
            self.rename(&install_dir, &self.backup())?;
            self.checkpoint()?;
        }
        self.rename(staging, &install_dir)?;
        self.checkpoint()
    }

    #[cfg(target_os = "macos")]
    fn undo_swap(&mut self, records: &[Record], staging: &Path) -> Result<()> {
        let install_dir = self.journal.begin.install_dir.clone();
        let mut swaps = records.iter().filter_map(|record| match record {
            Record::Swap { new } => Some(*new),
            _ => None,
        });
        let new_is_in_place =
            |new| files::exists(staging) && files::inode(&install_dir).ok() == Some(new);
        if swaps.next().is_some_and(new_is_in_place) {
            self.unblock(|| files::swap(staging, &install_dir).map(drop))?;
            self.pass();
        }
        Ok(())
    }

    fn read(&self, place: &Place) -> Result<Option<Content>> {
        place.read().map_err(Error::io(place.path()))
    }

    fn write(&mut self, place: &Place, content: Option<&Content>) -> Result<()> {
        place.write(content).map_err(Error::io(place.path()))?;
        self.pass();
        Ok(())
    }

    /// Changes something elsewhere in the system. `before` is what is there now.
    fn change(
        &mut self,
        place: &Place,
        before: Option<Content>,
        after: Option<&Content>,
    ) -> Result<()> {
        self.journal.push(Record::Change {
            place: place.clone(),
            before,
        })?;
        self.checkpoint()?;
        place.write(after).map_err(Error::io(place.path()))?;
        self.checkpoint()
    }

    fn remove_item(&mut self, item: &SystemItem) -> Result<()> {
        match self.read(&item.place)? {
            Some(now) if !item.taken_over(&now) => self.change(&item.place, Some(now), None),
            _ => Ok(()),
        }
    }

    fn remove_uninstallers(&mut self, keep: Option<&str>) {
        let keep = keep.map(|run| self.setup.uninstaller_path(run));
        for path in self.setup.uninstallers() {
            if Some(&path) == keep.as_ref() {
                continue;
            }
            let mut result = files::remove(&path);
            if result.is_err() && env::current_exe().is_ok_and(|exe| is_same(&exe, &path)) {
                // Windows cannot delete a running program, but it can move one.
                let run = &self.journal.begin.run;
                let suffix = env::consts::EXE_SUFFIX;
                let temporary = env::temp_dir().join(format!("rs_setup_{run}{suffix}"));
                result = fs::rename(&path, temporary).or_else(|_| {
                    // The temporary directory is on another disk.
                    let id = &self.setup.definition.id;
                    let state = &self.setup.locations.state;
                    fs::rename(&path, state.join(format!(".{id}.{run}.old")))
                });
            }
            self.warn(result.map_err(Error::io(path)));
        }
        self.pass();
    }

    /// Asks the observer for as long as the app is running.
    fn wait_until_closed(&mut self) -> Result<()> {
        let install_dir = self.journal.begin.install_dir.clone();
        for tries in 1.. {
            let used_by = os::current::running_in(&install_dir);
            if used_by.is_empty() {
                break;
            }
            // Programs that belong to the app may need a moment to exit after it.
            if tries % 20 != 0 {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            self.ask(used_by)?;
            self.checkpoint()?;
        }
        Ok(())
    }

    fn ask(&mut self, used_by: Vec<String>) -> Result<()> {
        let path = self.journal.begin.install_dir.clone();
        let blocked = Blocked { path, used_by };
        match self.observer.on_blocked(&blocked) {
            Decision::Retry => Ok(()),
            Decision::Abort => Err(Error::InUse(blocked.path)),
        }
    }

    fn rename(&mut self, from: &Path, to: &Path) -> Result<()> {
        self.unblock(|| fs::rename(from, to))
    }

    /// Asks the observer what to do for as long as something is in the way.
    fn unblock(&mut self, mut change: impl FnMut() -> io::Result<()>) -> Result<()> {
        let install_dir = self.journal.begin.install_dir.clone();
        for tries in 1.. {
            match change() {
                Ok(()) => break,
                Err(e) if files::is_blocked(&e) => {}
                Err(e) => return Err(Error::io(install_dir)(e)),
            }
            // Virus scanners open new files for a moment. Do not bother the user.
            if cfg!(windows) && tries % 20 != 0 {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            self.ask(os::current::users_of(&install_dir))?;
        }
        Ok(())
    }

    /// A point where the run can be cancelled.
    fn checkpoint(&mut self) -> Result<()> {
        if self.observer.cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    /// Like `checkpoint`, for when it is too late to cancel.
    fn pass(&mut self) {
        self.observer.cancelled();
    }

    fn clean_up(&mut self, path: &Path) {
        let result = files::remove(path).map_err(Error::io(path));
        self.warn(result);
        self.pass();
    }

    /// Whatever was fetched was for the version that was installed before.
    fn clear_cache(&mut self) {
        if let Some(cache) = self.cache.take() {
            for path in cache.contents() {
                // Windows cannot delete the installer of an update while it runs.
                // The next run will.
                if !(cfg!(windows) && is_running_in(&path)) {
                    self.clean_up(&path);
                }
            }
        }
    }

    fn notify(&self, install_dir: &Path) {
        // macOS has no use for a plain directory.
        let useful = !cfg!(target_os = "macos") || self.setup.definition.is_app_bundle();
        if self.setup.locations.notify && useful {
            os::current::notify(install_dir);
        }
    }

    fn warn(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.observer.on_event(Event::Warning(error.to_string()));
        }
    }
}

/// What was fetched earlier, unless it is still being fetched.
fn old_cache(setup: &Setup) -> Option<Cache> {
    let dir = setup.cache_dir();
    dir.exists().then(|| Cache::open(dir).ok()).flatten()
}

fn new_run() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = now.unwrap_or_default().as_nanos();
    format!("{nanos:x}{:x}", std::process::id())
}

/// Moves out of directories that are about to be moved or deleted. Windows cannot
/// do that with the current directory of a running program.
fn leave(dirs: &[&Path]) {
    let inside = |current: PathBuf| dirs.iter().any(|dir| current.starts_with(dir));
    if cfg!(windows) && env::current_dir().is_ok_and(inside) {
        let _ = env::set_current_dir(env::temp_dir());
    }
}

/// Whether this program was started from `dir`.
fn is_running_in(dir: &Path) -> bool {
    env::current_exe().is_ok_and(|exe| exe.ancestors().any(|parent| is_same(parent, dir)))
}

fn is_same(a: &Path, b: &Path) -> bool {
    same_file::is_same_file(a, b).unwrap_or(false)
}

/// Removes what earlier runs could not. Nothing depends on it, so errors are
/// left for the next time.
fn sweep(setup: &Setup, install_dir: &Path) {
    let dirs = [install_dir.parent(), Some(&*setup.locations.state)];
    let entries = dirs
        .into_iter()
        .flatten()
        .filter_map(|dir| fs::read_dir(dir).ok());
    for entry in entries.flatten().flatten() {
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(|name| {
            let run = name.strip_prefix(&format!(".{}.", setup.definition.id));
            let run = run.and_then(|r| r.strip_suffix(".new").or(r.strip_suffix(".old")));
            run.is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_hexdigit()))
        });
        if ours {
            let _ = files::remove(&entry.path());
        }
    }
}
