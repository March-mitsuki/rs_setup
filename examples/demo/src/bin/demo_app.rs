//! The app the demo installs. It shows how it was started.
//!
//! It keeps its data outside the install directory, as every app has to. The
//! arguments of the last start are kept in `started`, which the test reads.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;

use rs_setup::shell::{eframe, egui};

fn main() -> eframe::Result {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args = args.join(" ");
    if let Some(dirs) = directories::BaseDirs::new() {
        let data = dirs.data_local_dir().join("rs_setup_demo_data");
        let _ = fs::create_dir_all(&data).and_then(|()| fs::write(data.join("started"), &args));
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([360.0, 160.0]),
        ..Default::default()
    };
    eframe::run_ui_native("rs_setup Demo", options, move |ui, _| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("This is the installed demo app.");
            ui.label(format!("Started with: {args}"));
        });
    })
}
