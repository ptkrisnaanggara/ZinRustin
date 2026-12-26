//! Extracting and testing.

use crate::ctx::{self, Choice, Conflict, Ctx};
use crate::error::{Error, Result};
use crate::formats::{self, Sink, Want};
use crate::i18n::tr;
use crate::mask;
use crate::model::{Comp, Entry, Format, Link, Listing, Times};
use crate::util::{self, Deletion};
use crate::volumes;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Paths {
    /// Folders as stored in the archive.
    #[default]
    Full,
    /// Folders below this one of the archive.
    Relative(String),
    /// Files only.
    None,
    /// Drive letters and absolute paths as stored.
    Absolute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Overwrite {
    #[default]
    Ask,
    All,
    Skip,
    Rename,
    /// Keeps the file on disk under a new name.
    RenameExisting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Update {
    #[default]
    Replace,
    /// Skips files that are not older on disk.
    Newer,
    /// Like `Newer`, and only files that exist already.
    Freshen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum After {
    #[default]
    Never,
    Ask,
    Always,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub dest: PathBuf,
    /// Member positions; `None` takes all.
    pub select: Option<HashSet<usize>>,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub paths: Paths,
    pub overwrite: Overwrite,
    pub update: Update,
    pub password: Option<String>,
    pub keep_broken: bool,
    pub set_modified: bool,
    pub set_created: bool,
    pub set_accessed: bool,
    pub attributes: bool,
    /// Into a folder named like the archive.
    pub subfolder: bool,
    /// With `subfolder`: leaves out the archive's own top folder of that name.
    pub remove_redundant: bool,
    pub links: bool,
    /// Creates links that lead out of the destination too.
    pub unsafe_links: bool,
    /// Copies the "downloaded from the internet" mark of the archive (Windows).
    pub mark_of_web: bool,
    pub delete_archive: After,
    /// The archive's listing when it is known already.
    pub known: Option<Listing>,
}

impl Options {
    pub fn new(dest: impl Into<PathBuf>) -> Self {
        Options {
            dest: dest.into(),
            select: None,
            include: Vec::new(),
            exclude: Vec::new(),
            paths: Paths::Full,
            overwrite: Overwrite::Ask,
            update: Update::Replace,
            password: None,
            keep_broken: false,
            set_modified: true,
            set_created: false,
            set_accessed: false,
            attributes: true,
            subfolder: false,
            remove_redundant: false,
            links: true,
            unsafe_links: false,
            mark_of_web: true,
            delete_archive: After::Never,
            known: None,
        }
    }
    fn takes(&self, entry: &Entry) -> bool {
        self.select
            .as_ref()
            .is_none_or(|s| s.contains(&entry.index))
            && (self.include.is_empty() || mask::any(&self.include, &entry.name))
            && !mask::any(&self.exclude, &entry.name)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub files: u64,
    pub skipped: u64,
    pub failed: u64,
    pub dest: PathBuf,
}

/// The archive's name without extensions and volume numbers.
pub fn stem(path: &Path) -> String {
    let name = ctx::display(path);
    if let Some((stem, ..)) = volumes::split_part(&name) {
        return stem.trim_end_matches(".part").to_string();
    }
    let mut stem = name.as_str();
    if let Some((s, n)) = stem.rsplit_once('.') {
        if n.len() >= 3 && n.bytes().all(|b| b.is_ascii_digit()) {
            stem = s;
        }
    }
    let lower = stem.to_lowercase();
    for comp in Comp::ALL {
        let ext = format!(".tar.{}", comp.ext().to_lowercase());
        if comp != Comp::None && lower.ends_with(&ext) {
            return stem[..stem.len() - ext.len()].to_string();
        }
    }
    let out = stem.rsplit_once('.').map_or(stem, |s| s.0);
    if out.is_empty() { stem } else { out }.to_string()
}

fn clean_part(part: &str) -> String {
    let part = part.replace('\0', "_");
    if !cfg!(windows) {
        return part;
    }
    let mut out: String = part
        .chars()
        .map(|c| {
            if c < ' ' || "<>:\"|?*\\".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    while out.ends_with(['.', ' ']) {
        out.pop();
        out.push('_');
    }
    let stem = out
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() && n != "0")
    };
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
    {
        out.insert(0, '_');
    }
    out
}

/// Turns a stored name into a path below the destination. Parent folders,
/// roots and drive letters are left out, so nothing can be written elsewhere.
pub fn safe_relative(name: &str) -> PathBuf {
    let name = if cfg!(windows) {
        name.replace('\\', "/")
    } else {
        name.to_string()
    };
    let mut out = PathBuf::new();
    for (i, part) in name.split('/').enumerate() {
        let drive = i == 0 && part.len() == 2 && part.ends_with(':');
        if part.is_empty() || part == "." || part == ".." || drive {
            continue;
        }
        out.push(clean_part(part));
    }
    out
}

/// Whether a link in `parent` (relative to the destination) stays inside it.
fn link_is_safe(parent: &Path, target: &str) -> bool {
    let target = target.replace('\\', "/");
    let drive = target.as_bytes().get(1) == Some(&b':');
    if target.is_empty() || target.starts_with('/') || drive {
        return false;
    }
    let mut depth = parent.components().count();
    let mut down = false;
    for part in target.split('/') {
        match part {
            "" | "." => {}
            // Going up after going down could pass through another link.
            ".." if down || depth == 0 => return false,
            ".." => depth -= 1,
            _ => down = true,
        }
    }
    true
}

enum Pending {
    File {
        temp: PathBuf,
        dest: PathBuf,
    },
    Link {
        dest: PathBuf,
        relative: PathBuf,
        text: Rc<RefCell<Vec<u8>>>,
    },
}

struct Extractor<'a> {
    options: &'a Options,
    ctx: &'a Arc<Ctx>,
    root: PathBuf,
    strip: Option<String>,
    overwrite: Overwrite,
    pending: Option<Pending>,
    /// Members that are finished, for going on after a password question.
    finished: HashSet<usize>,
    written: HashSet<PathBuf>,
    dirs: Vec<(PathBuf, Entry)>,
    links: Vec<(PathBuf, PathBuf, String, Entry)>,
    zone: Option<Vec<u8>>,
    summary: Summary,
}

struct Buffer(Rc<RefCell<Vec<u8>>>);
impl Write for Buffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut data = self.0.borrow_mut();
        if data.len() + buf.len() > 1 << 16 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        data.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Extractor<'_> {
    /// Where a member goes, or `None` when it has no place there.
    fn relative(&self, name: &str) -> Option<PathBuf> {
        let mut name = name;
        if let Some(root) = &self.strip {
            name = name.strip_prefix(root.as_str())?.strip_prefix('/')?;
        }
        let path = match &self.options.paths {
            Paths::None => safe_relative(name.rsplit('/').next()?),
            Paths::Relative(base) if !base.is_empty() => safe_relative(
                name.strip_prefix(base.as_str())
                    .and_then(|n| n.strip_prefix('/'))
                    .unwrap_or_else(|| name.rsplit('/').next().unwrap_or(name)),
            ),
            _ => safe_relative(name),
        };
        (!path.as_os_str().is_empty()).then_some(path)
    }

    fn place(&self, name: &str) -> Option<(PathBuf, PathBuf)> {
        if self.options.paths == Paths::Absolute {
            let drive = cfg!(windows) && name.as_bytes().get(1) == Some(&b':');
            if drive || name.starts_with('/') {
                let path = PathBuf::from(name);
                return Some((path.clone(), path));
            }
        }
        let relative = self.relative(name)?;
        Some((self.root.join(&relative), relative))
    }

    /// Applies the update and overwrite modes; `None` skips the member.
    fn resolve(&mut self, dest: PathBuf, entry: &Entry) -> Result<Option<PathBuf>> {
        let Ok(old) = fs::symlink_metadata(&dest) else {
            return Ok((self.options.update != Update::Freshen).then_some(dest));
        };
        if self.written.contains(&dest) {
            // The archive holds the name twice; the later one counts.
            return Ok(Some(dest));
        }
        if old.is_dir() {
            return Err(Error::msg(format!(
                "{}: {}",
                dest.display(),
                tr(
                    "sudah ada folder dengan nama ini",
                    "a folder with this name exists"
                )
            )));
        }
        let old_time = old.modified().ok().map(util::nanos);
        if self.options.update != Update::Replace {
            // Compare what the coarsest formats store: two seconds.
            if let (Some(old), Some(new)) = (old_time, entry.times.modified) {
                if new < old + 2 * util::NANOS && new / util::NANOS <= old / util::NANOS {
                    return Ok(None);
                }
            }
        }
        match self.overwrite {
            Overwrite::All => return Ok(Some(dest)),
            Overwrite::Skip => return Ok(None),
            Overwrite::Rename => return Ok(Some(util::free_name(&dest))),
            Overwrite::RenameExisting => {
                fs::rename(&dest, util::free_name(&dest))?;
                return Ok(Some(dest));
            }
            Overwrite::Ask => {}
        }
        let choice = self.ctx.ui.overwrite(&Conflict {
            path: dest.clone(),
            old_size: old.len(),
            old_time,
            new_size: entry.size,
            new_time: entry.times.modified,
        });
        Ok(match choice {
            Choice::Yes => Some(dest),
            Choice::YesToAll => {
                self.overwrite = Overwrite::All;
                Some(dest)
            }
            Choice::No => None,
            Choice::NoToAll => {
                self.overwrite = Overwrite::Skip;
                None
            }
            Choice::RenameAll => {
                self.overwrite = Overwrite::Rename;
                Some(util::free_name(&dest))
            }
            Choice::Rename(name) => {
                let name = safe_relative(&name);
                let to = name.file_name().map(|n| dest.with_file_name(n));
                Some(to.map_or_else(|| util::free_name(&dest), |p| util::free_name(&p)))
            }
            Choice::Cancel => {
                self.ctx.cancel();
                return Err(Error::Cancelled);
            }
        })
    }

    fn times(&self, entry: &Entry) -> Times {
        let o = self.options;
        Times {
            modified: entry.times.modified.filter(|_| o.set_modified),
            created: entry.times.created.filter(|_| o.set_created),
            accessed: entry.times.accessed.filter(|_| o.set_accessed),
        }
    }

    fn attributes(&self, path: &Path, entry: &Entry) {
        if !self.options.attributes {
            return;
        }
        #[cfg(unix)]
        if let Some(mode) = entry.mode.map(|m| m & 0o777).filter(|m| *m != 0) {
            use std::os::unix::fs::PermissionsExt;
            // The owner always keeps access to what was just extracted.
            let mode = mode | if entry.is_dir { 0o700 } else { 0o400 };
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
        }
        #[cfg(windows)]
        if let Some(attrs) = entry.attrs {
            set_windows_attributes(path, attrs);
        }
        #[cfg(not(any(unix, windows)))]
        let _ = (path, entry);
    }

    fn fail(&mut self, entry: &Entry, error: &Error) {
        self.summary.failed += 1;
        self.ctx.error(format!("{}: {error}", entry.name));
    }

    fn start(&mut self, entry: &Entry) -> Result<Want> {
        let Some((dest, relative)) = self.place(&entry.name) else {
            return Ok(Want::Skip);
        };
        if entry.is_dir {
            if self.options.paths != Paths::None {
                match fs::symlink_metadata(&dest) {
                    Ok(m) if m.is_file() => {
                        return Err(io::Error::from(io::ErrorKind::AlreadyExists).into())
                    }
                    _ => fs::create_dir_all(&dest)?,
                }
                self.dirs.push((dest, entry.clone()));
            }
            self.finished.insert(entry.index);
            return Ok(Want::Skip);
        }
        if entry.link.is_some() && !self.options.links {
            self.summary.skipped += 1;
            self.finished.insert(entry.index);
            return Ok(Want::Skip);
        }
        let Some(dest) = self.resolve(dest, entry)? else {
            self.summary.skipped += 1;
            self.finished.insert(entry.index);
            return Ok(Want::Skip);
        };
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        match &entry.link {
            Some(Link::Symlink(target)) if target.is_empty() => {
                let text = Rc::new(RefCell::new(Vec::new()));
                self.pending = Some(Pending::Link {
                    dest,
                    relative,
                    text: text.clone(),
                });
                return Ok(Want::Write(Box::new(Buffer(text))));
            }
            Some(Link::Symlink(target)) => {
                self.links
                    .push((dest, relative, target.clone(), entry.clone()));
                self.finished.insert(entry.index);
                return Ok(Want::Skip);
            }
            Some(Link::Hard(target) | Link::Copy(target)) => {
                let hard = matches!(entry.link, Some(Link::Hard(_)));
                let from = self
                    .place(target)
                    .map(|p| p.0)
                    .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
                    .ok_or_else(|| {
                        Error::msg(format!(
                            "{}: {target}",
                            tr(
                                "file asalnya harus ikut diekstrak",
                                "the file it refers to must be extracted too"
                            )
                        ))
                    })?;
                if from != dest {
                    let _ = fs::remove_file(&dest);
                    if !hard || fs::hard_link(&from, &dest).is_err() {
                        fs::copy(&from, &dest)?;
                    }
                }
                self.written.insert(dest);
                self.summary.files += 1;
                self.finished.insert(entry.index);
                return Ok(Want::Skip);
            }
            None => {}
        }
        let temp = dest.with_file_name(format!(".zin-{}-{}.tmp", std::process::id(), entry.index));
        let file = File::create(&temp)?;
        self.pending = Some(Pending::File { temp, dest });
        Ok(Want::Write(Box::new(io::BufWriter::with_capacity(
            1 << 17,
            file,
        ))))
    }

    fn complete(&mut self, entry: &Entry, temp: &Path, dest: PathBuf) -> Result<()> {
        #[cfg(windows)]
        if let Ok(meta) = fs::metadata(&dest) {
            let mut permissions = meta.permissions();
            if permissions.readonly() {
                #[allow(clippy::permissions_set_readonly_false)] // Windows only
                permissions.set_readonly(false);
                let _ = fs::set_permissions(&dest, permissions);
            }
        }
        if let Err(e) = fs::rename(temp, &dest) {
            let _ = fs::remove_file(temp);
            return Err(e.into());
        }
        if let Some(zone) = &self.zone {
            let _ = fs::write(util::with_suffix(&dest, ":Zone.Identifier"), zone);
        }
        // Times before attributes: a read-only file refuses new times.
        let _ = util::set_times(&dest, &self.times(entry));
        self.attributes(&dest, entry);
        self.written.insert(dest);
        self.summary.files += 1;
        Ok(())
    }

    fn make_links(&mut self) {
        for (dest, relative, target, entry) in std::mem::take(&mut self.links) {
            let parent = relative.parent().unwrap_or(Path::new(""));
            let mut walk = self.root.clone();
            let through_link = parent.components().any(|c| {
                walk.push(c);
                fs::symlink_metadata(&walk).is_ok_and(|m| m.file_type().is_symlink())
            });
            if !self.options.unsafe_links && (through_link || !link_is_safe(parent, &target)) {
                self.fail(
                    &entry,
                    &Error::msg(format!(
                        "{} -> {target}",
                        tr(
                            "tautan ke luar folder tujuan dilewati",
                            "skipped a link that leads out of the destination"
                        )
                    )),
                );
                continue;
            }
            if fs::symlink_metadata(&dest).is_ok_and(|m| !m.is_dir()) {
                let _ = fs::remove_file(&dest);
            }
            match symlink(&target, &dest) {
                Ok(()) => self.summary.files += 1,
                Err(e) => self.fail(&entry, &e.into()),
            }
        }
    }

    fn finish_dirs(&mut self) {
        // Deepest first, since writing into a folder changes its time.
        for (path, entry) in std::mem::take(&mut self.dirs).into_iter().rev() {
            let _ = util::set_times(&path, &self.times(&entry));
            self.attributes(&path, &entry);
        }
    }
}

#[cfg(unix)]
fn symlink(target: &str, dest: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, dest)
}
#[cfg(windows)]
fn symlink(target: &str, dest: &Path) -> io::Result<()> {
    let target = target.replace('/', "\\");
    let full = dest.parent().unwrap_or(Path::new("")).join(&target);
    if full.is_dir() {
        std::os::windows::fs::symlink_dir(target, dest)
    } else {
        std::os::windows::fs::symlink_file(target, dest)
    }
}

#[cfg(windows)]
fn set_windows_attributes(path: &Path, attrs: u32) {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileAttributesW(name: *const u16, attributes: u32) -> i32;
    }
    let mut name: Vec<u16> = path.as_os_str().encode_wide().collect();
    name.push(0);
    // Read-only, hidden, system and archive only.
    let attrs = attrs & 0x27;
    let attrs = if attrs == 0 { 0x80 } else { attrs };
    // SAFETY: `name` is a valid wide string that ends with zero.
    unsafe {
        SetFileAttributesW(name.as_ptr(), attrs);
    }
}

