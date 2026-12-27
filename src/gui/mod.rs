//! The window.

mod browser;
mod dialogs;
mod icons;
mod job;
#[cfg(target_os = "macos")]
mod mac;
mod sfx_window;
mod viewer;

use crate::create::{self, Input};
use crate::ctx;
use crate::error::{Error, Result};
use crate::extract::{self, Paths};
use crate::i18n::tr;
use crate::integrate::{self, Power};
use crate::model::{Format, Listing};
use crate::settings::{self, Column, Settings, Theme};
use crate::util::{self, Deletion, TempDir};
use crate::{formats, mask, modify, notify, sfx, update, volumes};
use browser::{Opened, Row};
use dialogs::Dialog;
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, RichText};
use icons::Icon;
use job::{Finish, Job};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    SaveCopy,
    ChangeFolder,
    SetPassword,
    Copy,
    Paste,
    CopyNames,
    CopyPaths,
    SelectAll,
    SelectGroup,
    DeselectGroup,
    Invert,
    Exit,
    Add,
    Extract,
    ExtractHere,
    Test,
    View,
    Delete,
    Rename,
    Print,
    Comment,
    Protect,
    Lock,
    NewFolder,
    Wizard,
    Virus,
    Convert,
    Repair,
    ToSfx,
    Find,
    Info,
    Report,
    Checksum,
    Benchmark,
    AddFavorite,
    Favorites,
    Settings,
    ImportSettings,
    ExportSettings,
    Flat,
    Tree,
    ViewLog,
    ClearLog,
    About,
    Help,
    Homepage,
    Update,
    Up,
    Refresh,
    OpenItem,
    OpenExternal,
}

const CTRL: Modifiers = Modifiers::COMMAND;
const ALT: Modifiers = Modifiers::ALT;
const NONE: Modifiers = Modifiers::NONE;

impl Action {
    const ALL_KEYS: &'static [(Action, Modifiers, Key)] = &[
        (Action::Open, CTRL, Key::O),
        (Action::ChangeFolder, CTRL, Key::D),
        (Action::SetPassword, CTRL, Key::P),
        (Action::SelectAll, CTRL, Key::A),
        (Action::Add, ALT, Key::A),
        (Action::Extract, ALT, Key::E),
        (Action::ExtractHere, ALT, Key::W),
        (Action::Test, ALT, Key::T),
        (Action::View, ALT, Key::V),
        (Action::Delete, NONE, Key::Delete),
        (Action::Rename, NONE, Key::F2),
        (Action::Print, CTRL, Key::I),
        (Action::Comment, ALT, Key::M),
        (Action::Protect, ALT, Key::P),
        (Action::Lock, ALT, Key::L),
        (Action::NewFolder, NONE, Key::F7),
        (Action::Virus, ALT, Key::D),
        (Action::Convert, ALT, Key::Q),
        (Action::Repair, ALT, Key::R),
        (Action::ToSfx, ALT, Key::X),
        (Action::Find, NONE, Key::F3),
        (Action::Info, ALT, Key::I),
        (Action::Report, ALT, Key::G),
        (Action::Checksum, ALT, Key::H),
        (Action::Benchmark, ALT, Key::B),
        (Action::AddFavorite, CTRL, Key::F),
        (Action::Settings, CTRL, Key::S),
        (Action::Flat, CTRL, Key::H),
        (Action::Help, NONE, Key::F1),
        (Action::Refresh, NONE, Key::F5),
        (Action::Up, NONE, Key::Backspace),
        (Action::OpenItem, NONE, Key::Enter),
        (Action::SelectGroup, NONE, Key::Plus),
        (Action::DeselectGroup, NONE, Key::Minus),
    ];

    fn shortcut(self) -> Option<KeyboardShortcut> {
        let (_, m, k) = Self::ALL_KEYS.iter().find(|(a, ..)| *a == self)?;
        Some(KeyboardShortcut::new(*m, *k))
    }

    fn label(self) -> &'static str {
        match self {
            Action::Open => tr("Buka arsip...", "Open archive..."),
            Action::SaveCopy => tr("Simpan salinan arsip...", "Save archive copy as..."),
            Action::ChangeFolder => tr("Pindah folder...", "Change folder..."),
            Action::SetPassword => tr("Atur kata sandi default...", "Set default password..."),
            Action::Copy => tr("Salin file", "Copy files"),
            Action::Paste => tr("Tempel file", "Paste files"),
            Action::CopyNames => tr("Salin nama", "Copy names"),
            Action::CopyPaths => tr("Salin path lengkap", "Copy full paths"),
            Action::SelectAll => tr("Pilih semua", "Select all"),
            Action::SelectGroup => tr("Pilih grup...", "Select group..."),
            Action::DeselectGroup => tr("Batalkan pilihan grup...", "Deselect group..."),
            Action::Invert => tr("Balik pilihan", "Invert selection"),
            Action::Exit => tr("Keluar", "Exit"),
            Action::Add => tr("Tambahkan file ke arsip...", "Add files to archive..."),
            Action::Extract => tr("Ekstrak ke folder...", "Extract to a folder..."),
            Action::ExtractHere => tr("Ekstrak tanpa konfirmasi", "Extract without confirmation"),
            Action::Test => tr("Uji arsip", "Test archives"),
            Action::View => tr("Lihat file", "View file"),
            Action::Delete => tr("Hapus file", "Delete files"),
            Action::Rename => tr("Ganti nama...", "Rename..."),
            Action::Print => tr("Cetak file", "Print file"),
            Action::Comment => tr("Komentar arsip...", "Archive comment..."),
            Action::Protect => tr("Lindungi dari kerusakan...", "Protect from damage..."),
            Action::Lock => tr("Kunci arsip", "Lock archive"),
            Action::NewFolder => tr("Folder baru...", "New folder..."),
            Action::Wizard => tr("Wizard...", "Wizard..."),
            Action::Virus => tr("Pindai virus", "Scan for viruses"),
            Action::Convert => tr("Konversi arsip...", "Convert archives..."),
            Action::Repair => tr("Perbaiki arsip...", "Repair archive..."),
            Action::ToSfx => tr("Ubah arsip ke SFX...", "Convert archive to SFX..."),
            Action::Find => tr("Cari file...", "Find files..."),
            Action::Info => tr("Informasi arsip", "Archive information"),
            Action::Report => tr("Buat laporan...", "Generate report..."),
            Action::Checksum => tr("Checksum file...", "File checksums..."),
            Action::Benchmark => tr("Uji kecepatan...", "Benchmark..."),
            Action::AddFavorite => tr("Tambahkan ke favorit", "Add to favorites"),
            Action::Favorites => tr("Atur favorit...", "Organize favorites..."),
            Action::Settings => tr("Pengaturan...", "Settings..."),
            Action::ImportSettings => tr("Impor pengaturan...", "Import settings..."),
            Action::ExportSettings => tr("Ekspor pengaturan...", "Export settings..."),
            Action::Flat => tr("Tampilan folder datar", "Flat folders view"),
            Action::Tree => tr("Pohon folder", "Folder tree"),
            Action::ViewLog => tr("Lihat log", "View log"),
            Action::ClearLog => tr("Hapus log", "Clear log"),
            Action::About => tr("Tentang ZinRustin", "About ZinRustin"),
            Action::Help => tr("Bantuan", "Help"),
            Action::Homepage => tr("Halaman proyek", "Project page"),
            Action::Update => tr("Periksa versi baru", "Check for a new version"),
            Action::Up => tr("Naik satu tingkat", "Up one level"),
            Action::Refresh => tr("Segarkan", "Refresh"),
            Action::OpenItem => tr("Buka", "Open"),
            Action::OpenExternal => tr(
                "Buka dengan program terkait",
                "Open with associated program",
            ),
        }
    }
}

/// Files noted with "copy", for "paste".
enum Clip {
    Disk(Vec<PathBuf>),
    Archive {
        path: PathBuf,
        password: Option<String>,
        inner: String,
        members: HashSet<usize>,
    },
}

/// A member opened in another program, put back when it was changed.
struct Edited {
    archive: PathBuf,
    password: Option<String>,
    inner: String,
    file: PathBuf,
    changed: Option<SystemTime>,
    _temp: TempDir,
}

/// What the command line of the window asks for.
#[derive(Default)]
struct Launch {
    action: String,
    paths: Vec<PathBuf>,
}

pub struct App {
    settings: Settings,
    saved: Settings,
    egui: egui::Context,
    folder: PathBuf,
    address: String,
    opened: Vec<Opened>,
    rows: Vec<Row>,
    problem: Option<String>,
    selected: HashSet<String>,
    cursor: usize,
    anchor: usize,
    scroll: bool,
    typed: (String, Instant),
    dialog: Option<Dialog>,
    jobs: Vec<Job<App>>,
    default_password: Option<String>,
    clip: Option<Clip>,
    edited: Vec<Edited>,
    checked: Instant,
    folders: HashMap<PathBuf, Vec<PathBuf>>,
    /// The window belongs to one operation and closes after it.
    one_shot: bool,
    leave: bool,
    title: String,
    drives: Vec<PathBuf>,
    /// The answer to the question for a newer version.
    update: Option<Receiver<String>>,
    /// The note about it was put away until the next start.
    update_later: bool,
    /// Notifications that are being shown.
    notices: Vec<JoinHandle<()>>,
}

/// Shorter work gives no notification.
const LONG_WORK: Duration = Duration::from_secs(10);

pub fn power_combo(ui: &mut egui::Ui, power: &mut Power) {
    let label = |p| match p {
        Power::None => tr("Setelah selesai: tidak ada", "When done: nothing"),
        Power::Off => tr("Matikan komputer", "Turn the computer off"),
        Power::Restart => tr("Mulai ulang", "Restart"),
        Power::Sleep => tr("Tidur", "Sleep"),
        Power::Hibernate => tr("Hibernasi", "Hibernate"),
    };
    egui::ComboBox::from_id_salt("power")
        .selected_text(label(*power))
        .show_ui(ui, |ui| {
            for p in [
                Power::None,
                Power::Off,
                Power::Restart,
                Power::Sleep,
                Power::Hibernate,
            ] {
                ui.selectable_value(power, p, label(p));
            }
        });
}

fn drives() -> Vec<PathBuf> {
    if cfg!(windows) {
        return ('A'..='Z')
            .map(|c| PathBuf::from(format!("{c}:\\")))
            .filter(|p| p.exists())
            .collect();
    }
    let mut out = vec![PathBuf::from("/")];
    if let Some(dirs) = directories::UserDirs::new() {
        out.push(dirs.home_dir().to_path_buf());
        out.extend(dirs.desktop_dir().map(Path::to_path_buf));
        out.extend(dirs.download_dir().map(Path::to_path_buf));
        out.extend(dirs.document_dir().map(Path::to_path_buf));
    }
    // Mounted media.
    let user = std::env::var("USER").unwrap_or_default();
    for base in [
        format!("/media/{user}"),
        format!("/run/media/{user}"),
        "/Volumes".into(),
    ] {
        if let Ok(list) = std::fs::read_dir(base) {
            out.extend(list.flatten().map(|e| e.path()));
        }
    }
    out.retain(|p| p.is_dir());
    out
}

