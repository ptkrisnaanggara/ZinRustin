//! The dialog windows.

use super::job::Job;
use super::viewer::{Shown, Viewer};
use super::{browser, power_combo, Action, App};
use crate::create::{self, ArchiveTime, Input, Method, StorePaths, UpdateMode};
use crate::extract::{self, After, Overwrite, Paths, Update};
use crate::i18n::{tr, Lang};
use crate::integrate::{self, Power};
use crate::mask;
use crate::model::{Comp, Format, Listing};
use crate::settings::{Profile, Settings, Theme};
use crate::util::{self, Deletion};
use crate::{bench, ctx, find, hash, modify, recovery, repair, sfx};
use eframe::egui::{self, Key, RichText, Ui};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Then = Box<dyn FnOnce(&mut App)>;

pub enum Dialog {
    Messages {
        title: String,
        /// Errors are marked.
        lines: Vec<(bool, String)>,
    },
    Confirm {
        text: String,
        then: Option<Then>,
    },
    Password {
        text: String,
        show: bool,
    },
    Group {
        text: String,
        add: bool,
    },
    Rename {
        key: String,
        text: String,
    },
    NewFolder {
        text: String,
    },
    Comment {
        archive: PathBuf,
        text: String,
        password: Option<String>,
        writable: bool,
    },
    Protect {
        archive: PathBuf,
        percent: u32,
    },
    Repair {
        archive: PathBuf,
        folder: String,
    },
    Sfx {
        archive: PathBuf,
        config: sfx::Config,
        window: bool,
        module: String,
    },
    Info {
        path: PathBuf,
        listing: Arc<Listing>,
    },
    Favorites,
    Wizard,
    About,
    Help,
    Viewer(Box<Viewer>),
    Add(Box<Add>),
    Extract(Box<Extract>),
    Convert(Box<Convert>),
    Find(Box<Find>),
    Benchmark(Box<Benchmark>),
    Checksum(Box<Checksum>),
    Settings(Box<Preferences>),
}

pub struct Add {
    inputs: Vec<PathBuf>,
    base: PathBuf,
    archive: String,
    options: create::Options,
    /// Compression for the common formats, beside those of one file.
    tab: usize,
    password: String,
    repeat: String,
    show: bool,
    volume: String,
    dictionary: String,
    include: String,
    exclude: String,
    store: String,
    newer: String,
    older: String,
    comment: String,
    name_mask: String,
    use_mask: bool,
    separate: bool,
    hidden: bool,
    wait: bool,
    power: Power,
    profile: String,
    problem: String,
    updating: bool,
}

pub struct Extract {
    archives: Vec<PathBuf>,
    dest: String,
    options: extract::Options,
    /// Only the selected members.
    selected: Option<HashSet<usize>>,
    only_selected: bool,
    inner: String,
    paths: usize,
    open_folder: bool,
    wait: bool,
    tab: usize,
    save: bool,
    folder: String,
}

pub struct Convert {
    archives: Vec<PathBuf>,
    options: create::Options,
    folder: String,
    delete: bool,
    skip_same: bool,
    password: String,
}

pub struct Find {
    query: find::Query,
    folder: String,
    masks: String,
    results: Arc<Mutex<Vec<find::Found>>>,
    job: Option<Job<App>>,
    selected: Option<usize>,
    problem: String,
}

pub struct Benchmark {
    sample: Arc<Mutex<bench::Sample>>,
    job: Option<Job<App>>,
    threads: usize,
}

/// The checksums of one file, by kind.
type Sums = Option<Result<Vec<String>, String>>;

pub struct Checksum {
    files: Vec<PathBuf>,
    /// One for each file; empty until it was read.
    sums: Arc<Mutex<Vec<Sums>>>,
    job: Option<Job<App>>,
    kind: usize,
    expected: String,
    /// The only file is a list of the checksums of others.
    is_list: bool,
}

pub struct Preferences {
    new: Settings,
    tab: usize,
    integrated: bool,
    make_default: bool,
    note: String,
}

fn list(items: &[String]) -> String {
    items.join(" ")
}

fn tabs(ui: &mut Ui, tab: &mut usize, names: &[&str]) {
    ui.horizontal_wrapped(|ui| {
        for (i, name) in names.iter().enumerate() {
            ui.selectable_value(tab, i, *name);
        }
    });
    ui.separator();
}

/// OK and Cancel, with Enter and Escape. `None` while neither was chosen.
fn buttons(ui: &mut Ui, ok: &str, enabled: bool, enter: bool) -> Option<bool> {
    let mut out = None;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let accept = egui::Button::new(RichText::new(ok).strong());
        if ui.add_enabled(enabled, accept).clicked()
            || (enter && enabled && ui.input(|i| i.key_pressed(Key::Enter)))
        {
            out = Some(true);
        }
        if ui.button(tr("Batal", "Cancel")).clicked() {
            out = Some(false);
        }
    });
    if ui.input(|i| i.key_pressed(Key::Escape)) && !egui::Popup::is_any_open(ui.ctx()) {
        out = Some(false);
    }
    out
}

fn combo<T: PartialEq + Copy>(ui: &mut Ui, id: &str, value: &mut T, items: &[(T, &str)]) {
    let shown = items.iter().find(|i| i.0 == *value).map_or("", |i| i.1);
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(190.0)
        .show_ui(ui, |ui| {
            for (item, label) in items {
                ui.selectable_value(value, *item, *label);
            }
        });
}

fn browse_folder(ui: &mut Ui, text: &mut String) {
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 100.0).max(120.0);
        ui.add(egui::TextEdit::singleline(text).desired_width(width));
        if ui.button(tr("Telusuri...", "Browse...")).clicked() {
            let mut dialog = rfd::FileDialog::new();
            if Path::new(text.as_str()).is_dir() {
                dialog = dialog.set_directory(&*text);
            }
            if let Some(folder) = dialog.pick_folder() {
                *text = folder.display().to_string();
            }
        }
    });
}

fn password_field(ui: &mut Ui, text: &mut String, show: bool) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .password(!show)
            .desired_width(230.0),
    )
}

fn grid(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([14.0, 7.0])
        .show(ui, add);
}

fn dir_of(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_default()
}

fn levels() -> [(u8, &'static str); 6] {
    [
        (0, tr("Simpan saja", "Store")),
        (1, tr("Tercepat", "Fastest")),
        (2, tr("Cepat", "Fast")),
        (3, "Normal"),
        (4, tr("Bagus", "Good")),
        (5, tr("Terbaik", "Best")),
    ]
}

fn format_choice(ui: &mut Ui, ext: &mut String) -> bool {
    let before = ext.clone();
    let current = Format::from_name(Path::new(&format!("x.{ext}")));
    egui::ComboBox::from_id_salt("format")
        .selected_text(current.map(Format::name).unwrap_or_default())
        .width(190.0)
        .show_ui(ui, |ui| {
            let single = [
                Comp::Gz,
                Comp::Bz2,
                Comp::Xz,
                Comp::Zst,
                Comp::Lz,
                Comp::Lz4,
            ]
            .map(Format::Single);
            for f in Format::WRITABLE.into_iter().chain(single) {
                let name = match f {
                    Format::Single(_) => {
                        format!("{} ({})", f.name(), tr("satu file", "one file"))
                    }
                    _ => f.name(),
                };
                ui.selectable_value(ext, f.ext(), name);
            }
        });
    before != *ext
}

fn time_filter(text: &str) -> Option<Option<i64>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(None);
    }
    let date = text.contains('-') || text.bytes().all(|b| b.is_ascii_digit());
    let parsed = if date {
        crate::cli::parse_date(text)
    } else {
        crate::cli::parse_age(text)
    };
    parsed.map(Some)
}

impl Dialog {
    pub fn confirm(text: String, then: impl FnOnce(&mut App) + 'static) -> Dialog {
        Dialog::Confirm {
            text,
            then: Some(Box::new(then)),
        }
    }

    pub fn add(app: &App, inputs: Vec<PathBuf>) -> Dialog {
        let options = app.settings.default_profile();
        let base = app.settings.archive_folder.clone();
        let base = base.unwrap_or_else(|| app.folder.clone());
        let archive = match app.opened.last() {
            Some(open) => open.path.display().to_string(),
            None => browser::propose(&inputs, &app.folder, &options.format),
        };
        let mask = app
            .settings
            .profiles
            .iter()
            .find(|p| p.default)
            .map(|p| p.name_mask.clone())
            .unwrap_or_default();
        let mut add = Add {
            inputs,
            base,
            archive,
            tab: 0,
            password: app.password().unwrap_or_default(),
            repeat: app.password().unwrap_or_default(),
            show: false,
            volume: String::new(),
            dictionary: String::new(),
            include: String::new(),
            exclude: String::new(),
            store: String::new(),
            newer: String::new(),
            older: String::new(),
            comment: String::new(),
            use_mask: !mask.is_empty() && app.opened.is_empty(),
            name_mask: mask,
            separate: false,
            hidden: false,
            wait: false,
            power: Power::None,
            profile: String::new(),
            problem: String::new(),
            updating: app.opened.last().is_some(),
            options: create::Options::default(),
        };
        add.take(options);
        if let Some(open) = app.opened.last() {
            add.options.prefix.clone_from(&open.inner);
            add.options.format = open.listing.info.format.ext();
        }
        Dialog::Add(Box::new(add))
    }

    pub fn extract(app: &App, archives: Vec<PathBuf>, selected: Option<HashSet<usize>>) -> Dialog {
        let first = archives.first().cloned().unwrap_or_default();
        let options = app.extract_options();
        let folder = match app.opened.last() {
            // A nested archive lies in a temporary folder.
            Some(_) => app.folder.clone(),
            None => dir_of(&first),
        };
        let base = app.settings.extract_folder.clone().unwrap_or(folder);
        let dest = if options.subfolder || archives.len() > 1 {
            base
        } else {
            base.join(extract::stem(&first))
        };
        Dialog::Extract(Box::new(Extract {
            dest: dest.display().to_string(),
            only_selected: selected.is_some(),
            selected,
            inner: app
                .opened
                .last()
                .map(|o| o.inner.clone())
                .unwrap_or_default(),
            paths: 0,
            open_folder: app.settings.extract.open_folder,
            wait: false,
            tab: 0,
            save: false,
            folder: String::new(),
            options,
            archives,
        }))
    }

    pub fn convert(app: &App, archives: Vec<PathBuf>) -> Dialog {
        Dialog::Convert(Box::new(Convert {
            archives,
            options: app.settings.default_profile(),
            folder: String::new(),
            delete: false,
            skip_same: true,
            password: String::new(),
        }))
    }

    pub fn find(app: &App) -> Dialog {
        let place = app.opened.last().map_or(&app.folder, |o| &o.path);
        Dialog::Find(Box::new(Find {
            query: find::Query {
                subfolders: true,
                in_archives: !app.opened.is_empty(),
                password: app.password(),
                ..find::Query::default()
            },
            folder: place.display().to_string(),
            masks: "*".into(),
            results: Arc::default(),
            job: None,
            selected: None,
            problem: String::new(),
        }))
    }

    pub fn benchmark(app: &App) -> Dialog {
        let mut out = Benchmark {
            sample: Arc::default(),
            job: None,
            threads: app.settings.threads,
        };
        out.start(&app.egui);
        Dialog::Benchmark(Box::new(out))
    }

