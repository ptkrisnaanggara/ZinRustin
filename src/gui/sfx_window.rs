//! The window of a self-extracting archive.

use super::job::{self, Job};
use crate::ctx;
use crate::i18n::tr;
use crate::sfx::{self, Config};
use eframe::egui;
use std::path::PathBuf;

struct SfxApp {
    program: PathBuf,
    config: Config,
    dest: String,
    accepted: bool,
    job: Option<Job<SfxApp>>,
    problem: Vec<String>,
    leave: bool,
}

pub fn run(program: PathBuf, config: Config) -> eframe::Result {
    let title = if config.title.is_empty() {
        format!(
            "{} {}",
            tr("Ekstrak", "Extract"),
            crate::extract::stem(&program)
        )
    } else {
        config.title.clone()
    };
    let options = eframe::NativeOptions {
        viewport: super::viewport(&title)
            .with_inner_size([560.0, 400.0])
            .with_min_inner_size([460.0, 260.0]),
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        "zinrustin-sfx",
        options,
        Box::new(move |cc| {
            super::style(&cc.egui_ctx);
            let dest = if config.dest.is_empty() {
                program
                    .parent()
                    .map(|p| p.join(crate::extract::stem(&program)))
                    .unwrap_or_default()
            } else {
                sfx::expand(&config.dest)
            };
            let mut app = SfxApp {
                dest: dest.display().to_string(),
                accepted: config.license.is_empty(),
                program,
                job: None,
                problem: Vec::new(),
                leave: false,
                config,
            };
            if app.config.silent {
                app.start(&cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )
}

impl SfxApp {
    fn start(&mut self, egui: &egui::Context) {
        let (program, config) = (self.program.clone(), self.config.clone());
        let dest = PathBuf::from(self.dest.trim());
        let mut job = Job::new(tr("Mengekstrak", "Extracting"), egui, move |ctx| {
            let mut password = None;
            // Encrypted names are asked for before anything is run.
            crate::formats::list_asking(&program, &mut password, ctx)?;
            let done = sfx::extract(&program, &config, &dest, password.as_deref(), ctx)?;
            Ok(Box::new(move |app: &mut SfxApp| {
                app.leave = done.failed == 0;
            }))
        });
        job.start();
        self.job = Some(job);
    }
}

impl eframe::App for SfxApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let egui = ui.ctx().clone();
        if let Some(mut job) = self.job.take() {
            match job.poll() {
                Some(result) => {
                    self.problem = job
                        .ctx
                        .messages()
                        .into_iter()
                        .filter(|m| m.0)
                        .map(|m| m.1)
                        .collect();
                    match result {
                        Ok(finish) => finish(self),
                        Err(crate::Error::Cancelled) => {}
                        Err(e) => self.problem.push(e.to_string()),
                    }
                }
                None => self.job = Some(job),
            }
        }
        egui::Panel::bottom("buttons").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let ready = self.accepted && self.job.is_none() && !self.dest.trim().is_empty();
                if ui
                    .add_enabled(ready, egui::Button::new(tr("Ekstrak", "Extract")))
                    .clicked()
                {
                    self.problem.clear();
                    self.start(&egui);
                }
                if self.job.is_none() && ui.button(tr("Tutup", "Close")).clicked() {
                    self.leave = true;
                }
            });
            ui.add_space(6.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    let title = if self.config.title.is_empty() {
                        ctx::display(&self.program)
                    } else {
                        self.config.title.clone()
                    };
                    ui.heading(title);
                    if !self.config.text.is_empty() {
                        ui.label(&self.config.text);
                    }
                    if !self.config.license.is_empty() {
                        ui.add_space(6.0);
                        ui.group(|ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("license")
                                .max_height(140.0)
                                .show(ui, |ui| ui.label(&self.config.license));
                        });
                        ui.checkbox(
                            &mut self.accepted,
                            tr("Saya setuju dengan lisensi", "I accept the licence"),
                        );
                    }
                    ui.add_space(8.0);
                    if !self.config.temporary {
                        ui.label(tr("Folder tujuan", "Destination folder"));
                        ui.horizontal(|ui| {
                            let width = ui.available_width() - 90.0;
                            ui.add(egui::TextEdit::singleline(&mut self.dest).desired_width(width));
                            if ui.button(tr("Telusuri...", "Browse...")).clicked() {
                                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                    self.dest = folder.display().to_string();
                                }
                            }
                        });
                    }
                    for problem in &self.problem {
                        ui.colored_label(ui.visuals().error_fg_color, problem);
                    }
                    if let Some(job) = &mut self.job {
                        ui.separator();
                        job.show(ui, false);
                    }
                });
        });
        if let Some(job) = &mut self.job {
            job::ask(&egui, &mut job.question);
        }
        if self.leave {
            egui.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self) {
        if let Some(job) = &mut self.job {
            job.ctx.cancel();
            job.question = None;
            let since = std::time::Instant::now();
            while job.poll().is_none() && since.elapsed().as_secs() < 3 {
                job.question = None;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }
}