pub fn column_label(column: Column) -> &'static str {
    match column {
        Column::Name => tr("Nama", "Name"),
        Column::Size => tr("Ukuran", "Size"),
        Column::Packed => tr("Terkompres", "Packed"),
        Column::Kind => tr("Jenis", "Type"),
        Column::Modified => tr("Diubah", "Modified"),
        Column::Attributes => tr("Atribut", "Attributes"),
        Column::Crc => "CRC32",
        Column::Method => tr("Metode", "Method"),
    }
}

fn apply_look(egui: &egui::Context, settings: &Settings) {
    egui.set_theme(match settings.theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    });
    egui.set_zoom_factor(settings.scale);
}

fn style(egui: &egui::Context) {
    egui.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(7.0, 5.0);
        s.spacing.button_padding = egui::vec2(9.0, 4.0);
        s.interaction.selectable_labels = false;
    });
    // The usual gray of labels is hard to read in long lists.
    egui.style_mut_of(egui::Theme::Dark, |s| {
        s.visuals.widgets.noninteractive.fg_stroke.color = egui::Color32::from_gray(205);
    });
    egui.style_mut_of(egui::Theme::Light, |s| {
        s.visuals.widgets.noninteractive.fg_stroke.color = egui::Color32::from_gray(35);
    });
}