    pub fn checksum(app: &App, files: Vec<PathBuf>) -> Dialog {
        let sums: Arc<Mutex<Vec<Sums>>> = Arc::new(Mutex::new(vec![None; files.len()]));
        let (out, paths) = (sums.clone(), files.clone());
        let mut job = Job::new("", &app.egui, move |ctx| {
            let size = |p: &PathBuf| p.metadata().map_or(0, |m| m.len());
            ctx.stage("", paths.iter().map(size).sum());
            for (i, path) in paths.iter().enumerate() {
                let found = match hash::file(path, &hash::Kind::ALL, ctx) {
                    Err(crate::Error::Cancelled) => return Err(crate::Error::Cancelled),
                    other => other.map_err(|e| e.to_string()),
                };
                out.lock().unwrap()[i] = Some(found);
            }
            Ok(Box::new(|_: &mut App| {}))
        });
        job.start();
        let sha256 = hash::Kind::ALL
            .iter()
            .position(|k| *k == hash::Kind::Sha256);
        Dialog::Checksum(Box::new(Checksum {
            is_list: files.len() == 1 && hash::read_list(&files[0]).is_some(),
            files,
            sums,
            job: Some(job),
            kind: sha256.unwrap_or_default(),
            expected: String::new(),
        }))
    }

    pub fn settings(app: &App) -> Dialog {
        Dialog::Settings(Box::new(Preferences {
            new: app.settings.clone(),
            tab: 0,
            integrated: integrate::installed(),
            make_default: false,
            note: String::new(),
        }))
    }

    /// Draws the dialog; returns whether it stays open.
    pub fn show(&mut self, app: &mut App, egui: &egui::Context) -> bool {
        if let Dialog::Viewer(viewer) = self {
            let near = |step| viewer.is_picture() && app.near(&viewer.key, step).is_some();
            let near = [near(-1), near(1)];
            return match viewer.show(egui, near) {
                Shown::Open => true,
                Shown::Closed => false,
                Shown::Step(step) => {
                    app.step(&viewer.key, step, viewer.password.clone());
                    true
                }
            };
        }
        let room = egui.content_rect().size() - egui::vec2(60.0, 110.0);
        egui::Modal::new(egui::Id::unique("dialog"))
            .show(egui, |ui| {
                ui.set_max_width(room.x);
                self.contents(app, ui, room)
            })
            .inner
    }

    fn contents(&mut self, app: &mut App, ui: &mut Ui, room: egui::Vec2) -> bool {
        match self {
            Dialog::Viewer(_) => true,
            Dialog::Messages { title, lines } => {
                ui.set_width(520.0_f32.min(room.x));
                ui.heading(title.as_str());
                ui.add_space(4.0);
                egui::ScrollArea::both()
                    .max_height(room.y.min(340.0))
                    .show(ui, |ui| {
                        for (error, text) in lines.iter() {
                            let mut text = RichText::new(text);
                            if *error {
                                text = text.color(ui.visuals().error_fg_color);
                            }
                            ui.add(egui::Label::new(text).wrap().selectable(true));
                        }
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let close = ui.button(RichText::new("OK").strong()).clicked()
                        || ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape));
                    if ui.button(tr("Salin", "Copy")).clicked() {
                        let text: Vec<&str> = lines.iter().map(|l| l.1.as_str()).collect();
                        ui.ctx().copy_text(text.join("\n"));
                    }
                    !close
                })
                .inner
            }
            Dialog::Confirm { text, then } => {
                ui.set_width(420.0);
                ui.label(text.as_str());
                match buttons(ui, tr("Ya", "Yes"), true, true) {
                    Some(yes) => {
                        if let (true, Some(then)) = (yes, then.take()) {
                            then(app);
                        }
                        false
                    }
                    None => true,
                }
            }
            Dialog::Password { text, show } => {
                ui.set_width(380.0);
                ui.heading(tr("Kata sandi default", "Default password"));
                ui.label(tr(
                    "Dipakai untuk membuka, mengekstrak, dan membuat arsip sampai program ditutup. Tidak pernah disimpan ke disk.",
                    "Used to open, extract and create archives until the program closes. It is never saved to disk.",
                ));
                let edit = password_field(ui, text, *show);
                if ui.memory(|m| m.focused().is_none()) {
                    edit.request_focus();
                }
                ui.checkbox(show, tr("Tampilkan kata sandi", "Show password"));
                match buttons(ui, "OK", true, true) {
                    Some(true) => {
                        app.default_password = Some(text.clone()).filter(|t| !t.is_empty());
                        false
                    }
                    Some(false) => false,
                    None => true,
                }
            }
            Dialog::Group { text, add } => {
                ui.set_width(340.0);
                ui.heading(if *add {
                    Action::SelectGroup.label()
                } else {
                    Action::DeselectGroup.label()
                });
                ui.label(tr(
                    "Pola, misalnya *.txt; *.doc",
                    "Masks, such as *.txt; *.doc",
                ));
                let done = one_line(ui, text);
                if done == Some(true) {
                    app.select_group(text, *add);
                }
                done.is_none()
            }
            Dialog::Rename { key, text } => {
                ui.set_width(420.0);
                ui.heading(tr("Ganti nama", "Rename"));
                ui.label(key.as_str());
                let done = one_line(ui, text);
                if done == Some(true) {
                    app.rename(key.clone(), text.clone());
                }
                done.is_none()
            }
            Dialog::NewFolder { text } => {
                ui.set_width(380.0);
                ui.heading(tr("Folder baru", "New folder"));
                let done = one_line(ui, text);
                if done == Some(true) && !text.trim().is_empty() {
                    let path = app.folder.join(text.trim());
                    match std::fs::create_dir(&path) {
                        Ok(()) => {
                            app.refresh();
                            app.point(&path.to_string_lossy());
                        }
                        Err(e) => app.message(tr("Folder baru", "New folder"), e.to_string()),
                    }
                }
                done.is_none()
            }
            Dialog::Comment {
                archive,
                text,
                password,
                writable,
            } => {
                ui.set_width(560.0_f32.min(room.x));
                ui.heading(tr("Komentar arsip", "Archive comment"));
                ui.label(ctx::display(archive));
                egui::ScrollArea::vertical()
                    .max_height(room.y.min(280.0))
                    .show(ui, |ui| {
                        ui.add_enabled(
                            *writable,
                            egui::TextEdit::multiline(text)
                                .code_editor()
                                .desired_rows(12)
                                .desired_width(f32::INFINITY),
                        );
                    });
                if !*writable {
                    ui.weak(tr(
                        "Komentar arsip ini tidak bisa diubah.",
                        "The comment of this archive cannot be changed.",
                    ));
                }
                if ui
                    .add_enabled(
                        *writable,
                        egui::Button::new(tr("Muat dari file...", "Load from file...")),
                    )
                    .clicked()
                {
                    let data = rfd::FileDialog::new()
                        .pick_file()
                        .and_then(|p| std::fs::read(p).ok());
                    if let Some(data) = data {
                        *text = encoding_rs::UTF_8.decode(&data).0.into_owned();
                    }
                }
                match buttons(ui, "OK", *writable, false) {
                    Some(true) => {
                        let (archive, text, password) =
                            (archive.clone(), text.clone(), password.clone());
                        app.change(tr("Menyimpan komentar", "Saving the comment"), move |ctx| {
                            modify::set_comment(&archive, &text, password, ctx)
                        });
                        false
                    }
                    Some(false) => false,
                    None => true,
                }
            }
            Dialog::Protect { archive, percent } => {
                ui.set_width(430.0);
                ui.heading(tr("Lindungi dari kerusakan", "Protect from damage"));
                ui.label(ctx::display(archive));
                ui.label(tr(
                    "RAR menyimpan data pemulihan di dalam arsip. Untuk format lain dibuat file .zrr di sebelahnya. Data ini bisa memperbaiki bagian arsip yang rusak.",
                    "RAR keeps the recovery record in the archive. For other formats a .zrr file is made beside it. This data can repair damaged parts of the archive.",
                ));
                ui.add(egui::Slider::new(percent, 1..=100).suffix(" %"));
                match buttons(ui, "OK", true, true) {
                    Some(true) => {
                        let (archive, percent, password) =
                            (archive.clone(), *percent, app.password());
                        app.change(Action::Protect.label(), move |ctx| {
                            modify::protect(&archive, percent, password, ctx)
                        });
                        false
                    }
                    Some(false) => false,
                    None => true,
                }
            }
            Dialog::Repair { archive, folder } => {
                ui.set_width(480.0);
                ui.heading(tr("Perbaiki arsip", "Repair archive"));
                ui.label(ctx::display(archive));
                ui.label(tr(
                    "Simpan arsip hasil perbaikan ke",
                    "Put the repaired archive in",
                ));
                browse_folder(ui, folder);
                match buttons(ui, "OK", !folder.trim().is_empty(), true) {
                    Some(true) => {
                        let (archive, folder) = (archive.clone(), PathBuf::from(folder.trim()));
                        app.run(Action::Repair.label(), move |ctx| {
                            let outcome = repair::repair(&archive, &folder, ctx)?;
                            Ok(Box::new(move |app: &mut App| {
                                app.refresh();
                                app.message(Action::Repair.label(), repair::describe(&outcome));
                            }))
                        });
                        false
                    }
                    Some(false) => false,
                    None => true,
                }
            }
            Dialog::Sfx {
                archive,
                config,
                window,
                module,
            } => {
                ui.set_width(520.0_f32.min(room.x));
                ui.heading(tr("Ubah arsip ke SFX", "Convert archive to SFX"));
                ui.label(ctx::display(archive));
                egui::ScrollArea::vertical()
                    .max_height(room.y - 90.0)
                    .show(ui, |ui| sfx_options(ui, config, window, module));
                match buttons(ui, "OK", true, false) {
                    Some(true) => {
                        let (archive, config, window) = (archive.clone(), config.clone(), *window);
                        let module = module.trim().to_string();
                        app.run(Action::ToSfx.label(), move |ctx| {
                            let module = if module.is_empty() {
                                sfx::default_module(window)?
                            } else {
                                PathBuf::from(module)
                            };
                            let out = archive.with_extension(sfx::extension());
                            let question =
                                format!("{} {}?", tr("Timpa", "Overwrite"), out.display());
                            if out.exists() && !ctx.ui.confirm(&question) {
                                return Err(crate::Error::Cancelled);
                            }
                            sfx::make(&archive, &module, &config, &out, ctx)?;
                            Ok(Box::new(move |app: &mut App| {
                                app.refresh();
                                app.message(Action::ToSfx.label(), out.display().to_string());
                            }))
                        });
                        false
                    }
                    Some(false) => false,
                    None => true,
                }
            }
            Dialog::Info { path, listing } => {
                info(ui, path, listing);
                buttons_close(ui)
            }
            Dialog::Favorites => {
                ui.set_width(520.0_f32.min(room.x));
                ui.heading(tr("Favorit", "Favorites"));
                let mut remove = None;
                let mut swap = None;
                let count = app.settings.favorites.len();
                egui::ScrollArea::vertical()
                    .max_height(room.y - 90.0)
                    .show(ui, |ui| {
                        for (i, favorite) in app.settings.favorites.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut favorite.name)
                                        .desired_width(150.0),
                                );
                                if ui.add_enabled(i > 0, egui::Button::new("⏶")).clicked() {
                                    swap = Some((i, i - 1));
                                }
                                if ui
                                    .add_enabled(i + 1 < count, egui::Button::new("⏷"))
                                    .clicked()
                                {
                                    swap = Some((i, i + 1));
                                }
                                if ui
                                    .button("🗙")
                                    .on_hover_text(tr("Hapus", "Remove"))
                                    .clicked()
                                {
                                    remove = Some(i);
                                }
                                ui.add(
                                    egui::Label::new(favorite.path.display().to_string())
                                        .truncate(),
                                );
                            });
                        }
                    });
                if count == 0 {
                    ui.weak(tr("Belum ada favorit.", "There are no favorites yet."));
                }
                if let Some((a, b)) = swap {
                    app.settings.favorites.swap(a, b);
                }
                if let Some(i) = remove {
                    app.settings.favorites.remove(i);
                }
                buttons_close(ui)
            }
            Dialog::Wizard => wizard(app, ui),
            Dialog::About => {
                ui.set_width(420.0);
                ui.heading(format!("ZinRustin {}", crate::VERSION));
                ui.label(tr(
                    "Pengelola arsip untuk Linux, Windows, dan macOS.",
                    "An archive manager for Linux, Windows and macOS.",
                ));
                ui.label("© 2026 Krisna Anggara. MIT License.");
                ui.add_space(6.0);
                ui.label(tr(
                    "Proyek independen, tidak terkait dengan win.rar GmbH maupun WinRAR. Dukungan RAR memakai pustaka terbuka rars; format lain memakai zip, sevenz-rust2, unarc-rs, dan pustaka Rust lainnya.",
                    "An independent project, not affiliated with win.rar GmbH or WinRAR. RAR support uses the open library rars; other formats use zip, sevenz-rust2, unarc-rs and further Rust libraries.",
                ));
                if ui.link(crate::HOMEPAGE).clicked() {
                    let _ = util::open_external(crate::HOMEPAGE);
                }
                buttons_close(ui)
            }
            Dialog::Help => {
                ui.set_width(560.0_f32.min(room.x));
                ui.heading(tr("Bantuan", "Help"));
                egui::ScrollArea::vertical().max_height(room.y - 80.0).show(ui, |ui| {
                    ui.label(tr(
                        "Klik dua kali sebuah arsip untuk melihat isinya. Pilih file lalu tekan Tambah untuk mengompres, atau Ekstrak untuk mengeluarkan isinya. File juga bisa diseret ke jendela ini.",
                        "Double-click an archive to see what is in it. Select files and press Add to compress them, or Extract To to unpack. Files can also be dropped on this window.",
                    ));
                    ui.add_space(6.0);
                    ui.strong(tr("Pintasan keyboard", "Keyboard shortcuts"));
                    grid(ui, "keys", |ui| {
                        for (action, ..) in Action::ALL_KEYS {
                            if let Some(s) = action.shortcut() {
                                ui.monospace(ui.ctx().format_shortcut(&s));
                                ui.label(action.label());
                                ui.end_row();
                            }
                        }
                    });
                    ui.add_space(6.0);
                    ui.label(tr(
                        "Baris perintah: jalankan `zin --help`.",
                        "Command line: run `zin --help`.",
                    ));
                });
                buttons_close(ui)
            }
            Dialog::Add(add) => add.show(app, ui, room),
            Dialog::Extract(extract) => extract.show(app, ui, room),
            Dialog::Convert(convert) => convert.show(app, ui),
            Dialog::Find(find) => find.show(app, ui, room),
            Dialog::Benchmark(bench) => bench.show(app, ui),
            Dialog::Checksum(checksum) => checksum.show(app, ui, room),
            Dialog::Settings(preferences) => preferences.show(app, ui, room),
        }
    }
}

