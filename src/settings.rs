//! Settings, profiles, favourites and history, kept as JSON.

use crate::create;
use crate::error::{Error, Result};
use crate::extract::{After, Overwrite, Update};
use crate::i18n::Lang;
use crate::model::Format;
use crate::util;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Column {
    #[default]
    Name,
    Size,
    Packed,
    Kind,
    Modified,
    Attributes,
    Crc,
    Method,
}

impl Column {
    pub const ALL: [Column; 8] = [
        Column::Name,
        Column::Size,
        Column::Packed,
        Column::Kind,
        Column::Modified,
        Column::Attributes,
        Column::Crc,
        Column::Method,
    ];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub options: create::Options,
    /// Name pattern of the "generate archive name" option.
    #[serde(default)]
    pub name_mask: String,
    #[serde(default)]
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Favorite {
    pub name: String,
    pub path: PathBuf,
    /// Folder inside the archive.
    #[serde(default)]
    pub inner: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtractDefaults {
    pub overwrite: Overwrite,
    pub update: Update,
    pub keep_broken: bool,
    pub open_folder: bool,
    pub subfolder: bool,
    pub remove_redundant: bool,
    pub set_modified: bool,
    pub set_created: bool,
    pub set_accessed: bool,
    pub attributes: bool,
    pub links: bool,
    pub mark_of_web: bool,
    pub delete_archive: After,
}

impl Default for ExtractDefaults {
    fn default() -> Self {
        ExtractDefaults {
            overwrite: Overwrite::Ask,
            update: Update::Replace,
            keep_broken: false,
            open_folder: false,
            subfolder: false,
            remove_redundant: false,
            set_modified: true,
            set_created: false,
            set_accessed: false,
            attributes: true,
            links: true,
            mark_of_web: true,
            delete_archive: After::Never,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Lang,
    pub theme: Theme,
    pub scale: f32,
    pub threads: usize,
    /// Keep the folders and archives opened lately.
    pub history: bool,
    pub keep_log: bool,
    /// Tell when long work is done while another window is in front.
    pub notify: bool,
    /// Ask GitHub once a day for a newer version.
    pub check_updates: bool,
    /// When that was done last, in seconds since 1970.
    pub update_checked: i64,
    /// The newest version known, and the one not to mention again.
    pub update_latest: String,
    pub update_skipped: String,
    pub start_folder: Option<PathBuf>,
    pub last_folder: Option<PathBuf>,
    /// Folder new archives go to; empty for the current one.
    pub archive_folder: Option<PathBuf>,
    /// Folder extracted files go to; empty for beside the archive.
    pub extract_folder: Option<PathBuf>,
    pub temp_folder: Option<PathBuf>,
    pub toolbar_text: bool,
    pub toolbar_large: bool,
    pub show_address: bool,
    pub show_tree: bool,
    pub show_comment: bool,
    pub show_status: bool,
    pub show_hidden: bool,
    pub flat: bool,
    pub details: bool,
    pub archives_first: bool,
    pub confirm_delete: bool,
    pub delete_to_trash: bool,
    pub wipe_temp: bool,
    /// Open archives inside archives instead of handing them to a program.
    pub open_nested: bool,
    pub external_viewer: String,
    pub external_editor: String,
    pub virus_command: String,
    pub zip_encoding: String,
    pub columns: Vec<Column>,
    pub sort: Column,
    pub descending: bool,
    pub extract: ExtractDefaults,
    pub profiles: Vec<Profile>,
    pub favorites: Vec<Favorite>,
    pub recent: Vec<PathBuf>,
    pub recent_dest: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: Lang::Auto,
            theme: Theme::System,
            scale: 1.0,
            threads: 0,
            history: true,
            keep_log: true,
            notify: true,
            check_updates: true,
            update_checked: 0,
            update_latest: String::new(),
            update_skipped: String::new(),
            start_folder: None,
            last_folder: None,
            archive_folder: None,
            extract_folder: None,
            temp_folder: None,
            toolbar_text: true,
            toolbar_large: true,
            show_address: true,
            show_tree: false,
            show_comment: true,
            show_status: true,
            show_hidden: false,
            flat: false,
            details: true,
            archives_first: false,
            confirm_delete: true,
            delete_to_trash: true,
            wipe_temp: false,
            open_nested: true,
            external_viewer: String::new(),
            external_editor: String::new(),
            virus_command: String::new(),
            zip_encoding: String::new(),
            columns: vec![
                Column::Name,
                Column::Size,
                Column::Packed,
                Column::Kind,
                Column::Modified,
                Column::Crc,
            ],
            sort: Column::Name,
            descending: false,
            extract: ExtractDefaults::default(),
            profiles: default_profiles(),
            favorites: Vec::new(),
            recent: Vec::new(),
            recent_dest: Vec::new(),
        }
    }
}

fn default_profiles() -> Vec<Profile> {
    let make = |name: &str, default, options| Profile {
        name: name.to_string(),
        options,
        name_mask: String::new(),
        default,
    };
    let base = create::Options::default;
    vec![
        make("Default", true, base()),
        make(
            "ZIP",
            false,
            create::Options {
                format: "zip".into(),
                ..base()
            },
        ),
        make(
            "7z Ultra",
            false,
            create::Options {
                format: "7z".into(),
                level: 5,
                solid: true,
                dictionary: Some(64 << 20),
                ..base()
            },
        ),
        make(
            "Email 25 MB",
            false,
            create::Options {
                volume_size: Some(25_000_000),
                ..base()
            },
        ),
        make(
            "Backup",
            false,
            create::Options {
                recovery_percent: 5,
                store_created: true,
                test_after: true,
                ..base()
            },
        ),
    ]
}

pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ZINRUSTIN_CONFIG").filter(|d| !d.is_empty()) {
        return dir.into();
    }
    directories::ProjectDirs::from("", "", "ZinRustin")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".zinrustin"))
}

