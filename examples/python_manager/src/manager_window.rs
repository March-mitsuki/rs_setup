//! The window that lists the Pythons.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use egui::{Ui, ViewportCommand};
use egui_component::components::badge::{Badge, BadgeStyle};
use egui_component::components::card::{Card, CardStyle};
use egui_component::components::dialog::Dialog;
use egui_component::theme::{self, Color};
use rs_setup::{Setup, Silent};
use semver::Version;

use crate::instance::Request;
use crate::text::Text;
use crate::widgets::{
    danger, dim, heading, label, megabytes, outline, path, primary, progress, row, with,
};
use crate::worker::Worker;
use crate::{Installed, Manager, Minor, Offer, Problem, Pythons, Result};

const MARGIN: f32 = 20.0;

pub struct ManagerWindow {
    pythons: Arc<Pythons>,
    manager: Arc<Manager>,
    text: &'static Text,
    /// Newest first, or `None` until it is known.
    installed: Option<Vec<Installed>>,
    offers: Offers,
    /// How large the archives are, by their hash.
    sizes: HashMap<String, u64>,
    /// A newer version of the manager.
    update: Option<Arc<Setup>>,
    job: Option<(Job, Worker)>,
    question: Option<Question>,
    notice: Option<Notice>,
    /// The version that a link named, which is not looked for until the lists are there.
    wanted: Option<Minor>,
    shown: Option<Minor>,
    scroll: bool,
    copied: Option<(Minor, Instant)>,
    /// Close the window once what is running has stopped.
    closing: bool,
    ctx: egui::Context,
    sender: Sender<Message>,
    messages: Receiver<Message>,
    requests: Receiver<Request>,
}

enum Offers {
    Loading,
    Loaded(Vec<Offer>),
    Failed(String),
}

/// What was found out on another thread.
enum Message {
    Installed(Result<Vec<Installed>>),
    Offers(Result<Vec<Offer>>),
    Size(String, u64),
    Update(Arc<Setup>),
}

#[derive(Clone)]
enum Job {
    Install(Minor, Version),
    Uninstall(Minor, Version),
    UpdateManager,
}

impl Job {
    fn minor(&self) -> Option<Minor> {
        match self {
            Self::Install(minor, _) | Self::Uninstall(minor, _) => Some(*minor),
            Self::UpdateManager => None,
        }
    }
}

#[derive(Clone)]
enum Question {
    Upgrade(Installed, Offer),
    Uninstall(Installed),
}

struct Notice {
    text: String,
    details: Option<String>,
    is_error: bool,
}

/// What the user clicked, which is done once everything is drawn.
enum Click {
    Install(Offer),
    Ask(Question),
    Uninstall(Installed),
    Refresh,
    UpdateManager,
    UninstallManager,
}

impl ManagerWindow {
    pub fn new(
        ctx: egui::Context,
        pythons: Arc<Pythons>,
        manager: Arc<Manager>,
        requests: Receiver<Request>,
        text: &'static Text,
    ) -> Self {
        egui_extras::install_image_loaders(&ctx);
        let (sender, messages) = channel();
        let notice = manager.failed_update().map(|reason| Notice {
            text: text.update_failed.into(),
            details: Some(reason),
            is_error: true,
        });
        let window = Self {
            pythons,
            manager,
            text,
            installed: None,
            offers: Offers::Loading,
            sizes: HashMap::new(),
            update: None,
            job: None,
            question: None,
            notice,
            wanted: None,
            shown: None,
            scroll: false,
            copied: None,
            closing: false,
            ctx,
            sender,
            messages,
            requests,
        };
        window.load_installed();
        window.load_offers();
        let manager = window.manager.clone();
        window.load(move |send| {
            // Without a connection there is just no update.
            if let Ok(Some(update)) = manager.check(&mut Silent) {
                send(Message::Update(Arc::new(update)));
            }
        });
        window
    }

    fn load(&self, job: impl FnOnce(&dyn Fn(Message)) + Send + 'static) {
        let (sender, ctx) = (self.sender.clone(), self.ctx.clone());
        thread::spawn(move || {
            job(&|message| {
                let _ = sender.send(message);
                ctx.request_repaint();
            });
        });
    }

