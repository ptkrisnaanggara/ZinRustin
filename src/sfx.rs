//! Self-extracting archives.
//!
//! The program is ZinRustin itself (or its command line, for a console
//! module) with the archive behind it, then the settings as JSON and a fixed
//! trailer that says where both begin.

use crate::ctx::{self, Ctx};
use crate::error::{Error, Result};
use crate::extract::{self, Overwrite};
use crate::i18n::tr;
use crate::util;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"ZinSFX1\0";
const TRAILER: u64 = 8 + 8 + 4 + 8;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub title: String,
    /// Shown above the destination.
    pub text: String,
    pub license: String,
    /// Suggested destination; `~` and environment variables are allowed.
    pub dest: String,
    /// Commands run in the destination.
    pub run_before: String,
    pub run_after: String,
    /// Starts at once, without asking.
    pub silent: bool,
    pub overwrite: Overwrite,
    /// Extracts to a temporary folder that is removed after `run_after`.
    pub temporary: bool,
}

pub struct Module {
    pub start: u64,
    pub len: u64,
    pub config: Config,
}

/// Finds the archive in a program made by [`make`].
pub fn locate(file: &mut File) -> Result<Option<Module>> {
    let size = file.seek(SeekFrom::End(0))?;
    if size < TRAILER {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(size - TRAILER))?;
    let mut t = [0; TRAILER as usize];
    file.read_exact(&mut t)?;
    if &t[20..] != MAGIC {
        return Ok(None);
    }
    let start = u64::from_le_bytes(t[..8].try_into().expect("eight bytes"));
    let len = u64::from_le_bytes(t[8..16].try_into().expect("eight bytes"));
    let config = u64::from(u32::from_le_bytes(
        t[16..20].try_into().expect("four bytes"),
    ));
    let end = start.checked_add(len).and_then(|n| n.checked_add(config));
    if end != Some(size - TRAILER) || config > 1 << 24 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(start + len))?;
    let mut json = vec![0; config as usize];
    file.read_exact(&mut json)?;
    Ok(Some(Module {
        start,
        len,
        config: serde_json::from_slice(&json).unwrap_or_default(),
    }))
}

/// The module to put before an archive: with a window or for the console.
pub fn default_module(window: bool) -> Result<PathBuf> {
    let me = std::env::current_exe()?;
    let name = if window { "zinrustin" } else { "zin" };
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut places = vec![me.with_file_name(&file)];
    // Beside a test binary, and beside the program in a macOS bundle.
    if let Some(up) = me.parent().and_then(Path::parent) {
        places.push(up.join(&file));
        places.push(up.join("Resources").join(&file));
    }
    // Windows ignores case, and the package calls it ZinRustin.exe.
    places.into_iter().find(|p| p.is_file()).ok_or_else(|| {
        Error::msg(format!(
            "{}: {file}",
            tr("Modul SFX tidak ditemukan", "SFX module not found")
        ))
    })
}

pub fn extension() -> &'static str {
    if cfg!(windows) {
        "exe"
    } else {
        "sfx"
    }
}

/// Puts a module before an archive.
pub fn make(
    archive: &Path,
    module: &Path,
    config: &Config,
    out: &Path,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    let mut stub = File::open(module)?;
    // A module that already carries an archive gives its program part only.
    let stub_len = match locate(&mut stub)? {
        Some(m) => m.start,
        None => stub.metadata()?.len(),
    };
    stub.seek(SeekFrom::Start(0))?;
    let len = fs::metadata(archive)?.len();
    ctx.stage(tr("Membuat SFX", "Creating the SFX"), stub_len + len);
    let temp = util::with_suffix(out, ".tmp");
    let result = (|| {
        let mut to = File::create(&temp)?;
        ctx::copy(&mut (&mut stub).take(stub_len), &mut to, ctx)?;
        ctx::copy(&mut File::open(archive)?, &mut to, ctx)?;
        let json = serde_json::to_vec(config).map_err(|e| Error::msg(e.to_string()))?;
        to.write_all(&json)?;
        to.write_all(&stub_len.to_le_bytes())?;
        to.write_all(&len.to_le_bytes())?;
        to.write_all(&(json.len() as u32).to_le_bytes())?;
        to.write_all(MAGIC)?;
        to.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            to.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => util::replace(&temp, out),
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(e)
        }
    }
}