impl Sink for Extractor<'_> {
    fn needs(&self, entry: &Entry) -> bool {
        self.options.takes(entry) && !self.finished.contains(&entry.index)
    }
    fn want(&mut self, entry: &Entry) -> Result<Want> {
        if !self.needs(entry) {
            return Ok(Want::Skip);
        }
        match self.start(entry) {
            Ok(want) => Ok(want),
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(e) => {
                self.pending = None;
                self.fail(entry, &e);
                self.finished.insert(entry.index);
                Ok(Want::Skip)
            }
        }
    }
    fn done(&mut self, entry: &Entry, result: Result<()>) -> Result<()> {
        let pending = self.pending.take();
        if let Err(e) = result {
            let password = e.is_password();
            if let Some(Pending::File { temp, dest }) = pending {
                if self.options.keep_broken && !password && !matches!(e, Error::Cancelled) {
                    let _ = self.complete(entry, &temp, dest);
                    self.summary.files = self.summary.files.saturating_sub(1);
                } else {
                    let _ = fs::remove_file(temp);
                }
            }
            if password || matches!(e, Error::Cancelled) {
                return Err(e);
            }
            // A full disk fails every other file too.
            let full = matches!(&e, Error::Io(io) if io.kind() == io::ErrorKind::StorageFull);
            self.fail(entry, &e);
            self.finished.insert(entry.index);
            return if full { Err(e) } else { Ok(()) };
        }
        match pending {
            Some(Pending::File { temp, dest }) => {
                if let Err(e) = self.complete(entry, &temp, dest) {
                    self.fail(entry, &e);
                }
            }
            Some(Pending::Link {
                dest,
                relative,
                text,
            }) => {
                let target = String::from_utf8_lossy(&text.borrow()).into_owned();
                self.links.push((dest, relative, target, entry.clone()));
            }
            None => {}
        }
        self.finished.insert(entry.index);
        Ok(())
    }
}

