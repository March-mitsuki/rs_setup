use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use egui::{Align, Layout, UiBuilder, ViewportCommand, vec2};
use egui_component::components::button::{Button, ButtonStyle};
use egui_component::theme::ButtonVariant;
use rs_setup_core::cli::Args;
use rs_setup_core::{Conflict, Decision, Options, PlanKind, Setup, Silent};
use semver::Version;

use crate::run::{Job, Worker};
use crate::{Run, Strings, pages, show_error};

type Page<S> = Box<dyn FnMut(&mut egui::Ui, &mut PageCx<'_, S>)>;

const MARGIN: i8 = 24;
const FOOTER_HEIGHT: f32 = 36.0;

/// An installer window that leads through a list of pages.
///
/// `S` is your own state, shared by all pages.
pub struct Wizard<S> {
    setup: Arc<Setup>,
    args: Args,
    strings: Strings,
    names: HashMap<String, Name>,
    install_pages: Vec<Page<S>>,
    uninstall_pages: Vec<Page<S>>,
    current: usize,
    worker: Option<Worker>,
    shared: Shared<S>,
}

/// What users see instead of an id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Name {
    pub name: String,
    /// What it is for, or nothing.
    pub description: String,
}

/// What pages can change.
struct Shared<S> {
    state: S,
    options: Options,
    launch: bool,
    location: String,
    plan: Option<(Options, Result<Summary, String>)>,
    run: Run,
    restart_needed: bool,
}

/// What installing would do, from [`PageCx::plan`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Summary {
    pub kind: PlanKind,
    /// The version that is installed now.
    pub installed: Option<Version>,
    pub install_dir: PathBuf,
    /// In bytes.
    pub size: u64,
    /// Everything the user has to agree to, including what they already did.
    pub conflicts: Vec<Conflict>,
}

impl<S: 'static> Wizard<S> {
    pub fn new(setup: Setup, state: S) -> Self {
        let default = setup.default_install_dir();
        Self {
            args: Args::default(),
            strings: Strings::system(),
            names: HashMap::new(),
            install_pages: Vec::new(),
            uninstall_pages: Vec::new(),
            current: 0,
            worker: None,
            shared: Shared {
                state,
                options: Options::default(),
                launch: true,
                location: parent(&default),
                plan: None,
                run: Run::NotStarted,
                restart_needed: false,
            },
            setup: Arc::new(setup),
        }
    }

    pub fn page(mut self, page: impl FnMut(&mut egui::Ui, &mut PageCx<'_, S>) + 'static) -> Self {
        self.install_pages.push(Box::new(page));
        self
    }

    /// Replaces the ready-made pages for uninstalling, starting with the first
    /// one that is added.
    pub fn uninstall_page(
        mut self,
        page: impl FnMut(&mut egui::Ui, &mut PageCx<'_, S>) + 'static,
    ) -> Self {
        self.uninstall_pages.push(Box::new(page));
        self
    }

    /// Says what users see for a component or a runtime. Without this, it is the
    /// id.
    pub fn name(
        mut self,
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        let name = Name {
            name: name.into(),
            description: description.into(),
        };
        self.names.insert(id.into(), name);
        self
    }

    pub fn strings(mut self, strings: Strings) -> Self {
        self.strings = strings;
        self
    }

    /// Follows the command line, apart from `--silent`.
    pub fn args(mut self, args: Args) -> Self {
        self.shared.options = args.options();
        if let Some(dir) = &self.shared.options.install_dir {
            self.shared.location = parent(dir);
        }
        self.args = args;
        self
    }

    /// Opens the window and returns once it is closed. If there cannot be a
    /// window, a native dialog tells the user why.
    pub fn run(self) -> eframe::Result {
        let title = self.setup.name().to_owned();
        // Usually there is nothing to do. If this fails, starting tries again
        // and shows the error.
        let _ = self.setup.recover(&mut Silent);
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([600.0, 420.0])
                .with_resizable(false)
                .with_maximize_button(false),
            centered: true,
            ..Default::default()
        };
        let result = eframe::run_native(&title, options, Box::new(|_| Ok(Box::new(self))));
        if let Err(error) = &result {
            show_error(&title, error);
        }
        result
    }

    fn uninstalling(&self) -> bool {
        self.args.uninstall || self.setup.uninstall_only()
    }

    /// Draws one frame. [`run`](Self::run) does this for a window of its own;
    /// call it to put the wizard into another one.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        if let Some(worker) = &mut self.worker {
            let Shared {
                run,
                restart_needed,
                ..
            } = &mut self.shared;
            worker.update(run, restart_needed);
            if let Run::Running { .. } = run {
                // The speed changes even if nothing arrives.
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
        }
        if ui.input(|i| i.viewport().close_requested()) && self.shared.run.is_running() {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
            self.cancel();
        }
        let frame = egui::Frame::central_panel(ui.style()).inner_margin(MARGIN);
        egui::CentralPanel::default()
            .frame(frame)
            .show(ui, |ui| self.contents(ui));
    }
}

