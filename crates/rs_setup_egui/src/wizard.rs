use std::sync::Arc;

use egui::{Align, Layout, UiBuilder, ViewportCommand, vec2};
use egui_component::components::button::{Button, ButtonStyle};
use egui_component::theme::ButtonVariant;
use rs_setup_core::{Decision, Options, Setup};

use crate::install::Worker;
use crate::{Install, Strings};

type Page<S> = Box<dyn FnMut(&mut egui::Ui, &mut PageCx<'_, S>)>;

const MARGIN: i8 = 24;
const FOOTER_HEIGHT: f32 = 36.0;

/// An installer window that leads through a list of pages.
///
/// `S` is your own state, shared by all pages.
pub struct Wizard<S> {
    setup: Arc<Setup>,
    state: S,
    strings: Strings,
    options: Options,
    pages: Vec<Page<S>>,
    current: usize,
    install: Install,
    worker: Option<Worker>,
}

impl<S: 'static> Wizard<S> {
    pub fn new(setup: Setup, state: S) -> Self {
        Self {
            setup: Arc::new(setup),
            state,
            strings: Strings::system(),
            options: Options::default(),
            pages: Vec::new(),
            current: 0,
            install: Install::NotStarted,
            worker: None,
        }
    }

    pub fn page(mut self, page: impl FnMut(&mut egui::Ui, &mut PageCx<'_, S>) + 'static) -> Self {
        self.pages.push(Box::new(page));
        self
    }

    pub fn strings(mut self, strings: Strings) -> Self {
        self.strings = strings;
        self
    }

    pub fn options(mut self, options: Options) -> Self {
        self.options = options;
        self
    }

    /// Opens the window and returns once it is closed.
    pub fn run(self) -> eframe::Result {
        let title = self.setup.name().to_owned();
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([600.0, 420.0])
                .with_resizable(false)
                .with_maximize_button(false),
            centered: true,
            ..Default::default()
        };
        eframe::run_native(&title, options, Box::new(|_| Ok(Box::new(self))))
    }
}

enum Go {
    Back,
    Next,
    Close,
}

/// What a page can see and do.
pub struct PageCx<'a, S> {
    pub state: &'a mut S,
    pub options: &'a mut Options,
    pub setup: &'a Setup,
    pub strings: &'a Strings,
    pub install: &'a Install,
    can_go_back: bool,
    can_go_next: bool,
    go: Option<Go>,
    start: bool,
    answer: Option<Decision>,
}

impl<S> PageCx<'_, S> {
    /// Goes to the next page, or closes the window on the last one.
    pub fn next(&mut self) {
        self.go = Some(Go::Next);
    }

    pub fn back(&mut self) {
        self.go = Some(Go::Back);
    }

    /// Ignored while the installation is running.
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

    /// Starts installing with the current options. Does nothing if it already started.
    pub fn start_install(&mut self) {
        self.start = true;
    }

    /// Answers the question in [`Install::Running`]'s `blocked`.
    pub fn answer(&mut self, decision: Decision) {
        self.answer = Some(decision);
    }
}

impl<S: 'static> eframe::App for Wizard<S> {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(worker) = &self.worker {
            worker.update(&mut self.install);
        }
        let running = matches!(self.install, Install::Running { .. });
        if running && ui.input(|i| i.viewport().close_requested()) {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
        }

        let frame = egui::Frame::central_panel(ui.style()).inner_margin(MARGIN);
        egui::CentralPanel::default()
            .frame(frame)
            .show(ui, |ui| self.contents(ui, running));
    }
}

impl<S: 'static> Wizard<S> {
    fn contents(&mut self, ui: &mut egui::Ui, running: bool) {
        let last = self.current + 1 >= self.pages.len();
        let mut cx = PageCx {
            state: &mut self.state,
            options: &mut self.options,
            setup: &self.setup,
            strings: &self.strings,
            install: &self.install,
            can_go_back: self.current > 0 && !running,
            can_go_next: !running,
            go: None,
            start: false,
            answer: None,
        };

        // The page comes first because it decides which buttons are enabled.
        let area = ui.available_rect_before_wrap();
        let (page_area, footer) = area.split_top_bottom_at_y(area.bottom() - FOOTER_HEIGHT);
        if let Some(page) = self.pages.get_mut(self.current) {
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
            let label = if last {
                cx.strings.finish
            } else {
                cx.strings.next
            };
            if ui.add_enabled(cx.can_go_next, Button::new(label)).clicked() {
                cx.next();
            }
            let back = Button::new(cx.strings.back).style(outline.clone());
            if self.current > 0 && !last && ui.add_enabled(cx.can_go_back, back).clicked() {
                cx.back();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let cancel = Button::new(cx.strings.cancel).style(outline);
                if !last && ui.add_enabled(!running, cancel).clicked() {
                    cx.close();
                }
            });
        });

        let PageCx {
            go, start, answer, ..
        } = cx;
        self.apply(ui.ctx(), go, start, answer);
    }

    fn apply(
        &mut self,
        ctx: &egui::Context,
        go: Option<Go>,
        start: bool,
        answer: Option<Decision>,
    ) {
        if start && matches!(self.install, Install::NotStarted) {
            self.install = Install::Running {
                progress: None,
                file: None,
                blocked: None,
            };
            let setup = self.setup.clone();
            self.worker = Some(Worker::start(setup, self.options.clone(), ctx.clone()));
        }
        // Only an open question can be answered, or the answer would go to the next one.
        if let (Some(decision), Install::Running { blocked, .. }) = (answer, &mut self.install)
            && blocked.take().is_some()
            && let Some(worker) = &self.worker
        {
            worker.answer(decision);
        }
        match go {
            Some(Go::Back) => self.current = self.current.saturating_sub(1),
            Some(Go::Next) if self.current + 1 < self.pages.len() => self.current += 1,
            Some(Go::Next | Go::Close) => ctx.send_viewport_cmd(ViewportCommand::Close),
            None => return,
        }
        ctx.request_repaint();
    }
}