/// Lists an archive unless that means decompressing all of it twice.
fn preview(archive: &Path, options: &mut Options, ctx: &Ctx) -> Result<Option<Listing>> {
    if let Some(known) = options.known.take() {
        return Ok(Some(known));
    }
    let detected = formats::detect(archive)?;
    if matches!(detected.format, Format::Tar(c) if c != Comp::None) && !options.subfolder {
        return Ok(None);
    }
    formats::list_asking(archive, &mut options.password, ctx).map(Some)
}

/// Runs `sink` over the archive, asking for the password when needed.
fn read_asking(
    archive: &Path,
    password: &mut Option<String>,
    sink: &mut dyn Sink,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    loop {
        match formats::read(archive, password.as_deref(), sink, ctx) {
            Err(Error::Password(wrong)) => match ctx.ui.password(&ctx::display(archive), wrong) {
                Some(given) => *password = Some(given),
                None => return Err(Error::Password(wrong)),
            },
            other => return other,
        }
    }
}

pub fn extract(archive: &Path, options: &Options, ctx: &Arc<Ctx>) -> Result<Summary> {
    let mut options = options.clone();
    let listing = preview(archive, &mut options, ctx)?;
    let total = listing.as_ref().map_or(0, |l| {
        let wanted = l.entries.iter().filter(|e| options.takes(e));
        wanted.map(|e| e.size).sum()
    });
    let mut root = options.dest.clone();
    let mut strip = None;
    if options.subfolder {
        let name = stem(archive);
        root.push(safe_relative(&name));
        if let (true, Some(l)) = (options.remove_redundant, &listing) {
            let inside = format!("{name}/");
            let only = l
                .entries
                .iter()
                .all(|e| (e.is_dir && e.name == name) || e.name.starts_with(&inside));
            if only && !l.entries.is_empty() {
                strip = Some(name);
            }
        }
    }
    fs::create_dir_all(&root)?;
    ctx.stage(tr("Mengekstrak", "Extracting"), total);
    let zone = (cfg!(windows) && options.mark_of_web)
        .then(|| fs::read(util::with_suffix(archive, ":Zone.Identifier")).ok())
        .flatten();
    let mut password = options.password.clone();
    let mut extractor = Extractor {
        options: &options,
        ctx,
        root: root.clone(),
        strip,
        overwrite: options.overwrite,
        pending: None,
        finished: HashSet::new(),
        written: HashSet::new(),
        dirs: Vec::new(),
        links: Vec::new(),
        zone,
        summary: Summary {
            dest: root,
            ..Summary::default()
        },
    };
    let result = read_asking(archive, &mut password, &mut extractor, ctx);
    if let Some(Pending::File { temp, .. }) = extractor.pending.take() {
        let _ = fs::remove_file(temp);
    }
    if !matches!(result, Err(Error::Cancelled)) {
        extractor.make_links();
    }
    extractor.finish_dirs();
    result?;
    let summary = extractor.summary;
    if summary.failed == 0 {
        let delete = match options.delete_archive {
            After::Never => false,
            After::Always => true,
            After::Ask => ctx.ui.confirm(&format!(
                "{} {}?",
                tr("Hapus arsip", "Delete the archive"),
                ctx::display(archive)
            )),
        };
        if delete {
            for part in volumes::discover(archive).parts {
                util::delete(&part, Deletion::Permanent)?;
            }
        }
    }
    Ok(summary)
}