impl App {
    fn new(egui: &egui::Context, launch: Launch) -> App {
        let settings = Settings::load();
        settings.apply();
        style(egui);
        apply_look(egui, &settings);
        let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
        let folder = settings
            .start_folder
            .clone()
            .or(settings.last_folder.clone())
            .filter(|p| p.is_dir())
            .or(home)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("/"));
        let mut app = App {
            saved: settings.clone(),
            settings,
            egui: egui.clone(),
            address: String::new(),
            folder,
            opened: Vec::new(),
            rows: Vec::new(),
            problem: None,
            selected: HashSet::new(),
            cursor: 0,
            anchor: 0,
            scroll: false,
            typed: (String::new(), Instant::now()),
            dialog: None,
            jobs: Vec::new(),
            default_password: None,
            clip: None,
            edited: Vec::new(),
            checked: Instant::now(),
            folders: HashMap::new(),
            one_shot: false,
            leave: false,
            title: String::new(),
            drives: drives(),
            update: None,
            update_later: false,
            notices: Vec::new(),
        };
        app.refresh();
        app.launch(launch);
        app.check_update();
        app
    }

    /// Asks for a newer version in the background, once a day.
    fn check_update(&mut self) {
        let now = chrono::Utc::now().timestamp();
        let s = &self.settings;
        if self.one_shot || !s.check_updates || !update::is_due(s.update_checked, now) {
            return;
        }
        let (send, receive) = channel();
        let egui = self.egui.clone();
        self.update = Some(receive);
        std::thread::spawn(move || {
            // Without a network it is tried again at the next start.
            if let Ok(version) = update::latest() {
                let _ = send.send(version);
                egui.request_repaint();
            }
        });
    }

    fn found_version(&mut self, version: String) {
        self.settings.update_latest = version;
        self.settings.update_checked = chrono::Utc::now().timestamp();
    }

    /// The note about a newer version, above the list.
    fn update_note(&mut self, ui: &mut egui::Ui) {
        let version = self.settings.update_latest.clone();
        if self.one_shot
            || self.update_later
            || !self.settings.check_updates
            || self.settings.update_skipped == version
            || !update::is_newer(&version)
        {
            return;
        }
        egui::Panel::top("update").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(format!(
                    "ZinRustin {version} {}",
                    tr("sudah tersedia.", "is available.")
                ));
                if ui
                    .button(tr("Buka halaman unduhan", "Open the download page"))
                    .clicked()
                {
                    let _ = util::open_external(update::page(&version));
                    self.update_later = true;
                }
                if ui.button(tr("Nanti", "Later")).clicked() {
                    self.update_later = true;
                }
                if ui
                    .button(tr("Lewati versi ini", "Skip this version"))
                    .clicked()
                {
                    self.settings.update_skipped.clone_from(&version);
                }
            });
        });
    }

    fn launch(&mut self, launch: Launch) {
        let Some(first) = launch.paths.first().cloned() else {
            return;
        };
        let beside = first.parent().map(Path::to_path_buf).unwrap_or_default();
        self.one_shot = !launch.action.is_empty();
        match launch.action.as_str() {
            "--extract-here" | "--extract-folder" => {
                for path in launch.paths {
                    let mut options = self.extract_options();
                    options.dest = path.parent().map(Path::to_path_buf).unwrap_or_default();
                    options.subfolder = launch.action == "--extract-folder";
                    options.remove_redundant |= options.subfolder;
                    self.extract(vec![path], options, false, false);
                }
            }
            "--extract-to" => {
                self.dialog = Some(Dialog::extract(self, launch.paths, None));
            }
            "--test" => self.test(launch.paths, None),
            "--add" => {
                self.folder = beside;
                self.dialog = Some(Dialog::add(self, launch.paths));
            }
            "--add-quick" => {
                let options = self.settings.default_profile();
                let name = browser::propose(&launch.paths, &beside, &options.format);
                let target = util::free_name(&beside.join(name));
                let inputs = launch.paths.iter().map(Input::new).collect();
                self.create(target, inputs, options, Power::None, false, false);
            }
            _ if first.is_dir() => self.go(&first),
            _ => {
                self.go(&beside);
                self.open_archive(&first, None);
            }
        }
    }

    // Places

    fn refresh(&mut self) {
        let result = match self.opened.last() {
            Some(open) => Ok(browser::in_archive(
                &open.listing,
                &open.inner,
                self.settings.flat,
            )),
            None => browser::in_folder(&self.folder, &self.settings),
        };
        self.problem = None;
        self.rows = result.unwrap_or_else(|e| {
            self.problem = Some(e.to_string());
            Vec::new()
        });
        if !self.opened.is_empty() || self.folder.parent().is_some() {
            self.rows.push(Row {
                name: "..".into(),
                key: "..".into(),
                is_dir: true,
                parent: true,
                ..Row::default()
            });
        }
        browser::sort(&mut self.rows, &self.settings);
        let keys: HashSet<&String> = self.rows.iter().map(|r| &r.key).collect();
        self.selected.retain(|k| keys.contains(k));
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.address = self.location();
        self.title = match self.opened.last() {
            Some(open) => ctx::display(&open.path),
            None => ctx::display(&self.folder),
        };
        let title = format!("{} - ZinRustin", self.title);
        self.egui
            .send_viewport_cmd(egui::ViewportCommand::Title(title));
    }

    fn location(&self) -> String {
        let mut out = match self.opened.first() {
            Some(open) => open.path.display().to_string(),
            None => return self.folder.display().to_string(),
        };
        for (i, open) in self.opened.iter().enumerate() {
            if i > 0 {
                out += &format!(" > {}", ctx::display(&open.path));
            }
            if !open.inner.is_empty() {
                out += &format!("/{}", open.inner);
            }
        }
        out
    }

    fn forget(&mut self) {
        self.selected.clear();
        self.cursor = 0;
        self.anchor = 0;
        self.scroll = true;
    }

    fn go(&mut self, folder: &Path) {
        let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
        self.opened.clear();
        self.folder = folder;
        self.settings.last_folder = Some(self.folder.clone());
        self.forget();
        self.refresh();
    }

    /// Selects a row by its key, as after going up from a folder.
    fn point(&mut self, key: &str) {
        if let Some(at) = self.rows.iter().position(|r| r.key == key) {
            self.cursor = at;
            self.anchor = at;
            self.selected = HashSet::from([key.to_string()]);
            self.scroll = true;
        }
    }

    fn up(&mut self) {
        let Some(open) = self.opened.last_mut() else {
            if let Some(parent) = self.folder.parent().map(Path::to_path_buf) {
                let from = self.folder.to_string_lossy().into_owned();
                self.go(&parent);
                self.point(&from);
            }
            return;
        };
        let from = if open.inner.is_empty() {
            let left = self.opened.pop().expect("checked above");
            left.path.to_string_lossy().into_owned()
        } else {
            let from = open.inner.clone();
            open.inner = from
                .rsplit_once('/')
                .map(|p| p.0.to_string())
                .unwrap_or_default();
            from
        };
        self.forget();
        self.refresh();
        self.point(&from);
    }

    fn navigate(&mut self, text: &str) {
        let path = sfx::expand(text.trim());
        if path.is_dir() {
            self.go(&path);
        } else if path.is_file() {
            if let Some(parent) = path.parent() {
                self.go(parent);
            }
            self.open_archive(&path, None);
        } else {
            self.message(
                tr("Tidak ditemukan", "Not found"),
                path.display().to_string(),
            );
            self.address = self.location();
        }
    }

    fn password(&self) -> Option<String> {
        self.opened
            .last()
            .and_then(|o| o.password.clone())
            .or_else(|| self.default_password.clone())
    }

    fn open_archive(&mut self, path: &Path, temp: Option<TempDir>) {
        self.load(path.to_path_buf(), temp, String::new(), false);
    }

    fn load(&mut self, path: PathBuf, temp: Option<TempDir>, inner: String, replace: bool) {
        let password = if replace {
            self.password()
        } else {
            self.default_password.clone()
        };
        let title = format!("{} {}", tr("Membuka", "Opening"), ctx::display(&path));
        self.run(title, move |ctx| {
            ctx.stage(tr("Membaca arsip", "Reading the archive"), 0);
            let mut password = password;
            let path = volumes::first(&path);
            let changed = browser::stamp(&path);
            let listing = Arc::new(formats::list_asking(&path, &mut password, ctx)?);
            Ok(Box::new(move |app: &mut App| {
                let old = if replace { app.opened.pop() } else { None };
                if temp.is_none() && old.is_none() {
                    app.settings.remember(&path);
                }
                app.opened.push(Opened {
                    path,
                    listing,
                    password,
                    inner,
                    changed,
                    temp: temp.or(old.and_then(|o| o.temp)),
                });
                if !replace {
                    app.forget();
                }
                app.refresh();
            }))
        });
    }

    /// Reads the open archive again after it was changed.
    fn reload(&mut self) {
        let Some(open) = self.opened.last() else {
            self.refresh();
            return;
        };
        if !open.path.exists() {
            // Deleting its last file removes an archive.
            self.opened.pop();
            self.forget();
            self.refresh();
            return;
        }
        let (path, inner) = (open.path.clone(), open.inner.clone());
        self.load(path, None, inner, true);
    }

    fn open_row(&mut self, at: usize) {
        let Some(row) = self.rows.get(at).cloned() else {
            return;
        };
        if row.parent {
            self.up();
        } else if row.is_dir {
            match self.opened.last_mut() {
                Some(open) => {
                    open.inner = row.key;
                    self.forget();
                    self.refresh();
                }
                None => self.go(Path::new(&row.key)),
            }
        } else if self.opened.is_empty() {
            let path = PathBuf::from(&row.key);
            if row.is_archive {
                self.open_archive(&path, None);
            } else {
                self.open_file(path);
            }
        } else {
            let nested = row.is_archive && self.settings.open_nested;
            self.take_out(&row, move |app, file, temp| {
                if nested {
                    app.open_archive(&file, Some(temp));
                } else {
                    app.watch(&file, temp);
                    app.open_file(file);
                }
            });
        }
    }

    fn open_file(&mut self, path: PathBuf) {
        let editor = self.settings.external_editor.trim().to_string();
        let result = if editor.is_empty() {
            util::open_external(&path)
        } else {
            run_tool(&editor, &path)
        };
        if let Err(e) = result {
            self.message(tr("Tidak bisa membuka", "Cannot open"), e.to_string());
        }
    }

    /// Extracts one member to a temporary folder and goes on with it.
    fn take_out(
        &mut self,
        row: &Row,
        then: impl FnOnce(&mut App, PathBuf, TempDir) + Send + 'static,
    ) {
        let (Some(open), Some(index)) = (self.opened.last(), row.index) else {
            return;
        };
        let (path, listing) = (open.path.clone(), open.listing.clone());
        let mut options = self.extract_options();
        options.password = self.password();
        options.select = Some(HashSet::from([index]));
        options.paths = Paths::None;
        options.overwrite = extract::Overwrite::All;
        options.links = false;
        options.delete_archive = extract::After::Never;
        options.subfolder = false;
        options.known = Some((*listing).clone());
        let parent = self.settings.temp_folder.clone();
        let name = row.name.rsplit('/').next().unwrap_or("").to_string();
        self.run(name, move |ctx| {
            let temp = TempDir::new(parent.as_deref())?;
            options.dest = temp.path().to_path_buf();
            extract::extract(&path, &options, ctx)?;
            let file = std::fs::read_dir(temp.path())?
                .flatten()
                .map(|e| e.path())
                .next()
                .ok_or_else(|| {
                    Error::msg(tr(
                        "File tidak bisa diekstrak",
                        "The file could not be extracted",
                    ))
                })?;
            Ok(Box::new(move |app: &mut App| then(app, file, temp)))
        });
    }

    fn watch(&mut self, file: &Path, temp: TempDir) {
        let Some(open) = self.opened.last() else {
            return;
        };
        self.edited.push(Edited {
            archive: open.path.clone(),
            password: open.password.clone().or(self.default_password.clone()),
            inner: open.inner.clone(),
            file: file.to_path_buf(),
            changed: browser::stamp(file),
            _temp: temp,
        });
    }

    /// Offers to put files back that were changed in another program.
    fn check_edited(&mut self) {
        if self.checked.elapsed() < Duration::from_secs(2) || self.dialog.is_some() {
            return;
        }
        self.checked = Instant::now();
        let changed = self.edited.iter().position(|e| {
            let now = browser::stamp(&e.file);
            now.is_some() && now != e.changed
        });
        if let Some(at) = changed {
            let edit = &mut self.edited[at];
            edit.changed = browser::stamp(&edit.file);
            let text = format!(
                "{} {}\n{} {}?",
                ctx::display(&edit.file),
                tr("telah diubah.", "was changed."),
                tr("Perbarui di arsip", "Update it in"),
                ctx::display(&edit.archive)
            );
            let (archive, file) = (edit.archive.clone(), edit.file.clone());
            let mut options = create::Options {
                prefix: edit.inner.clone(),
                password: edit.password.clone(),
                paths: create::StorePaths::None,
                ..create::Options::default()
            };
            self.dialog = Some(Dialog::confirm(text, move |app| {
                options.threads = app.settings.threads;
                app.create(
                    archive,
                    vec![Input::new(file)],
                    options,
                    Power::None,
                    false,
                    false,
                );
            }));
        } else if let Some(open) = self.opened.last() {
            // Changed by another program or window.
            if self.jobs.is_empty() && browser::stamp(&open.path) != open.changed {
                self.reload();
            }
        }
    }

    // Jobs

    fn run(
        &mut self,
        title: impl Into<String>,
        work: impl FnOnce(&Arc<ctx::Ctx>) -> Result<Finish<App>> + Send + 'static,
    ) {
        self.queue(Job::new(title, &self.egui.clone(), work));
    }

    fn queue(&mut self, mut job: Job<App>) {
        if !job.wait || self.jobs.is_empty() {
            job.start();
        }
        self.jobs.push(job);
    }

    fn poll_jobs(&mut self) {
        let mut at = 0;
        while at < self.jobs.len() {
            let Some(result) = self.jobs[at].poll() else {
                at += 1;
                continue;
            };
            let job = self.jobs.remove(at);
            let messages = job.ctx.messages();
            let failed = messages.iter().any(|m| m.0);
            if self.settings.keep_log {
                for (_, text) in &messages {
                    settings::log(&format!("{}: {text}", job.title));
                }
            }
            self.notify(&job, result.as_ref().err(), failed);
            match result {
                Ok(finish) => {
                    finish(self);
                    if self.settings.keep_log && !job.title.is_empty() {
                        settings::log(&format!("{}: OK", job.title));
                    }
                }
                Err(Error::Cancelled) => self.refresh(),
                Err(e) => {
                    if self.settings.keep_log {
                        settings::log(&format!("{}: {e}", job.title));
                    }
                    let mut lines = vec![(true, e.to_string())];
                    lines.extend(messages.clone());
                    self.dialog = Some(Dialog::Messages {
                        title: job.title.clone(),
                        lines,
                    });
                    self.refresh();
                }
            }
            if !messages.is_empty() && !matches!(self.dialog, Some(Dialog::Messages { .. })) {
                self.dialog = Some(Dialog::Messages {
                    title: job.title.clone(),
                    lines: messages,
                });
            }
            if job.power != Power::None && !job.ctx.is_cancelled() && !failed {
                if let Err(e) = integrate::power(job.power) {
                    self.message(tr("Kesalahan", "Error"), e.to_string());
                }
            }
            if let Some(next) = self.jobs.iter_mut().find(|j| !j.running()) {
                next.start();
            }
        }
    }

    /// Checks the files a list of checksums names.
    fn verify(&mut self, list: PathBuf) {
        self.run(tr("Memeriksa checksum", "Checking checksums"), move |ctx| {
            let mut lines = Vec::new();
            let wrong = crate::hash::verify(&list, ctx, &mut |name, problem| {
                let text = problem.as_deref().unwrap_or("OK");
                lines.push((problem.is_some(), format!("{name}: {text}")));
            })?;
            let result = if wrong == 0 {
                tr("Semua file cocok.", "All files match.").to_string()
            } else {
                let text = tr("file bermasalah", "files have problems");
                format!("{} {text}", util::group(wrong))
            };
            lines.insert(0, (wrong > 0, result));
            Ok(Box::new(move |app: &mut App| {
                app.dialog = Some(Dialog::Messages {
                    title: ctx::display(&list),
                    lines,
                });
            }))
        });
    }

    /// Tells about the end of long work when another window is in front.
    fn notify(&mut self, job: &Job<App>, error: Option<&Error>, failed: bool) {
        let away = self.egui.input(|i| {
            let window = i.viewport();
            window.focused == Some(false) || window.minimized == Some(true)
        });
        if !away
            || !self.settings.notify
            || job.took() < LONG_WORK
            || job.ctx.is_cancelled()
            || matches!(error, Some(Error::Cancelled))
        {
            return;
        }
        let title = match error {
            Some(_) => tr("Gagal", "Failed"),
            None if failed => tr("Selesai dengan kesalahan", "Finished with errors"),
            None => tr("Selesai", "Finished"),
        };
        let text = match error {
            Some(e) => format!("{}: {e}", job.title),
            None => job.title.clone(),
        };
        self.egui
            .send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        self.notices.retain(|n| !n.is_finished());
        self.notices.push(std::thread::spawn(move || {
            // A desktop without notifications is nothing to complain about.
            let _ = notify::show(title, &text);
        }));
    }

    fn message(&mut self, title: &str, text: String) {
        self.dialog = Some(Dialog::Messages {
            title: title.to_string(),
            lines: vec![(false, text)],
        });
    }

    fn extract_options(&self) -> extract::Options {
        let d = &self.settings.extract;
        let mut o = extract::Options::new("");
        o.overwrite = d.overwrite;
        o.update = d.update;
        o.keep_broken = d.keep_broken;
        o.subfolder = d.subfolder;
        o.remove_redundant = d.remove_redundant;
        o.set_modified = d.set_modified;
        o.set_created = d.set_created;
        o.set_accessed = d.set_accessed;
        o.attributes = d.attributes;
        o.links = d.links;
        o.mark_of_web = d.mark_of_web;
        o.delete_archive = d.delete_archive;
        o.password = self.password();
        o
    }

    fn extract(
        &mut self,
        archives: Vec<PathBuf>,
        options: extract::Options,
        open_folder: bool,
        wait: bool,
    ) {
        let names: Vec<String> = archives.iter().map(|a| ctx::display(a)).collect();
        let title = format!("{} {}", tr("Mengekstrak", "Extracting"), names.join(", "));
        let mut job = Job::new(title, &self.egui, move |ctx| {
            let mut dest = options.dest.clone();
            for archive in &archives {
                let done = extract::extract(archive, &options, ctx)?;
                if archives.len() == 1 {
                    dest = done.dest;
                }
            }
            Ok(Box::new(move |app: &mut App| {
                if open_folder {
                    let _ = util::open_external(&dest);
                }
                if app.opened.last().is_some_and(|o| !o.path.exists()) {
                    app.opened.pop();
                }
                app.refresh();
            }))
        });
        job.wait = wait;
        self.queue(job);
    }

    fn test(&mut self, archives: Vec<PathBuf>, select: Option<HashSet<usize>>) {
        let password = self.password();
        self.run(tr("Uji arsip", "Test archives"), move |ctx| {
            let mut files = 0;
            for archive in &archives {
                let mut options = extract::Options::new("");
                options.password.clone_from(&password);
                options.select.clone_from(&select);
                files += extract::test(archive, &options, ctx)?.files;
            }
            Ok(Box::new(move |app: &mut App| {
                app.message(
                    tr("Uji arsip", "Test archives"),
                    format!(
                        "{} {}",
                        util::group(files),
                        tr("file diuji tanpa kesalahan.", "files tested, no errors.")
                    ),
                );
            }))
        });
    }

    fn create(
        &mut self,
        archive: PathBuf,
        inputs: Vec<Input>,
        options: create::Options,
        power: Power,
        wait: bool,
        hidden: bool,
    ) {
        let title = format!(
            "{} {}",
            tr("Membuat arsip", "Creating archive"),
            ctx::display(&archive)
        );
        let mut job = Job::new(title, &self.egui, move |ctx| {
            let made = create::create(&archive, &inputs, &options, ctx)?;
            Ok(Box::new(move |app: &mut App| {
                app.after_change(made.files.first().cloned())
            }))
        });
        job.power = power;
        job.wait = wait;
        job.hidden = hidden;
        self.queue(job);
    }

    /// Shows the result of a job that wrote an archive.
    fn after_change(&mut self, file: Option<PathBuf>) {
        if !self.opened.is_empty() {
            self.reload();
            return;
        }
        self.refresh();
        if let Some(file) = file {
            self.point(&file.to_string_lossy());
        }
    }

    /// Runs a change of an archive and shows it again.
    fn change(
        &mut self,
        title: &str,
        work: impl FnOnce(&Arc<ctx::Ctx>) -> Result<()> + Send + 'static,
    ) {
        self.run(title, move |ctx| {
            work(ctx)?;
            Ok(Box::new(|app: &mut App| app.after_change(None)))
        });
    }

    // Selection

    fn chosen(&self) -> impl Iterator<Item = &Row> {
        self.rows
            .iter()
            .filter(|r| !r.parent && self.selected.contains(&r.key))
    }

    fn chosen_paths(&self) -> Vec<PathBuf> {
        self.chosen().map(|r| PathBuf::from(&r.key)).collect()
    }

    fn current(&self) -> Option<&Row> {
        self.rows
            .get(self.cursor)
            .filter(|r| !r.parent && self.selected.contains(&r.key))
            .or_else(|| self.chosen().next())
    }

    fn members(&self) -> Option<HashSet<usize>> {
        let open = self.opened.last()?;
        let set = browser::members(&open.listing, &self.rows, &self.selected);
        (!set.is_empty()).then_some(set)
    }

    /// The archive that is open, or those selected on disk.
    fn archives(&self) -> Vec<PathBuf> {
        match self.opened.last() {
            Some(open) => vec![open.path.clone()],
            None => self
                .chosen()
                .filter(|r| !r.is_dir)
                .map(|r| PathBuf::from(&r.key))
                .collect(),
        }
    }

    fn select(&mut self, at: usize, modifiers: Modifiers) {
        let Some(key) = self.rows.get(at).map(|r| r.key.clone()) else {
            return;
        };
        if modifiers.shift {
            let (a, b) = (self.anchor.min(at), self.anchor.max(at));
            self.selected = self.rows[a..=b.min(self.rows.len() - 1)]
                .iter()
                .map(|r| r.key.clone())
                .collect();
        } else if modifiers.command {
            if !self.selected.remove(&key) {
                self.selected.insert(key);
            }
            self.anchor = at;
        } else {
            self.selected = HashSet::from([key]);
            self.anchor = at;
        }
        self.cursor = at;
    }

    // Commands

    fn act(&mut self, action: Action) {
        let need = |app: &mut App| {
            app.message(
                tr("Tidak ada arsip", "No archive"),
                tr(
                    "Pilih atau buka sebuah arsip lebih dulu.",
                    "Select or open an archive first.",
                )
                .into(),
            );
        };
        let archives = self.archives();
        let one = archives.first().cloned();
        match action {
            Action::Open => {
                let picked = rfd::FileDialog::new()
                    .set_directory(&self.folder)
                    .add_filter(tr("Arsip", "Archives"), settings::EXTENSIONS)
                    .add_filter(tr("Semua file", "All files"), &["*"])
                    .pick_file();
                if let Some(path) = picked {
                    self.navigate(&path.to_string_lossy());
                }
            }
            Action::SaveCopy => match one {
                Some(from) => {
                    let to = rfd::FileDialog::new()
                        .set_directory(&self.folder)
                        .set_file_name(ctx::display(&from))
                        .save_file();
                    if let Some(to) = to.filter(|t| *t != from) {
                        self.run(Action::SaveCopy.label(), move |ctx| {
                            ctx.stage(tr("Menyalin", "Copying"), std::fs::metadata(&from)?.len());
                            let temp = util::with_suffix(&to, ".tmp");
                            let mut input = std::fs::File::open(&from)?;
                            let copied =
                                ctx::copy(&mut input, &mut std::fs::File::create(&temp)?, ctx);
                            if let Err(e) = copied {
                                let _ = std::fs::remove_file(&temp);
                                return Err(e);
                            }
                            util::replace(&temp, &to)?;
                            Ok(Box::new(|app: &mut App| app.refresh()))
                        });
                    }
                }
                None => need(self),
            },
            Action::ChangeFolder => {
                let picked = rfd::FileDialog::new()
                    .set_directory(&self.folder)
                    .pick_folder();
                if let Some(path) = picked {
                    self.go(&path);
                }
            }
            Action::SetPassword => {
                self.dialog = Some(Dialog::Password {
                    text: self.default_password.clone().unwrap_or_default(),
                    show: false,
                });
            }
            Action::Copy => {
                self.clip = match (self.opened.last(), self.members()) {
                    (Some(open), Some(members)) => Some(Clip::Archive {
                        path: open.path.clone(),
                        password: self.password(),
                        inner: open.inner.clone(),
                        members,
                    }),
                    (None, _) => Some(Clip::Disk(self.chosen_paths())),
                    _ => None,
                };
            }
            Action::Paste => self.paste(),
            Action::CopyNames | Action::CopyPaths => {
                let full = action == Action::CopyPaths;
                let names: Vec<&str> = self
                    .chosen()
                    .map(|r| {
                        if full {
                            r.key.as_str()
                        } else {
                            r.name.as_str()
                        }
                    })
                    .collect();
                self.egui.copy_text(names.join("\n"));
            }
            Action::SelectAll => {
                self.selected = self
                    .rows
                    .iter()
                    .filter(|r| !r.parent)
                    .map(|r| r.key.clone())
                    .collect();
            }
            Action::SelectGroup | Action::DeselectGroup => {
                self.dialog = Some(Dialog::Group {
                    text: "*.*".into(),
                    add: action == Action::SelectGroup,
                });
            }
            Action::Invert => {
                self.selected = self
                    .rows
                    .iter()
                    .filter(|r| !r.parent && !r.is_dir && !self.selected.contains(&r.key))
                    .map(|r| r.key.clone())
                    .collect();
            }
            Action::Exit => self.leave = true,
            Action::Add => {
                let paths = if self.opened.is_empty() {
                    self.chosen_paths()
                } else {
                    // The archive is open; the files come from a dialog.
                    let picked = rfd::FileDialog::new()
                        .set_directory(&self.folder)
                        .set_title(tr("Pilih file untuk ditambahkan", "Choose files to add"))
                        .pick_files();
                    match picked {
                        Some(files) => files,
                        None => return,
                    }
                };
                self.dialog = Some(Dialog::add(self, paths));
            }
            Action::Extract => {
                if archives.is_empty() {
                    return need(self);
                }
                self.dialog = Some(Dialog::extract(self, archives, self.members()));
            }
            Action::ExtractHere => {
                if archives.is_empty() {
                    return need(self);
                }
                let mut options = self.extract_options();
                options.dest = self.folder.clone();
                if let Some(open) = self.opened.last() {
                    options.select = self.members();
                    options.paths = Paths::Relative(open.inner.clone());
                    options.known = Some((*open.listing).clone());
                }
                self.extract(archives, options, false, false);
            }
            Action::Test => {
                if archives.is_empty() {
                    return need(self);
                }
                self.test(archives, self.members());
            }
            Action::View => self.view(),
            Action::Delete => self.delete(),
            Action::Rename => {
                if let Some(row) = self.current() {
                    self.dialog = Some(Dialog::Rename {
                        key: row.key.clone(),
                        text: row.name.clone(),
                    });
                }
            }
            Action::Print => {
                if let Some(row) = self.current().filter(|r| !r.is_dir).cloned() {
                    if self.opened.is_empty() {
                        self.print(Path::new(&row.key));
                    } else {
                        self.take_out(&row, |app, file, temp| {
                            app.print(&file);
                            // The spooler reads the file a little later.
                            app.watch(&file, temp);
                        });
                    }
                }
            }
            Action::Comment => match one {
                Some(path) => self.with_listing(path, |app, path, listing, password| {
                    app.dialog = Some(Dialog::Comment {
                        archive: path,
                        text: listing.info.comment.clone().unwrap_or_default(),
                        password,
                        writable: listing.info.format.has_comment() && !listing.info.locked,
                    });
                }),
                None => need(self),
            },
            Action::Protect => match one {
                Some(archive) => {
                    self.dialog = Some(Dialog::Protect {
                        archive,
                        percent: 3,
                    });
                }
                None => need(self),
            },
            Action::Lock => match one {
                Some(archive) => {
                    let text = format!(
                        "{}\n{}",
                        ctx::display(&archive),
                        tr(
                            "Arsip yang dikunci tidak bisa diubah lagi. Lanjutkan?",
                            "A locked archive can never be changed again. Continue?"
                        )
                    );
                    self.dialog = Some(Dialog::confirm(text, move |app| {
                        let password = app.password();
                        app.change(Action::Lock.label(), move |ctx| {
                            modify::lock(&archive, password, ctx)
                        });
                    }));
                }
                None => need(self),
            },
            Action::NewFolder => {
                if self.opened.is_empty() {
                    self.dialog = Some(Dialog::NewFolder {
                        text: String::new(),
                    });
                }
            }
            Action::Wizard => self.dialog = Some(Dialog::Wizard),
            Action::Virus => match one {
                Some(archive) => {
                    let set = self.settings.virus_command.clone();
                    let command = if set.trim().is_empty() {
                        crate::virus::detect().unwrap_or_default()
                    } else {
                        set
                    };
                    let password = self.password();
                    self.run(Action::Virus.label(), move |ctx| {
                        let verdict = crate::virus::scan(&archive, &command, password, ctx)?;
                        Ok(Box::new(move |app: &mut App| {
                            let headline = if verdict.clean {
                                tr("Tidak ada virus ditemukan", "No viruses were found")
                            } else {
                                tr("Ancaman ditemukan!", "Threats were found!")
                            };
                            app.dialog = Some(Dialog::Messages {
                                title: Action::Virus.label().into(),
                                lines: vec![
                                    (!verdict.clean, headline.into()),
                                    (false, verdict.output),
                                ],
                            });
                        }))
                    });
                }
                None => need(self),
            },
            Action::Convert => {
                if archives.is_empty() {
                    return need(self);
                }
                self.dialog = Some(Dialog::convert(self, archives));
            }
            Action::Repair => match one {
                Some(archive) => {
                    self.dialog = Some(Dialog::Repair {
                        folder: archive
                            .parent()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                        archive,
                    });
                }
                None => need(self),
            },
            Action::ToSfx => match one {
                Some(archive) => {
                    self.dialog = Some(Dialog::Sfx {
                        archive,
                        config: sfx::Config::default(),
                        window: true,
                        module: String::new(),
                    });
                }
                None => need(self),
            },
            Action::Find => self.dialog = Some(Dialog::find(self)),
            Action::Info => match one {
                Some(path) => self.with_listing(path, |app, path, listing, _| {
                    app.dialog = Some(Dialog::Info { path, listing });
                }),
                None => need(self),
            },
            Action::Report => match one {
                Some(path) => self.with_listing(path, |app, path, listing, _| {
                    let out = rfd::FileDialog::new()
                        .set_directory(&app.folder)
                        .set_file_name(format!("{}.html", extract::stem(&path)))
                        .add_filter("HTML", &["html"])
                        .add_filter(tr("Teks", "Text"), &["txt"])
                        .add_filter("CSV", &["csv"])
                        .add_filter("JSON", &["json"])
                        .save_file();
                    if let Some(out) = out {
                        let kind = crate::report::Kind::from_name(&out);
                        let text = crate::report::generate(&path, &listing, kind);
                        match std::fs::write(&out, text) {
                            Ok(()) => {
                                let _ = util::open_external(&out);
                                app.refresh();
                            }
                            Err(e) => app.message(Action::Report.label(), e.to_string()),
                        }
                    }
                }),
                None => need(self),
            },
            Action::Checksum => {
                if self.opened.is_empty() && !archives.is_empty() {
                    self.dialog = Some(Dialog::checksum(self, archives));
                }
            }
            Action::Benchmark => self.dialog = Some(Dialog::benchmark(self)),
            Action::AddFavorite => {
                let (path, inner) = match self.opened.first() {
                    Some(open) => (open.path.clone(), open.inner.clone()),
                    None => (self.folder.clone(), String::new()),
                };
                let entry = settings::Favorite {
                    name: ctx::display(&path),
                    path,
                    inner,
                };
                if !self.settings.favorites.contains(&entry) {
                    self.settings.favorites.push(entry);
                }
                self.dialog = Some(Dialog::Favorites);
            }
            Action::Favorites => self.dialog = Some(Dialog::Favorites),
            Action::Settings => {
                self.dialog = Some(Dialog::settings(self));
            }
            Action::ImportSettings => {
                let picked = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file();
                if let Some(path) = picked {
                    match Settings::import(&path) {
                        Ok(new) => self.adopt(new),
                        Err(e) => self.message(action.label(), e.to_string()),
                    }
                }
            }
            Action::ExportSettings => {
                let picked = rfd::FileDialog::new()
                    .set_file_name("zinrustin-settings.json")
                    .save_file();
                if let Some(path) = picked {
                    if let Err(e) = self.settings.export(&path) {
                        self.message(action.label(), e.to_string());
                    }
                }
            }
            Action::Flat => {
                self.settings.flat = !self.settings.flat;
                self.refresh();
            }
            Action::Tree => self.settings.show_tree = !self.settings.show_tree,
            Action::ViewLog => {
                let text = std::fs::read(settings::log_path()).unwrap_or_default();
                self.dialog = Some(Dialog::Viewer(Box::new(viewer::Viewer::new(
                    "zinrustin.log".into(),
                    text,
                    self.egui.input(|i| i.max_texture_side),
                ))));
            }
            Action::ClearLog => {
                let _ = std::fs::remove_file(settings::log_path());
            }
            Action::About => self.dialog = Some(Dialog::About),
            Action::Help => self.dialog = Some(Dialog::Help),
            Action::Homepage => {
                let _ = util::open_external(crate::HOMEPAGE);
            }
            Action::Update => self.run(Action::Update.label(), |_| {
                let version = update::latest()?;
                Ok(Box::new(move |app: &mut App| {
                    app.found_version(version.clone());
                    if !update::is_newer(&version) {
                        let text = tr("Ini versi terbaru.", "This is the newest version.");
                        let text = format!("ZinRustin {}. {text}", crate::VERSION);
                        return app.message(Action::Update.label(), text);
                    }
                    let text = format!(
                        "ZinRustin {version} {}",
                        tr(
                            "sudah tersedia. Buka halaman unduhannya?",
                            "is available. Open its download page?"
                        )
                    );
                    app.dialog = Some(Dialog::confirm(text, move |_| {
                        let _ = util::open_external(update::page(&version));
                    }));
                }))
            }),
            Action::Up => self.up(),
            Action::Refresh => {
                self.folders.clear();
                self.drives = drives();
                self.reload();
            }
            Action::OpenItem => self.open_row(self.cursor),
            Action::OpenExternal => {
                if let Some(row) = self.current().filter(|r| !r.is_dir).cloned() {
                    if self.opened.is_empty() {
                        self.open_file(PathBuf::from(&row.key));
                    } else {
                        self.take_out(&row, |app, file, temp| {
                            app.watch(&file, temp);
                            app.open_file(file);
                        });
                    }
                }
            }
        }
    }

    fn adopt(&mut self, new: Settings) {
        self.settings = new;
        self.settings.apply();
        apply_look(&self.egui, &self.settings);
        self.refresh();
    }

    /// Goes on with an archive's listing, reading it when it is not open.
    fn with_listing(
        &mut self,
        path: PathBuf,
        then: impl FnOnce(&mut App, PathBuf, Arc<Listing>, Option<String>) + Send + 'static,
    ) {
        if let Some(open) = self.opened.last().filter(|o| o.path == path) {
            let (listing, password) = (open.listing.clone(), self.password());
            return then(self, path, listing, password);
        }
        let mut password = self.password();
        self.run(ctx::display(&path), move |ctx| {
            let listing = Arc::new(formats::list_asking(&path, &mut password, ctx)?);
            Ok(Box::new(move |app: &mut App| {
                then(app, path, listing, password)
            }))
        });
    }

    fn print(&mut self, path: &Path) {
        let mut command = if cfg!(windows) {
            let mut c = std::process::Command::new("powershell");
            let name = path.to_string_lossy().replace('\'', "''");
            c.args(["-NoProfile", "-Command"]);
            c.arg(format!("Start-Process -LiteralPath '{name}' -Verb Print"));
            c
        } else {
            let mut c = std::process::Command::new("lp");
            c.arg("--").arg(path);
            c
        };
        match command.status() {
            Ok(s) if s.success() => {}
            Ok(s) => self.message(Action::Print.label(), s.to_string()),
            Err(e) => self.message(Action::Print.label(), e.to_string()),
        }
    }

    fn view(&mut self) {
        if let Some(row) = self.current().filter(|r| !r.is_dir).cloned() {
            self.view_row(row, self.password());
        }
    }

    /// The picture before (-1) or after (1) a row of the list.
    fn near(&self, key: &str, step: isize) -> Option<&Row> {
        let mut at = self.rows.iter().position(|r| r.key == key)?;
        loop {
            at = at.checked_add_signed(step)?;
            let row = self.rows.get(at)?;
            if !row.is_dir && viewer::is_picture(&row.name) {
                return Some(row);
            }
        }
    }

    /// Goes on to another picture; the viewer stays until it is there.
    fn step(&mut self, key: &str, step: isize, password: Option<String>) {
        if !self.jobs.is_empty() {
            return;
        }
        if let Some(row) = self.near(key, step).cloned() {
            self.point(&row.key);
            self.view_row(row, password);
        }
    }

    fn view_row(&mut self, row: Row, mut password: Option<String>) {
        let external = self.settings.external_viewer.trim().to_string();
        const LIMIT: u64 = 64 << 20;
        if !external.is_empty() {
            let show = move |app: &mut App, file: &Path| {
                if let Err(e) = run_tool(&external, file) {
                    app.message(Action::View.label(), e.to_string());
                }
            };
            if self.opened.is_empty() {
                show(self, Path::new(&row.key));
            } else {
                self.take_out(&row, move |app, file, temp| {
                    app.watch(&file, temp);
                    show(app, &file);
                });
            }
            return;
        }
        if row.size > LIMIT {
            return self.message(
                Action::View.label(),
                tr(
                    "File terlalu besar untuk penampil bawaan (maksimum 64 MB).",
                    "The file is too large for the internal viewer (64 MB at most).",
                )
                .into(),
            );
        }
        let archive = self.opened.last().map(|o| o.path.clone());
        let side = self.egui.input(|i| i.max_texture_side);
        let name = row.name.clone();
        self.run(name.clone(), move |ctx| {
            let data = match (archive, row.index) {
                (Some(archive), Some(index)) => loop {
                    match formats::read_one(&archive, password.as_deref(), index, ctx) {
                        Err(Error::Password(wrong)) => {
                            let given = ctx.ui.password(&ctx::display(&archive), wrong);
                            password = Some(given.ok_or(Error::Cancelled)?);
                        }
                        other => break other?,
                    }
                },
                _ => std::fs::read(&row.key)?,
            };
            let mut viewer = viewer::Viewer::new(name, data, side);
            viewer.key = row.key;
            viewer.password = password;
            Ok(Box::new(move |app: &mut App| {
                app.dialog = Some(Dialog::Viewer(Box::new(viewer)));
            }))
        });
    }

    fn delete(&mut self) {
        let count = self.chosen().count();
        if count == 0 {
            return;
        }
        let what = match self.current() {
            Some(row) if count == 1 => row.name.clone(),
            _ => format!("{count} {}", tr("item", "items")),
        };
        let open = self.opened.last().map(|o| o.path.clone());
        let trash = open.is_none() && self.settings.delete_to_trash;
        let text = format!(
            "{} {what}{}?",
            tr("Hapus", "Delete"),
            match (&open, trash) {
                (Some(archive), _) => format!(" {} {}", tr("dari", "from"), ctx::display(archive)),
                (_, true) => tr(" ke Sampah", " to the trash").into(),
                _ => tr(" secara permanen", " permanently").into(),
            }
        );
        let paths = self.chosen_paths();
        let members = self.members();
        let password = self.password();
        let work = move |app: &mut App| match (open, members) {
            (Some(archive), Some(members)) => {
                app.change(Action::Delete.label(), move |ctx| {
                    modify::delete(&archive, &members, password, ctx).map(|_| ())
                });
            }
            (None, _) => {
                let how = if trash {
                    Deletion::Trash
                } else {
                    Deletion::Permanent
                };
                app.change(Action::Delete.label(), move |ctx| {
                    for path in paths {
                        ctx.check()?;
                        ctx.file(&path.to_string_lossy(), 0);
                        if let Err(e) = util::delete(&path, how) {
                            ctx.error(format!("{}: {e}", path.display()));
                        }
                    }
                    Ok(())
                });
            }
            _ => {}
        };
        if self.settings.confirm_delete {
            self.dialog = Some(Dialog::confirm(text, work));
        } else {
            work(self);
        }
    }

    fn rename(&mut self, key: String, to: String) {
        let to = to.trim().to_string();
        if to.is_empty() {
            return;
        }
        let Some(open) = self.opened.last() else {
            let from = PathBuf::from(&key);
            let target = from.with_file_name(&to);
            if to.contains(['/', '\\'])
                || std::fs::symlink_metadata(&target).is_ok() && target != from
            {
                self.message(
                    Action::Rename.label(),
                    tr(
                        "Nama ini tidak bisa dipakai atau sudah ada.",
                        "This name is not valid or already exists.",
                    )
                    .into(),
                );
                return;
            }
            match std::fs::rename(&from, &target) {
                Ok(()) => {
                    self.refresh();
                    self.point(&target.to_string_lossy());
                }
                Err(e) => self.message(Action::Rename.label(), e.to_string()),
            }
            return;
        };
        // A flat view shows names with their folders below the current one.
        let new = if self.settings.flat && !open.inner.is_empty() {
            format!("{}/{to}", open.inner)
        } else if self.settings.flat {
            to
        } else {
            match key.rsplit_once('/') {
                Some((parent, _)) => format!("{parent}/{to}"),
                None => to,
            }
        };
        let (archive, password) = (open.path.clone(), self.password());
        self.change(Action::Rename.label(), move |ctx| {
            modify::rename(&archive, &[(key, new)], password, ctx).map(|_| ())
        });
    }

    fn paste(&mut self) {
        match self.clip.take() {
            Some(Clip::Disk(paths)) if !paths.is_empty() => {
                if self.opened.is_empty() {
                    self.copy_here(paths.clone());
                } else {
                    self.dialog = Some(Dialog::add(self, paths.clone()));
                }
                self.clip = Some(Clip::Disk(paths));
            }
            Some(Clip::Archive {
                path,
                password,
                inner,
                members,
            }) if self.opened.is_empty() => {
                let mut options = self.extract_options();
                options.dest = self.folder.clone();
                options.password.clone_from(&password);
                options.select = Some(members.clone());
                options.paths = Paths::Relative(inner.clone());
                options.subfolder = false;
                self.extract(vec![path.clone()], options, false, false);
                self.clip = Some(Clip::Archive {
                    path,
                    password,
                    inner,
                    members,
                });
            }
            other => self.clip = other,
        }
    }

    fn copy_here(&mut self, paths: Vec<PathBuf>) {
        let folder = self.folder.clone();
        self.change(tr("Menyalin file", "Copying files"), move |ctx| {
            for path in paths {
                let to = util::free_name(&folder.join(ctx::display(&path)));
                if to.starts_with(&path) && path.is_dir() {
                    return Err(Error::msg(tr(
                        "Folder tidak bisa disalin ke dalam dirinya sendiri",
                        "A folder cannot be copied into itself",
                    )));
                }
                for entry in walkdir::WalkDir::new(&path).into_iter() {
                    ctx.check()?;
                    let entry = entry.map_err(|e| Error::msg(e.to_string()))?;
                    let rest = entry.path().strip_prefix(&path).unwrap_or(Path::new(""));
                    let target = if rest.as_os_str().is_empty() {
                        to.clone()
                    } else {
                        to.join(rest)
                    };
                    ctx.file(&entry.path().to_string_lossy(), 0);
                    if entry.file_type().is_dir() {
                        std::fs::create_dir_all(&target)?;
                    } else {
                        std::fs::copy(entry.path(), &target)?;
                        let times = util::times_of(&std::fs::metadata(entry.path())?);
                        let _ = util::set_times(&target, &times);
                    }
                }
            }
            Ok(())
        });
    }

    fn dropped(&mut self, paths: Vec<PathBuf>) {
        let single = paths.len() == 1
            && self.opened.is_empty()
            && (paths[0].is_dir() || settings::is_archive_name(&paths[0]));
        if single {
            self.navigate(&paths[0].to_string_lossy());
        } else {
            self.dialog = Some(Dialog::add(self, paths));
        }
    }

    // Drawing

    fn item(&self, ui: &mut egui::Ui, action: Action, enabled: bool, out: &mut Option<Action>) {
        let mut button = egui::Button::new(action.label());
        if let Some(shortcut) = action.shortcut() {
            button = button.shortcut_text(ui.ctx().format_shortcut(&shortcut));
        }
        if ui.add_enabled(enabled, button).clicked() {
            *out = Some(action);
            ui.close();
        }
    }

    fn menu(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut out = None;
        let mut visit = None;
        let some = self.chosen().next().is_some();
        let archive = !self.archives().is_empty();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                self.item(ui, Action::Open, true, &mut out);
                self.item(ui, Action::SaveCopy, archive, &mut out);
                self.item(ui, Action::ChangeFolder, true, &mut out);
                self.item(ui, Action::SetPassword, true, &mut out);
                ui.separator();
                self.item(ui, Action::Copy, some, &mut out);
                self.item(ui, Action::Paste, self.clip.is_some(), &mut out);
                self.item(ui, Action::CopyNames, some, &mut out);
                self.item(ui, Action::CopyPaths, some, &mut out);
                ui.separator();
                self.item(ui, Action::SelectAll, true, &mut out);
                self.item(ui, Action::SelectGroup, true, &mut out);
                self.item(ui, Action::DeselectGroup, some, &mut out);
                self.item(ui, Action::Invert, true, &mut out);
                if !self.settings.recent.is_empty() {
                    ui.separator();
                    ui.menu_button(tr("Arsip terakhir", "Recent archives"), |ui| {
                        for path in &self.settings.recent {
                            if ui.button(path.display().to_string()).clicked() {
                                visit = Some((path.clone(), String::new()));
                                ui.close();
                            }
                        }
                    });
                }
                ui.separator();
                self.item(ui, Action::Exit, true, &mut out);
            });
            ui.menu_button(tr("Perintah", "Commands"), |ui| {
                self.item(ui, Action::Add, true, &mut out);
                self.item(ui, Action::Extract, archive, &mut out);
                self.item(ui, Action::ExtractHere, archive, &mut out);
                self.item(ui, Action::Test, archive, &mut out);
                ui.separator();
                self.item(ui, Action::View, some, &mut out);
                self.item(ui, Action::OpenExternal, some, &mut out);
                self.item(ui, Action::Delete, some, &mut out);
                self.item(ui, Action::Rename, some, &mut out);
                self.item(ui, Action::Print, some, &mut out);
                self.item(ui, Action::NewFolder, self.opened.is_empty(), &mut out);
                ui.separator();
                self.item(ui, Action::Comment, archive, &mut out);
                self.item(ui, Action::Protect, archive, &mut out);
                self.item(ui, Action::Lock, archive, &mut out);
            });
            ui.menu_button(tr("Alat", "Tools"), |ui| {
                self.item(ui, Action::Wizard, true, &mut out);
                ui.separator();
                self.item(ui, Action::Virus, archive, &mut out);
                self.item(ui, Action::Convert, archive, &mut out);
                self.item(ui, Action::Repair, archive, &mut out);
                self.item(ui, Action::ToSfx, archive, &mut out);
                ui.separator();
                self.item(ui, Action::Find, true, &mut out);
                self.item(ui, Action::Info, archive, &mut out);
                self.item(ui, Action::Report, archive, &mut out);
                let on_disk = self.opened.is_empty() && archive;
                self.item(ui, Action::Checksum, on_disk, &mut out);
                self.item(ui, Action::Benchmark, true, &mut out);
            });
            ui.menu_button(tr("Favorit", "Favorites"), |ui| {
                self.item(ui, Action::AddFavorite, true, &mut out);
                self.item(ui, Action::Favorites, true, &mut out);
                if !self.settings.favorites.is_empty() {
                    ui.separator();
                }
                for favorite in &self.settings.favorites {
                    if ui.button(&favorite.name).clicked() {
                        visit = Some((favorite.path.clone(), favorite.inner.clone()));
                        ui.close();
                    }
                }
            });
            ui.menu_button(tr("Opsi", "Options"), |ui| {
                self.item(ui, Action::Settings, true, &mut out);
                self.item(ui, Action::ImportSettings, true, &mut out);
                self.item(ui, Action::ExportSettings, true, &mut out);
                ui.separator();
                let mut changed = false;
                ui.menu_button(tr("Daftar file", "File list"), |ui| {
                    let s = &mut self.settings;
                    changed |= ui
                        .radio_value(&mut s.details, true, tr("Rinci", "Details"))
                        .clicked();
                    changed |= ui
                        .radio_value(&mut s.details, false, tr("Daftar", "List"))
                        .clicked();
                    ui.separator();
                    changed |= ui
                        .checkbox(&mut s.flat, tr("Folder datar", "Flat folders"))
                        .clicked();
                    changed |= ui
                        .checkbox(
                            &mut s.archives_first,
                            tr("Arsip lebih dulu", "Archives first"),
                        )
                        .clicked();
                    changed |= ui
                        .checkbox(&mut s.show_hidden, tr("File tersembunyi", "Hidden files"))
                        .clicked();
                    ui.separator();
                    for column in Column::ALL {
                        let mut on = s.columns.contains(&column);
                        let box_ = egui::Checkbox::new(&mut on, column_label(column));
                        if ui.add_enabled(column != Column::Name, box_).clicked() {
                            s.columns.retain(|c| *c != column);
                            if on {
                                s.columns.push(column);
                                s.columns
                                    .sort_by_key(|c| Column::ALL.iter().position(|a| a == c));
                            }
                        }
                    }
                });
                let s = &mut self.settings;
                ui.checkbox(&mut s.show_tree, Action::Tree.label());
                ui.checkbox(&mut s.show_address, tr("Bilah alamat", "Address bar"));
                ui.checkbox(&mut s.show_comment, tr("Panel komentar", "Comment pane"));
                ui.checkbox(&mut s.show_status, tr("Bilah status", "Status bar"));
                ui.checkbox(&mut s.toolbar_text, tr("Teks di toolbar", "Toolbar text"));
                ui.menu_button(tr("Tema", "Themes"), |ui| {
                    for (theme, label) in [
                        (Theme::System, tr("Ikuti sistem", "Follow the system")),
                        (Theme::Light, tr("Terang", "Light")),
                        (Theme::Dark, tr("Gelap", "Dark")),
                    ] {
                        if ui.radio_value(&mut s.theme, theme, label).clicked() {
                            apply_look(&self.egui, s);
                        }
                    }
                });
                ui.separator();
                self.item(ui, Action::ViewLog, true, &mut out);
                self.item(ui, Action::ClearLog, true, &mut out);
                if changed {
                    self.refresh();
                }
            });
            ui.menu_button(tr("Bantuan", "Help"), |ui| {
                self.item(ui, Action::Help, true, &mut out);
                self.item(ui, Action::Homepage, true, &mut out);
                self.item(ui, Action::Update, true, &mut out);
                self.item(ui, Action::About, true, &mut out);
            });
        });
        if let Some((path, inner)) = visit {
            self.visit(&path, inner);
        }
        out
    }

    /// Opens a favourite, a recent archive or a find.
    fn visit(&mut self, path: &Path, inner: String) {
        if path.is_dir() {
            self.go(path);
        } else if path.is_file() {
            if let Some(parent) = path.parent() {
                self.go(parent);
            }
            self.load(path.to_path_buf(), None, inner, false);
        } else {
            self.settings.recent.retain(|p| p != path);
            self.message(
                tr("Tidak ditemukan", "Not found"),
                path.display().to_string(),
            );
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut out = None;
        let in_archive = !self.opened.is_empty();
        let mut buttons = vec![
            (Action::Add, Icon::Add, tr("Tambah", "Add")),
            (Action::Extract, Icon::Extract, tr("Ekstrak", "Extract To")),
            (Action::Test, Icon::Test, tr("Uji", "Test")),
            (Action::View, Icon::View, tr("Lihat", "View")),
            (Action::Delete, Icon::Delete, tr("Hapus", "Delete")),
            (Action::Find, Icon::Find, tr("Cari", "Find")),
            (Action::Wizard, Icon::Wizard, "Wizard"),
            (Action::Info, Icon::Info, tr("Info", "Info")),
        ];
        // The set changes with the place, as WinRAR's does.
        if in_archive {
            buttons.extend([
                (Action::Virus, Icon::Virus, tr("Pindai", "VirusScan")),
                (Action::Comment, Icon::Comment, tr("Komentar", "Comment")),
                (Action::Protect, Icon::Protect, tr("Lindungi", "Protect")),
                (Action::ToSfx, Icon::Sfx, "SFX"),
            ]);
        } else {
            buttons.push((Action::Repair, Icon::Repair, tr("Perbaiki", "Repair")));
        }
        let icon = if self.settings.toolbar_large {
            34.0
        } else {
            22.0
        };
        let text = self.settings.toolbar_text;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (action, image, label) in buttons {
                let size = egui::vec2(
                    if text {
                        f32::max(icon + 26.0, 56.0)
                    } else {
                        icon + 12.0
                    },
                    icon + if text { 24.0 } else { 10.0 },
                );
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                if response.hovered() || response.has_focus() {
                    let visuals = ui.style().interact(&response);
                    ui.painter().rect_filled(rect, 6.0, visuals.weak_bg_fill);
                }
                let place = egui::Rect::from_center_size(
                    egui::pos2(rect.center().x, rect.top() + 5.0 + icon / 2.0),
                    egui::vec2(icon, icon),
                );
                icons::paint(ui, place, image);
                if text {
                    ui.painter().text(
                        egui::pos2(rect.center().x, rect.bottom() - 9.0),
                        egui::Align2::CENTER_CENTER,
                        label,
                        egui::FontId::proportional(12.0),
                        ui.visuals().text_color(),
                    );
                }
                let hint = match action.shortcut() {
                    Some(s) => format!("{} ({})", action.label(), ui.ctx().format_shortcut(&s)),
                    None => action.label().into(),
                };
                if response.on_hover_text(hint).clicked() {
                    out = Some(action);
                }
            }
        });
        out
    }

    fn address_bar(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut out = None;
        let mut visit = None;
        ui.horizontal(|ui| {
            let (rect, up) = ui.allocate_exact_size(egui::vec2(26.0, 24.0), egui::Sense::click());
            if up.hovered() {
                let visuals = ui.style().interact(&up);
                ui.painter().rect_filled(rect, 4.0, visuals.weak_bg_fill);
            }
            icons::paint(ui, rect.shrink(4.0), Icon::Up);
            if up.on_hover_text(Action::Up.label()).clicked() {
                out = Some(Action::Up);
            }
            ui.menu_button("⏷", |ui| {
                for path in self.drives.iter().chain(&self.settings.recent) {
                    if ui.button(path.display().to_string()).clicked() {
                        visit = Some(path.clone());
                        ui.close();
                    }
                }
            });
            let edit =
                ui.add(egui::TextEdit::singleline(&mut self.address).desired_width(f32::INFINITY));
            if edit.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) && self.address != self.location() {
                    let text = self.address.clone();
                    self.navigate(&text);
                } else {
                    self.address = self.location();
                }
            }
        });
        if let Some(path) = visit {
            self.visit(&path, String::new());
        }
        out
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (mut files, mut folders, mut bytes) = (0u64, 0u64, 0u64);
            let chosen = self.selected.iter().any(|k| k != "..");
            for row in self.rows.iter().filter(|r| !r.parent) {
                if chosen && !self.selected.contains(&row.key) {
                    continue;
                }
                bytes += row.size;
                if row.is_dir {
                    folders += 1;
                } else {
                    files += 1;
                }
            }
            let mut text = if chosen {
                tr("Dipilih", "Selected").to_string()
            } else {
                "Total".to_string()
            };
            if folders > 0 {
                text += &format!(" {} {}", util::group(folders), tr("folder", "folders"));
            }
            text += &format!(
                "{} {} {}, {} B",
                if folders > 0 { "," } else { "" },
                util::group(files),
                tr("file", "files"),
                util::group(bytes)
            );
            ui.label(text);
            if self.default_password.is_some() {
                ui.label(RichText::new(tr("Sandi default aktif", "Default password set")).weak());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let waiting = self.jobs.iter().filter(|j| !j.running()).count();
                if waiting > 0 {
                    ui.label(format!("+{waiting}"));
                }
                let mut show = None;
                for (i, job) in self.jobs.iter().enumerate().filter(|(_, j)| j.hidden) {
                    let s = job.ctx.snapshot();
                    let bar = egui::ProgressBar::new(s.fraction())
                        .desired_width(150.0)
                        .text(job.title.chars().take(24).collect::<String>());
                    if ui.add(bar).interact(egui::Sense::click()).clicked() {
                        show = Some(i);
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                }
                if let Some(i) = show {
                    self.jobs[i].hidden = false;
                }
            });
        });
    }

    fn tree(&mut self, ui: &mut egui::Ui) {
        let mut go = None;
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            for root in self.drives.clone() {
                branch(ui, &mut self.folders, &root, &self.folder, &mut go, true);
            }
        });
        if let Some(folder) = go {
            self.go(&folder);
        }
    }

    fn context_menu(&self, ui: &mut egui::Ui, out: &mut Option<Action>) {
        let archive = !self.archives().is_empty();
        self.item(ui, Action::OpenItem, true, out);
        self.item(ui, Action::View, true, out);
        self.item(ui, Action::OpenExternal, true, out);
        ui.separator();
        self.item(ui, Action::Add, true, out);
        self.item(ui, Action::Extract, archive, out);
        self.item(ui, Action::ExtractHere, archive, out);
        self.item(ui, Action::Test, archive, out);
        ui.separator();
        self.item(ui, Action::Copy, true, out);
        self.item(ui, Action::Paste, self.clip.is_some(), out);
        self.item(ui, Action::CopyNames, true, out);
        self.item(ui, Action::Rename, true, out);
        self.item(ui, Action::Delete, true, out);
        ui.separator();
        self.item(ui, Action::Virus, archive, out);
        self.item(ui, Action::Info, archive, out);
        let on_disk = self.opened.is_empty() && archive;
        self.item(ui, Action::Checksum, on_disk, out);
    }

    fn list(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        use egui_extras::{Column as Width, TableBuilder};
        let mut out = None;
        if let Some(problem) = &self.problem {
            ui.colored_label(ui.visuals().error_fg_color, problem);
        }
        let in_archive = !self.opened.is_empty();
        let columns: Vec<Column> = self
            .settings
            .columns
            .iter()
            .copied()
            .filter(|c| self.settings.details || *c == Column::Name)
            .filter(|c| in_archive || !matches!(c, Column::Packed | Column::Crc | Column::Method))
            .collect();
        let mut clicked = None;
        let mut opened = None;
        let mut sort = None;
        let scroll = std::mem::take(&mut self.scroll);
        ui.push_id((in_archive, columns.len()), |ui| {
            let mut table = TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .sense(egui::Sense::click())
                .auto_shrink(false)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
            for column in &columns {
                table = table.column(match column {
                    Column::Name if columns.len() == 1 => Width::remainder().clip(true),
                    Column::Name => Width::initial(330.0).at_least(120.0).clip(true),
                    Column::Size | Column::Packed => {
                        Width::initial(110.0).at_least(60.0).clip(true)
                    }
                    Column::Modified => Width::initial(140.0).at_least(60.0).clip(true),
                    Column::Method => Width::initial(150.0).at_least(60.0).clip(true),
                    _ => Width::initial(100.0).at_least(50.0).clip(true),
                });
            }
            if scroll && !self.rows.is_empty() {
                table = table.scroll_to_row(self.cursor, None);
            }
            table
                .header(24.0, |mut header| {
                    for column in &columns {
                        let (_, response) = header.col(|ui| {
                            let arrow =
                                match (self.settings.sort == *column, self.settings.descending) {
                                    (true, false) => " ⏶",
                                    (true, true) => " ⏷",
                                    _ => "",
                                };
                            ui.strong(format!("{}{arrow}", column_label(*column)));
                        });
                        if response.clicked() {
                            sort = Some(*column);
                        }
                    }
                })
                .body(|body| {
                    body.rows(23.0, self.rows.len(), |mut line| {
                        let at = line.index();
                        let row = &self.rows[at];
                        line.set_selected(self.selected.contains(&row.key));
                        for column in &columns {
                            line.col(|ui| cell(ui, row, *column));
                        }
                        let response = line.response();
                        if response.double_clicked() {
                            opened = Some(at);
                        } else if response.clicked() {
                            clicked = Some((at, false));
                        }
                        if response.secondary_clicked() {
                            clicked = Some((at, true));
                        }
                        response.context_menu(|ui| self.context_menu(ui, &mut out));
                    });
                });
        });
        if let Some(column) = sort {
            if self.settings.sort == column {
                self.settings.descending = !self.settings.descending;
            } else {
                self.settings.sort = column;
                self.settings.descending = false;
            }
            self.refresh();
        }
        if let Some((at, context)) = clicked {
            let keep = context && self.selected.contains(&self.rows[at].key);
            if keep {
                self.cursor = at;
            } else {
                let modifiers = ui.input(|i| i.modifiers);
                self.select(at, if context { NONE } else { modifiers });
            }
        }
        if let Some(at) = opened {
            self.select(at, NONE);
            self.open_row(at);
        }
        out
    }

    fn keys(&mut self, egui: &egui::Context) -> Option<Action> {
        if self.dialog.is_some() || egui.egui_wants_keyboard_input() {
            return None;
        }
        let mut out = None;
        egui.input_mut(|i| {
            for (action, modifiers, key) in Action::ALL_KEYS {
                if i.consume_key(*modifiers, *key) {
                    out = Some(*action);
                }
            }
            for event in &i.events {
                match event {
                    egui::Event::Copy => out = Some(Action::Copy),
                    egui::Event::Paste(_) => out = Some(Action::Paste),
                    _ => {}
                }
            }
        });
        if out.is_some() {
            return out;
        }
        let (step, modifiers, text) = egui.input(|i| {
            let page = 15;
            let mut step = None;
            for (key, by) in [
                (Key::ArrowDown, 1),
                (Key::ArrowUp, -1),
                (Key::PageDown, page),
                (Key::PageUp, -page),
                (Key::Home, isize::MIN / 2),
                (Key::End, isize::MAX / 2),
            ] {
                if i.key_pressed(key) {
                    step = Some(by);
                }
            }
            let text: String = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            (step, i.modifiers, text)
        });
        if let Some(step) = step {
            if !self.rows.is_empty() {
                let last = self.rows.len() as isize - 1;
                let at = (self.cursor as isize).saturating_add(step).clamp(0, last);
                let keep = Modifiers {
                    shift: modifiers.shift,
                    ..NONE
                };
                self.select(at as usize, keep);
                self.scroll = true;
            }
        }
        match text.as_str() {
            "" => {}
            "+" => return Some(Action::SelectGroup),
            "-" => return Some(Action::DeselectGroup),
            "*" => return Some(Action::Invert),
            _ => {
                // Typing jumps to the first name that begins so.
                if self.typed.1.elapsed() > Duration::from_millis(900) {
                    self.typed.0.clear();
                }
                self.typed.0 += &text.to_lowercase();
                self.typed.1 = Instant::now();
                let found = self
                    .rows
                    .iter()
                    .position(|r| r.name.to_lowercase().starts_with(&self.typed.0));
                if let Some(at) = found {
                    self.select(at, NONE);
                    self.scroll = true;
                }
            }
        }
        None
    }

    fn select_group(&mut self, text: &str, add: bool) {
        let masks = mask::split(text);
        for row in self.rows.iter().filter(|r| !r.parent && !r.is_dir) {
            // `*.*` means every file, also one without a dot.
            let all = masks.iter().any(|m| m == "*.*");
            if all || mask::any(&masks, &row.name) {
                if add {
                    self.selected.insert(row.key.clone());
                } else {
                    self.selected.remove(&row.key);
                }
            }
        }
    }
}