impl Settings {
    pub fn load() -> Settings {
        Self::import(&config_dir().join("settings.json")).unwrap_or_default()
    }

    pub fn import(path: &Path) -> Result<Settings> {
        let text = fs::read(path)?;
        let mut settings: Settings =
            serde_json::from_slice(&text).map_err(|e| Error::msg(e.to_string()))?;
        settings.scale = settings.scale.clamp(0.5, 3.0);
        if !settings.columns.contains(&Column::Name) {
            settings.columns.insert(0, Column::Name);
        }
        Ok(settings)
    }

    pub fn save(&self) -> Result<()> {
        let dir = config_dir();
        fs::create_dir_all(&dir)?;
        self.export(&dir.join("settings.json"))
    }

    pub fn export(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| Error::msg(e.to_string()))?;
        // Another window may read it at this moment.
        let temp = util::with_suffix(path, &format!(".{}.tmp", std::process::id()));
        fs::write(&temp, text)?;
        util::replace(&temp, path)
    }

    /// Applies what the library keeps globally.
    pub fn apply(&self) {
        crate::i18n::set(self.language);
        crate::formats::zip::set_name_encoding(&self.zip_encoding);
    }

    pub fn default_profile(&self) -> create::Options {
        let chosen = self.profiles.iter().find(|p| p.default);
        let mut options = chosen
            .or(self.profiles.first())
            .map(|p| p.options.clone())
            .unwrap_or_default();
        if options.threads == 0 {
            options.threads = self.threads;
        }
        options
    }

    pub fn remember(&mut self, archive: &Path) {
        if self.history {
            push_recent(&mut self.recent, archive);
        }
    }
    pub fn remember_dest(&mut self, folder: &Path) {
        if self.history {
            push_recent(&mut self.recent_dest, folder);
        }
    }
}

fn push_recent(list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(15);
}

/// Extensions the program opens as archives.
pub const EXTENSIONS: &[&str] = &[
    "rar", "zip", "7z", "tar", "gz", "tgz", "bz2", "tbz", "tbz2", "xz", "txz", "zst", "tzst", "lz",
    "tlz", "lzma", "lz4", "br", "z", "taz", "iso", "cab", "arj", "lzh", "lha", "ace", "arc", "zoo",
    "uue", "uu", "zipx", "jar", "cbr", "cbz", "cb7", "cbt", "rev", "zrr", "001",
];

/// Whether a file is shown and opened as an archive, going by its name.
pub fn is_archive_name(path: &Path) -> bool {
    let name = crate::ctx::display(path).to_lowercase();
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    // `.r00`, `.z01` and `.002` are further volumes.
    let digits = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    EXTENSIONS.contains(&ext)
        || ext.strip_prefix(['r', 'z', 'a']).is_some_and(digits)
        || (ext.len() == 3
            && ext.bytes().all(|b| b.is_ascii_digit())
            && Format::from_name(Path::new(stem)).is_some())
        || (ext == "sfx")
}

/// Appends finished operations and errors to the log.
pub fn log(line: &str) {
    use std::io::Write;
    let path = log_path();
    let _ = fs::create_dir_all(config_dir());
    // Half a megabyte of history is enough.
    if fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = fs::rename(&path, util::with_suffix(&path, ".old"));
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(file, "{time}  {line}");
    }
}

pub fn log_path() -> PathBuf {
    config_dir().join("zinrustin.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json");
        let mut settings = Settings::default();
        settings.remember(Path::new("/a.rar"));
        settings.remember(Path::new("/b.rar"));
        settings.remember(Path::new("/a.rar"));
        assert_eq!(settings.recent.len(), 2);
        settings.export(&path).unwrap();
        assert_eq!(Settings::import(&path).unwrap(), settings);
        // Settings of another version: unknown and missing fields are fine.
        fs::write(&path, r#"{"theme":"Dark","new_thing":1}"#).unwrap();
        assert_eq!(Settings::import(&path).unwrap().theme, Theme::Dark);
    }

    #[test]
    fn passwords_are_never_saved() {
        let mut settings = Settings::default();
        settings.profiles[0].options.password = Some("secret-value".into());
        let text = serde_json::to_string(&settings).unwrap();
        assert!(!text.contains("secret-value"));
    }

    #[test]
    fn archive_names() {
        for n in ["a.rar", "a.R00", "a.z01", "a.7z.002", "x.tar.GZ", "b.sfx"] {
            assert!(is_archive_name(Path::new(n)), "{n}");
        }
        for n in ["a.txt", "rar", "a.123", "a.exe"] {
            assert!(!is_archive_name(Path::new(n)), "{n}");
        }
    }
}
