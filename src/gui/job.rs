//! Operations in the background, their progress window and their questions.

use crate::ctx::{Choice, Conflict, Ctx, Ui as Asks};
use crate::error::Result;
use crate::i18n::tr;
use crate::integrate::Power;
use crate::util;
use eframe::egui;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What to do in the window once the work is done.
pub type Finish<A> = Box<dyn FnOnce(&mut A) + Send>;
type Work<A> = Box<dyn FnOnce(&Arc<Ctx>) -> Result<Finish<A>> + Send>;

pub enum Question {
    Password {
        archive: String,
        retry: bool,
        text: String,
        show: bool,
        reply: Sender<Option<String>>,
    },
    Overwrite {
        conflict: Conflict,
        name: Option<String>,
        reply: Sender<Choice>,
    },
    Confirm {
        text: String,
        reply: Sender<bool>,
    },
}

struct Asker {
    questions: Sender<Question>,
    egui: egui::Context,
}

impl Asker {
    fn ask<T>(&self, build: impl FnOnce(Sender<T>) -> Question) -> Option<T> {
        let (reply, answer) = channel();
        self.questions.send(build(reply)).ok()?;
        self.egui.request_repaint();
        // The window closing drops the sender, which ends the wait.
        answer.recv().ok()
    }
}

impl Asks for Asker {
    fn password(&self, archive: &str, retry: bool) -> Option<String> {
        self.ask(|reply| Question::Password {
            archive: archive.to_string(),
            retry,
            text: String::new(),
            show: false,
            reply,
        })
        .flatten()
    }
    fn overwrite(&self, conflict: &Conflict) -> Choice {
        self.ask(|reply| Question::Overwrite {
            conflict: conflict.clone(),
            name: None,
            reply,
        })
        .unwrap_or(Choice::Cancel)
    }
    fn confirm(&self, question: &str) -> bool {
        self.ask(|reply| Question::Confirm {
            text: question.to_string(),
            reply,
        })
        .unwrap_or(false)
    }
}

pub struct Job<A> {
    pub title: String,
    pub ctx: Arc<Ctx>,
    pub hidden: bool,
    pub power: Power,
    /// Starts only when the jobs before it are done.
    pub wait: bool,
    work: Option<Work<A>>,
    started: Option<Instant>,
    result: Receiver<Result<Finish<A>>>,
    done: Sender<Result<Finish<A>>>,
    questions: Receiver<Question>,
    pub question: Option<Question>,
    egui: egui::Context,
}

impl<A: 'static> Job<A> {
    pub fn new(
        title: impl Into<String>,
        egui: &egui::Context,
        work: impl FnOnce(&Arc<Ctx>) -> Result<Finish<A>> + Send + 'static,
    ) -> Job<A> {
        let (ask, questions) = channel();
        let (done, result) = channel();
        Job {
            title: title.into(),
            ctx: Arc::new(Ctx::new(Box::new(Asker {
                questions: ask,
                egui: egui.clone(),
            }))),
            hidden: false,
            power: Power::None,
            wait: false,
            work: Some(Box::new(work)),
            started: None,
            result,
            done,
            questions,
            question: None,
            egui: egui.clone(),
        }
    }

    pub fn running(&self) -> bool {
        self.started.is_some()
    }

    /// How long the work has been going on.
    pub fn took(&self) -> Duration {
        self.started.map_or(Duration::ZERO, |s| s.elapsed())
    }

    pub fn start(&mut self) {
        let Some(work) = self.work.take() else {
            return;
        };
        self.started = Some(Instant::now());
        let (ctx, done, egui) = (self.ctx.clone(), self.done.clone(), self.egui.clone());
        std::thread::spawn(move || {
            // A bug in a decoder must not leave the window waiting forever.
            let run = std::panic::AssertUnwindSafe(|| work(&ctx));
            let result = std::panic::catch_unwind(run).unwrap_or_else(|panic| {
                let text = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                Err(crate::Error::msg(format!(
                    "{}: {text}",
                    tr("Kesalahan internal", "Internal error")
                )))
            });
            let _ = done.send(result);
            egui.request_repaint();
        });
    }

    /// The result, once there is one.
    pub fn poll(&mut self) -> Option<Result<Finish<A>>> {
        if self.question.is_none() {
            self.question = self.questions.try_recv().ok();
        }
        self.result.try_recv().ok()
    }

    /// Short work needs no window that only flashes up.
    pub fn visible(&self) -> bool {
        !self.hidden
            && self
                .started
                .is_none_or(|s| s.elapsed() > Duration::from_millis(350))
    }

    /// The contents of the progress window. Returns whether to hide it.
    pub fn show(&mut self, ui: &mut egui::Ui, can_hide: bool) -> bool {
        let s = self.ctx.snapshot();
        let mut hide = false;
        ui.set_width(440.0);
        ui.heading(&self.title);
        ui.add_space(4.0);
        if !self.running() {
            ui.label(tr(
                "Menunggu operasi lain selesai...",
                "Waiting for other operations...",
            ));
        } else {
            ui.label(&s.stage);
            ui.add(
                egui::Label::new(if s.current.is_empty() {
                    " "
                } else {
                    &s.current
                })
                .truncate(),
            );
            if s.file_total > 0 && s.file_done > 0 {
                ui.add(egui::ProgressBar::new(s.file_fraction()).desired_height(10.0));
            }
            if s.total > 0 {
                ui.add(egui::ProgressBar::new(s.fraction()).show_percentage());
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    if s.done > 0 {
                        ui.label(util::human(s.done));
                    }
                });
            }
            egui::Grid::new("progress").num_columns(2).show(ui, |ui| {
                ui.label(tr("Waktu berjalan", "Elapsed time"));
                ui.monospace(util::duration(s.elapsed));
                ui.end_row();
                ui.label(tr("Sisa waktu", "Time left"));
                ui.monospace(
                    s.remaining()
                        .map(util::duration)
                        .unwrap_or_else(|| "--:--:--".into()),
                );
                ui.end_row();
                if s.done > 0 && s.elapsed.as_secs() > 0 {
                    ui.label(tr("Kecepatan", "Speed"));
                    let speed = s.done as f64 / s.elapsed.as_secs_f64();
                    ui.monospace(format!("{}/s", util::human(speed as u64)));
                    ui.end_row();
                }
            });
        }
        let errors: Vec<String> = self
            .ctx
            .messages()
            .into_iter()
            .filter(|m| m.0)
            .map(|m| m.1)
            .collect();
        if let Some(last) = errors.last() {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("({}) {last}", errors.len()),
            );
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if can_hide && ui.button(tr("Latar belakang", "Background")).clicked() {
                hide = true;
            }
            let label = if s.paused {
                tr("Lanjutkan", "Continue")
            } else {
                tr("Jeda", "Pause")
            };
            if ui.button(label).clicked() {
                self.ctx.set_paused(!s.paused);
            }
            if ui.button(tr("Batal", "Cancel")).clicked() {
                self.ctx.cancel();
            }
            if can_hide {
                super::power_combo(ui, &mut self.power);
            }
        });
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        hide
    }
}