/// Runs an external viewer or editor; `%f` stands for the file.
fn run_tool(command: &str, file: &Path) -> Result<()> {
    let mut parts = crate::virus::split(command);
    if parts.is_empty() {
        return Ok(());
    }
    let program = parts.remove(0);
    let name = file.to_string_lossy();
    if !parts.iter().any(|p| p.contains("%f")) {
        parts.push("%f".into());
    }
    std::process::Command::new(&program)
        .args(parts.iter().map(|p| p.replace("%f", &name)))
        .spawn()
        .map_err(|e| Error::msg(format!("{program}: {e}")))?;
    Ok(())
}

fn cell(ui: &mut egui::Ui, row: &Row, column: Column) {
    let right = |ui: &mut egui::Ui, text: String| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(text).truncate());
        });
    };
    let left = |ui: &mut egui::Ui, text: &str| {
        ui.add(egui::Label::new(text).truncate());
    };
    match column {
        Column::Name => {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(17.0, 17.0), egui::Sense::hover());
            icons::paint(
                ui,
                rect,
                if row.parent {
                    Icon::Up
                } else if row.is_dir {
                    Icon::Folder
                } else if row.is_archive {
                    Icon::Archive
                } else {
                    Icon::File
                },
            );
            let star = if row.encrypted { " *" } else { "" };
            left(ui, &format!("{}{star}", row.name));
        }
        _ if row.parent => {}
        Column::Size if row.is_dir && row.size == 0 => {}
        Column::Size => right(ui, util::group(row.size)),
        Column::Packed => right(ui, row.packed.map(util::group).unwrap_or_default()),
        Column::Kind => left(ui, &row.kind()),
        Column::Modified => left(ui, &util::format_time(row.modified)),
        Column::Attributes => left(ui, &row.attributes),
        Column::Crc => left(ui, &row.crc.map(|c| format!("{c:08X}")).unwrap_or_default()),
        Column::Method => left(ui, &row.method),
    }
}