/// Takes the archive back out of a self-extracting program.
pub fn strip(program: &Path, out: &Path, ctx: &Arc<Ctx>) -> Result<()> {
    let mut file = File::open(program)?;
    let (start, len) = match locate(&mut file)? {
        Some(m) => (m.start, m.len),
        None => {
            let mut head = Vec::new();
            file.seek(SeekFrom::Start(0))?;
            (&mut file)
                .take(rars::SFX_SCAN_LIMIT as u64)
                .read_to_end(&mut head)?;
            let start = crate::formats::find_rar(&head)
                .or_else(|| crate::formats::find_7z(&head))
                .filter(|s| *s > 0)
                .ok_or_else(|| {
                    Error::msg(tr("Ini bukan arsip SFX", "This is not an SFX archive"))
                })? as u64;
            (start, file.metadata()?.len() - start)
        }
    };
    ctx.stage(tr("Mengubah SFX", "Converting the SFX"), len);
    file.seek(SeekFrom::Start(start))?;
    let temp = util::with_suffix(out, ".tmp");
    let copied = File::create(&temp)
        .map_err(Error::from)
        .and_then(|mut to| ctx::copy(&mut file.take(len), &mut to, ctx));
    match copied {
        Ok(_) => util::replace(&temp, out),
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(e)
        }
    }
}

/// The settings of the running program, when it carries an archive.
pub fn own() -> Option<(PathBuf, Config)> {
    let me = std::env::current_exe().ok()?;
    let module = locate(&mut File::open(&me).ok()?).ok()??;
    Some((me, module.config))
}

/// `~`, `$NAME`, `${NAME}` and `%NAME%` in a destination.
pub fn expand(text: &str) -> PathBuf {
    let mut out = String::new();
    let mut rest = text;
    if let Some(tail) = text
        .strip_prefix('~')
        .filter(|t| t.is_empty() || t.starts_with(['/', '\\']))
    {
        if let Some(dirs) = directories::BaseDirs::new() {
            out.push_str(&dirs.home_dir().to_string_lossy());
            rest = tail;
        }
    }
    while let Some(at) = rest.find(['$', '%']) {
        out.push_str(&rest[..at]);
        let mark = rest.as_bytes()[at];
        let tail = &rest[at + 1..];
        let (name, after) = if mark == b'%' {
            tail.split_once('%').unwrap_or(("", tail))
        } else if let Some((name, after)) = tail.strip_prefix('{').and_then(|t| t.split_once('}')) {
            (name, after)
        } else {
            let end = tail
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(tail.len());
            tail.split_at(end)
        };
        match std::env::var(name) {
            Ok(value) if !name.is_empty() => out.push_str(&value),
            _ => {
                out.push(mark as char);
                rest = tail;
                continue;
            }
        }
        rest = after;
    }
    out.push_str(rest);
    PathBuf::from(out)
}

fn run(command: &str, folder: &Path) -> Result<()> {
    if command.trim().is_empty() {
        return Ok(());
    }
    let mut shell = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.arg("/C");
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.arg("-c");
        c
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        shell.raw_arg(command);
    }
    #[cfg(not(windows))]
    shell.arg(command);
    shell.current_dir(folder).status()?;
    Ok(())
}

/// Extracts the archive in this program and runs its commands.
pub fn extract(
    program: &Path,
    config: &Config,
    dest: &Path,
    password: Option<&str>,
    ctx: &Arc<Ctx>,
) -> Result<extract::Summary> {
    let temporary = config
        .temporary
        .then(|| util::TempDir::new(None))
        .transpose()?;
    let dest = temporary.as_ref().map_or(dest, |t| t.path());
    fs::create_dir_all(dest)?;
    run(&config.run_before, dest)?;
    let mut options = extract::Options::new(dest);
    options.overwrite = config.overwrite;
    options.password = password.map(str::to_string);
    let summary = extract::extract(program, &options, ctx)?;
    if summary.failed == 0 {
        run(&config.run_after, dest)?;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_locate_strip() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        fs::write(at("stub"), b"program").unwrap();
        fs::write(at("a.zip"), b"PK archive").unwrap();
        let config = Config {
            title: "T".into(),
            ..Config::default()
        };
        let ctx = Arc::new(Ctx::default());
        make(&at("a.zip"), &at("stub"), &config, &at("a.sfx"), &ctx).unwrap();
        let module = locate(&mut File::open(at("a.sfx")).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!((module.start, module.len), (7, 10));
        assert_eq!(module.config, config);
        // Used as a module itself, only the program part is taken.
        make(&at("a.zip"), &at("a.sfx"), &config, &at("b.sfx"), &ctx).unwrap();
        assert_eq!(
            fs::read(at("a.sfx")).unwrap(),
            fs::read(at("b.sfx")).unwrap()
        );
        strip(&at("b.sfx"), &at("c.zip"), &ctx).unwrap();
        assert_eq!(fs::read(at("c.zip")).unwrap(), b"PK archive");
    }

    #[test]
    fn expands_variables() {
        std::env::set_var("ZIN_TEST_DIR", "/x");
        assert_eq!(expand("$ZIN_TEST_DIR/a"), Path::new("/x/a"));
        assert_eq!(expand("%ZIN_TEST_DIR%/a"), Path::new("/x/a"));
        assert_eq!(expand("a$"), Path::new("a$"));
        assert_eq!(expand("100%/b"), Path::new("100%/b"));
    }
}