struct Tester<'a> {
    options: &'a Options,
    ctx: &'a Ctx,
    finished: HashSet<usize>,
    summary: Summary,
}
impl Sink for Tester<'_> {
    fn needs(&self, entry: &Entry) -> bool {
        self.options.takes(entry) && !self.finished.contains(&entry.index)
    }
    fn want(&mut self, entry: &Entry) -> Result<Want> {
        Ok(if self.needs(entry) && !entry.is_dir {
            Want::Write(Box::new(io::sink()))
        } else {
            Want::Skip
        })
    }
    fn done(&mut self, entry: &Entry, result: Result<()>) -> Result<()> {
        match result {
            Ok(()) => self.summary.files += 1,
            Err(e @ (Error::Password(_) | Error::Cancelled)) => return Err(e),
            Err(e) => {
                self.summary.failed += 1;
                self.ctx.error(format!("{}: {e}", entry.name));
            }
        }
        self.finished.insert(entry.index);
        Ok(())
    }
}

/// Decompresses everything without writing, checking the checksums.
pub fn test(archive: &Path, options: &Options, ctx: &Arc<Ctx>) -> Result<Summary> {
    let mut options = options.clone();
    let listing = preview(archive, &mut options, ctx)?;
    let total = listing.as_ref().map_or(0, |l| {
        let wanted = l.entries.iter().filter(|e| options.takes(e));
        wanted.map(|e| e.size).sum()
    });
    ctx.stage(tr("Menguji", "Testing"), total);
    let mut password = options.password.clone();
    let mut tester = Tester {
        options: &options,
        ctx,
        finished: HashSet::new(),
        summary: Summary::default(),
    };
    read_asking(archive, &mut password, &mut tester, ctx)?;
    Ok(tester.summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside() {
        assert_eq!(safe_relative("../../etc/passwd"), Path::new("etc/passwd"));
        assert_eq!(safe_relative("/abs/./x"), Path::new("abs/x"));
        assert_eq!(safe_relative("C:/x"), Path::new("x"));
        assert_eq!(safe_relative(".."), Path::new(""));
    }

    #[test]
    fn links_stay_inside() {
        let at = |p: &str, t: &str| link_is_safe(Path::new(p), t);
        assert!(at("a/b", "../c"));
        assert!(at("", "x/y"));
        assert!(!at("", "../x"));
        assert!(!at("a", "../../x"));
        assert!(!at("a", "/etc"));
        assert!(!at("a", "b/../../.."));
        assert!(!at("a", "C:\\x"));
        assert!(!at("a", "..\\..\\x"));
    }

    #[test]
    fn archive_stems() {
        for (name, expected) in [
            ("a.tar.gz", "a"),
            ("b.part01.rar", "b"),
            ("c.7z.001", "c"),
            ("d.v1.zip", "d.v1"),
            ("noext", "noext"),
        ] {
            assert_eq!(stem(Path::new(name)), expected);
        }
    }
}
