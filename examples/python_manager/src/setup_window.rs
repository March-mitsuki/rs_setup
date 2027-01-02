//! The installer's window. It only uses the engine, not the ready-made shell: there is
//! one page with one button, and everything happens in place.

use std::sync::Arc;

use egui::{Align, Layout, Ui, ViewportCommand};
use egui_component::components::checkbox::Checkbox;
use rs_setup::cli::Args;
use rs_setup::{Conflict, Observer, Options, PlanKind, Setup};

use crate::text::Text;
use crate::widgets::{danger, dim, heading, label, outline, path, primary, progress, row, with};
use crate::worker::Worker;
use crate::{Installed, Pythons, Result};

const MARGIN: f32 = 28.0;

pub struct SetupWindow {
    setup: Arc<Setup>,
    pythons: Arc<Pythons>,
    args: Args,
    options: Options,
    text: &'static Text,
    uninstalling: bool,
    /// The ones to ask about, when uninstalling.
    installed: Vec<Installed>,
    delete_pythons: bool,
    state: State,
}

enum State {
    Asking { error: Option<String> },
    Running(Worker),
    Done,
}

/// Uninstalls the manager, and the Pythons too if `delete_pythons` is set. They are
/// first, so that the manager is still there to try again if one of them is in use.
pub fn uninstall(
    setup: &Setup,
    pythons: &Pythons,
    args: &Args,
    delete_pythons: bool,
    observer: &mut dyn Observer,
) -> Result<()> {
    args.wait()?;
    if delete_pythons {
        pythons.uninstall_all(observer)?;
    }
    setup.run(args, observer)?;
    pythons.home().clean();
    Ok(())
}

impl SetupWindow {
    pub fn new(
        setup: Setup,
        pythons: Pythons,
        args: Args,
        delete_pythons: bool,
        text: &'static Text,
    ) -> Self {
        let uninstalling = setup.uninstalls(&args);
        // If this fails, uninstalling says why.
        let installed = match uninstalling {
            true => pythons.installed().unwrap_or_default(),
            false => Vec::new(),
        };
        Self {
            options: args.options(),
            setup: Arc::new(setup),
            pythons: Arc::new(pythons),
            args,
            text,
            uninstalling,
            installed,
            delete_pythons,
            state: State::Asking { error: None },
        }
    }

