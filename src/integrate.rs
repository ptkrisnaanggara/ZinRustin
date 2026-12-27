//! File types and context menus of the desktop, and shutting down.

use crate::error::{Error, Result};
use crate::i18n::tr;
use std::path::PathBuf;
use std::process::Command;

/// The window's program, wherever this runs from.
fn program() -> Result<PathBuf> {
    // An AppImage runs from a mount that is gone afterwards.
    if let Some(image) = std::env::var_os("APPIMAGE") {
        return Ok(image.into());
    }
    let me = std::env::current_exe()?;
    let window = me.with_file_name(format!("zinrustin{}", std::env::consts::EXE_SUFFIX));
    Ok(if window.is_file() { window } else { me })
}

/// Menu entries: command line switch and text.
fn archive_actions() -> [(&'static str, &'static str); 4] {
    [
        ("--extract-to", tr("Ekstrak file...", "Extract files...")),
        ("--extract-here", tr("Ekstrak di sini", "Extract here")),
        (
            "--extract-folder",
            tr("Ekstrak ke folder baru", "Extract to a new folder"),
        ),
        ("--test", tr("Uji arsip", "Test archive")),
    ]
}
fn file_actions() -> [(&'static str, &'static str); 2] {
    [
        ("--add", tr("Tambahkan ke arsip...", "Add to archive...")),
        ("--add-quick", tr("Kompres sekarang", "Compress now")),
    ]
}