/// One folder of the tree; its subfolders are read when it is opened.
fn branch(
    ui: &mut egui::Ui,
    known: &mut HashMap<PathBuf, Vec<PathBuf>>,
    path: &Path,
    current: &Path,
    go: &mut Option<PathBuf>,
    root: bool,
) {
    let id = ui.make_persistent_id(("tree", path, root));
    let label = if root {
        path.display().to_string()
    } else {
        ctx::display(path)
    };
    let state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    state
        .show_header(ui, |ui| {
            if ui.selectable_label(path == current, label).clicked() {
                *go = Some(path.to_path_buf());
            }
        })
        .body(|ui| {
            let list = known.entry(path.to_path_buf()).or_insert_with(|| {
                let mut out: Vec<PathBuf> = std::fs::read_dir(path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.path())
                    .collect();
                out.sort_by(|a, b| util::natural(&ctx::display(a), &ctx::display(b)));
                out
            });
            for child in list.clone() {
                branch(ui, known, &child, current, go, false);
            }
        });
}

impl eframe::App for App {
    /// Goes on while the window is minimized, too.
    fn logic(&mut self, _egui: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_jobs();
        if let Some(version) = self.update.as_ref().and_then(|u| u.try_recv().ok()) {
            self.update = None;
            self.found_version(version);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let egui = ui.ctx().clone();
        self.check_edited();
        #[cfg(target_os = "macos")]
        {
            let (action, paths) = mac::opened(&egui);
            if !paths.is_empty() {
                self.launch(Launch {
                    action: action.into(),
                    paths,
                });
            }
        }
        let mut action = self.keys(&egui);
        let dropped: Vec<PathBuf> = egui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() && self.dialog.is_none() {
            self.dropped(dropped);
        }

        egui::Panel::top("menu").show(ui, |ui| {
            action = action.or(self.menu(ui));
        });
        egui::Panel::top("tools").show(ui, |ui| {
            ui.add_space(3.0);
            action = action.or(self.toolbar(ui));
            if self.settings.show_address {
                action = action.or(self.address_bar(ui));
            }
            ui.add_space(3.0);
        });
        self.update_note(ui);
        if self.settings.show_status {
            egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
        }
        if self.settings.show_tree {
            egui::Panel::left("tree")
                .default_size(220.0)
                .resizable(true)
                .show(ui, |ui| self.tree(ui));
        }
        let comment = self
            .opened
            .last()
            .and_then(|o| o.listing.info.comment.clone())
            .filter(|c| self.settings.show_comment && !c.is_empty());
        if let Some(comment) = comment {
            egui::Panel::right("comment")
                .default_size(230.0)
                .resizable(true)
                .show(ui, |ui| {
                    ui.strong(tr("Komentar", "Comment"));
                    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(comment).monospace()).selectable(true),
                        );
                    });
                });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            action = action.or(self.list(ui));
        });
        if let Some(action) = action {
            self.act(action);
        }

        if let Some(mut dialog) = self.dialog.take() {
            let stays = dialog.show(self, &egui);
            // The dialog may have opened another one.
            if stays && self.dialog.is_none() {
                self.dialog = Some(dialog);
            }
        }
        if let Some(job) = self.jobs.iter_mut().find(|j| j.question.is_some()) {
            job::ask(&egui, &mut job.question);
        } else if let Some(job) = self.jobs.iter_mut().find(|j| j.visible()) {
            let hide = egui::Modal::new(egui::Id::unique("job"))
                .show(&egui, |ui| job.show(ui, !self.one_shot))
                .inner;
            job.hidden |= hide;
        }
        if !self.jobs.is_empty() || !self.edited.is_empty() || !self.opened.is_empty() {
            egui.request_repaint_after(Duration::from_millis(if self.jobs.is_empty() {
                2000
            } else {
                120
            }));
        }

        if self.one_shot && self.jobs.is_empty() && self.dialog.is_none() {
            self.leave = true;
        }
        if self.settings != self.saved && !egui.input(|i| i.pointer.any_down()) {
            self.saved = self.settings.clone();
            let _ = self.settings.save();
        }
        if egui.input(|i| i.viewport().close_requested()) {
            for job in &self.jobs {
                job.ctx.cancel();
            }
        }
        if self.leave {
            egui.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self) {
        // Give the jobs a moment to remove what they had begun.
        for job in &mut self.jobs {
            job.ctx.cancel();
            job.question = None;
        }
        let since = Instant::now();
        while !self.jobs.is_empty() && since.elapsed() < Duration::from_secs(3) {
            self.jobs.retain_mut(|j| j.running() && j.poll().is_none());
            for job in &mut self.jobs {
                job.question = None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // A window from a context menu closes as soon as its work is done.
        let since = Instant::now();
        while self.notices.iter().any(|n| !n.is_finished())
            && since.elapsed() < Duration::from_secs(2)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.settings.save();
    }
}

/// Explorer starts the program once for each selected file. The first one
/// collects the names of all and goes on; the others end.
#[cfg(windows)]
fn collect(launch: &mut Launch) -> bool {
    use std::io::Write;
    let spool = std::env::temp_dir().join(format!("zinrustin{}.lst", launch.action));
    let size = || std::fs::metadata(&spool).map(|m| m.len()).unwrap_or(0);
    let fresh = std::fs::metadata(&spool)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(3)));
    if !fresh {
        let _ = std::fs::remove_file(&spool);
    }
    let mut options = std::fs::OpenOptions::new();
    let first = options.write(true).create_new(true).open(&spool).is_ok();
    if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(&spool) {
        let lines: String = launch
            .paths
            .iter()
            .map(|p| format!("{}\n", p.display()))
            .collect();
        let _ = file.write_all(lines.as_bytes());
    }
    if !first {
        return false;
    }
    let mut last = size();
    loop {
        std::thread::sleep(Duration::from_millis(350));
        let now = size();
        if now == last {
            break;
        }
        last = now;
    }
    if let Ok(text) = std::fs::read_to_string(&spool) {
        launch.paths = text.lines().map(PathBuf::from).collect();
    }
    let _ = std::fs::remove_file(&spool);
    true
}

