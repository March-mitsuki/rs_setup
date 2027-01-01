//! Ready-made pages. Each is a plain function, so it can be passed to
//! [`Wizard::page`](crate::Wizard::page) or called inside a page of your own.

use std::path::Path;

use egui::Ui;
use egui_component::components::button::{Button, ButtonStyle};
use egui_component::components::checkbox::Checkbox;
use egui_component::components::progress::Progress;
use egui_component::components::text::{Text, TextStyle, TextVariant};
use egui_component::components::text_edit::TextEdit;
use egui_component::theme::ButtonVariant;
use rs_setup_core::{Conflict, Decision, PlanKind};

use crate::{PageCx, Run, Step};

pub fn welcome<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    title(ui, cx);
    ui.add(Text::new(cx.strings.welcome));
}

/// Lets the user pick where to install. An installed app stays where it is.
pub fn location<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    heading(ui, cx.strings.location);
    let installed = cx.plan().is_ok_and(|plan| plan.installed.is_some());
    if installed {
        ui.add(Text::new(cx.strings.location_fixed));
    } else {
        ui.add(Text::new(cx.strings.location_hint));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            // Placed from the right, so that the text gets the rest of the row.
            let layout = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(layout, |ui| {
                let browse = Button::new(cx.strings.browse).style(outline(ui));
                if ui.add(browse).clicked() {
                    let start = Path::new(&*cx.location);
                    let dialog = rfd::FileDialog::new().set_directory(start);
                    if let Some(folder) = dialog.pick_folder() {
                        *cx.location = folder.display().to_string();
                        cx.set_location();
                    }
                }
                let label = cx.strings.location;
                let edit = TextEdit::singleline(cx.location).aria_label(label);
                if ui.add(edit).changed() {
                    cx.set_location();
                }
            });
        });
    }
    ui.add_space(12.0);
    match cx.plan() {
        Ok(plan) => path(ui, &plan.install_dir),
        Err(error) => {
            cx.block_next();
            ui.add(Text::new(error).selectable(true));
        }
    }
}

/// Lets the user decline shortcuts. Shows nothing where there are none, such as
/// on macOS, so call it from a page of your own that has more to offer.
pub fn shortcuts<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    #[cfg(windows)]
    {
        use rs_setup_core::os::windows::Shortcut;

        let all = cx.setup.shortcuts();
        for shortcut in all {
            let label = match shortcut {
                Shortcut::StartMenu => cx.strings.start_menu_shortcut,
                Shortcut::Desktop => cx.strings.desktop_shortcut,
            };
            let mut wanted = cx.setup.wants_shortcut(cx.options, *shortcut);
            if ui.add(Checkbox::new(&mut wanted, label)).changed() {
                let others = all.iter().filter(|other| *other != shortcut);
                let others = others.filter(|other| cx.setup.wants_shortcut(cx.options, **other));
                let chosen = others.chain(wanted.then_some(shortcut));
                cx.options.shortcuts = Some(chosen.copied().collect());
            }
            ui.add_space(4.0);
        }
    }
    #[cfg(not(windows))]
    let _ = (ui, cx);
}

/// Lets the user pick components. Shows nothing if there are none, so leave it out
/// then.
pub fn components<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    let all = cx.setup.components();
    if all.is_empty() {
        return;
    }
    heading(ui, cx.strings.components);
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.set_width(ui.available_width());
        for component in all {
            let id = &component.id;
            let name = cx.name(id);
            let label = format!("{} ({})", name.name, size(cx.setup.component_size(id)));
            let mut wanted = cx.setup.wants_component(cx.options, id);
            if ui.add(Checkbox::new(&mut wanted, label)).changed() {
                cx.options.components.insert(id.clone(), wanted);
            }
            if !name.description.is_empty() {
                ui.add(Text::new(name.description));
            }
            ui.add_space(8.0);
        }
    });
}

/// Shows what is about to happen, and asks about conflicts.
pub fn ready<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    title(ui, cx);
    let plan = match cx.plan() {
        Ok(plan) => plan,
        Err(error) => {
            cx.block_next();
            ui.add(Text::new(error).selectable(true));
            return;
        }
    };
    let installed = plan.installed.map(|v| v.to_string()).unwrap_or_default();
    let (text, label) = match plan.kind {
        PlanKind::Install => (cx.strings.ready_to_install, cx.strings.install),
        PlanKind::Upgrade => (cx.strings.ready_to_upgrade, cx.strings.upgrade),
        PlanKind::Repair => (cx.strings.ready_to_repair, cx.strings.repair),
        PlanKind::Modify => (cx.strings.ready_to_modify, cx.strings.modify),
        PlanKind::Downgrade => (cx.strings.ready_to_downgrade, cx.strings.install),
    };
    cx.next_label(label);
    ui.add(Text::new(text.replace("{}", &installed)));
    ui.add_space(8.0);
    path(ui, &plan.install_dir);
    ui.add(Text::new(size(plan.size)));

    for conflict in &plan.conflicts {
        ui.add_space(12.0);
        let (text, label, agreed) = match conflict {
            Conflict::UnknownDirectory(_) => (
                cx.strings.unknown_directory,
                cx.strings.replace_unknown,
                &mut cx.options.replace_unknown,
            ),
            Conflict::Downgrade(_) => (
                cx.strings.downgrade,
                cx.strings.allow_downgrade,
                &mut cx.options.allow_downgrade,
            ),
            other => {
                ui.add(Text::new(other.to_string()));
                cx.block_next();
                continue;
            }
        };
        ui.add(Text::new(text.replace("{}", &installed)));
        ui.add_space(4.0);
        ui.add(Checkbox::new(agreed, label));
        if !*agreed {
            cx.block_next();
        }
    }
}