/// The switch of a menu entry, if there is one by that name.
#[cfg(any(target_os = "macos", test))]
pub fn switch(name: &str) -> Option<&'static str> {
    let mut all = archive_actions().into_iter().chain(file_actions());
    all.find(|(switch, _)| *switch == name).map(|(s, _)| s)
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use super::*;
    use std::fs;

    pub const MIMES: &str = "application/vnd.rar;application/x-rar;application/x-rar-compressed;\
application/zip;application/x-zip-compressed;application/x-7z-compressed;application/x-tar;\
application/x-compressed-tar;application/x-bzip-compressed-tar;application/x-bzip2-compressed-tar;\
application/x-xz-compressed-tar;application/x-zstd-compressed-tar;application/x-lzip-compressed-tar;\
application/gzip;application/x-bzip;application/x-bzip2;application/x-xz;application/zstd;application/x-lzip;\
application/x-lzma;application/x-lz4;application/x-compress;application/x-cd-image;\
application/vnd.efi.iso;application/vnd.ms-cab-compressed;application/x-arj;application/x-lha;\
application/x-lzh-compressed;application/x-ace;application/x-java-archive;\
application/vnd.comicbook+zip;application/vnd.comicbook-rar;";

    fn data() -> Result<PathBuf> {
        directories::BaseDirs::new()
            .map(|d| d.data_dir().to_path_buf())
            .ok_or_else(|| Error::msg("no home directory"))
    }

    fn files() -> Result<Vec<PathBuf>> {
        let data = data()?;
        let mut out = vec![
            data.join("applications/zinrustin.desktop"),
            data.join("kio/servicemenus/zinrustin-archive.desktop"),
            data.join("kio/servicemenus/zinrustin-add.desktop"),
            data.join("icons/hicolor/256x256/apps/zinrustin.png"),
        ];
        for manager in ["nautilus", "nemo"] {
            let folder = data.join(manager).join("scripts/ZinRustin");
            if data.join(manager).exists() || has_program(manager) {
                out.push(folder);
            }
        }
        Ok(out)
    }

    fn has_program(name: &str) -> bool {
        crate::virus::which(name).is_some()
    }

    /// Quotes a program name for an `Exec` line.
    fn exec(path: &std::path::Path) -> String {
        let mut out = String::from("\"");
        for c in path.to_string_lossy().chars() {
            match c {
                '"' | '`' | '$' | '\\' => out.extend(['\\', '\\', c]),
                '%' => out.push_str("%%"),
                c => out.push(c),
            }
        }
        out + "\""
    }

    fn write(path: &std::path::Path, text: &[u8], run: bool) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(path.parent().expect("has a folder"))?;
        fs::write(path, text)?;
        if run {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    }

    pub fn install(default: bool) -> Result<()> {
        let exe = program()?;
        let run = exec(&exe);
        let files = files()?;
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=ZinRustin\nGenericName=Archive Manager\n\
GenericName[id]=Pengelola Arsip\nComment=Create, open and extract archives\n\
Comment[id]=Membuat, membuka, dan mengekstrak arsip\nExec={run} %F\nIcon=zinrustin\n\
Terminal=false\nCategories=Utility;Archiving;Compression;\nMimeType={MIMES}\n\
StartupWMClass=zinrustin\n"
        );
        write(&files[0], entry.as_bytes(), false)?;
        write(&files[3], include_bytes!("../assets/icon-256.png"), false)?;
        let menu = |mimes: &str, actions: &[(&str, &str)]| {
            let names: Vec<String> = (0..actions.len()).map(|i| format!("a{i}")).collect();
            let mut out = format!(
                "[Desktop Entry]\nType=Service\nX-KDE-ServiceTypes=KonqPopupMenu/Plugin\n\
MimeType={mimes}\nActions={}\nX-KDE-Submenu=ZinRustin\nIcon=zinrustin\n",
                names.join(";")
            );
            for (i, (switch, text)) in actions.iter().enumerate() {
                out += &format!(
                    "\n[Desktop Action a{i}]\nName={text}\nIcon=zinrustin\nExec={run} {switch} %F\n"
                );
            }
            out
        };
        // Plasma runs only service menus that are marked executable.
        write(&files[1], menu(MIMES, &archive_actions()).as_bytes(), true)?;
        write(
            &files[2],
            menu("application/octet-stream;inode/directory;", &file_actions()).as_bytes(),
            true,
        )?;
        let quoted = format!("'{}'", exe.to_string_lossy().replace('\'', "'\\''"));
        for folder in &files[4..] {
            for (switch, text) in archive_actions().iter().chain(&file_actions()) {
                let script = format!("#!/bin/sh\nexec {quoted} {switch} \"$@\"\n");
                let name = text.trim_end_matches('.');
                write(&folder.join(name), script.as_bytes(), true)?;
            }
        }
        let applications = files[0].parent().expect("has a folder");
        let _ = Command::new("update-desktop-database")
            .arg(applications)
            .status();
        if default {
            let types: Vec<&str> = MIMES.split(';').filter(|m| !m.is_empty()).collect();
            let set = Command::new("xdg-mime")
                .args(["default", "zinrustin.desktop"])
                .args(types)
                .status();
            if !set.is_ok_and(|s| s.success()) {
                return Err(Error::msg(tr(
                    "Menu dipasang, tetapi xdg-mime gagal menjadikannya program bawaan",
                    "The menus are installed, but xdg-mime could not make it the default",
                )));
            }
        }
        Ok(())
    }

    pub fn remove() -> Result<()> {
        for path in files()? {
            if path.is_dir() {
                fs::remove_dir_all(path)?;
            } else if path.exists() {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    pub fn installed() -> bool {
        files().is_ok_and(|f| f[0].exists())
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    const CLASSES: &str = r"Software\Classes";
    const ID: &str = "ZinRustin.Archive";

    fn set(path: &str, name: &str, value: &str) -> Result<()> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(path)?;
        Ok(key.set_value(name, &value)?)
    }

    fn menu(place: &str, exe: &str, actions: &[(&str, &str)]) -> Result<()> {
        let base = format!(r"{CLASSES}\{place}\shell\ZinRustin");
        set(&base, "MUIVerb", "ZinRustin")?;
        set(&base, "Icon", exe)?;
        set(&base, "SubCommands", "")?;
        for (i, (switch, text)) in actions.iter().enumerate() {
            let verb = format!(r"{base}\shell\{i}");
            set(&verb, "MUIVerb", text)?;
            set(&verb, "MultiSelectModel", "Player")?;
            set(
                &format!(r"{verb}\command"),
                "",
                &format!("\"{exe}\" {switch} \"%1\""),
            )?;
        }
        Ok(())
    }

    fn extensions() -> impl Iterator<Item = &'static &'static str> {
        crate::settings::EXTENSIONS.iter()
    }

    pub fn install(default: bool) -> Result<()> {
        let exe = program()?.to_string_lossy().into_owned();
        let class = format!(r"{CLASSES}\{ID}");
        set(&class, "", tr("Arsip ZinRustin", "ZinRustin archive"))?;
        set(
            &format!(r"{class}\DefaultIcon"),
            "",
            &format!("\"{exe}\",0"),
        )?;
        set(
            &format!(r"{class}\shell\open\command"),
            "",
            &format!("\"{exe}\" \"%1\""),
        )?;
        for ext in extensions() {
            set(&format!(r"{CLASSES}\.{ext}\OpenWithProgids"), ID, "")?;
            if default {
                set(&format!(r"{CLASSES}\.{ext}"), "", ID)?;
            }
            menu(
                &format!(r"SystemFileAssociations\.{ext}"),
                &exe,
                &archive_actions(),
            )?;
        }
        menu("*", &exe, &file_actions())?;
        menu("Directory", &exe, &file_actions())?;
        changed();
        Ok(())
    }

    pub fn remove() -> Result<()> {
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let drop = |path: String| {
            let _ = root.delete_subkey_all(path);
        };
        drop(format!(r"{CLASSES}\{ID}"));
        drop(format!(r"{CLASSES}\*\shell\ZinRustin"));
        drop(format!(r"{CLASSES}\Directory\shell\ZinRustin"));
        drop(format!(
            r"{CLASSES}\AppUserModelId\{}",
            crate::notify::APP_ID
        ));
        for ext in extensions() {
            drop(format!(
                r"{CLASSES}\SystemFileAssociations\.{ext}\shell\ZinRustin"
            ));
            let access = winreg::enums::KEY_READ | winreg::enums::KEY_WRITE;
            if let Ok(key) = root.open_subkey_with_flags(format!(r"{CLASSES}\.{ext}"), access) {
                // Only what was set here; another program may have come since.
                if key.get_value::<String, _>("").is_ok_and(|v| v == ID) {
                    let _ = key.delete_value("");
                }
                if let Ok(list) = key.open_subkey_with_flags("OpenWithProgids", access) {
                    let _ = list.delete_value(ID);
                }
            }
        }
        changed();
        Ok(())
    }

    pub fn installed() -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(format!(r"{CLASSES}\{ID}"))
            .is_ok()
    }

    fn changed() {
        #[link(name = "shell32")]
        extern "system" {
            fn SHChangeNotify(event: i32, flags: u32, a: *const u8, b: *const u8);
        }
        // SAFETY: SHCNE_ASSOCCHANGED takes no items, so both may be null.
        unsafe { SHChangeNotify(0x0800_0000, 0, std::ptr::null(), std::ptr::null()) };
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    /// Tells Launch Services about the bundle, whose Info.plist names the
    /// file types and the services in the Finder's context menu.
    pub fn install(_default: bool) -> Result<()> {
        let exe = program()?;
        let bundle = exe
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .ok_or_else(|| {
                Error::msg(tr(
                    "Pindahkan ZinRustin.app ke folder Aplikasi dan jalankan dari sana",
                    "Move ZinRustin.app to Applications and run it from there",
                ))
            })?;
        let tool = "/System/Library/Frameworks/CoreServices.framework/Frameworks/\
LaunchServices.framework/Support/lsregister";
        let status = Command::new(tool).arg("-f").arg(bundle).status()?;
        if status.success() {
            objc2_app_kit::NSUpdateDynamicServices();
            Ok(())
        } else {
            Err(Error::msg("lsregister"))
        }
    }
    pub fn remove() -> Result<()> {
        Err(Error::msg(tr(
            "Di macOS, hapus ZinRustin.app untuk melepas menu dan jenis filenya",
            "On macOS, removing ZinRustin.app removes its menu and file types",
        )))
    }
    pub fn installed() -> bool {
        false
    }
}

pub use imp::{install, installed, remove};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Power {
    #[default]
    None,
    Off,
    Restart,
    Sleep,
    Hibernate,
}

pub fn power(action: Power) -> Result<()> {
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        match action {
            Power::None => return Ok(()),
            Power::Off => ("shutdown", &["/s", "/t", "30"]),
            Power::Restart => ("shutdown", &["/r", "/t", "30"]),
            Power::Hibernate => ("shutdown", &["/h"]),
            Power::Sleep => ("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
        }
    } else if cfg!(target_os = "macos") {
        match action {
            Power::None => return Ok(()),
            Power::Off => (
                "osascript",
                &["-e", "tell application \"System Events\" to shut down"],
            ),
            Power::Restart => (
                "osascript",
                &["-e", "tell application \"System Events\" to restart"],
            ),
            Power::Sleep | Power::Hibernate => ("pmset", &["sleepnow"]),
        }
    } else {
        match action {
            Power::None => return Ok(()),
            Power::Off => ("systemctl", &["poweroff"]),
            Power::Restart => ("systemctl", &["reboot"]),
            Power::Sleep => ("systemctl", &["suspend"]),
            Power::Hibernate => ("systemctl", &["hibernate"]),
        }
    };
    let status = Command::new(program).args(args).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::msg(format!("{program}: {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Finder's menu is written down in the bundle, not made here.
    #[test]
    fn finder_services_match_the_actions() {
        let plist = include_str!("../packaging/macos/Info.plist");
        let id = include_str!("../packaging/macos/id.lproj/ServicesMenu.strings");
        let en = include_str!("../packaging/macos/en.lproj/ServicesMenu.strings");
        let after = |text: &str, key: &str| -> Vec<String> {
            text.split(&format!("<key>{key}</key>"))
                .skip(1)
                .filter_map(|t| {
                    Some(
                        t.split_once("<string>")?
                            .1
                            .split_once("</string>")?
                            .0
                            .into(),
                    )
                })
                .collect()
        };
        let switches = after(plist, "NSUserData");
        let expected: Vec<&str> = (archive_actions().iter())
            .chain(&file_actions())
            .map(|a| a.0)
            .collect();
        assert_eq!(switches, expected);
        assert!(switches.iter().all(|s| switch(s).is_some()));
        assert_eq!(switch("--uninstall"), None);
        let titles = after(plist, "NSMenuItem");
        assert_eq!(titles.len(), expected.len());
        for title in titles {
            assert!(
                en.contains(&format!("\"{title}\" = \"{title}\";")),
                "{title}"
            );
            assert!(id.contains(&format!("\"{title}\" = ")), "{title}");
        }
    }
}