    fn load_installed(&self) {
        let pythons = self.pythons.clone();
        self.load(move |send| send(Message::Installed(pythons.installed())));
    }

    fn load_offers(&self) {
        let pythons = self.pythons.clone();
        self.load(move |send| {
            let offers = pythons.offers(&mut Silent);
            let all = offers.as_ref().map(Clone::clone).unwrap_or_default();
            send(Message::Offers(offers));
            for offer in all {
                if let Ok(size) = pythons.size(&offer, &mut Silent) {
                    send(Message::Size(offer.sha256, size));
                }
            }
        });
    }

    fn receive(&mut self) {
        while let Ok(message) = self.messages.try_recv() {
            match message {
                Message::Installed(Ok(installed)) => self.installed = Some(installed),
                Message::Installed(Err(error)) => {
                    self.installed.get_or_insert_default();
                    self.fail(self.text.failed, &error);
                }
                Message::Offers(Ok(offers)) => self.offers = Offers::Loaded(offers),
                Message::Offers(Err(error)) => self.offers = Offers::Failed(error.to_string()),
                Message::Size(hash, size) => {
                    self.sizes.insert(hash, size);
                }
                Message::Update(setup) => self.update = Some(setup),
            }
        }
        while let Ok(request) = self.requests.try_recv() {
            self.wanted = None;
            match request {
                Request::Show => {}
                Request::ShowVersion(minor) => self.wanted = Some(minor),
                Request::ShowUnknown => {
                    self.shown = None;
                    self.notice = Some(Notice {
                        text: self.text.unknown_link.into(),
                        details: None,
                        is_error: false,
                    });
                }
            }
        }
        if let Some((job, worker)) = &mut self.job
            && let Some(result) = worker.update()
        {
            let job = job.clone();
            self.job = None;
            self.finish(&job, result);
        }
    }