fn one_line(ui: &mut Ui, text: &mut String) -> Option<bool> {
    let edit = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
    if ui.memory(|m| m.focused().is_none()) {
        edit.request_focus();
    }
    buttons(ui, "OK", !text.trim().is_empty(), true)
}

fn buttons_close(ui: &mut Ui) -> bool {
    ui.add_space(8.0);
    let close = ui
        .button(RichText::new(tr("Tutup", "Close")).strong())
        .clicked();
    !(close || ui.input(|i| i.key_pressed(Key::Escape)))
}

fn wizard(app: &mut App, ui: &mut Ui) -> bool {
    ui.set_width(440.0);
    ui.heading(tr(
        "Wizard: mau melakukan apa?",
        "Wizard: what do you want to do?",
    ));
    ui.add_space(6.0);
    let pick = |title: &str, app: &App| {
        rfd::FileDialog::new()
            .set_title(title)
            .set_directory(&app.folder)
            .pick_files()
    };
    let wide = |ui: &mut Ui, text: &str| {
        ui.add_sized([ui.available_width(), 34.0], egui::Button::new(text))
            .clicked()
    };
    if wide(
        ui,
        tr("Membuka (mengekstrak) sebuah arsip", "Unpack an archive"),
    ) {
        if let Some(files) = pick(tr("Pilih arsip", "Choose archives"), app) {
            app.dialog = Some(Dialog::extract(app, files, None));
        }
        return false;
    }
    if wide(ui, tr("Membuat arsip baru", "Create a new archive")) {
        if let Some(files) = pick(tr("Pilih file", "Choose files"), app) {
            app.dialog = Some(Dialog::add(app, files));
        }
        return false;
    }
    if wide(
        ui,
        tr(
            "Menambah file ke arsip yang ada",
            "Add files to an existing archive",
        ),
    ) {
        let archive = rfd::FileDialog::new()
            .set_title(tr("Pilih arsip", "Choose the archive"))
            .set_directory(&app.folder)
            .pick_file();
        if let Some(archive) = archive {
            if let Some(files) = pick(
                tr("Pilih file untuk ditambahkan", "Choose files to add"),
                app,
            ) {
                let mut dialog = Dialog::add(app, files);
                if let Dialog::Add(add) = &mut dialog {
                    add.archive = archive.display().to_string();
                    add.updating = true;
                    add.options.prefix.clear();
                    if let Some(format) = Format::from_name(&archive) {
                        add.options.format = format.ext();
                    }
                }
                app.dialog = Some(dialog);
            }
        }
        return false;
    }
    buttons_close(ui)
}

fn info(ui: &mut Ui, path: &Path, listing: &Listing) {
    ui.set_width(460.0);
    ui.heading(ctx::display(path));
    let i = &listing.info;
    let files = listing.entries.iter().filter(|e| !e.is_dir).count() as u64;
    let folders = listing.entries.len() as u64 - files;
    let yes = |on| {
        if on {
            tr("Ya", "Yes")
        } else {
            tr("Tidak", "No")
        }
        .to_string()
    };
    let ratio = listing.ratio().unwrap_or(100);
    ui.add(
        egui::ProgressBar::new((ratio as f32 / 100.0).min(1.0))
            .text(format!("{}: {ratio}%", tr("Rasio", "Ratio"))),
    );
    ui.add_space(4.0);
    let mut rows = vec![
        ("Format", i.version.clone()),
        (
            tr("Ukuran asli", "Original size"),
            format!("{} B", util::group(listing.total_size())),
        ),
        (
            tr("Ukuran arsip", "Archive size"),
            format!("{} B", util::group(i.archive_size)),
        ),
        ("File", util::group(files)),
        ("Folder", util::group(folders)),
        (tr("Volume", "Volumes"), util::group(i.volumes as u64)),
        ("Solid", yes(i.solid)),
        (tr("Terenkripsi", "Encrypted"), yes(i.encrypted)),
        (
            tr("Nama file terenkripsi", "Encrypted file names"),
            yes(i.names_encrypted),
        ),
        (tr("Terkunci", "Locked"), yes(i.locked)),
        ("SFX", yes(i.sfx)),
        (
            tr("Data pemulihan", "Recovery data"),
            match i.recovery {
                Some(0) => yes(true),
                Some(p) => format!("{p}%"),
                None if recovery::sidecar_name(path).exists() => ".zrr".into(),
                None => yes(false),
            },
        ),
    ];
    if let Some(comment) = &i.comment {
        rows.push((tr("Komentar", "Comment"), format!("{} B", comment.len())));
    }
    grid(ui, "info", |ui| {
        for (label, value) in rows {
            ui.label(label);
            ui.add(egui::Label::new(value).selectable(true));
            ui.end_row();
        }
    });
}