    /// Draws one frame.
    pub fn show(&mut self, ui: &mut Ui) {
        if let State::Running(worker) = &mut self.state {
            if let Some(result) = worker.update() {
                self.state = match result {
                    Ok(()) => State::Done,
                    Err(error) => State::Asking {
                        error: (!error.is_cancelled()).then(|| error.to_string()),
                    },
                };
            } else if ui.input(|i| i.viewport().close_requested()) {
                ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
                worker.cancel();
            }
        }
        let frame = egui::Frame::central_panel(ui.style()).inner_margin(MARGIN);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let text = self.text;
            heading(ui, self.setup.name());
            dim(ui, self.setup.version().to_string());
            ui.add_space(16.0);
            match &mut self.state {
                State::Running(worker) => {
                    let changing = match self.uninstalling {
                        true => text.uninstalling,
                        false => text.installing,
                    };
                    progress(ui, text, worker, changing);
                }
                State::Done => self.done(ui),
                State::Asking { .. } if self.uninstalling => self.ask_to_uninstall(ui),
                State::Asking { .. } => self.ask_to_install(ui),
            }
        });
    }

    fn ask_to_install(&mut self, ui: &mut Ui) {
        let text = self.text;
        label(ui, text.setup_hint);
        self.error(ui);
        // The system may have changed since the last frame, and this is quick.
        let plan = match self.setup.plan(&self.options) {
            Ok(plan) => plan,
            Err(error) => {
                ui.add_space(12.0);
                dim(ui, error.to_string());
                return;
            }
        };
        let detected = self.setup.detect().ok();
        let installed = detected.as_ref().and_then(|detected| detected.receipt());
        let button = match (plan.kind, installed.map(|receipt| &receipt.version)) {
            (PlanKind::Upgrade, Some(version)) => with(text.setup_upgrade, version),
            (PlanKind::Repair | PlanKind::Modify, _) => text.setup_repair.into(),
            _ => text.install.into(),
        };
        ui.add_space(16.0);
        label(ui, text.setup_location);
        row(
            ui,
            |ui| path(ui, &plan.install_dir),
            |ui| {
                // What is installed stays where it is.
                if installed.is_none() && outline(ui, text.setup_change, true) {
                    let dialog = rfd::FileDialog::new();
                    if let Some(parent) = dialog.pick_folder() {
                        self.options.install_dir = Some(self.setup.install_dir_in(&parent));
                    }
                }
            },
        );
        let mut can_start = true;
        for conflict in &plan.conflicts {
            ui.add_space(8.0);
            let (question, agreed) = match conflict {
                Conflict::UnknownDirectory(_) => (
                    text.setup_replace.to_owned(),
                    &mut self.options.replace_unknown,
                ),
                Conflict::Downgrade(version) => (
                    with(text.setup_downgrade, version),
                    &mut self.options.allow_downgrade,
                ),
                other => {
                    dim(ui, other.to_string());
                    can_start = false;
                    continue;
                }
            };
            ui.add(Checkbox::new(agreed, question));
            can_start &= *agreed;
        }
        let clicked = bottom(ui, |ui| primary(ui, button, can_start));
        if clicked {
            let (setup, args) = (self.setup.clone(), self.args.clone());
            let options = self.options.clone();
            self.start(ui, move |observer| {
                args.wait()?;
                setup.recover(observer)?;
                setup.install(&options, observer)?;
                Ok(())
            });
        }
    }

    fn ask_to_uninstall(&mut self, ui: &mut Ui) {
        let text = self.text;
        label(ui, text.setup_remove_title);
        self.error(ui);
        if !self.installed.is_empty() {
            ui.add_space(12.0);
            label(ui, text.setup_remove_hint);
            let names = self.installed.iter().map(|python| {
                let version = &python.version;
                format!("{}.{}.{}", version.major, version.minor, version.patch)
            });
            dim(ui, names.collect::<Vec<_>>().join(", "));
            ui.add_space(8.0);
            let delete = &mut self.delete_pythons;
            ui.add(Checkbox::new(delete, text.setup_remove_pythons));
            dim(ui, text.setup_keep_pythons);
        }
        let clicked = bottom(ui, |ui| {
            let clicked = danger(ui, text.uninstall, true);
            if outline(ui, text.cancel, true) {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            clicked
        });
        if clicked {
            let (setup, pythons) = (self.setup.clone(), self.pythons.clone());
            let (args, delete) = (self.args.clone(), self.delete_pythons);
            self.start(ui, move |observer| {
                uninstall(&setup, &pythons, &args, delete, observer)
            });
        }
    }

    fn error(&self, ui: &mut Ui) {
        if let State::Asking { error: Some(error) } = &self.state {
            ui.add_space(8.0);
            label(ui, self.text.failed);
            dim(ui, error);
        }
    }

    fn done(&self, ui: &mut Ui) {
        let text = self.text;
        label(
            ui,
            match self.uninstalling {
                true => text.setup_removed,
                false => text.setup_done,
            },
        );
        bottom(ui, |ui| {
            if !self.uninstalling && primary(ui, text.setup_open, true) {
                if let Err(error) = self.setup.launch() {
                    crate::widgets::show_error(error);
                }
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            if outline(ui, text.close, true) {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        });
    }

    fn start(
        &mut self,
        ui: &Ui,
        job: impl FnOnce(&mut dyn Observer) -> Result<()> + Send + 'static,
    ) {
        self.state = State::Running(Worker::start(ui.ctx().clone(), job));
    }
}

/// Buttons in the lower right corner.
fn bottom<R>(ui: &mut Ui, buttons: impl FnOnce(&mut Ui) -> R) -> R {
    let layout = Layout::right_to_left(Align::Max);
    ui.with_layout(layout, buttons).inner
}

impl eframe::App for SetupWindow {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