fn parent(dir: &Path) -> String {
    dir.parent().unwrap_or(dir).display().to_string()
}

enum Go {
    Back,
    Next,
    Close,
}

/// What a page can see and do.
#[non_exhaustive]
pub struct PageCx<'a, S> {
    pub state: &'a mut S,
    pub options: &'a mut Options,
    /// Whether to start the app when the window closes after installing.
    pub launch: &'a mut bool,
    /// The directory the user picked to install into. Setting it alone changes
    /// nothing, see [`set_location`](Self::set_location).
    pub location: &'a mut String,
    pub setup: &'a Setup,
    pub strings: &'a Strings,
    pub run: &'a Run,
    /// Whether something that was installed needs a restart of the computer.
    pub restart_needed: bool,
    names: &'a HashMap<String, Name>,
    /// Whether the window is there to uninstall.
    pub uninstalling: bool,
    plan: &'a mut Option<(Options, Result<Summary, String>)>,
    can_go_back: bool,
    can_go_next: bool,
    next_label: &'a str,
    go: Option<Go>,
    start: bool,
    answer: Option<Decision>,
    pause: Option<bool>,
}

impl<'a, S> PageCx<'a, S> {
    /// Goes to the next page, or closes the window on the last one.
    pub fn next(&mut self) {
        self.go = Some(Go::Next);
    }

    pub fn back(&mut self) {
        self.go = Some(Go::Back);
    }

    /// While running, this cancels and leaves the window open.
    pub fn close(&mut self) {
        self.go = Some(Go::Close);
    }

    /// Disables the Back button for this frame.
    pub fn block_back(&mut self) {
        self.can_go_back = false;
    }

    /// Disables the Next button for this frame.
    pub fn block_next(&mut self) {
        self.can_go_next = false;
    }

    /// Changes the text of the Next button for this frame.
    pub fn next_label(&mut self, label: &'a str) {
        self.next_label = label;
    }

    /// Starts installing with the current options, or uninstalling. Does nothing
    /// if that is running or has succeeded. What was downloaded before it failed
    /// or was cancelled is not downloaded again.
    pub fn start(&mut self) {
        self.start = true;
    }

    /// Answers the question in [`Run::Running`]'s `blocked`.
    pub fn answer(&mut self, decision: Decision) {
        self.answer = Some(decision);
    }

    /// Interrupts the download or goes on with it. Until something has to be
    /// downloaded, pausing has no effect.
    pub fn pause(&mut self, paused: bool) {
        self.pause = Some(paused);
    }

    /// What to show for a component or a runtime.
    pub fn name(&self, id: &str) -> Name {
        self.names.get(id).cloned().unwrap_or_else(|| Name {
            name: id.into(),
            description: String::new(),
        })
    }

    /// Installs into the app's own directory inside [`location`](Self::location).
    /// What the user agreed to for another directory does not count any more.
    pub fn set_location(&mut self) {
        let dir = self.setup.install_dir_in(Path::new(self.location.trim()));
        self.options.install_dir = Some(dir);
        self.options.replace_unknown = false;
    }

    /// What installing with the current options would do, or why it cannot be done.
    pub fn plan(&mut self) -> Result<Summary, String> {
        let mut options = self.options.clone();
        options.replace_unknown = false;
        options.allow_downgrade = false;
        if let Some((planned, plan)) = &*self.plan
            && *planned == options
        {
            return plan.clone();
        }
        let plan = self.summarize(&options).map_err(|e| e.to_string());
        *self.plan = Some((options, plan.clone()));
        plan
    }

    fn summarize(&self, options: &Options) -> rs_setup_core::Result<Summary> {
        let plan = self.setup.plan(options)?;
        let detected = self.setup.detect()?;
        Ok(Summary {
            kind: plan.kind,
            installed: detected.receipt().map(|receipt| receipt.version.clone()),
            install_dir: plan.install_dir.clone(),
            size: plan.size,
            conflicts: plan.conflicts.clone(),
        })
    }
}