fn sfx_options(ui: &mut Ui, c: &mut sfx::Config, window: &mut bool, module: &mut String) {
    grid(ui, "sfx", |ui| {
        ui.label(tr("Modul", "Module"));
        ui.horizontal(|ui| {
            ui.radio_value(window, true, tr("Jendela", "Window"));
            ui.radio_value(window, false, "Terminal");
        });
        ui.end_row();
        ui.label(tr("Modul lain", "Other module"));
        ui.add(
            egui::TextEdit::singleline(module)
                .hint_text(tr("kosong: sistem ini", "empty: this system"))
                .desired_width(280.0),
        )
        .on_hover_text(tr(
            "File zin atau zinrustin untuk sistem lain, misalnya zin.exe untuk membuat SFX Windows",
            "The zin or zinrustin file of another system, such as zin.exe for a Windows SFX",
        ));
        ui.end_row();
        for (label, value) in [
            (tr("Judul", "Title"), &mut c.title),
            (tr("Folder tujuan", "Destination"), &mut c.dest),
            (tr("Jalankan sebelum", "Run before"), &mut c.run_before),
            (tr("Jalankan setelah", "Run after"), &mut c.run_after),
        ] {
            ui.label(label);
            ui.add(egui::TextEdit::singleline(value).desired_width(280.0));
            ui.end_row();
        }
        ui.label(tr("Timpa file", "Overwrite"));
        overwrite_combo(ui, &mut c.overwrite);
        ui.end_row();
    });
    ui.checkbox(
        &mut c.silent,
        tr("Mulai tanpa bertanya", "Start without asking"),
    );
    ui.checkbox(
        &mut c.temporary,
        tr(
            "Ekstrak ke folder sementara",
            "Unpack to a temporary folder",
        ),
    );
    ui.label(tr("Teks", "Text"));
    ui.add(
        egui::TextEdit::multiline(&mut c.text)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    ui.label(tr("Lisensi", "Licence"));
    ui.add(
        egui::TextEdit::multiline(&mut c.license)
            .desired_rows(3)
            .desired_width(f32::INFINITY),
    );
}

fn overwrite_combo(ui: &mut Ui, value: &mut Overwrite) {
    combo(
        ui,
        "overwrite",
        value,
        &[
            (Overwrite::Ask, tr("Tanya dulu", "Ask before overwrite")),
            (
                Overwrite::All,
                tr("Timpa tanpa tanya", "Overwrite without prompt"),
            ),
            (
                Overwrite::Skip,
                tr("Lewati yang sudah ada", "Skip existing files"),
            ),
            (
                Overwrite::Rename,
                tr("Ganti nama otomatis", "Rename automatically"),
            ),
            (
                Overwrite::RenameExisting,
                tr("Ganti nama file lama", "Rename the existing files"),
            ),
        ],
    );
}

fn after_combo(ui: &mut Ui, value: &mut After) {
    combo(
        ui,
        "after",
        value,
        &[
            (After::Never, tr("Tidak pernah", "Never")),
            (After::Ask, tr("Tanya dulu", "Ask")),
            (After::Always, tr("Selalu", "Always")),
        ],
    );
}

impl Add {
    /// Fills the fields from a profile.
    fn take(&mut self, options: create::Options) {
        let size = |v: Option<u64>| match v {
            None => String::new(),
            Some(n) if n % (1 << 20) == 0 => format!("{} MB", n >> 20),
            Some(n) if n % 1_000_000 == 0 => format!("{}M", n / 1_000_000),
            Some(n) => n.to_string(),
        };
        self.volume = size(options.volume_size);
        self.dictionary = size(options.dictionary);
        self.include = list(&options.include);
        self.exclude = list(&options.exclude);
        self.store = list(&options.store_masks);
        let prefix = std::mem::take(&mut self.options.prefix);
        self.options = options;
        self.options.prefix = prefix;
        if !self.updating {
            self.set_extension();
        }
    }

    fn format(&self) -> Option<Format> {
        self.options.target_format()
    }

    fn set_extension(&mut self) {
        let path = PathBuf::from(&self.archive);
        if Format::from_name(&path).is_none() {
            self.archive += &format!(".{}", self.options.format);
            return;
        }
        let stem = extract::stem(&path);
        let name = format!("{stem}.{}", self.options.format);
        self.archive = path.with_file_name(name).display().to_string();
    }

    /// Checks the fields and moves them into the options.
    fn collect(&mut self) -> Result<create::Options, &'static str> {
        let mut o = self.options.clone();
        let size = |text: &str, unit: &str| {
            let text = text.trim();
            if text.is_empty() {
                return Ok(None);
            }
            let plain = text.bytes().all(|b| b.is_ascii_digit() || b == b'.');
            util::parse_size(&if plain {
                format!("{text}{unit}")
            } else {
                text.into()
            })
            .map(Some)
            .ok_or(tr("Ukuran tidak valid", "The size is not valid"))
        };
        o.volume_size = size(&self.volume, "")?;
        o.dictionary = size(&self.dictionary, "mb")?;
        if self.password != self.repeat && !self.show {
            return Err(tr("Kata sandi tidak sama", "The passwords do not match"));
        }
        let format = self.format();
        let secret = format.is_some_and(Format::has_password) && !self.password.is_empty();
        o.password = secret.then(|| self.password.clone());
        o.include = mask::split(&self.include);
        o.exclude = mask::split(&self.exclude);
        o.store_masks = mask::split(&self.store);
        let bad = tr(
            "Waktu tidak valid. Contoh: 2026-01-31 atau 5d12h",
            "The time is not valid. Examples: 2026-01-31 or 5d12h",
        );
        o.newer_than = time_filter(&self.newer).ok_or(bad)?;
        o.older_than = time_filter(&self.older).ok_or(bad)?;
        if !self.comment.is_empty() && format.is_some_and(Format::has_comment) {
            o.comment = Some(self.comment.clone());
        }
        if self.inputs.is_empty() {
            return Err(tr(
                "Pilih file di tab File",
                "Choose files on the Files tab",
            ));
        }
        if self.archive.trim().is_empty() {
            return Err(tr("Nama arsip kosong", "The archive name is empty"));
        }
        Ok(o)
    }

    fn show(&mut self, app: &mut App, ui: &mut Ui, room: egui::Vec2) -> bool {
        ui.set_width(660.0_f32.min(room.x));
        ui.heading(tr(
            "Nama arsip dan parameter",
            "Archive name and parameters",
        ));
        tabs(
            ui,
            &mut self.tab,
            &[
                tr("Umum", "General"),
                tr("Lanjutan", "Advanced"),
                "File",
                tr("Cadangan", "Backup"),
                tr("Waktu", "Time"),
                tr("Komentar", "Comment"),
                "SFX",
            ],
        );
        egui::ScrollArea::vertical()
            .max_height((room.y - 120.0).max(160.0))
            .min_scrolled_height((room.y - 120.0).clamp(160.0, 390.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                match self.tab {
                    0 => self.general(app, ui),
                    1 => self.advanced(app, ui),
                    2 => self.files(app, ui),
                    3 => self.backup(ui),
                    4 => self.time(ui),
                    5 => {
                        let has = self.format().is_some_and(Format::has_comment);
                        ui.add_enabled(
                            has,
                            egui::TextEdit::multiline(&mut self.comment)
                                .code_editor()
                                .desired_rows(14)
                                .desired_width(f32::INFINITY),
                        );
                        if !has {
                            ui.weak(tr(
                                "Hanya RAR dan ZIP yang memiliki komentar",
                                "Only RAR and ZIP archives have comments",
                            ));
                        }
                    }
                    _ => {
                        let can = matches!(
                            self.format(),
                            Some(Format::Rar | Format::Zip | Format::SevenZ)
                        ) && !self.updating;
                        self.options.sfx &= can;
                        ui.add_enabled(
                            can,
                            egui::Checkbox::new(
                                &mut self.options.sfx,
                                tr("Buat arsip SFX", "Create SFX archive"),
                            ),
                        );
                        let mut module = self
                            .options
                            .sfx_module
                            .as_ref()
                            .map(|m| m.display().to_string())
                            .unwrap_or_default();
                        ui.add_enabled_ui(self.options.sfx, |ui| {
                            sfx_options(
                                ui,
                                &mut self.options.sfx_config,
                                &mut self.options.sfx_window,
                                &mut module,
                            );
                        });
                        self.options.sfx_module =
                            Some(PathBuf::from(module)).filter(|m| !m.as_os_str().is_empty());
                    }
                }
            });
        if !self.problem.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.problem);
        }
        match buttons(ui, "OK", true, false) {
            Some(true) => match self.collect() {
                Ok(options) => {
                    self.start(app, options);
                    false
                }
                Err(problem) => {
                    self.problem = problem.into();
                    true
                }
            },
            Some(false) => false,
            None => true,
        }
    }

    fn start(&mut self, app: &mut App, options: create::Options) {
        // The name is relative to the folder shown, not to the program's.
        let archive = self.base.join(self.archive.trim());
        let base = self.base.clone();
        let inputs: Vec<Input> = self
            .inputs
            .iter()
            .map(|p| match p.parent() {
                Some(parent) => Input::below(p, parent),
                None => Input::new(p),
            })
            .collect();
        if self.separate && !self.updating {
            let folder = archive.parent().map_or(base, Path::to_path_buf);
            let mut job = Job::new(
                tr("Membuat arsip", "Creating archives"),
                &app.egui,
                move |ctx| {
                    create::create_separate(&folder, &inputs, &options, ctx)?;
                    Ok(Box::new(|app: &mut App| app.after_change(None)))
                },
            );
            job.power = self.power;
            job.wait = self.wait;
            job.hidden = self.hidden;
            app.queue(job);
            return;
        }
        let archive = if self.use_mask && !self.name_mask.is_empty() && !self.updating {
            create::name_by_mask(&archive, &self.name_mask)
        } else {
            archive
        };
        app.create(archive, inputs, options, self.power, self.wait, self.hidden);
    }

    fn general(&mut self, app: &mut App, ui: &mut Ui) {
        let format = self.format();
        ui.label(tr("Nama arsip", "Archive name"));
        ui.horizontal(|ui| {
            let width = ui.available_width() - 100.0;
            ui.add_enabled(
                !self.updating,
                egui::TextEdit::singleline(&mut self.archive).desired_width(width),
            );
            if ui
                .add_enabled(
                    !self.updating,
                    egui::Button::new(tr("Telusuri...", "Browse...")),
                )
                .clicked()
            {
                let picked = rfd::FileDialog::new()
                    .set_directory(&self.base)
                    .set_file_name(ctx::display(Path::new(&self.archive)))
                    .save_file();
                if let Some(path) = picked {
                    self.archive = path.display().to_string();
                    if let Some(f) = Format::from_name(&path) {
                        self.options.format = f.ext();
                    } else {
                        self.set_extension();
                    }
                }
            }
        });
        ui.horizontal_top(|ui| {
            grid(ui, "general", |ui| {
                ui.label(tr("Profil", "Profile"));
                let mut chosen = None;
                ui.menu_button(tr("Pilih...", "Choose..."), |ui| {
                    for profile in &app.settings.profiles {
                        if ui.button(&profile.name).clicked() {
                            chosen = Some(profile.clone());
                            ui.close();
                        }
                    }
                });
                if let Some(profile) = chosen {
                    self.name_mask.clone_from(&profile.name_mask);
                    self.use_mask = !profile.name_mask.is_empty();
                    let old = self.options.format.clone();
                    self.take(profile.options);
                    if self.updating {
                        self.options.format = old;
                    }
                }
                ui.end_row();
                ui.label("Format");
                ui.add_enabled_ui(!self.updating, |ui| {
                    if format_choice(ui, &mut self.options.format) {
                        self.set_extension();
                    }
                });
                ui.end_row();
                ui.label(tr("Metode kompresi", "Compression method"));
                combo(ui, "level", &mut self.options.level, &levels());
                ui.end_row();
                ui.label(tr("Mode pembaruan", "Update mode"));
                combo(
                    ui,
                    "update",
                    &mut self.options.update,
                    &[
                        (
                            UpdateMode::AddReplace,
                            tr("Tambah dan ganti", "Add and replace files"),
                        ),
                        (
                            UpdateMode::AddUpdate,
                            tr("Tambah dan perbarui", "Add and update files"),
                        ),
                        (
                            UpdateMode::Freshen,
                            tr("Hanya yang sudah ada", "Fresh existing files only"),
                        ),
                        (
                            UpdateMode::Synchronize,
                            tr("Sinkronkan isi arsip", "Synchronize archive contents"),
                        ),
                    ],
                );
                ui.end_row();
                ui.label(tr("Bagi menjadi volume", "Split to volumes, size"));
                let can = format.is_some_and(|f| !matches!(f, Format::Single(_))) && !self.updating;
                if !can {
                    self.volume.clear();
                }
                ui.add_enabled_ui(can, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.volume).desired_width(90.0))
                            .on_hover_text(tr(
                                "Contoh: 100 MB, 4 GB, 700M",
                                "Examples: 100 MB, 4 GB, 700M",
                            ));
                        ui.menu_button("⏷", |ui| {
                            for (label, value) in [
                                ("5 MB", "5 MB"),
                                ("25 MB (email)", "25M"),
                                ("100 MB", "100 MB"),
                                ("700 MB (CD)", "700 MB"),
                                ("4095 MB (FAT32)", "4095 MB"),
                                ("4481 MB (DVD+R)", "4481 MB"),
                                ("23040 MB (BD-R)", "23040 MB"),
                            ] {
                                if ui.button(label).clicked() {
                                    self.volume = value.into();
                                    ui.close();
                                }
                            }
                        });
                    });
                });
                ui.end_row();
            });
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.strong(tr("Opsi pengarsipan", "Archiving options"));
                let mut delete = self.options.delete_after.is_some();
                if ui
                    .checkbox(
                        &mut delete,
                        tr(
                            "Hapus file setelah diarsipkan",
                            "Delete files after archiving",
                        ),
                    )
                    .changed()
                {
                    self.options.delete_after = delete.then_some(Deletion::Permanent);
                }
                if let Some(how) = &mut self.options.delete_after {
                    combo(
                        ui,
                        "deletion",
                        how,
                        &[
                            (Deletion::Trash, tr("Pindah ke Sampah", "Move to the trash")),
                            (
                                Deletion::Permanent,
                                tr("Hapus permanen", "Delete permanently"),
                            ),
                            (
                                Deletion::Wipe,
                                tr("Hapus aman (timpa data)", "Wipe (overwrite data)"),
                            ),
                        ],
                    );
                }
                let solid = super::is_solid_format(format);
                self.options.solid &= solid;
                ui.add_enabled(
                    solid,
                    egui::Checkbox::new(
                        &mut self.options.solid,
                        tr("Buat arsip solid", "Create solid archive"),
                    ),
                );
                let mut recovery = self.options.recovery_percent > 0;
                if ui
                    .checkbox(
                        &mut recovery,
                        tr("Tambahkan data pemulihan", "Add recovery record"),
                    )
                    .changed()
                {
                    self.options.recovery_percent = if recovery { 3 } else { 0 };
                }
                ui.checkbox(
                    &mut self.options.test_after,
                    tr("Uji file yang diarsipkan", "Test archived files"),
                );
                let rar = format == Some(Format::Rar);
                self.options.lock &= rar;
                ui.add_enabled(
                    rar,
                    egui::Checkbox::new(&mut self.options.lock, tr("Kunci arsip", "Lock archive")),
                );
            });
        });
        ui.separator();
        let can = format.is_some_and(Format::has_password);
        ui.add_enabled_ui(can, |ui| {
            grid(ui, "password", |ui| {
                ui.label(tr("Kata sandi", "Password"));
                password_field(ui, &mut self.password, self.show);
                ui.end_row();
                if !self.show {
                    ui.label(tr("Ulangi", "Repeat"));
                    password_field(ui, &mut self.repeat, false);
                    ui.end_row();
                }
            });
            ui.checkbox(&mut self.show, tr("Tampilkan kata sandi", "Show password"));
            let hide = format.is_some_and(Format::can_hide_names);
            self.options.encrypt_names &= hide;
            ui.add_enabled(
                hide,
                egui::Checkbox::new(
                    &mut self.options.encrypt_names,
                    tr("Enkripsi nama file", "Encrypt file names"),
                ),
            );
            if format == Some(Format::Zip) {
                ui.checkbox(
                    &mut self.options.zip_crypto,
                    tr(
                        "Enkripsi ZIP lama (lemah, untuk program tua)",
                        "ZIP legacy encryption (weak, for old programs)",
                    ),
                );
            }
        });
    }

    fn advanced(&mut self, app: &mut App, ui: &mut Ui) {
        let format = self.format();
        grid(ui, "advanced", |ui| {
            if matches!(format, Some(Format::Zip | Format::SevenZ)) {
                ui.label(tr("Algoritma", "Algorithm"));
                combo(
                    ui,
                    "method",
                    &mut self.options.method,
                    &[
                        (Method::Auto, tr("Otomatis", "Automatic")),
                        (Method::Deflate, "Deflate"),
                        (Method::Bzip2, "BZip2"),
                        (Method::Lzma, "LZMA / XZ"),
                        (Method::Zstd, "Zstandard"),
                        (Method::Ppmd, "PPMd"),
                    ],
                );
                ui.end_row();
            }
            ui.label(tr("Ukuran kamus (MB)", "Dictionary size (MB)"));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.dictionary).desired_width(90.0));
                ui.weak(tr("kosong: otomatis", "empty: automatic"));
            });
            ui.end_row();
            ui.label(tr("Jumlah thread", "Threads"));
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.options.threads).range(0..=256));
                ui.weak(tr("0: semua inti", "0: all cores"));
            });
            ui.end_row();
            ui.label(tr("Data pemulihan (%)", "Recovery record (%)"));
            ui.add(egui::Slider::new(
                &mut self.options.recovery_percent,
                0..=100,
            ));
            ui.end_row();
            ui.label(tr("Volume pemulihan", "Recovery volumes"));
            ui.add_enabled(
                !self.volume.trim().is_empty(),
                egui::DragValue::new(&mut self.options.recovery_volumes).range(0..=1000),
            );
            ui.end_row();
            ui.label("");
            power_combo(ui, &mut self.power);
            ui.end_row();
        });
        ui.checkbox(
            &mut self.options.quick_open,
            tr("Informasi buka cepat (RAR)", "Quick open information (RAR)"),
        );
        ui.checkbox(
            &mut self.hidden,
            tr("Kerjakan di latar belakang", "Work in the background"),
        );
        ui.checkbox(
            &mut self.wait,
            tr(
                "Tunggu sampai operasi lain selesai",
                "Wait until other operations are done",
            ),
        );
        ui.checkbox(
            &mut self.options.store_links,
            tr(
                "Simpan tautan simbolik sebagai tautan",
                "Store symbolic links as links",
            ),
        );
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(tr("Simpan sebagai profil", "Save as a profile"));
            ui.add(egui::TextEdit::singleline(&mut self.profile).desired_width(160.0));
            if ui
                .add_enabled(
                    !self.profile.trim().is_empty(),
                    egui::Button::new(tr("Simpan", "Save")),
                )
                .clicked()
            {
                match self.collect() {
                    Ok(options) => {
                        let name = self.profile.trim().to_string();
                        app.settings
                            .profiles
                            .retain(|p| p.name != name || p.default);
                        app.settings.profiles.push(Profile {
                            name,
                            options,
                            name_mask: if self.use_mask {
                                self.name_mask.clone()
                            } else {
                                String::new()
                            },
                            default: false,
                        });
                        self.problem = tr("Profil tersimpan", "Profile saved").into();
                    }
                    Err(problem) => self.problem = problem.into(),
                }
            }
        });
    }

    fn files(&mut self, app: &mut App, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong(format!(
                "{} ({})",
                tr("File yang ditambahkan", "Files to add"),
                self.inputs.len()
            ));
            if ui.button(tr("Tambah file...", "Append files...")).clicked() {
                let picked = rfd::FileDialog::new()
                    .set_directory(&app.folder)
                    .pick_files();
                self.inputs.extend(picked.unwrap_or_default());
            }
            if ui
                .button(tr("Tambah folder...", "Append folder..."))
                .clicked()
            {
                let picked = rfd::FileDialog::new()
                    .set_directory(&app.folder)
                    .pick_folders();
                self.inputs.extend(picked.unwrap_or_default());
            }
        });
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("inputs")
            .max_height(110.0)
            .show(ui, |ui| {
                for (i, path) in self.inputs.iter().enumerate().take(500) {
                    ui.horizontal(|ui| {
                        if ui.small_button("🗙").clicked() {
                            remove = Some(i);
                        }
                        ui.add(egui::Label::new(path.display().to_string()).truncate());
                    });
                }
            });
        if let Some(i) = remove {
            self.inputs.remove(i);
        }
        ui.separator();
        grid(ui, "files", |ui| {
            for (label, value) in [
                (tr("Sertakan hanya", "Include only"), &mut self.include),
                (tr("Kecualikan", "Files to exclude"), &mut self.exclude),
                (
                    tr("Simpan tanpa kompresi", "Store without compression"),
                    &mut self.store,
                ),
            ] {
                ui.label(label);
                ui.add(
                    egui::TextEdit::singleline(value)
                        .hint_text("*.jpg *.mp4")
                        .desired_width(300.0),
                );
                ui.end_row();
            }
            ui.label(tr("Path file", "File paths"));
            combo(
                ui,
                "paths",
                &mut self.options.paths,
                &[
                    (
                        StorePaths::Relative,
                        tr("Simpan path relatif", "Store relative paths"),
                    ),
                    (
                        StorePaths::Full,
                        tr("Simpan path lengkap", "Store full paths"),
                    ),
                    (
                        StorePaths::FullWithDrive,
                        tr("Lengkap dengan huruf drive", "Full paths with drive letter"),
                    ),
                    (
                        StorePaths::None,
                        tr("Jangan simpan path", "Do not store paths"),
                    ),
                ],
            );
            ui.end_row();
            ui.label(tr("Folder di dalam arsip", "Folder in the archive"));
            ui.add(egui::TextEdit::singleline(&mut self.options.prefix).desired_width(300.0));
            ui.end_row();
        });
        ui.checkbox(
            &mut self.options.empty_dirs,
            tr("Simpan folder", "Store folders"),
        );
        ui.add_enabled(
            !self.updating,
            egui::Checkbox::new(
                &mut self.separate,
                tr(
                    "Tiap file ke arsip terpisah",
                    "Put each file to separate archive",
                ),
            ),
        );
    }

    fn backup(&mut self, ui: &mut Ui) {
        ui.checkbox(
            &mut self.options.fresh,
            tr(
                "Buat ulang arsip dari awal",
                "Erase the old archive contents",
            ),
        );
        #[cfg(windows)]
        {
            ui.checkbox(
                &mut self.options.only_archive_attr,
                tr(
                    "Hanya file dengan atribut arsip",
                    "Add only files with the archive attribute",
                ),
            );
            ui.checkbox(
                &mut self.options.clear_archive_attr,
                tr(
                    "Hapus atribut arsip setelahnya",
                    "Clear the archive attribute after compressing",
                ),
            );
        }
        ui.checkbox(
            &mut self.use_mask,
            tr("Buat nama arsip dari pola", "Generate archive name by mask"),
        );
        ui.add_enabled_ui(self.use_mask, |ui| {
            if self.use_mask && self.name_mask.is_empty() {
                self.name_mask = "{-}YYYYMMDD{-}HHMMSS".into();
            }
            ui.text_edit_singleline(&mut self.name_mask);
            if self.use_mask {
                let name = create::name_by_mask(&self.base.join(&self.archive), &self.name_mask);
                ui.weak(ctx::display(&name));
            }
            ui.weak(tr(
                "Y tahun, M bulan, D hari, H jam, I menit, S detik, W minggu, N nomor; {teks} tetap",
                "Y year, M month, D day, H hour, I minute, S second, W week, N number; {text} is kept",
            ));
        });
        ui.horizontal(|ui| {
            let mut keep = self.options.keep_versions > 0;
            if ui
                .checkbox(
                    &mut keep,
                    tr(
                        "Simpan versi file sebelumnya",
                        "Keep previous file versions",
                    ),
                )
                .changed()
            {
                self.options.keep_versions = if keep { 10 } else { 0 };
            }
            if keep {
                ui.add(egui::DragValue::new(&mut self.options.keep_versions).range(1..=10_000));
            }
        });
    }

    fn time(&mut self, ui: &mut Ui) {
        ui.label(tr(
            "Waktu modifikasi selalu disimpan.",
            "The modification time is always stored.",
        ));
        ui.checkbox(
            &mut self.options.store_created,
            tr("Simpan waktu pembuatan", "Store creation time"),
        );
        ui.checkbox(
            &mut self.options.store_accessed,
            tr("Simpan waktu akses terakhir", "Store last access time"),
        );
        ui.add_space(6.0);
        grid(ui, "time", |ui| {
            ui.label(tr(
                "Hanya file yang lebih baru dari",
                "Only files newer than",
            ));
            ui.add(egui::TextEdit::singleline(&mut self.newer).hint_text("2026-01-31 / 5d12h"));
            ui.end_row();
            ui.label(tr(
                "Hanya file yang lebih lama dari",
                "Only files older than",
            ));
            ui.add(egui::TextEdit::singleline(&mut self.older).hint_text("2026-01-31 / 5d12h"));
            ui.end_row();
            ui.label(tr("Waktu arsip", "Archive time"));
            combo(
                ui,
                "archive_time",
                &mut self.options.archive_time,
                &[
                    (
                        ArchiveTime::Now,
                        tr("Waktu sekarang", "Current system time"),
                    ),
                    (
                        ArchiveTime::Original,
                        tr("Waktu arsip semula", "Original archive time"),
                    ),
                    (
                        ArchiveTime::Newest,
                        tr("Waktu file terbaru", "Latest file time"),
                    ),
                ],
            );
            ui.end_row();
        });
    }
}

