//! Carries out a run and undoes it.
//!
//! Failing and being killed are undone by the same code, which only looks at
//! the journal and at which directories exist. It can itself be killed and run
//! again.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{fs, thread};

use serde_json::Value;

use crate::journal::{Begin, Journal, Kind, Record};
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

    let begin = Begin {
        run: new_run(),
        kind: Kind::Install,
        install_dir: plan.install_dir.clone(),
        existed: plan.existed,
        parents: files::missing_parents(&plan.install_dir),
        previous: plan.previous.clone(),
    };
    sweep(setup, &plan.install_dir);
    let mut run = Run {
        journal: Journal::start(&setup.journal_path(), begin)?,
        setup,
        observer,
    };
    match run.install() {
        Ok(receipt) => run.finish_install(receipt),
        Err(cause) => Err(run.fail(cause)),
    }
}

pub(crate) fn uninstall(setup: &Setup, observer: &mut dyn Observer) -> Result<()> {
    let _lock = setup.lock()?;
    let previous = setup.receipt()?.ok_or(Error::NotInstalled)?;
    setup.check_actions(&previous)?;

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
}

impl Run<'_> {
    fn install(&mut self) -> Result<Receipt> {
        self.checkpoint()?;
        let begin = self.journal.begin.clone();
        let staging = self.staging();
        for dir in &begin.parents {
            fs::create_dir(dir).map_err(Error::io(dir))?;
            self.checkpoint()?;
        }
        unpack(&self.setup.payload, &staging, self.observer)?;
        self.checkpoint()?;

        self.journal.push(Record::Move)?;
        self.checkpoint()?;
        if begin.existed {
            self.rename(&begin.install_dir, &self.backup())?;
            self.checkpoint()?;
        }
        self.rename(&staging, &begin.install_dir)?;
        self.checkpoint()?;

        let setup = self.setup;
        let previous = begin.previous.as_ref();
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
        let receipt = Receipt {
            app_id: setup.definition.id.clone(),
            version: setup.version().clone(),
            install_dir: begin.install_dir,
            retired: retired.cloned().collect(),
            actions,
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
        self.clean_up(&self.backup());
        let removed = self.journal.remove();
        if let Err(error) = removed {
            self.observer.on_event(Event::Warning(error.to_string()));
        }
        Ok(receipt)
    }

    fn uninstall(&mut self, previous: &Receipt) -> Result<()> {
        self.checkpoint()?;
        for old in previous.actions.iter().chain(&previous.retired).rev() {
            self.journal.push(Record::Revert { id: old.id.clone() })?;
            self.checkpoint()?;
            self.revert(self.setup.action(&old.id)?, &old.saved, None)?;
            self.checkpoint()?;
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
        if let Some(previous) = &self.journal.begin.previous {
            files::remove_empty(&previous.parents);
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
        }
        self.clean_up(&staging);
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

    /// Asks the observer what to do for as long as something is in the way.
    fn rename(&mut self, from: &Path, to: &Path) -> Result<()> {
        let mut tries = 0;
        loop {
            let error = match fs::rename(from, to) {
                Ok(()) => return Ok(()),
                Err(e) if files::is_blocked(&e) => e,
                Err(e) => return Err(Error::io(from)(e)),
            };
            // Virus scanners open new files for a moment. Do not bother the user.
            tries += 1;
            if cfg!(windows) && tries % 20 != 0 {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            let blocked = Blocked {
                path: self.journal.begin.install_dir.clone(),
                used_by: Vec::new(),
            };
            drop(error);
            match self.observer.on_blocked(&blocked) {
                Decision::Retry => {}
                Decision::Abort => return Err(Error::InUse(blocked.path)),
            }
        }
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

    fn warn(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.observer.on_event(Event::Warning(error.to_string()));
        }
    }
}

fn new_run() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = now.unwrap_or_default().as_nanos();
    format!("{nanos:x}{:x}", std::process::id())
}

/// Removes what earlier runs could not. Nothing depends on it, so errors are
/// left for the next time.
fn sweep(setup: &Setup, install_dir: &Path) {
    let Some(entries) = install_dir.parent().and_then(|dir| fs::read_dir(dir).ok()) else {
        return;
    };
    for entry in entries.flatten() {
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