/// Runs the window, or the self-extractor when an archive is attached.
pub fn run() -> eframe::Result {
    if let Some((program, config)) = sfx::own() {
        return sfx_window::run(program, config);
    }
    let mut launch = Launch::default();
    for arg in std::env::args_os().skip(1) {
        let text = arg.to_string_lossy();
        if text.starts_with("--") && launch.paths.is_empty() {
            launch.action = text.into_owned();
        } else {
            let path = PathBuf::from(&arg);
            launch
                .paths
                .push(std::path::absolute(&path).unwrap_or(path));
        }
    }
    match launch.action.as_str() {
        "--version" => {
            println!("ZinRustin {}", crate::VERSION);
            return Ok(());
        }
        "--install" | "--uninstall" => {
            Settings::load().apply();
            let result = if launch.action == "--install" {
                integrate::install(false)
            } else {
                integrate::remove()
            };
            if let Err(e) = result {
                eprintln!("{e}");
                std::process::exit(1);
            }
            return Ok(());
        }
        _ => {}
    }
    #[cfg(windows)]
    if !launch.action.is_empty() && !launch.paths.is_empty() && !collect(&mut launch) {
        return Ok(());
    }
    let small = !launch.action.is_empty();
    let options = eframe::NativeOptions {
        viewport: viewport("ZinRustin")
            .with_inner_size(if small {
                [760.0, 560.0]
            } else {
                [1040.0, 680.0]
            })
            .with_min_inner_size([640.0, 420.0])
            .with_drag_and_drop(true),
        persist_window: !small,
        ..Default::default()
    };
    let app: eframe::AppCreator<'_> = Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, launch))));
    #[cfg(target_os = "macos")]
    return mac::run(options, app, small);
    #[cfg(not(target_os = "macos"))]
    eframe::run_native("zinrustin", options, app)
}

fn viewport(title: &str) -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title(title)
        .with_app_id("zinrustin")
        .with_icon(Arc::new(
            eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-256.png"))
                .expect("the bundled icon is a valid PNG"),
        ))
}

/// The formats new archives can have, with the open one's for updates.
fn is_solid_format(format: Option<Format>) -> bool {
    format.is_some_and(Format::has_solid)
}