impl Extract {
    fn show(&mut self, app: &mut App, ui: &mut Ui, room: egui::Vec2) -> bool {
        ui.set_width(620.0_f32.min(room.x));
        ui.heading(tr("Path dan opsi ekstraksi", "Extraction path and options"));
        let names: Vec<String> = self.archives.iter().map(|a| ctx::display(a)).collect();
        ui.add(egui::Label::new(RichText::new(names.join(", ")).weak()).truncate());
        ui.label(tr(
            "Folder tujuan (dibuat jika belum ada)",
            "Destination path (will be created if it does not exist)",
        ));
        browse_folder(ui, &mut self.dest);
        tabs(
            ui,
            &mut self.tab,
            &[tr("Umum", "General"), tr("Lanjutan", "Advanced")],
        );
        let o = &mut self.options;
        egui::ScrollArea::vertical()
            .max_height((room.y - 190.0).max(140.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if self.tab == 0 {
                    ui.columns(2, |columns| {
                        let ui = &mut columns[0];
                        ui.strong(tr("Mode pembaruan", "Update mode"));
                        for (value, label) in [
                            (
                                Update::Replace,
                                tr("Ekstrak dan ganti file", "Extract and replace files"),
                            ),
                            (
                                Update::Newer,
                                tr("Ekstrak dan perbarui file", "Extract and update files"),
                            ),
                            (
                                Update::Freshen,
                                tr("Hanya file yang sudah ada", "Fresh existing files only"),
                            ),
                        ] {
                            ui.radio_value(&mut o.update, value, label);
                        }
                        ui.add_space(6.0);
                        ui.strong(tr("Mode timpa", "Overwrite mode"));
                        overwrite_combo(ui, &mut o.overwrite);
                        ui.add_space(6.0);
                        ui.strong(tr("Lain-lain", "Miscellaneous"));
                        ui.checkbox(
                            &mut o.subfolder,
                            tr(
                                "Tiap arsip ke subfolder sendiri",
                                "Extract archives to subfolders",
                            ),
                        );
                        ui.add_enabled(
                            o.subfolder,
                            egui::Checkbox::new(
                                &mut o.remove_redundant,
                                tr("Buang folder ganda", "Remove redundant folders"),
                            ),
                        );
                        ui.checkbox(
                            &mut o.keep_broken,
                            tr("Simpan file rusak", "Keep broken files"),
                        );
                        ui.checkbox(
                            &mut self.open_folder,
                            tr("Buka folder setelah selesai", "Show the folder when done"),
                        );
                        if self.selected.is_some() {
                            ui.checkbox(
                                &mut self.only_selected,
                                tr("Hanya file yang dipilih", "Only the selected files"),
                            );
                        }
                        let ui = &mut columns[1];
                        ui.strong(tr(
                            "Tujuan sebelumnya dan tempat",
                            "Previous destinations and places",
                        ));
                        let mut pick = None;
                        egui::ScrollArea::both()
                            .id_salt("places")
                            .max_height(170.0)
                            .show(ui, |ui| {
                                for path in &app.settings.recent_dest {
                                    let label = path.display().to_string();
                                    if ui.selectable_label(self.dest == label, &label).clicked() {
                                        pick = Some(path.clone());
                                    }
                                }
                                let current = PathBuf::from(&self.dest);
                                for root in app.drives.clone() {
                                    super::branch(
                                        ui,
                                        &mut app.folders,
                                        &root,
                                        &current,
                                        &mut pick,
                                        true,
                                    );
                                }
                            });
                        if let Some(path) = pick {
                            self.dest = path.display().to_string();
                        }
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.folder)
                                    .hint_text(tr("Folder baru", "New folder"))
                                    .desired_width(140.0),
                            );
                            let ready = !self.folder.trim().is_empty();
                            if ui
                                .add_enabled(ready, egui::Button::new(tr("Buat", "Create")))
                                .clicked()
                            {
                                let path = Path::new(&self.dest).join(self.folder.trim());
                                if std::fs::create_dir_all(&path).is_ok() {
                                    app.folders.clear();
                                    self.dest = path.display().to_string();
                                    self.folder.clear();
                                }
                            }
                        });
                    });
                } else {
                    ui.strong(tr("Path file", "File paths"));
                    for (i, label) in [
                        tr("Ekstrak path relatif", "Extract relative paths"),
                        tr("Ekstrak path lengkap", "Extract full paths"),
                        tr("Tanpa path", "Do not extract paths"),
                        tr(
                            "Ekstrak path absolut (hati-hati)",
                            "Extract absolute paths (careful)",
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        ui.radio_value(&mut self.paths, i, label);
                    }
                    ui.add_space(6.0);
                    ui.strong(tr("Waktu file", "File time"));
                    ui.checkbox(
                        &mut o.set_modified,
                        tr("Atur waktu modifikasi", "Set modification time"),
                    );
                    ui.checkbox(
                        &mut o.set_created,
                        tr("Atur waktu pembuatan", "Set creation time"),
                    );
                    ui.checkbox(
                        &mut o.set_accessed,
                        tr("Atur waktu akses", "Set last access time"),
                    );
                    ui.add_space(6.0);
                    ui.strong(tr("Atribut", "Attributes"));
                    ui.checkbox(
                        &mut o.attributes,
                        tr(
                            "Pulihkan atribut dan izin",
                            "Restore attributes and permissions",
                        ),
                    );
                    ui.checkbox(
                        &mut o.links,
                        tr("Buat tautan simbolik", "Create symbolic links"),
                    );
                    ui.add_enabled(
                        o.links,
                        egui::Checkbox::new(
                            &mut o.unsafe_links,
                            tr(
                                "Izinkan tautan ke luar folder tujuan",
                                "Allow links that lead out of the destination",
                            ),
                        ),
                    );
                    if cfg!(windows) {
                        ui.checkbox(
                            &mut o.mark_of_web,
                            tr("Teruskan Mark of the Web", "Propagate the Mark of the Web"),
                        );
                    }
                    ui.add_space(6.0);
                    ui.strong(tr(
                        "Hapus arsip setelah diekstrak",
                        "Delete archive after extraction",
                    ));
                    after_combo(ui, &mut o.delete_archive);
                    ui.checkbox(
                        &mut self.wait,
                        tr(
                            "Tunggu sampai operasi lain selesai",
                            "Wait until other operations are done",
                        ),
                    );
                }
            });
        ui.checkbox(
            &mut self.save,
            tr("Simpan pengaturan ini", "Save these settings"),
        );
        match buttons(ui, "OK", !self.dest.trim().is_empty(), true) {
            Some(true) => {
                self.start(app);
                false
            }
            Some(false) => false,
            None => true,
        }
    }

    fn start(&mut self, app: &mut App) {
        let mut options = self.options.clone();
        options.dest = app.folder.join(sfx::expand(self.dest.trim()));
        let inner = if self.only_selected {
            self.inner.clone()
        } else {
            String::new()
        };
        options.paths = match self.paths {
            0 => Paths::Relative(inner),
            1 => Paths::Full,
            2 => Paths::None,
            _ => Paths::Absolute,
        };
        if self.only_selected {
            options.select = self.selected.clone();
        }
        if let Some(open) = app.opened.last() {
            options.known = Some((*open.listing).clone());
        }
        if self.save {
            let d = &mut app.settings.extract;
            d.overwrite = options.overwrite;
            d.update = options.update;
            d.keep_broken = options.keep_broken;
            d.open_folder = self.open_folder;
            d.subfolder = options.subfolder;
            d.remove_redundant = options.remove_redundant;
            d.set_modified = options.set_modified;
            d.set_created = options.set_created;
            d.set_accessed = options.set_accessed;
            d.attributes = options.attributes;
            d.links = options.links;
            d.mark_of_web = options.mark_of_web;
            d.delete_archive = options.delete_archive;
        }
        app.settings.remember_dest(&options.dest);
        app.extract(self.archives.clone(), options, self.open_folder, self.wait);
    }
}