impl<S: 'static> eframe::App for Wizard<S> {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl<S: 'static> Wizard<S> {
    fn contents(&mut self, ui: &mut egui::Ui) {
        let uninstalling = self.uninstalling();
        if self.uninstall_pages.is_empty() {
            self.uninstall_pages = vec![
                Box::new(pages::uninstall),
                Box::new(pages::progress),
                Box::new(pages::finish),
            ];
        }
        let pages = if uninstalling {
            &mut self.uninstall_pages
        } else {
            &mut self.install_pages
        };
        let last = self.current + 1 >= pages.len();
        let running = self.shared.run.is_running();
        let done = matches!(self.shared.run, Run::Succeeded);
        let mut cx = PageCx {
            state: &mut self.shared.state,
            options: &mut self.shared.options,
            launch: &mut self.shared.launch,
            location: &mut self.shared.location,
            plan: &mut self.shared.plan,
            setup: &self.setup,
            strings: &self.strings,
            run: &self.shared.run,
            restart_needed: self.shared.restart_needed,
            names: &self.names,
            uninstalling,
            can_go_back: self.current > 0 && !running && !done,
            can_go_next: !running,
            next_label: if last {
                self.strings.finish
            } else {
                self.strings.next
            },
            go: None,
            start: false,
            answer: None,
            pause: None,
        };

        // The page comes first because it decides which buttons are enabled.
        let area = ui.available_rect_before_wrap();
        let (page_area, footer) = area.split_top_bottom_at_y(area.bottom() - FOOTER_HEIGHT);
        if let Some(page) = pages.get_mut(self.current) {
            // Separate ids, so that widget state does not carry over between pages.
            let builder = UiBuilder::new().id_salt(self.current).max_rect(page_area);
            ui.scope_builder(builder, |ui| page(ui, &mut cx));
        }

        let layout = Layout::right_to_left(Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(footer).layout(layout), |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            let outline = ButtonStyle::builder()
                .variant(ButtonVariant::Outline)
                .build(ui);
            let next = Button::new(cx.next_label);
            if ui.add_enabled(cx.can_go_next, next).clicked() {
                cx.next();
            }
            let back = Button::new(cx.strings.back).style(outline.clone());
            if self.current > 0 && !last && ui.add_enabled(cx.can_go_back, back).clicked() {
                cx.back();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let cancel = Button::new(cx.strings.cancel).style(outline);
                if !last && ui.add(cancel).clicked() {
                    cx.close();
                }
            });
        });

        let PageCx {
            go,
            start,
            answer,
            pause,
            ..
        } = cx;
        if let (Some(pause), Some(worker)) = (pause, &mut self.worker) {
            worker.pause(pause);
        }
        self.apply(ui.ctx(), go, start, answer, last);
    }

    fn apply(
        &mut self,
        ctx: &egui::Context,
        go: Option<Go>,
        start: bool,
        answer: Option<Decision>,
        last: bool,
    ) {
        let can_start = !matches!(self.shared.run, Run::Running { .. } | Run::Succeeded);
        if start && can_start {
            self.shared.run = Run::started();
            let job = Job {
                setup: self.setup.clone(),
                args: self.args.clone(),
                options: self.shared.options.clone(),
                uninstall: self.uninstalling(),
            };
            self.worker = Some(Worker::start(job, ctx.clone()));
        }
        if let Some(decision) = answer {
            self.answer(decision);
        }
        match go {
            Some(Go::Close) if self.shared.run.is_running() => self.cancel(),
            Some(Go::Back) => {
                self.current = self.current.saturating_sub(1);
                // Going forward again starts over.
                self.shared.run = Run::NotStarted;
            }
            Some(Go::Next) if !last => self.current += 1,
            Some(Go::Next | Go::Close) => {
                if matches!(self.shared.run, Run::Succeeded) {
                    self.launch();
                }
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            None => return,
        }
        // The system may have changed in the meantime.
        self.shared.plan = None;
        ctx.request_repaint();
    }

    /// Only an open question can be answered, or the answer would go to the next one.
    fn answer(&mut self, decision: Decision) {
        if let Run::Running { blocked, .. } = &mut self.shared.run
            && blocked.take().is_some()
            && let Some(worker) = &self.worker
        {
            worker.answer(decision);
        }
    }

    fn cancel(&mut self) {
        if let Some(worker) = &self.worker {
            worker.cancel();
        }
        self.answer(Decision::Abort);
    }

    fn launch(&self) {
        if self.shared.launch
            && !self.uninstalling()
            && self.setup.can_launch()
            && let Err(error) = self.setup.launch()
        {
            show_error(self.setup.name(), error);
        }
    }
}
