//! What both windows are made of.

use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;

use egui::{Align, Layout, Ui};
use egui_component::components::button::{Button, ButtonStyle};
use egui_component::components::progress::Progress as Bar;
use egui_component::components::text::{Text as Label, TextStyle, TextVariant};
use egui_component::theme::{self, ButtonVariant};
use rs_setup::Decision;

use crate::NAME;
use crate::text::Text;
use crate::worker::{Step, Worker};

/// Parses the command line. If it is wrong, this shows a dialog, because a program
/// with a window has no terminal on Windows.
pub fn parse_args<T: clap::Parser>() -> Result<T, ExitCode> {
    T::try_parse().map_err(|error| {
        let _ = error.print();
        if error.use_stderr() {
            show_error(error);
            return ExitCode::FAILURE;
        }
        if !std::io::stdout().is_terminal() {
            show(rfd::MessageLevel::Info, error);
        }
        ExitCode::SUCCESS
    })
}

pub fn show_error(error: impl std::fmt::Display) {
    show(rfd::MessageLevel::Error, error);
}

fn show(level: rfd::MessageLevel, text: impl std::fmt::Display) {
    rfd::MessageDialog::new()
        .set_level(level)
        .set_title(NAME)
        .set_description(text.to_string())
        .show();
}

pub fn with(text: &str, value: impl ToString) -> String {
    text.replace("{}", &value.to_string())
}

pub fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

pub fn heading(ui: &mut Ui, text: impl Into<String>) {
    let style = TextStyle::builder().variant(TextVariant::Heading).build(ui);
    ui.add(Label::new(text).style(style));
}

pub fn label(ui: &mut Ui, text: impl Into<String>) {
    ui.add(Label::new(text));
}

/// Less important than the rest.
pub fn dim(ui: &mut Ui, text: impl Into<String>) {
    let style = dimmed(ui);
    ui.add(Label::new(text).style(style));
}

fn dimmed(ui: &Ui) -> TextStyle {
    let theme = theme::current(ui);
    let mut style = TextStyle::builder().build(ui);
    style.color = ui.visuals().text_color();
    style.font.size = theme.text_size.sm;
    style
}

/// One line that can be selected, cut off if it is too long.
pub fn path(ui: &mut Ui, path: &Path) {
    let mut style = dimmed(ui);
    style.truncate = true;
    let text = path.display().to_string();
    let response = ui.add(Label::new(text.clone()).style(style).selectable(true));
    response.on_hover_text(text);
}

pub fn outline(ui: &mut Ui, text: impl Into<String>, enabled: bool) -> bool {
    let style = ButtonStyle::builder()
        .variant(ButtonVariant::Outline)
        .build(ui);
    ui.add_enabled(enabled, Button::new(text).style(style))
        .clicked()
}

pub fn primary(ui: &mut Ui, text: impl Into<String>, enabled: bool) -> bool {
    ui.add_enabled(enabled, Button::new(text)).clicked()
}

/// For what cannot be taken back.
pub fn danger(ui: &mut Ui, text: impl Into<String>, enabled: bool) -> bool {
    let red = theme::current(ui).colors.red;
    let style = ButtonStyle::builder().color(red).build(ui);
    ui.add_enabled(enabled, Button::new(text).style(style))
        .clicked()
}

/// A row with something at its right end.
pub fn row(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            right(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), left);
        });
    });
}

/// How far it is, and what the user can do about it. `changing` says what it does
/// apart from downloading.
pub fn progress(ui: &mut Ui, text: &Text, worker: &mut Worker, changing: &str) {
    let progress = worker.progress();
    let step = progress.step;
    if let Some(blocked) = &progress.blocked {
        label(ui, text.blocked);
        match blocked.used_by.is_empty() {
            true => path(ui, &blocked.path),
            false => dim(ui, blocked.used_by.join(", ")),
        }
        ui.add_space(6.0);
        let mut decision = None;
        ui.horizontal(|ui| {
            if primary(ui, text.retry, true) {
                decision = Some(Decision::Retry);
            }
            if outline(ui, text.cancel, true) {
                decision = Some(Decision::Abort);
            }
        });
        if let Some(decision) = decision {
            worker.answer(decision);
        }
        return;
    }
    let (doing, details) = match step {
        Step::Preparing => (text.preparing, String::new()),
        Step::Changing => (changing, String::new()),
        Step::Undoing => (text.undoing, String::new()),
        Step::Downloading {
            done,
            total,
            speed,
            paused,
        } => {
            let mut details = format!("{} / {}", megabytes(done), megabytes(total));
            if let Some(speed) = speed.filter(|_| !paused) {
                details += &format!(" · {}/s", megabytes(speed as u64));
            }
            let doing = if paused {
                text.paused
            } else {
                text.downloading
            };
            (doing, details)
        }
    };
    let part = progress.part;
    row(
        ui,
        |ui| {
            label(ui, doing);
            dim(ui, details);
        },
        |ui| {
            if outline(ui, text.cancel, step != Step::Undoing) {
                worker.cancel();
            }
            if let Step::Downloading { paused, .. } = step {
                let label = if paused { text.resume } else { text.pause };
                if outline(ui, label, true) {
                    worker.pause(!paused);
                }
            }
        },
    );
    ui.add_space(6.0);
    ui.add(Bar::new(part).aria_label(doing));
    // The speed changes even if nothing arrives.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(500));
}