impl Convert {
    fn show(&mut self, app: &mut App, ui: &mut Ui) -> bool {
        ui.set_width(480.0);
        ui.heading(tr("Konversi arsip", "Convert archives"));
        egui::ScrollArea::vertical()
            .max_height(110.0)
            .show(ui, |ui| {
                for path in &self.archives {
                    ui.label(ctx::display(path));
                }
            });
        ui.separator();
        grid(ui, "convert", |ui| {
            ui.label(tr("Format tujuan", "Target format"));
            format_choice(ui, &mut self.options.format);
            ui.end_row();
            ui.label(tr("Metode kompresi", "Compression method"));
            combo(ui, "level", &mut self.options.level, &levels());
            ui.end_row();
            let format = self.options.target_format();
            ui.label(tr("Kata sandi baru", "New password"));
            ui.add_enabled_ui(format.is_some_and(Format::has_password), |ui| {
                password_field(ui, &mut self.password, false);
            });
            ui.end_row();
        });
        let solid = super::is_solid_format(self.options.target_format());
        self.options.solid &= solid;
        ui.add_enabled(
            solid,
            egui::Checkbox::new(&mut self.options.solid, tr("Arsip solid", "Solid archive")),
        );
        ui.label(tr(
            "Folder hasil (kosong: folder yang sama)",
            "Folder for the results (empty: the same folder)",
        ));
        browse_folder(ui, &mut self.folder);
        ui.checkbox(
            &mut self.delete,
            tr("Hapus arsip asli", "Delete original archives"),
        );
        ui.checkbox(
            &mut self.skip_same,
            tr(
                "Lewati arsip yang sudah berformat itu",
                "Skip archives already in that format",
            ),
        );
        match buttons(ui, "OK", true, true) {
            Some(true) => {
                self.start(app);
                false
            }
            Some(false) => false,
            None => true,
        }
    }

    fn start(&mut self, app: &mut App) {
        let archives = self.archives.clone();
        let mut options = self.options.clone();
        let format = options.target_format();
        if !self.password.is_empty() && format.is_some_and(Format::has_password) {
            options.password = Some(self.password.clone());
        }
        let folder = Some(PathBuf::from(self.folder.trim())).filter(|f| !f.as_os_str().is_empty());
        let (delete, skip) = (self.delete, self.skip_same);
        let password = app.password();
        app.run(Action::Convert.label(), move |ctx| {
            let format = format.ok_or_else(|| crate::Error::msg("format"))?;
            let mut lines = Vec::new();
            for archive in &archives {
                let old = crate::formats::detect(archive)?.format;
                if skip && old == format {
                    lines.push((
                        false,
                        format!("{}: {}", ctx::display(archive), tr("dilewati", "skipped")),
                    ));
                    continue;
                }
                let target = modify::converted_name(archive, format, folder.as_deref());
                // Never on top of another archive or the original.
                let target = util::free_name(&target);
                let made = modify::convert(archive, &target, &options, password.clone(), ctx)?;
                lines.push((
                    false,
                    format!(
                        "{} -> {} ({})",
                        ctx::display(archive),
                        ctx::display(&target),
                        util::human(made.packed)
                    ),
                ));
                if delete {
                    for part in crate::volumes::discover(archive).parts {
                        util::delete(&part, Deletion::Trash)?;
                    }
                }
            }
            Ok(Box::new(move |app: &mut App| {
                app.opened.retain(|o| o.path.exists());
                app.refresh();
                app.dialog = Some(Dialog::Messages {
                    title: Action::Convert.label().into(),
                    lines,
                });
            }))
        });
    }
}