/// Asks whether to uninstall.
pub fn uninstall<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    title(ui, cx);
    cx.next_label(cx.strings.uninstall);
    ui.add(Text::new(cx.strings.ready_to_uninstall));
    if let Ok(Some(receipt)) = cx.setup.detect().map(|d| d.receipt().cloned()) {
        ui.add_space(8.0);
        path(ui, &receipt.install_dir);
    }
}

/// Starts when it is first shown, and moves on once it succeeds. Downloads can be
/// paused, and what failed or was cancelled can be tried again.
pub fn progress<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    cx.block_next();
    let strings = cx.strings;
    let (doing, failed) = if cx.uninstalling {
        (strings.uninstalling, strings.uninstall_failed)
    } else {
        (strings.installing, strings.failed)
    };
    match cx.run {
        Run::NotStarted => cx.start(),
        Run::Succeeded => cx.next(),
        Run::Cancelled => {
            heading(ui, strings.cancelled);
            retry(ui, cx);
        }
        Run::Failed(error) => {
            heading(ui, failed);
            ui.add(Text::new(error).selectable(true));
            ui.add_space(12.0);
            retry(ui, cx);
        }
        Run::Running {
            step,
            progress,
            file,
            blocked,
        } => {
            let doing = match step {
                Step::Checking => strings.checking.into(),
                Step::Downloading { paused: true, .. } => strings.paused.into(),
                Step::Downloading { .. } => strings.downloading.into(),
                Step::Runtime(id) => {
                    let name = cx.name(id).name;
                    strings.installing_runtime.replace("{}", &name)
                }
                _ => doing.to_owned(),
            };
            heading(ui, &*doing);
            ui.add(Progress::new(*progress).aria_label(doing));
            ui.add_space(8.0);
            if let Some(blocked) = blocked {
                ui.add(Text::new(strings.blocked));
                path(ui, &blocked.path);
                if !blocked.used_by.is_empty() {
                    ui.add(Text::new(blocked.used_by.join(", ")));
                }
                ui.add_space(8.0);
                if ui.add(Button::new(strings.retry)).clicked() {
                    cx.answer(Decision::Retry);
                }
            } else if let Step::Downloading {
                done,
                total,
                speed,
                paused,
            } = step
            {
                let mut text = format!("{} / {}", size(*done), size(*total));
                if let Some(speed) = speed.filter(|_| !paused) {
                    text += &format!(" ({}/s)", size(speed as u64));
                }
                ui.add(Text::new(text));
                ui.add_space(8.0);
                let label = if *paused {
                    strings.resume
                } else {
                    strings.pause
                };
                if ui.add(Button::new(label).style(outline(ui))).clicked() {
                    cx.pause(!paused);
                }
            } else if let Some(file) = file {
                path(ui, file);
            }
        }
    }
}

/// Offers to start the app.
pub fn finish<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    if cx.uninstalling {
        heading(ui, cx.strings.uninstalled);
        return;
    }
    heading(ui, cx.strings.succeeded);
    if cx.restart_needed {
        ui.add(Text::new(cx.strings.restart_needed));
        ui.add_space(8.0);
    }
    if cx.setup.can_launch() {
        ui.add(Checkbox::new(cx.launch, cx.strings.launch));
    }
}

fn retry<S>(ui: &mut Ui, cx: &mut PageCx<'_, S>) {
    if ui.add(Button::new(cx.strings.retry)).clicked() {
        cx.start();
    }
}

fn size(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

fn title<S>(ui: &mut Ui, cx: &PageCx<'_, S>) {
    heading(ui, format!("{} {}", cx.setup.name(), cx.setup.version()));
}

fn heading(ui: &mut Ui, text: impl Into<String>) {
    let style = TextStyle::builder().variant(TextVariant::Heading).build(ui);
    ui.add(Text::new(text).style(style));
    ui.add_space(12.0);
}

/// One line, cut off if it is too long.
fn path(ui: &mut Ui, path: &Path) {
    let mut style = TextStyle::builder().build(ui);
    style.truncate = true;
    ui.add(Text::new(path.display().to_string()).style(style));
}

fn outline(ui: &Ui) -> ButtonStyle {
    ButtonStyle::builder()
        .variant(ButtonVariant::Outline)
        .build(ui)
}
