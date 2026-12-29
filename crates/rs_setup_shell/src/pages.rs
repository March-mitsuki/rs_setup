//! Ready-made pages. Each is a plain function, so it can be passed to
//! [`Wizard::page`](crate::Wizard::page) or called inside a page of your own.

use egui::Ui;
use egui_component::components::button::{Button, ButtonStyle};
use egui_component::components::progress::Progress;
use egui_component::components::text::{Text, TextStyle, TextVariant};
use egui_component::theme::ButtonVariant;
use rs_setup_core::Decision;

use crate::{Install, PageCx};

pub fn welcome<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    heading(ui, format!("{} {}", cx.setup.name(), cx.setup.version()));
    ui.add(Text::new(cx.strings.welcome));
}

/// Starts the installation when it is first shown, and moves on once it succeeds.
pub fn progress<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    cx.block_back();
    cx.block_next();
    match cx.install {
        Install::NotStarted => cx.start_install(),
        Install::Succeeded => cx.next(),
        Install::Failed(error) => {
            heading(ui, cx.strings.failed);
            ui.add(Text::new(error).selectable(true));
        }
        Install::Running {
            progress,
            file,
            blocked,
        } => {
            heading(ui, cx.strings.installing);
            ui.add(Progress::new(*progress).aria_label(cx.strings.installing));
            ui.add_space(8.0);
            if let Some(blocked) = blocked {
                ui.add(Text::new(cx.strings.blocked));
                ui.add(Text::new(blocked.path.display().to_string()));
                if !blocked.used_by.is_empty() {
                    ui.add(Text::new(blocked.used_by.join(", ")));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(Button::new(cx.strings.retry)).clicked() {
                        cx.answer(Decision::Retry);
                    }
                    let outline = ButtonStyle::builder()
                        .variant(ButtonVariant::Outline)
                        .build(ui);
                    let later = Button::new(cx.strings.later).style(outline.clone());
                    if ui.add(later).clicked() {
                        cx.answer(Decision::Defer);
                    }
                    let cancel = Button::new(cx.strings.cancel).style(outline);
                    if ui.add(cancel).clicked() {
                        cx.answer(Decision::Abort);
                    }
                });
            } else if let Some(file) = file {
                let mut style = TextStyle::builder().build(ui);
                style.truncate = true;
                ui.add(Text::new(file.display().to_string()).style(style));
            }
        }
    }
}

pub fn finish<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    heading(ui, cx.strings.succeeded);
}

fn heading(ui: &mut Ui, text: impl Into<String>) {
    let style = TextStyle::builder().variant(TextVariant::Heading).build(ui);
    ui.add(Text::new(text).style(style));
    ui.add_space(12.0);
}