/// Shows a question of a job until it is answered.
pub fn ask(egui: &egui::Context, slot: &mut Option<Question>) {
    let Some(question) = slot else {
        return;
    };
    let mut answered = false;
    egui::Modal::new(egui::Id::unique("question")).show(egui, |ui| {
        ui.set_width(430.0);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        match question {
            Question::Password {
                archive,
                retry,
                text,
                show,
                reply,
            } => {
                ui.heading(tr("Masukkan kata sandi", "Enter password"));
                ui.label(archive.as_str());
                if *retry {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        tr("Kata sandi salah, coba lagi", "Wrong password, try again"),
                    );
                }
                let edit = ui.add(
                    egui::TextEdit::singleline(text)
                        .password(!*show)
                        .desired_width(f32::INFINITY),
                );
                if text.is_empty() {
                    edit.request_focus();
                }
                ui.checkbox(show, tr("Tampilkan kata sandi", "Show password"));
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() || enter {
                        let _ = reply.send(Some(text.clone()));
                        answered = true;
                    }
                    if ui.button(tr("Batal", "Cancel")).clicked() || escape {
                        let _ = reply.send(None);
                        answered = true;
                    }
                });
            }
            Question::Overwrite {
                conflict,
                name,
                reply,
            } => {
                ui.heading(tr("Timpa file?", "Overwrite file?"));
                ui.label(conflict.path.display().to_string());
                ui.add_space(4.0);
                egui::Grid::new("conflict")
                    .num_columns(3)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        for (label, size, time) in [
                            (
                                tr("Yang ada", "Existing"),
                                conflict.old_size,
                                conflict.old_time,
                            ),
                            (
                                tr("Dari arsip", "From the archive"),
                                conflict.new_size,
                                conflict.new_time,
                            ),
                        ] {
                            ui.strong(label);
                            ui.label(format!("{} B", util::group(size)));
                            ui.label(util::format_time(time));
                            ui.end_row();
                        }
                    });
                ui.add_space(6.0);
                let mut choice = None;
                if let Some(text) = name {
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(text);
                        if (ui.button("OK").clicked() || enter) && !text.trim().is_empty() {
                            choice = Some(Choice::Rename(text.trim().to_string()));
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        for (label, value) in [
                            (tr("Ya", "Yes"), Choice::Yes),
                            (tr("Ya semua", "Yes to all"), Choice::YesToAll),
                            (tr("Tidak", "No"), Choice::No),
                            (tr("Tidak semua", "No to all"), Choice::NoToAll),
                        ] {
                            if ui.button(label).clicked() {
                                choice = Some(value);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button(tr("Ganti nama...", "Rename...")).clicked() {
                            *name = Some(crate::ctx::display(&conflict.path));
                        }
                        if ui.button(tr("Ganti nama semua", "Rename all")).clicked() {
                            choice = Some(Choice::RenameAll);
                        }
                        if ui.button(tr("Batal", "Cancel")).clicked() || escape {
                            choice = Some(Choice::Cancel);
                        }
                    });
                }
                if let Some(choice) = choice {
                    let _ = reply.send(choice);
                    answered = true;
                }
            }
            Question::Confirm { text, reply } => {
                ui.label(text.as_str());
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(tr("Ya", "Yes")).clicked() || enter {
                        let _ = reply.send(true);
                        answered = true;
                    }
                    if ui.button(tr("Tidak", "No")).clicked() || escape {
                        let _ = reply.send(false);
                        answered = true;
                    }
                });
            }
        }
    });
    if answered {
        *slot = None;
        egui.request_repaint();
    }
}