impl Find {
    fn start(&mut self, egui: &egui::Context) {
        self.problem.clear();
        self.selected = None;
        self.results.lock().unwrap().clear();
        self.query.folder = PathBuf::from(self.folder.trim());
        self.query.masks = mask::split(&self.masks);
        self.query.only_archives = self.query.folder.is_file();
        let (query, results, repaint) = (self.query.clone(), self.results.clone(), egui.clone());
        let mut job = Job::new("", egui, move |ctx| {
            find::search(&query, ctx, &mut |found| {
                results.lock().unwrap().push(found);
                repaint.request_repaint();
            })?;
            Ok(Box::new(|_: &mut App| {}))
        });
        job.start();
        self.job = Some(job);
    }

    fn show(&mut self, app: &mut App, ui: &mut Ui, room: egui::Vec2) -> bool {
        if let Some(job) = &mut self.job {
            if let Some(result) = job.poll() {
                if let Err(e) = result {
                    if !matches!(e, crate::Error::Cancelled) {
                        self.problem = e.to_string();
                    }
                }
                self.job = None;
            }
        }
        ui.set_width(680.0_f32.min(room.x));
        ui.heading(tr("Cari file", "Find files"));
        grid(ui, "find", |ui| {
            ui.label(tr("Nama file", "File names"));
            ui.add(egui::TextEdit::singleline(&mut self.masks).desired_width(360.0));
            ui.end_row();
            ui.label(tr("Teks di dalamnya", "String to find"));
            ui.add(egui::TextEdit::singleline(&mut self.query.text).desired_width(360.0));
            ui.end_row();
            ui.label(tr("Cari di", "Search in"));
            browse_folder(ui, &mut self.folder);
            ui.end_row();
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.query.subfolders, tr("Subfolder", "Subfolders"));
            ui.checkbox(
                &mut self.query.in_archives,
                tr("Di dalam arsip", "In archives"),
            );
            ui.checkbox(
                &mut self.query.match_case,
                tr("Beda huruf besar", "Match case"),
            );
            ui.checkbox(&mut self.query.hex, tr("Heksadesimal", "Hexadecimal"));
        });
        ui.horizontal(|ui| match &self.job {
            Some(job) => {
                ui.spinner();
                if ui.button(tr("Hentikan", "Stop")).clicked() {
                    job.ctx.cancel();
                }
                ui.add(egui::Label::new(job.ctx.snapshot().current).truncate());
            }
            None => {
                if ui
                    .button(RichText::new(tr("Cari", "Find")).strong())
                    .clicked()
                    || ui.input(|i| i.key_pressed(Key::Enter))
                {
                    let egui = ui.ctx().clone();
                    self.start(&egui);
                }
            }
        });
        if !self.problem.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.problem);
        }
        ui.separator();
        let mut open = None;
        {
            let results = self.results.lock().unwrap();
            ui.label(format!("{} {}", results.len(), tr("ditemukan", "found")));
            egui::ScrollArea::both()
                .max_height((room.y - 290.0).max(100.0))
                .auto_shrink([false, true])
                .show_rows(ui, 20.0, results.len(), |ui, range| {
                    for i in range {
                        let f = &results[i];
                        let text = match &f.archive {
                            Some(a) => format!("{} > {}", a.display(), f.name),
                            None => f.name.clone(),
                        };
                        let row = format!(
                            "{text}   {}   {}",
                            util::human(f.size),
                            util::format_time(f.modified)
                        );
                        let response = ui.selectable_label(self.selected == Some(i), row);
                        if response.double_clicked() {
                            open = Some(f.clone());
                        } else if response.clicked() {
                            self.selected = Some(i);
                        }
                    }
                });
        }
        let mut stays = true;
        ui.horizontal(|ui| {
            let chosen = self
                .selected
                .and_then(|i| self.results.lock().unwrap().get(i).cloned());
            if ui
                .add_enabled(
                    chosen.is_some(),
                    egui::Button::new(tr("Buka lokasi", "Locate")),
                )
                .clicked()
            {
                open = chosen;
            }
            if ui.button(tr("Tutup", "Close")).clicked() || ui.input(|i| i.key_pressed(Key::Escape))
            {
                stays = false;
            }
        });
        if let Some(found) = open {
            match &found.archive {
                Some(archive) => {
                    let inner = found.name.rsplit_once('/').map_or("", |p| p.0);
                    app.visit(archive, inner.to_string());
                }
                None => {
                    let path = PathBuf::from(&found.name);
                    app.go(&dir_of(&path));
                    app.point(&found.name);
                }
            }
            stays = false;
        }
        if !stays {
            if let Some(job) = &self.job {
                job.ctx.cancel();
            }
        }
        stays
    }
}

impl Benchmark {
    fn start(&mut self, egui: &egui::Context) {
        self.stop();
        let (sample, threads) = (Arc::new(Mutex::new(bench::Sample::default())), self.threads);
        self.sample = sample.clone();
        let mut job = Job::new("", egui, move |ctx| {
            bench::run(threads, ctx, |s| {
                *sample.lock().unwrap() = s;
                false
            })?;
            Ok(Box::new(|_: &mut App| {}))
        });
        job.start();
        self.job = Some(job);
    }

    fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            job.ctx.cancel();
        }
    }

    fn show(&mut self, app: &mut App, ui: &mut Ui) -> bool {
        ui.set_width(380.0);
        ui.heading(tr(
            "Uji kecepatan dan perangkat keras",
            "Benchmark and hardware test",
        ));
        let s = *self.sample.lock().unwrap();
        grid(ui, "bench", |ui| {
            ui.label(tr("Kecepatan", "Speed"));
            ui.heading(format!("{} KB/s", util::group(s.speed as u64)));
            ui.end_row();
            ui.label(tr("Diproses", "Processed"));
            ui.label(util::human(s.bytes));
            ui.end_row();
            ui.label(tr("Waktu", "Elapsed time"));
            ui.label(util::duration(s.elapsed));
            ui.end_row();
            ui.label(tr("Kesalahan", "Errors"));
            ui.label(s.errors.to_string());
            ui.end_row();
            ui.label("Threads");
            ui.horizontal(|ui| {
                let changed = ui
                    .add(egui::DragValue::new(&mut self.threads).range(0..=256))
                    .changed();
                ui.weak(tr("0: semua inti", "0: all cores"));
                if changed && self.job.is_some() {
                    self.start(&app.egui);
                }
            });
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if self.job.is_some() {
                if ui.button(tr("Hentikan", "Stop")).clicked() {
                    self.stop();
                }
            } else if ui.button(tr("Mulai", "Start")).clicked() {
                self.start(&app.egui);
            }
        });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(200));
        let stays = buttons_close(ui);
        if !stays {
            self.stop();
        }
        stays
    }
}

/// What was pasted to compare with: a checksum, or a line of a list.
fn pasted(text: &str) -> String {
    let word = text.split_whitespace().next().unwrap_or_default();
    // Written as `sha256:...` on some download pages.
    let word = word.rsplit(':').next().unwrap_or_default();
    word.to_lowercase()
}

impl Checksum {
    fn show(&mut self, app: &mut App, ui: &mut Ui, room: egui::Vec2) -> bool {
        if self.job.as_mut().is_some_and(|j| j.poll().is_some()) {
            self.job = None;
        }
        let sums = self.sums.lock().unwrap().clone();
        ui.set_width(720.0_f32.min(room.x));
        ui.heading(tr("Checksum file", "File checksums"));
        if let [Some(Err(problem))] = sums.as_slice() {
            ui.colored_label(ui.visuals().error_fg_color, problem);
        }
        let error = ui.visuals().error_fg_color;
        if let [path] = self.files.as_slice() {
            ui.label(ctx::display(path));
            let found = sums[0].as_ref().and_then(|s| s.as_ref().ok());
            grid(ui, "checksums", |ui| {
                for (i, kind) in hash::Kind::ALL.into_iter().enumerate() {
                    ui.label(kind.name());
                    let sum = found.map_or("", |f| f[i].as_str());
                    ui.horizontal(|ui| {
                        let copy = egui::Button::new(tr("Salin", "Copy"));
                        if ui.add_enabled(found.is_some(), copy).clicked() {
                            ui.ctx().copy_text(sum.to_string());
                        }
                        let text = RichText::new(sum).monospace();
                        ui.add(egui::Label::new(text).truncate().selectable(true));
                    });
                    ui.end_row();
                }
            });
        } else {
            let kinds: Vec<(usize, &str)> = hash::Kind::ALL
                .into_iter()
                .enumerate()
                .map(|(i, k)| (i, k.name()))
                .collect();
            combo(ui, "kind", &mut self.kind, &kinds);
            egui::ScrollArea::both()
                .max_height((room.y - 230.0).clamp(80.0, 320.0))
                .auto_shrink([false, true])
                .show_rows(ui, 20.0, self.files.len(), |ui, range| {
                    for i in range {
                        let text = match &sums[i] {
                            None => RichText::new("..."),
                            Some(Ok(found)) => RichText::new(&found[self.kind]).monospace(),
                            Some(Err(e)) => RichText::new(e).color(error),
                        };
                        ui.horizontal(|ui| {
                            ui.label(ctx::display(&self.files[i]));
                            ui.add(egui::Label::new(text).extend().selectable(true));
                        });
                    }
                });
        }
        if let Some(job) = &self.job {
            ui.add(egui::ProgressBar::new(job.ctx.snapshot().fraction()).show_percentage());
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        ui.add_space(6.0);
        ui.label(tr("Bandingkan dengan", "Compare with"));
        ui.add(
            egui::TextEdit::singleline(&mut self.expected)
                .hint_text(tr("Tempel checksum di sini", "Paste a checksum here"))
                .desired_width(f32::INFINITY),
        );
        let expected = pasted(&self.expected);
        let same = sums.iter().position(|s| {
            let found = s.as_ref().and_then(|s| s.as_ref().ok());
            found.is_some_and(|f| f.contains(&expected))
        });
        match hash::Kind::of(&expected) {
            _ if expected.is_empty() => {}
            None => {
                ui.colored_label(error, tr("Ini bukan checksum.", "This is not a checksum."));
            }
            Some(kind) => match same {
                Some(i) => {
                    let green = if ui.visuals().dark_mode {
                        egui::Color32::from_rgb(110, 210, 120)
                    } else {
                        egui::Color32::from_rgb(20, 120, 40)
                    };
                    let text = format!(
                        "{} {}: {}",
                        kind.name(),
                        tr("cocok", "matches"),
                        ctx::display(&self.files[i])
                    );
                    ui.colored_label(green, RichText::new(text).strong());
                }
                None if self.job.is_some() => {}
                None => {
                    let text = format!("{} {}", kind.name(), tr("tidak cocok.", "does not match."));
                    ui.colored_label(error, RichText::new(text).strong());
                }
            },
        }
        ui.add_space(8.0);
        let mut stays = true;
        ui.horizontal(|ui| {
            if self.files.len() > 1 && ui.button(tr("Salin semua", "Copy all")).clicked() {
                let lines: Vec<String> = (self.files.iter().zip(&sums))
                    .filter_map(|(file, sums)| {
                        let found = sums.as_ref()?.as_ref().ok()?;
                        Some(hash::line(&found[self.kind], &ctx::display(file)))
                    })
                    .collect();
                ui.ctx().copy_text(lines.join("\n"));
            }
            if self.is_list
                && ui
                    .button(tr(
                        "Periksa file dalam daftar ini",
                        "Check the files in this list",
                    ))
                    .clicked()
            {
                app.verify(self.files[0].clone());
                stays = false;
            }
            if ui.button(tr("Tutup", "Close")).clicked() {
                stays = false;
            }
        });
        if ui.input(|i| i.key_pressed(Key::Escape)) && !egui::Popup::is_any_open(ui.ctx()) {
            stays = false;
        }
        if let Some(job) = self.job.as_ref().filter(|_| !stays) {
            job.ctx.cancel();
        }
        stays
    }
}

fn optional_folder(ui: &mut Ui, label: &str, value: &mut Option<PathBuf>) {
    ui.label(label);
    let mut text = value
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    browse_folder(ui, &mut text);
    *value = Some(PathBuf::from(text.trim())).filter(|p| !p.as_os_str().is_empty());
}

impl Preferences {
    fn show(&mut self, app: &mut App, ui: &mut Ui, room: egui::Vec2) -> bool {
        ui.set_width(600.0_f32.min(room.x));
        ui.heading(tr("Pengaturan", "Settings"));
        tabs(
            ui,
            &mut self.tab,
            &[
                tr("Umum", "General"),
                tr("Kompresi", "Compression"),
                "Path",
                tr("Daftar file", "File list"),
                tr("Penampil", "Viewer"),
                "Virus",
                tr("Integrasi", "Integration"),
            ],
        );
        egui::ScrollArea::vertical()
            .max_height((room.y - 120.0).max(160.0))
            .min_scrolled_height((room.y - 120.0).clamp(160.0, 330.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.page(ui);
            });
        match buttons(ui, "OK", true, false) {
            Some(true) => {
                // What the window itself keeps goes on as it is.
                let mut new = self.new.clone();
                new.recent.clone_from(&app.settings.recent);
                new.last_folder.clone_from(&app.settings.last_folder);
                new.update_checked = app.settings.update_checked;
                new.update_latest.clone_from(&app.settings.update_latest);
                new.update_skipped.clone_from(&app.settings.update_skipped);
                if !new.history {
                    new.recent.clear();
                    new.recent_dest.clear();
                }
                app.adopt(new);
                false
            }
            Some(false) => false,
            None => true,
        }
    }