    fn finish(&mut self, job: &Job, result: Result<()>) {
        let text = self.text;
        let done = match (job, &result) {
            // The installer waits for this.
            (Job::UpdateManager, Ok(())) => {
                self.ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            (Job::Install(_, version), _) => with(text.was_installed, number(version)),
            (Job::Uninstall(_, version), _) => with(text.was_uninstalled, number(version)),
            (Job::UpdateManager, Err(_)) => String::new(),
        };
        match result {
            Ok(()) => {
                self.notice = Some(Notice {
                    text: done,
                    details: None,
                    is_error: false,
                });
            }
            Err(error) if error.is_cancelled() => {}
            Err(error) => self.fail(text.failed, &error),
        }
        if self.closing {
            self.ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.load_installed();
    }

    fn fail(&mut self, text: &str, error: &Problem) {
        self.notice = Some(Notice {
            text: text.into(),
            details: Some(error.to_string()),
            is_error: true,
        });
    }

    /// Every version there is something to say about, newest first.
    fn rows(&self) -> Vec<(Minor, Option<Installed>, Option<Offer>)> {
        let mut rows = BTreeMap::<Minor, (Option<Installed>, Option<Offer>)>::new();
        for installed in self.installed.iter().flatten() {
            rows.entry(installed.minor).or_default().0 = Some(installed.clone());
        }
        if let Offers::Loaded(offers) = &self.offers {
            for offer in offers {
                rows.entry(offer.minor).or_default().1 = Some(offer.clone());
            }
        }
        let rows = rows.into_iter().rev();
        rows.map(|(minor, (installed, offer))| (minor, installed, offer))
            .collect()
    }

    /// Draws one frame.
    pub fn show(&mut self, ui: &mut Ui) {
        self.receive();
        if ui.input(|i| i.viewport().close_requested())
            && let Some((_, worker)) = &mut self.job
        {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
            worker.cancel();
            self.closing = true;
        }
        let rows = self.rows();
        let loaded = self.installed.is_some() && !matches!(self.offers, Offers::Loading);
        let there = |minor: &Minor| rows.iter().any(|(other, ..)| other == minor);
        if let Some(minor) = self.wanted.take_if(|minor| loaded || there(minor)) {
            let there = there(&minor);
            self.shown = there.then_some(minor);
            self.scroll = there;
            if !there {
                self.notice = Some(Notice {
                    text: with(self.text.no_such_version, minor),
                    details: None,
                    is_error: false,
                });
            }
        }
        let mut click = None;
        let frame = egui::Frame::central_panel(ui.style()).inner_margin(MARGIN);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            self.header(ui, &mut click);
            ui.add_space(12.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                for (minor, installed, offer) in &rows {
                    let python = (installed.as_ref(), offer.as_ref());
                    self.python(ui, *minor, python, &mut click);
                }
                self.footer(ui, rows.is_empty(), &mut click);
            });
        });
        self.ask(ui.ctx(), &mut click);
        if let Some(click) = click {
            self.click(click);
        }
    }

    fn header(&mut self, ui: &mut Ui, click: &mut Option<Click>) {
        let text = self.text;
        let idle = self.job.is_none();
        row(
            ui,
            |ui| {
                ui.vertical(|ui| {
                    heading(ui, text.title);
                    dim(ui, text.subtitle);
                });
            },
            |ui| {
                let can_refresh = idle && !matches!(self.offers, Offers::Loading);
                if outline(ui, text.refresh, can_refresh) {
                    *click = Some(Click::Refresh);
                }
            },
        );
        if let Some(update) = &self.update {
            ui.add_space(8.0);
            Card::new().show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some((Job::UpdateManager, worker)) = &mut self.job {
                    progress(ui, text, worker, text.installing);
                    return;
                }
                row(
                    ui,
                    |ui| label(ui, with(text.update_ready, update.version())),
                    |ui| {
                        if primary(ui, text.update_now, idle) {
                            *click = Some(Click::UpdateManager);
                        }
                    },
                );
            });
        }
        let Some(notice) = &self.notice else {
            return;
        };
        let mut close = false;
        ui.add_space(8.0);
        let colors = theme::current(ui).colors;
        let color = if notice.is_error {
            colors.red
        } else {
            colors.blue
        };
        Card::new().style(outlined(ui, color)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            row(
                ui,
                |ui| {
                    ui.vertical(|ui| {
                        label(ui, &notice.text);
                        if let Some(details) = &notice.details {
                            dim(ui, details);
                        }
                    });
                },
                |ui| close = outline(ui, text.close, true),
            );
        });
        if close {
            self.notice = None;
        }
    }

    fn python(
        &mut self,
        ui: &mut Ui,
        minor: Minor,
        (installed, offer): (Option<&Installed>, Option<&Offer>),
        click: &mut Option<Click>,
    ) {
        let text = self.text;
        let style = match self.shown == Some(minor) {
            true => outlined(ui, theme::current(ui).colors.primary),
            false => CardStyle::builder().build(ui),
        };
        // Until this is known, something may be interrupted and need recovering.
        let idle = self.job.is_none() && self.installed.is_some();
        let newer = offer.filter(|o| installed.is_some_and(|i| o.version > i.version));
        let card = Card::new().style(style).show(ui, |ui| {
            ui.set_width(ui.available_width());
            row(
                ui,
                |ui| {
                    heading(ui, format!("Python {minor}"));
                    let version = installed.map(|i| &i.version);
                    let version = version.or(offer.map(|o| &o.version));
                    dim(ui, version.map(number).unwrap_or_default());
                    let colors = theme::current(ui).colors;
                    if newer.is_some() {
                        badge(ui, text.upgradable, colors.orange);
                    } else if installed.is_some() {
                        badge(ui, text.installed, colors.green);
                    }
                    let retired = matches!(self.offers, Offers::Loaded(_)) && offer.is_none();
                    if retired {
                        badge(ui, text.retired, colors.gray);
                    }
                    let size = offer.and_then(|offer| self.sizes.get(&offer.sha256));
                    if let Some(size) = size.filter(|_| installed.is_none() || newer.is_some()) {
                        dim(ui, megabytes(*size));
                    }
                },
                |ui| match (installed, offer) {
                    (Some(installed), _) => {
                        if outline(ui, text.uninstall, idle) {
                            let question = Question::Uninstall(installed.clone());
                            *click = Some(Click::Ask(question));
                        }
                        let Some(newer) = newer else {
                            return;
                        };
                        let mut version = number(&newer.version);
                        if newer.version.cmp_precedence(&installed.version).is_eq() {
                            let build = with(text.built, &newer.version.build);
                            version = format!("{version} ({build})");
                        }
                        if primary(ui, with(text.upgrade_to, version), idle) {
                            *click = Some(match installed.packages.is_empty() {
                                true => Click::Install(newer.clone()),
                                false => {
                                    Click::Ask(Question::Upgrade(installed.clone(), newer.clone()))
                                }
                            });
                        }
                    }
                    (None, Some(offer)) => {
                        if primary(ui, text.install, idle) {
                            *click = Some(Click::Install(offer.clone()));
                        }
                    }
                    (None, None) => {}
                },
            );
            if let Some((job, worker)) = &mut self.job
                && job.minor() == Some(minor)
            {
                let changing = match job {
                    Job::Uninstall(..) => text.uninstalling,
                    _ => text.installing,
                };
                ui.add_space(8.0);
                progress(ui, text, worker, changing);
            } else if let Some(installed) = installed {
                self.details(ui, installed);
            }
        });
        if self.scroll && self.shown == Some(minor) {
            card.response.scroll_to_me(Some(egui::Align::Center));
            self.scroll = false;
        }
    }

    /// Where it is, and how to use it.
    fn details(&mut self, ui: &mut Ui, installed: &Installed) {
        let text = self.text;
        ui.add_space(4.0);
        row(
            ui,
            |ui| path(ui, &installed.dir),
            |ui| {
                if outline(ui, text.open_folder, true)
                    && let Err(error) = open_folder(&installed.dir)
                {
                    self.fail(text.failed, &error);
                }
            },
        );
        ui.add_space(4.0);
        dim(ui, text.venv);
        let command = installed.venv_command();
        row(
            ui,
            |ui| {
                let code = egui::RichText::new(&command).monospace();
                ui.add(egui::Label::new(code).truncate())
                    .on_hover_text(&command);
            },
            |ui| {
                let now = Instant::now();
                let copied = self.copied.is_some_and(|(minor, since)| {
                    minor == installed.minor && now - since < Duration::from_secs(2)
                });
                if copied {
                    ui.ctx().request_repaint_after(Duration::from_secs(2));
                }
                if outline(ui, if copied { text.copied } else { text.copy }, true) {
                    ui.ctx().copy_text(command.clone());
                    self.copied = Some((installed.minor, now));
                }
            },
        );
    }

    fn footer(&mut self, ui: &mut Ui, is_empty: bool, click: &mut Option<Click>) {
        let text = self.text;
        match &self.offers {
            Offers::Loading => label(ui, text.loading),
            Offers::Failed(error) => {
                if is_empty && self.installed.is_some() {
                    label(ui, text.nothing_here);
                }
                label(ui, text.no_list);
                dim(ui, error);
                if outline(ui, text.retry, self.job.is_none()) {
                    *click = Some(Click::Refresh);
                }
            }
            Offers::Loaded(_) => {}
        }
        if self.manager.version().is_some() {
            ui.add_space(8.0);
            if outline(ui, text.uninstall_manager, self.job.is_none()) {
                *click = Some(Click::UninstallManager);
            }
        }
    }

    fn ask(&mut self, ctx: &egui::Context, click: &mut Option<Click>) {
        let Some(question) = self.question.clone() else {
            return;
        };
        let text = self.text;
        let (title, hint, packages) = match &question {
            Question::Upgrade(installed, _) => (
                with(text.upgrade_title, installed.minor),
                text.upgrade_packages,
                &installed.packages,
            ),
            Question::Uninstall(installed) => (
                with(text.uninstall_title, number(&installed.version)),
                text.uninstall_hint,
                &installed.packages,
            ),
        };
        let mut open = true;
        let mut cancelled = false;
        Dialog::new(egui::Id::unique("question"))
            .open(&mut open)
            .title(title)
            .close_aria_label(text.close)
            .footer(|ui| {
                let right_to_left = egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(right_to_left, |ui| match &question {
                    Question::Upgrade(_, offer) => {
                        if danger(ui, text.upgrade_anyway, true) {
                            *click = Some(Click::Install(offer.clone()));
                        }
                        cancelled = outline(ui, text.cancel, true);
                    }
                    Question::Uninstall(installed) => {
                        if danger(ui, text.uninstall, true) {
                            *click = Some(Click::Uninstall(installed.clone()));
                        }
                        cancelled = outline(ui, text.cancel, true);
                    }
                });
            })
            .show(ctx, |ui| {
                label(ui, hint);
                if let (Question::Uninstall(_), false) = (&question, packages.is_empty()) {
                    ui.add_space(6.0);
                    label(ui, text.uninstall_packages);
                }
                for package in packages {
                    dim(ui, package);
                }
            });
        if !open || cancelled || click.is_some() {
            self.question = None;
        }
    }

    fn click(&mut self, click: Click) {
        if self.job.is_some() {
            return;
        }
        let (pythons, ctx) = (self.pythons.clone(), self.ctx.clone());
        let (job, worker) = match click {
            Click::Ask(question) => {
                self.question = Some(question);
                return;
            }
            Click::Refresh => {
                self.offers = Offers::Loading;
                self.load_installed();
                self.load_offers();
                return;
            }
            Click::UninstallManager => {
                self.uninstall_manager();
                return;
            }
            Click::Install(offer) => (
                Job::Install(offer.minor, offer.version.clone()),
                Worker::start(ctx, move |observer| pythons.install(&offer, observer)),
            ),
            Click::Uninstall(installed) => (
                Job::Uninstall(installed.minor, installed.version.clone()),
                Worker::start(ctx, move |observer| {
                    pythons.uninstall(installed.minor, observer)
                }),
            ),
            Click::UpdateManager => {
                let Some(update) = self.update.clone() else {
                    return;
                };
                let manager = self.manager.clone();
                let job =
                    move |observer: &mut dyn rs_setup::Observer| manager.update(&update, observer);
                (Job::UpdateManager, Worker::start(ctx, job))
            }
        };
        self.notice = None;
        self.job = Some((job, worker));
    }

    // This program ends before the uninstaller does.
    #[allow(clippy::zombie_processes)]
    fn uninstall_manager(&mut self) {
        let Some(mut uninstaller) = self.manager.uninstaller() else {
            self.fail(self.text.failed, &rs_setup::Error::NoInstaller.into());
            return;
        };
        match uninstaller.spawn() {
            Ok(_) => self.ctx.send_viewport_cmd(ViewportCommand::Close),
            Err(error) => {
                let error = Problem::io(uninstaller.get_program())(error);
                self.fail(self.text.failed, &error);
            }
        }
    }
}

impl eframe::App for ManagerWindow {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// Without the date it was built on.
fn number(version: &Version) -> String {
    format!("{}.{}.{}", version.major, version.minor, version.patch)
}

fn badge(ui: &mut Ui, text: &str, color: Color) {
    let style = BadgeStyle::builder().color(color).build(ui);
    ui.add(Badge::new(text).style(style));
}

fn outlined(ui: &Ui, color: Color) -> CardStyle {
    let mut style = CardStyle::builder().build(ui);
    style.frame.stroke = egui::Stroke::new(1.5, color.normal());
    style
}

// Explorer and Finder go on without this program.
#[allow(clippy::zombie_processes)]
fn open_folder(dir: &Path) -> Result<()> {
    let program = match cfg!(windows) {
        true => "explorer",
        false => "open",
    };
    let opened = Command::new(program).arg(dir).spawn();
    opened.map(drop).map_err(Problem::io(dir))
}