    fn page(&mut self, ui: &mut Ui) {
        let s = &mut self.new;
        match self.tab {
            0 => {
                grid(ui, "general", |ui| {
                    ui.label(tr("Bahasa", "Language"));
                    combo(
                        ui,
                        "language",
                        &mut s.language,
                        &[
                            (Lang::Auto, tr("Ikuti sistem", "Follow the system")),
                            (Lang::Id, "Bahasa Indonesia"),
                            (Lang::En, "English"),
                        ],
                    );
                    ui.end_row();
                    ui.label(tr("Tema", "Theme"));
                    combo(
                        ui,
                        "theme",
                        &mut s.theme,
                        &[
                            (Theme::System, tr("Ikuti sistem", "Follow the system")),
                            (Theme::Light, tr("Terang", "Light")),
                            (Theme::Dark, tr("Gelap", "Dark")),
                        ],
                    );
                    ui.end_row();
                    ui.label(tr("Skala tampilan", "Display scale"));
                    ui.add(egui::Slider::new(&mut s.scale, 0.5..=3.0).step_by(0.1));
                    ui.end_row();
                    ui.label(tr("Jumlah thread", "Threads"));
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut s.threads).range(0..=256));
                        ui.weak(tr("0: semua inti", "0: all cores"));
                    });
                    ui.end_row();
                });
                ui.checkbox(
                    &mut s.toolbar_large,
                    tr("Tombol toolbar besar", "Large toolbar buttons"),
                );
                ui.checkbox(
                    &mut s.toolbar_text,
                    tr("Teks di toolbar", "Show button text"),
                );
                ui.checkbox(
                    &mut s.history,
                    tr(
                        "Ingat arsip dan folder terakhir",
                        "Remember recent archives and folders",
                    ),
                );
                ui.checkbox(
                    &mut s.keep_log,
                    tr("Catat operasi ke log", "Log operations"),
                );
                ui.checkbox(
                    &mut s.notify,
                    tr(
                        "Beri tahu saat pekerjaan lama selesai",
                        "Notify when long work is finished",
                    ),
                );
                ui.checkbox(
                    &mut s.check_updates,
                    tr(
                        "Periksa versi baru di GitHub sekali sehari",
                        "Check GitHub for a new version once a day",
                    ),
                );
                ui.checkbox(
                    &mut s.confirm_delete,
                    tr("Konfirmasi sebelum menghapus", "Confirm before deleting"),
                );
                ui.checkbox(
                    &mut s.delete_to_trash,
                    tr("Hapus file ke Sampah", "Delete files to the trash"),
                );
            }
            1 => {
                ui.label(tr(
                    "Profil kompresi. Profil bawaan dipakai saat dialog Tambah dibuka.",
                    "Compression profiles. The default one is used when the Add dialog opens.",
                ));
                let mut remove = None;
                let mut default = None;
                let count = s.profiles.len();
                for (i, p) in s.profiles.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        if ui
                            .radio(p.default, "")
                            .on_hover_text(tr("Bawaan", "Default"))
                            .clicked()
                        {
                            default = Some(i);
                        }
                        ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(150.0));
                        ui.push_id(i, |ui| {
                            format_choice(ui, &mut p.options.format);
                            combo(ui, "level", &mut p.options.level, &levels());
                        });
                        if ui.add_enabled(count > 1, egui::Button::new("🗙")).clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(at) = default {
                    for (i, p) in s.profiles.iter_mut().enumerate() {
                        p.default = i == at;
                    }
                }
                if let Some(i) = remove {
                    s.profiles.remove(i);
                }
                if ui.button(tr("Tambah profil", "Add profile")).clicked() {
                    s.profiles.push(Profile {
                        name: format!("{} {}", tr("Profil", "Profile"), count + 1),
                        options: create::Options::default(),
                        name_mask: String::new(),
                        default: false,
                    });
                }
            }
            2 => {
                optional_folder(
                    ui,
                    tr(
                        "Folder awal (kosong: yang terakhir)",
                        "Start folder (empty: the last one)",
                    ),
                    &mut s.start_folder,
                );
                optional_folder(
                    ui,
                    tr(
                        "Folder untuk arsip baru (kosong: folder aktif)",
                        "Folder for archives (empty: the current one)",
                    ),
                    &mut s.archive_folder,
                );
                optional_folder(
                    ui,
                    tr(
                        "Folder untuk hasil ekstraksi (kosong: di sebelah arsip)",
                        "Folder for extracted files (empty: beside the archive)",
                    ),
                    &mut s.extract_folder,
                );
                optional_folder(
                    ui,
                    tr(
                        "Folder file sementara (kosong: bawaan sistem)",
                        "Folder for temporary files (empty: the system's)",
                    ),
                    &mut s.temp_folder,
                );
            }
            3 => {
                ui.checkbox(
                    &mut s.show_hidden,
                    tr("Tampilkan file tersembunyi", "Show hidden files"),
                );
                ui.checkbox(
                    &mut s.archives_first,
                    tr("Arsip lebih dulu", "Show archives first"),
                );
                ui.checkbox(
                    &mut s.flat,
                    tr("Folder datar di dalam arsip", "Flat folders in archives"),
                );
                ui.checkbox(
                    &mut s.open_nested,
                    tr("Buka arsip di dalam arsip", "Open archives inside archives"),
                );
                ui.add_space(6.0);
                ui.label(tr(
                    "Enkode nama untuk ZIP lama",
                    "Name encoding for old ZIP files",
                ));
                let label = if s.zip_encoding.is_empty() {
                    tr("Otomatis (CP437)", "Automatic (CP437)").to_string()
                } else {
                    s.zip_encoding.clone()
                };
                egui::ComboBox::from_id_salt("zip_encoding")
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut s.zip_encoding,
                            String::new(),
                            tr("Otomatis (CP437)", "Automatic (CP437)"),
                        );
                        for name in [
                            "windows-1252",
                            "shift_jis",
                            "gbk",
                            "big5",
                            "euc-kr",
                            "windows-1251",
                            "windows-1256",
                            "windows-874",
                        ] {
                            ui.selectable_value(&mut s.zip_encoding, name.into(), name);
                        }
                    });
            }
            4 => {
                ui.label(tr(
                    "Penampil eksternal (kosong: bawaan)",
                    "External viewer (empty: internal)",
                ));
                ui.text_edit_singleline(&mut s.external_viewer);
                ui.label(tr(
                    "Program untuk membuka file (kosong: program terkait)",
                    "Program to open files with (empty: the associated one)",
                ));
                ui.text_edit_singleline(&mut s.external_editor);
                ui.weak(tr("%f berarti nama file", "%f stands for the file name"));
            }
            5 => {
                ui.label(tr("Perintah pemindai virus", "Virus scanner command"));
                ui.add(
                    egui::TextEdit::singleline(&mut s.virus_command).desired_width(f32::INFINITY),
                );
                ui.weak(tr(
                    "%f berarti folder yang dipindai",
                    "%f stands for the folder to scan",
                ));
                if ui.button(tr("Deteksi otomatis", "Detect")).clicked() {
                    match crate::virus::detect() {
                        Some(command) => s.virus_command = command,
                        None => {
                            self.note = tr(
                                "Tidak ditemukan ClamAV atau Windows Defender",
                                "Neither ClamAV nor Windows Defender was found",
                            )
                            .into()
                        }
                    }
                }
                ui.label(&self.note);
            }
            _ => {
                ui.label(tr(
                    "Menambahkan ZinRustin ke menu klik kanan pengelola file dan ke daftar \"Buka dengan\" untuk arsip.",
                    "Adds ZinRustin to the file manager's context menu and to \"Open with\" for archives.",
                ));
                if !cfg!(target_os = "macos") {
                    ui.checkbox(
                        &mut self.make_default,
                        tr(
                            "Jadikan program bawaan untuk arsip",
                            "Make it the default program for archives",
                        ),
                    );
                }
                ui.horizontal(|ui| {
                    if ui.button(tr("Pasang", "Install")).clicked() {
                        self.note = match integrate::install(self.make_default) {
                            Ok(()) => tr("Terpasang", "Installed").into(),
                            Err(e) => e.to_string(),
                        };
                        self.integrated = integrate::installed();
                    }
                    if ui
                        .add_enabled(self.integrated, egui::Button::new(tr("Lepas", "Remove")))
                        .clicked()
                    {
                        self.note = match integrate::remove() {
                            Ok(()) => tr("Dilepas", "Removed").into(),
                            Err(e) => e.to_string(),
                        };
                        self.integrated = integrate::installed();
                    }
                });
                ui.label(&self.note);
            }
        }
    }
}
