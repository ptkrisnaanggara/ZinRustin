//! Creating and updating archives.
//!
//! An update writes a whole new archive beside the old one and replaces it
//! only when that succeeded, so a failure never harms the old archive.

use crate::ctx::{self, Counted, Ctx};
use crate::error::{Error, Result};
use crate::extract;
use crate::formats::{self, sevenz, stream, zip as zipread, Sink, Want};
use crate::i18n::tr;
use crate::mask;
use crate::model::{Comp, Entry, Format, Link, Listing, Times};
use crate::recovery;
use crate::sfx;
use crate::util::{self, Deletion, TempDir, NANOS};
use crate::volumes::{self, Splitter};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UpdateMode {
    #[default]
    AddReplace,
    /// Replaces only members that are older.
    AddUpdate,
    /// Updates members that exist already and adds none.
    Freshen,
    /// Also removes members that are not among the added files.
    Synchronize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StorePaths {
    #[default]
    Relative,
    /// Without the drive letter or root.
    Full,
    FullWithDrive,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Method {
    #[default]
    Auto,
    Deflate,
    Bzip2,
    Lzma,
    Zstd,
    Ppmd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ArchiveTime {
    #[default]
    Now,
    /// Keeps the time the archive had before the update.
    Original,
    /// The time of the newest member.
    Newest,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Extension of the format, such as `rar` or `tar.gz`.
    pub format: String,
    /// 0 stores, 1 is fastest, 3 normal, 5 best.
    pub level: u8,
    pub method: Method,
    pub dictionary: Option<u64>,
    pub volume_size: Option<u64>,
    pub update: UpdateMode,
    pub solid: bool,
    #[serde(skip)]
    pub password: Option<String>,
    pub encrypt_names: bool,
    /// The old, weak ZIP encryption, for programs that know no other.
    pub zip_crypto: bool,
    pub recovery_percent: u32,
    /// Recovery volumes for a multi-volume archive.
    pub recovery_volumes: u32,
    pub lock: bool,
    pub quick_open: bool,
    pub sfx: bool,
    /// The SFX module has a window; otherwise it runs in a terminal.
    pub sfx_window: bool,
    pub sfx_module: Option<PathBuf>,
    pub sfx_config: sfx::Config,
    #[serde(skip)]
    pub comment: Option<String>,
    pub threads: usize,
    pub test_after: bool,
    pub delete_after: Option<Deletion>,
    pub paths: StorePaths,
    /// Folder inside the archive to add to.
    #[serde(skip)]
    pub prefix: String,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    /// Files stored without compression.
    pub store_masks: Vec<String>,
    pub recurse: bool,
    pub empty_dirs: bool,
    /// Stores links as links instead of the files they lead to.
    pub store_links: bool,
    pub newer_than: Option<i64>,
    pub older_than: Option<i64>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub store_created: bool,
    pub store_accessed: bool,
    pub archive_time: ArchiveTime,
    /// Keeps this many earlier versions of replaced members.
    pub keep_versions: u32,
    pub only_archive_attr: bool,
    pub clear_archive_attr: bool,
    /// Starts from an empty archive.
    pub fresh: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            format: "rar".into(),
            level: 3,
            method: Method::Auto,
            dictionary: None,
            volume_size: None,
            update: UpdateMode::AddReplace,
            solid: false,
            password: None,
            encrypt_names: false,
            zip_crypto: false,
            recovery_percent: 0,
            recovery_volumes: 0,
            lock: false,
            quick_open: true,
            sfx: false,
            sfx_window: true,
            sfx_module: None,
            sfx_config: sfx::Config::default(),
            comment: None,
            threads: 0,
            test_after: false,
            delete_after: None,
            paths: StorePaths::Relative,
            prefix: String::new(),
            include: Vec::new(),
            exclude: Vec::new(),
            store_masks: Vec::new(),
            recurse: true,
            empty_dirs: true,
            store_links: true,
            newer_than: None,
            older_than: None,
            min_size: None,
            max_size: None,
            store_created: false,
            store_accessed: false,
            archive_time: ArchiveTime::Now,
            keep_versions: 0,
            only_archive_attr: false,
            clear_archive_attr: false,
            fresh: false,
        }
    }
}

impl Options {
    pub fn target_format(&self) -> Option<Format> {
        Format::from_name(Path::new(&format!("x.{}", self.format)))
    }
}

/// Where a member's data comes from.
#[derive(Clone, Debug)]
pub enum Source {
    None,
    Path(PathBuf),
    /// A member of the archive being updated, by its position.
    Old(usize),
}

#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub is_dir: bool,
    pub link: Option<Link>,
    pub source: Source,
    pub size: u64,
    pub times: Times,
    pub mode: Option<u32>,
    pub attrs: Option<u32>,
    pub comment: Option<String>,
    /// Was encrypted in the old archive.
    pub encrypted: bool,
}

impl Member {
    pub fn from_entry(entry: &Entry) -> Member {
        Member {
            name: entry.name.clone(),
            is_dir: entry.is_dir,
            link: entry.link.clone(),
            source: if entry.is_dir {
                Source::None
            } else {
                Source::Old(entry.index)
            },
            size: entry.size,
            times: entry.times,
            mode: entry.mode,
            attrs: entry.attrs,
            comment: entry.comment.clone(),
            encrypted: entry.encrypted,
        }
    }
    fn unix_mode(&self) -> u32 {
        let kind = match (&self.link, self.is_dir) {
            (Some(Link::Symlink(_)), _) => 0o120000,
            (_, true) => 0o040000,
            _ => 0o100000,
        };
        let default = if self.is_dir { 0o755 } else { 0o644 };
        kind | self.mode.unwrap_or(default)
    }
    fn dos_attrs(&self) -> u32 {
        self.attrs.unwrap_or(if self.is_dir { 0x10 } else { 0x20 }) & 0x37
    }
    fn symlink(&self) -> Option<&str> {
        match &self.link {
            Some(Link::Symlink(target)) => Some(target),
            _ => None,
        }
    }
}

/// A file or folder to add, and the folder its stored name begins below.
#[derive(Clone, Debug)]
pub struct Input {
    pub path: PathBuf,
    pub base: Option<PathBuf>,
}

impl Input {
    pub fn new(path: impl Into<PathBuf>) -> Input {
        Input {
            path: path.into(),
            base: None,
        }
    }
    pub fn below(path: impl Into<PathBuf>, base: impl Into<PathBuf>) -> Input {
        Input {
            path: path.into(),
            base: Some(base.into()),
        }
    }
}

fn join_parts(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            _ => {}
        }
    }
    parts.join("/")
}

fn stored_name(path: &Path, input: &Input, options: &Options) -> String {
    let absolute = || std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let name = match options.paths {
        StorePaths::None => path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        StorePaths::Full => join_parts(&absolute()),
        StorePaths::FullWithDrive => {
            let full = absolute();
            let parts = join_parts(&full);
            match full.components().next() {
                Some(Component::Prefix(p)) => {
                    format!("{}/{parts}", p.as_os_str().to_string_lossy())
                }
                _ => format!("/{parts}"),
            }
        }
        StorePaths::Relative => {
            let below = input
                .base
                .as_deref()
                .and_then(|base| path.strip_prefix(base).ok())
                .map(join_parts);
            below.unwrap_or_else(|| {
                if input.path.is_absolute() || input.path.starts_with("..") {
                    // Outside the current folder: keep what was named, not
                    // the way to it.
                    let parent = input.path.parent().unwrap_or(Path::new(""));
                    join_parts(path.strip_prefix(parent).unwrap_or(path))
                } else {
                    join_parts(path)
                }
            })
        }
    };
    let prefix = options.prefix.trim_matches('/');
    if prefix.is_empty() {
        name
    } else if name.is_empty() {
        String::new()
    } else {
        format!("{prefix}/{}", name.trim_start_matches('/'))
    }
}

/// Collects the files to add. Files that cannot be read are reported and
/// left out, as WinRAR does.
pub fn gather(
    inputs: &[Input],
    options: &Options,
    skip: &[PathBuf],
    ctx: &Ctx,
) -> Result<Vec<Member>> {
    let mut out: Vec<Member> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let skip: HashSet<PathBuf> = skip
        .iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .collect();
    for input in inputs {
        ctx.check()?;
        if let Err(e) = fs::symlink_metadata(&input.path) {
            ctx.error(format!("{}: {e}", input.path.display()));
            continue;
        }
        let depth = if options.recurse { usize::MAX } else { 1 };
        let walk = walkdir::WalkDir::new(&input.path)
            .follow_links(!options.store_links)
            .max_depth(depth)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| {
                let name = stored_name(e.path(), input, options);
                e.depth() == 0 || !mask::any(&options.exclude, &name)
            });
        for found in walk {
            ctx.check()?;
            let found = match found {
                Ok(f) => f,
                Err(e) => {
                    ctx.error(e.to_string());
                    continue;
                }
            };
            let path = found.path();
            let name = stored_name(path, input, options);
            let kind = found.file_type();
            if name.trim_matches('/').is_empty() || mask::any(&options.exclude, &name) {
                continue;
            }
            // The name of a symbolic link given directly refers to the link.
            let meta = if options.store_links {
                fs::symlink_metadata(path)
            } else {
                fs::metadata(path)
            };
            let meta = match meta {
                Ok(m) => m,
                Err(e) => {
                    ctx.error(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            let is_link = options.store_links && kind.is_symlink();
            let is_dir = meta.is_dir();
            if !is_dir && !options.include.is_empty() && !mask::any(&options.include, &name) {
                continue;
            }
            let mut times = util::times_of(&meta);
            if is_dir {
                if !options.empty_dirs || options.paths == StorePaths::None {
                    continue;
                }
            } else if !is_link {
                if !meta.is_file() {
                    ctx.info(format!(
                        "{}: {}",
                        path.display(),
                        tr("bukan file biasa, dilewati", "not a regular file, skipped")
                    ));
                    continue;
                }
                let time = times.modified.unwrap_or(0) / NANOS;
                if options.newer_than.is_some_and(|t| time < i128::from(t))
                    || options.older_than.is_some_and(|t| time >= i128::from(t))
                    || options.min_size.is_some_and(|s| meta.len() < s)
                    || options.max_size.is_some_and(|s| meta.len() > s)
                {
                    continue;
                }
                if !skip.is_empty() && fs::canonicalize(path).is_ok_and(|p| skip.contains(&p)) {
                    continue;
                }
                if let Err(e) = File::open(path) {
                    ctx.error(format!("{}: {e}", path.display()));
                    continue;
                }
            }
            let attrs = util::windows_attrs(&meta);
            if options.only_archive_attr && attrs.is_some_and(|a| a & 0x20 == 0) && !is_dir {
                continue;
            }
            if !options.store_created {
                times.created = None;
            }
            if !options.store_accessed {
                times.accessed = None;
            }
            let link = if is_link {
                let target = fs::read_link(path)?.to_string_lossy().into_owned();
                Some(Link::Symlink(if cfg!(windows) {
                    target.replace('\\', "/")
                } else {
                    target
                }))
            } else {
                None
            };
            let member = Member {
                is_dir,
                source: if is_dir || is_link {
                    Source::None
                } else {
                    Source::Path(path.to_path_buf())
                },
                size: if is_dir || is_link { 0 } else { meta.len() },
                link,
                times,
                mode: util::unix_mode(&meta),
                attrs,
                comment: None,
                encrypted: false,
                name: name.clone(),
            };
            match at.get(&name) {
                Some(&i) => out[i] = member,
                None => {
                    at.insert(name, out.len());
                    out.push(member);
                }
            }
        }
    }
    Ok(out)
}

/// Fills in a name from a pattern such as `YYYYMMDD-HHMMSS` or `{backup}-N`.
/// Text in braces is kept; `N` counts up to the first free name.
pub fn name_by_mask(archive: &Path, pattern: &str) -> PathBuf {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    let build = |number: u32| {
        let chars: Vec<char> = pattern.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        let mut hours_seen = false;
        while i < chars.len() {
            let c = chars[i];
            if c == '{' {
                let end = chars[i..].iter().position(|c| *c == '}');
                let end = end.map_or(chars.len(), |n| i + n);
                out.extend(&chars[i + 1..end]);
                i = end + 1;
                continue;
            }
            let run = chars[i..].iter().take_while(|x| **x == c).count();
            let pad = |v: u32| format!("{v:0run$}");
            match c {
                'Y' if run <= 2 => out.push_str(&pad(now.year() as u32 % 100)),
                'Y' => out.push_str(&pad(now.year() as u32)),
                'M' if hours_seen => out.push_str(&pad(now.minute())),
                'M' if run == 3 => out.push_str(&now.format("%b").to_string()),
                'M' => out.push_str(&pad(now.month())),
                'D' => out.push_str(&pad(now.day())),
                'W' => out.push_str(&pad(now.iso_week().week())),
                'E' => out.push_str(&pad(now.ordinal())),
                'A' => out.push_str(&pad(now.weekday().number_from_monday())),
                'H' => {
                    hours_seen = true;
                    out.push_str(&pad(now.hour()));
                }
                'I' => out.push_str(&pad(now.minute())),
                'S' => out.push_str(&pad(now.second())),
                'N' => out.push_str(&pad(number)),
                other => out.extend(std::iter::repeat_n(other, run)),
            }
            i += run;
        }
        let name = ctx::display(archive);
        let stem = extract::stem(archive);
        let ext = name.strip_prefix(stem.as_str()).unwrap_or("");
        archive.with_file_name(format!("{stem}{out}{ext}"))
    };
    let plain: String = {
        let mut depth = 0;
        let keep = |c: &char| {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => return depth == 0,
            }
            false
        };
        pattern.chars().filter(keep).collect()
    };
    if !plain.contains('N') {
        return build(1);
    }
    (1..1_000_000)
        .map(build)
        .find(|p| !p.exists())
        .unwrap_or_else(|| build(1))
}

#[derive(Clone, Debug, Default)]
pub struct Created {
    /// All volumes, or the one archive.
    pub files: Vec<PathBuf>,
    pub members: usize,
    pub original: u64,
    pub packed: u64,
}

/// Creates `archive` from `inputs`, or updates it.
pub fn create(
    archive: &Path,
    inputs: &[Input],
    options: &Options,
    ctx: &Arc<Ctx>,
) -> Result<Created> {
    ctx.stage(tr("Mencari file", "Scanning files"), 0);
    let exists = archive.is_file() && !options.fresh;
    let format = if exists {
        formats::detect(archive)?.format
    } else {
        // The name decides when it names a format that can be written.
        Format::from_name(archive)
            .filter(|f| f.can_modify() || matches!(f, Format::Single(c) if c.can_write()))
            .or_else(|| options.target_format())
            .ok_or_else(|| Error::msg(tr("Format tidak dikenal", "Unknown format")))?
    };
    if exists && !format.can_modify() {
        return Err(Error::msg(format!(
            "{}: {}",
            format.name(),
            tr(
                "arsip ini tidak bisa diubah",
                "this archive cannot be changed"
            )
        )));
    }
    let mut options = options.clone();
    let mut old = None;
    if exists {
        let mut password = options.password.clone();
        let listing = formats::list_asking(archive, &mut password, ctx)?;
        check_changeable(archive, &listing)?;
        old = Some((listing, password));
    }
    let fresh = gather(inputs, &options, &[archive.to_path_buf()], ctx)?;
    let mut members = match &old {
        Some((listing, _)) => merge(&listing.entries, fresh, &options),
        None if options.update == UpdateMode::Freshen => Vec::new(),
        None => fresh,
    };
    let added: Vec<PathBuf> = members
        .iter()
        .filter_map(|m| match &m.source {
            Source::Path(p) => Some(p.clone()),
            _ => None,
        })
        .collect();
    let has_new = members
        .iter()
        .any(|m| matches!(m.source, Source::Path(_) | Source::None));
    if members.is_empty() || (!has_new && options.update != UpdateMode::Synchronize) {
        if old.is_some() || options.update == UpdateMode::Freshen {
            // Nothing newer: the archive is up to date.
            return Ok(Created {
                files: vec![archive.to_path_buf()],
                ..Created::default()
            });
        }
        return Err(Error::msg(tr(
            "Tidak ada file untuk ditambahkan",
            "There are no files to add",
        )));
    }
    if options.solid && old.is_none() {
        // Files of one kind next to each other compress better together.
        members.sort_by_key(|m| {
            let ext = m.name.rsplit_once('.').map(|e| e.1.to_lowercase());
            (!m.is_dir, if m.is_dir { None } else { ext })
        });
    }
    if let Some((listing, _)) = &old {
        inherit(&mut options, listing);
    }
    let created = write(archive, format, members, old, &options, ctx)?;

    if let (Some(how), 0) = (options.delete_after, ctx.errors()) {
        ctx.stage(tr("Menghapus file asal", "Deleting the original files"), 0);
        for path in &added {
            util::delete(path, how)?;
        }
        // Folders go too, once nothing is left in them.
        for input in inputs.iter().filter(|i| i.path.is_dir()) {
            for dir in walkdir::WalkDir::new(&input.path)
                .contents_first(true)
                .into_iter()
                .flatten()
                .filter(|e| e.file_type().is_dir())
            {
                let _ = fs::remove_dir(dir.path());
            }
        }
    }
    #[cfg(windows)]
    if options.clear_archive_attr {
        for path in &added {
            let _ = std::process::Command::new("attrib")
                .arg("-A")
                .arg(path)
                .status();
        }
    }
    Ok(created)
}

pub fn check_changeable(archive: &Path, listing: &Listing) -> Result<()> {
    if listing.info.locked {
        return Err(Error::Locked);
    }
    if volumes::discover(archive).parts.len() > 1
        || (listing.info.format == Format::Rar
            && volumes::split_part(&ctx::display(archive)).is_some())
    {
        return Err(Error::msg(tr(
            "Arsip multivolume tidak bisa diubah",
            "Multi-volume archives cannot be changed",
        )));
    }
    if listing.info.sfx {
        return Err(Error::msg(tr(
            "Arsip SFX tidak bisa diubah; ubah dulu menjadi arsip biasa",
            "SFX archives cannot be changed; convert it to a normal archive first",
        )));
    }
    if !listing.info.format.can_modify() {
        return Err(Error::msg(format!(
            "{}: {}",
            listing.info.format.name(),
            tr(
                "arsip ini tidak bisa diubah",
                "this archive cannot be changed"
            )
        )));
    }
    Ok(())
}

/// Properties of the old archive that an update keeps.
pub fn inherit(options: &mut Options, listing: &Listing) {
    options.solid |= listing.info.solid && listing.info.format == Format::Rar;
    options.encrypt_names |= listing.info.names_encrypted;
    if options.comment.is_none() {
        options.comment.clone_from(&listing.info.comment);
    }
    if options.recovery_percent == 0 {
        options.recovery_percent = listing.info.recovery.unwrap_or(0) as u32;
    }
}

fn merge(old: &[Entry], fresh: Vec<Member>, options: &Options) -> Vec<Member> {
    let old_at: HashMap<&str, &Entry> = old.iter().map(|e| (e.name.as_str(), e)).collect();
    let names: HashSet<String> = fresh.iter().map(|m| m.name.clone()).collect();
    let taken: Vec<Member> = fresh
        .into_iter()
        .filter(|m| {
            let before = old_at.get(m.name.as_str());
            let newer = before.is_none_or(|e| {
                let seconds = |t: Option<i128>| t.unwrap_or(0).div_euclid(NANOS);
                // ZIP and old RAR round to two seconds.
                m.is_dir || seconds(m.times.modified) > seconds(e.times.modified) + 1
            });
            match options.update {
                UpdateMode::AddReplace => true,
                UpdateMode::AddUpdate | UpdateMode::Synchronize => {
                    newer && !(m.is_dir && before.is_some())
                }
                UpdateMode::Freshen => before.is_some() && newer && !m.is_dir,
            }
        })
        .collect();
    let replaced: HashSet<&str> = taken.iter().map(|m| m.name.as_str()).collect();
    let mut out = Vec::new();
    for entry in old {
        if replaced.contains(entry.name.as_str()) {
            if options.keep_versions > 0 && !entry.is_dir {
                let last = (1..)
                    .take_while(|n| old_at.contains_key(format!("{};{n}", entry.name).as_str()))
                    .last()
                    .unwrap_or(0);
                let mut member = Member::from_entry(entry);
                member.name = format!("{};{}", entry.name, last + 1);
                out.push(member);
            }
            continue;
        }
        if options.update == UpdateMode::Synchronize && !names.contains(&entry.name) {
            continue;
        }
        out.push(Member::from_entry(entry));
    }
    if options.keep_versions > 0 {
        // Drop the oldest versions and number the rest from 1 again.
        for name in &replaced {
            let prefix = format!("{name};");
            let versions: Vec<usize> = (0..out.len())
                .filter(|i| {
                    let rest = out[*i].name.strip_prefix(&prefix);
                    rest.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                })
                .collect();
            let extra = versions
                .len()
                .saturating_sub(options.keep_versions as usize);
            for (n, i) in versions.iter().enumerate() {
                if n < extra {
                    out[*i].name.clear();
                } else {
                    out[*i].name = format!("{prefix}{}", n - extra + 1);
                }
            }
        }
        out.retain(|m| !m.name.is_empty());
    }
    out.extend(taken);
    out
}

/// Extracts old members into files of a temporary folder.
fn stage_old(
    archive: &Path,
    password: Option<&str>,
    members: &mut [Member],
    folder: &Path,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    struct Staging<'a> {
        wanted: HashSet<usize>,
        folder: &'a Path,
    }
    impl Sink for Staging<'_> {
        fn needs(&self, entry: &Entry) -> bool {
            self.wanted.contains(&entry.index)
        }
        fn want(&mut self, entry: &Entry) -> Result<Want> {
            if !self.needs(entry) || entry.is_dir {
                return Ok(Want::Skip);
            }
            let file = File::create(self.folder.join(entry.index.to_string()))?;
            Ok(Want::Write(Box::new(BufWriter::new(file))))
        }
        fn done(&mut self, entry: &Entry, result: Result<()>) -> Result<()> {
            // A damaged member must not silently vanish from the archive.
            result.map_err(|e| match e {
                Error::Corrupt(what) => Error::Corrupt(format!("{}: {what}", entry.name)),
                other => other,
            })
        }
    }
    let wanted: HashSet<usize> = members
        .iter()
        .filter(|m| m.symlink().is_none_or(str::is_empty))
        .filter_map(|m| match m.source {
            Source::Old(i) => Some(i),
            _ => None,
        })
        .collect();
    if wanted.is_empty() {
        return Ok(());
    }
    let total = members
        .iter()
        .filter(|m| matches!(m.source, Source::Old(_)))
        .map(|m| m.size)
        .sum();
    ctx.stage(tr("Membaca arsip lama", "Reading the old archive"), total);
    formats::read(archive, password, &mut Staging { wanted, folder }, ctx)?;
    // Hard links and copies take the data of the file they refer to.
    let origin: HashMap<String, PathBuf> = members
        .iter()
        .filter(|m| m.link.is_none())
        .filter_map(|m| match m.source {
            Source::Old(i) => Some((m.name.clone(), folder.join(i.to_string()))),
            _ => None,
        })
        .collect();
    for member in members {
        let Source::Old(index) = member.source else {
            continue;
        };
        let staged = folder.join(index.to_string());
        match &member.link {
            Some(Link::Symlink(target)) => {
                if target.is_empty() {
                    let text = fs::read(&staged)?;
                    member.link = Some(Link::Symlink(String::from_utf8_lossy(&text).into_owned()));
                }
                member.source = Source::None;
                continue;
            }
            Some(Link::Hard(target) | Link::Copy(target)) => {
                let from = origin.get(target).ok_or_else(|| {
                    Error::msg(format!(
                        "{} -> {target}: {}",
                        member.name,
                        tr("file asal tidak ada", "the original file is missing")
                    ))
                })?;
                member.source = Source::Path(from.clone());
                member.link = None;
            }
            None => member.source = Source::Path(staged),
        }
        if let Source::Path(p) = &member.source {
            member.size = fs::metadata(p)?.len();
        }
    }
    Ok(())
}

/// Writes the archive and everything that belongs to it, then puts it in
/// place of an old one.
pub fn write(
    archive: &Path,
    format: Format,
    mut members: Vec<Member>,
    old: Option<(Listing, Option<String>)>,
    options: &Options,
    ctx: &Arc<Ctx>,
) -> Result<Created> {
    let folder = match archive.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&folder)?;
    let original_time = fs::metadata(archive).ok().map(|m| util::times_of(&m));
    let old_password = old.as_ref().and_then(|o| o.1.clone());
    let mut options = options.clone();
    if options.password.as_deref() == Some("") {
        options.password = None;
    }
    if options.password.is_some() && !format.has_password() {
        return Err(Error::msg(format!(
            "{}: {}",
            format.name(),
            tr(
                "format ini tidak mengenal kata sandi",
                "this format has no passwords"
            )
        )));
    }
    if options.volume_size.is_some_and(|s| s < 1024) {
        return Err(Error::msg(tr(
            "Ukuran volume terlalu kecil",
            "The volume size is too small",
        )));
    }
    if options.sfx && options.volume_size.is_some() && format != Format::Rar {
        return Err(Error::msg(tr(
            "SFX multivolume hanya untuk format RAR",
            "Multi-volume SFX is for the RAR format only",
        )));
    }
    let staging = TempDir::new(Some(&folder))?;
    // ZIP and 7z copy old data as it is; the others write everything again.
    if old.is_some() {
        match format {
            Format::Zip => {}
            Format::SevenZ => {
                let set = volumes::discover(archive);
                let (parsed, ..) = sevenz::open(&set, old_password.as_deref())?;
                let whole = whole_blocks(&parsed, &members);
                let (mut kept, mut rest): (Vec<Member>, Vec<Member>) =
                    members.into_iter().partition(|m| match m.source {
                        Source::Old(i) => parsed
                            .stream_map
                            .file_block_index
                            .get(i)
                            .copied()
                            .flatten()
                            .is_some_and(|b| whole.contains(&b) && parsed.files[i].has_stream),
                        _ => true,
                    });
                stage_old(
                    archive,
                    old_password.as_deref(),
                    &mut rest,
                    staging.path(),
                    ctx,
                )?;
                kept.extend(rest);
                members = kept;
            }
            _ => stage_old(
                archive,
                old_password.as_deref(),
                &mut members,
                staging.path(),
                ctx,
            )?,
        }
    }
    if format == Format::Rar && options.password.is_none() && members.iter().any(|m| m.encrypted) {
        options.password.clone_from(&old_password);
    }

    let total: u64 = members.iter().map(|m| m.size).sum();
    let stage = if options.level == 0 {
        tr("Menyimpan", "Storing")
    } else {
        tr("Mengompres", "Compressing")
    };
    ctx.stage(stage, total);
    let work = staging.path().join(ctx::display(archive));
    let mut produced: Vec<PathBuf> = match (format, options.volume_size) {
        (Format::Rar, _) => write_rar(&work, &members, &options, staging.path(), ctx)?,
        (_, Some(size)) => {
            let mut splitter = Splitter::new(&work, size);
            write_plain(
                &mut splitter,
                format,
                &members,
                archive,
                old_password.as_deref(),
                &options,
                ctx,
            )?;
            (0..)
                .map(|i| Splitter::part_name(&work, i))
                .take_while(|p| p.exists())
                .collect()
        }
        (_, None) => {
            let mut file = BufWriter::with_capacity(
                1 << 18,
                File::options()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&work)?,
            );
            write_plain(
                &mut file,
                format,
                &members,
                archive,
                old_password.as_deref(),
                &options,
                ctx,
            )?;
            file.flush()?;
            file.get_ref().sync_all()?;
            vec![work.clone()]
        }
    };
    // One volume is an ordinary archive.
    if produced.len() == 1 && options.volume_size.is_some() && produced[0] != work {
        fs::rename(&produced[0], &work)?;
        produced = vec![work.clone()];
    }

    if options.sfx {
        let module = match &options.sfx_module {
            Some(path) => path.clone(),
            None => sfx::default_module(options.sfx_window)?,
        };
        let ext = module
            .extension()
            .filter(|e| e.eq_ignore_ascii_case("exe"))
            .map_or(sfx::extension(), |_| "exe");
        let first = produced[0].clone();
        let program = first.with_extension(ext);
        sfx::make(&first, &module, &options.sfx_config, &program, ctx)?;
        if program != first {
            fs::remove_file(&first)?;
        }
        produced[0] = program;
    }
    if options.test_after {
        let mut test = extract::Options::new("");
        test.password.clone_from(&options.password);
        if test.password.is_none() {
            test.password.clone_from(&old_password);
        }
        let result = extract::test(&produced[0], &test, ctx)?;
        if result.failed > 0 {
            return Err(Error::corrupt(tr(
                "arsip baru gagal diuji; arsip lama tidak diubah",
                "the new archive failed its test; nothing was changed",
            )));
        }
    }
    if options.recovery_volumes > 0 && produced.len() > 1 {
        let volumes = recovery::create_volumes(&produced, options.recovery_volumes as usize, ctx)?;
        produced.extend(volumes);
    }
    if options.recovery_percent > 0 && format != Format::Rar && produced.len() == 1 {
        produced.push(recovery::create_sidecar(
            &produced[0],
            options.recovery_percent,
            ctx,
        )?);
    }

    let time = match options.archive_time {
        ArchiveTime::Now => None,
        ArchiveTime::Original => original_time.and_then(|t| t.modified),
        ArchiveTime::Newest => members
            .iter()
            .filter(|m| !m.is_dir)
            .filter_map(|m| m.times.modified)
            .max(),
    };
    ctx.check()?;
    // An old sidecar no longer fits the archive.
    let stale = recovery::sidecar_name(archive);
    if stale.exists() {
        let _ = fs::remove_file(stale);
    }
    let mut files = Vec::new();
    for path in &produced {
        let to = folder.join(path.file_name().expect("made above"));
        if time.is_some() {
            util::set_times(
                path,
                &Times {
                    modified: time,
                    ..Times::default()
                },
            )?;
        }
        util::replace(path, &to)?;
        files.push(to);
    }
    let packed = files
        .iter()
        .filter_map(|p| fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    Ok(Created {
        files,
        members: members.len(),
        original: total,
        packed,
    })
}

fn write_plain<W: Write + Seek + Send>(
    out: &mut W,
    format: Format,
    members: &[Member],
    archive: &Path,
    old_password: Option<&str>,
    options: &Options,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    let has_old = members.iter().any(|m| matches!(m.source, Source::Old(_)));
    match format {
        Format::Zip => {
            let mut old = has_old
                .then(|| zipread::open(&volumes::discover(archive)))
                .transpose()?;
            write_zip(out, members, old.as_mut(), options, ctx)
        }
        Format::SevenZ => {
            let mut old = has_old
                .then(|| sevenz::open(&volumes::discover(archive), old_password))
                .transpose()?;
            write_7z(
                out,
                members,
                old.as_mut().map(|o| (&o.0, &mut o.1)),
                options,
                ctx,
            )
        }
        Format::Tar(comp) => write_tar(out, comp, members, options, ctx),
        Format::Single(comp) => {
            let [member] = members else {
                return Err(Error::msg(format!(
                    "{}: {}",
                    format.name(),
                    tr(
                        "format ini hanya memuat satu file",
                        "this format holds a single file"
                    )
                )));
            };
            let Source::Path(path) = &member.source else {
                return Err(Error::msg(tr(
                    "Folder perlu format TAR",
                    "Folders need a TAR format",
                )));
            };
            ctx.file(&member.name, member.size);
            let mut encoder = stream::encoder(
                comp,
                out,
                options.level,
                options.dictionary,
                options.threads,
            )?;
            ctx::copy(&mut File::open(path)?, &mut encoder, ctx)?;
            encoder.finish()
        }
        _ => Err(Error::msg(tr(
            "Format ini tidak bisa dibuat",
            "This format cannot be created",
        ))),
    }
}

fn stores(member: &Member, options: &Options) -> bool {
    options.level == 0 || mask::any(&options.store_masks, &member.name)
}

fn write_zip<W: Write + Seek + Send>(
    out: &mut W,
    members: &[Member],
    mut old: Option<&mut zipread::Archive>,
    options: &Options,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    use zip::unstable::write::FileOptionsExt;
    use zip::write::{FullFileOptions, PreparedZipFile};
    use zip::{AesMode, CompressionMethod};

    let mut writer = zip::ZipWriter::new(out);
    if let Some(comment) = options.comment.as_deref().filter(|c| !c.is_empty()) {
        writer.set_comment(comment)?;
    }
    let (method, level) = match (options.method, options.level.min(5)) {
        (_, 0) => (CompressionMethod::Stored, None),
        (Method::Bzip2, l) => (
            CompressionMethod::Bzip2,
            Some([1, 1, 3, 6, 8, 9][l as usize]),
        ),
        // The library reads the older LZMA method but writes only this one.
        (Method::Lzma, l) => (CompressionMethod::Xz, Some([0, 1, 3, 6, 7, 9][l as usize])),
        (Method::Zstd, l) => (
            CompressionMethod::Zstd,
            Some([1, 2, 5, 9, 15, 19][l as usize]),
        ),
        (Method::Ppmd, l) => (
            CompressionMethod::Ppmd,
            Some([1, 1, 3, 6, 8, 9][l as usize]),
        ),
        (_, l) => (
            CompressionMethod::Deflated,
            Some([0, 1, 3, 6, 8, 9][l as usize]),
        ),
    };
    let password = options.password.as_deref();
    let plain_options = |m: &Member| -> Result<FullFileOptions<'static, 'static>> {
        let mut o = FullFileOptions::default().large_file(m.size >= 0xffff_0000);
        if let Some((y, mo, d, h, mi, s)) = m.times.modified.and_then(util::to_dos) {
            if let Ok(time) = zip::DateTime::from_date_and_time(y, mo, d, h, mi, s.min(59)) {
                o = o.last_modified_time(time);
            }
        }
        let unix = |t: Option<i128>| t.and_then(|t| u32::try_from(t.div_euclid(NANOS)).ok());
        if unix(m.times.modified).is_some() {
            o = o.with_extended_timestamp(
                unix(m.times.modified),
                unix(m.times.accessed),
                unix(m.times.created),
            )?;
        }
        if let (Some(c), Some(modified)) = (m.times.created, m.times.modified) {
            let accessed = m.times.accessed.unwrap_or(modified);
            o = o.with_ntfs_times(
                util::to_filetime(modified),
                util::to_filetime(accessed),
                util::to_filetime(c),
            )?;
        }
        o = match m.mode {
            Some(mode) => o.unix_permissions(mode & 0o7777),
            None => o
                .system(zip::System::Dos)
                .external_attributes(m.dos_attrs()),
        };
        if stores(m, options) || m.size == 0 {
            o = o.compression_method(CompressionMethod::Stored);
        } else {
            o = o.compression_method(method).compression_level(level);
        }
        if let Some(comment) = &m.comment {
            o = o.with_file_comment(comment.as_str());
        }
        Ok(o)
    };

    let workers = stream::threads(options.threads);
    // Small files are compressed side by side, large ones one at a time.
    const SMALL: u64 = 16 << 20;
    const BATCH: u64 = 64 << 20;
    let mut at = 0;
    while at < members.len() {
        ctx.check()?;
        let member = &members[at];
        if let Source::Old(index) = member.source {
            let old = old.as_mut().expect("old members come from an old archive");
            ctx.file(&member.name, member.size);
            let file = old.by_index_raw(index)?;
            if zipread::decode_name(file.name_raw()) == member.name {
                writer.raw_copy_file(file)?;
            } else {
                writer.raw_copy_file_rename(file, member.name.as_str())?;
            }
            ctx.advance(member.size)?;
            at += 1;
            continue;
        }
        if member.is_dir {
            if let Source::None = member.source {
                writer.add_directory(member.name.as_str(), plain_options(member)?)?;
            }
            at += 1;
            continue;
        }
        if let Some(target) = member.symlink() {
            writer.add_symlink(member.name.as_str(), target, plain_options(member)?)?;
            at += 1;
            continue;
        }
        let parallel =
            |m: &Member| matches!(m.source, Source::Path(_)) && m.link.is_none() && m.size <= SMALL;
        if workers > 1 && password.is_none() && parallel(member) {
            let mut end = at;
            let mut bytes = 0;
            while end < members.len() && parallel(&members[end]) && bytes < BATCH {
                bytes += members[end].size;
                end += 1;
            }
            let batch = &members[at..end];
            if batch.len() > 1 {
                let next = AtomicUsize::new(0);
                let done: Vec<Mutex<Option<Result<PreparedZipFile>>>> =
                    batch.iter().map(|_| Mutex::new(None)).collect();
                std::thread::scope(|scope| {
                    for _ in 0..workers.min(batch.len()) {
                        scope.spawn(|| loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            let Some(m) = batch.get(i) else {
                                break;
                            };
                            let prepare = || -> Result<PreparedZipFile> {
                                ctx.check()?;
                                let Source::Path(path) = &m.source else {
                                    unreachable!("only files are prepared")
                                };
                                ctx.file(&m.name, m.size);
                                let mut builder =
                                    zip::write::ZipFileBuilder::new(&m.name, plain_options(m)?)?;
                                ctx::copy(&mut File::open(path)?, &mut builder, ctx)?;
                                Ok(builder.finish()?)
                            };
                            let result = prepare();
                            let failed = result.is_err();
                            *done[i].lock().unwrap() = Some(result);
                            if failed {
                                break;
                            }
                        });
                    }
                });
                let mut results: Vec<_> =
                    done.into_iter().map(|d| d.into_inner().unwrap()).collect();
                // The real error first; others may have stopped because of it.
                if let Some(i) = results.iter().position(|r| matches!(r, Some(Err(_)))) {
                    if let Some(Err(e)) = results.swap_remove(i) {
                        return Err(e);
                    }
                }
                for file in results.into_iter().flatten() {
                    writer.add_prepared_file(file?)?;
                }
                at = end;
                continue;
            }
        }
        let Source::Path(path) = &member.source else {
            at += 1;
            continue;
        };
        ctx.file(&member.name, member.size);
        let mut o: FullFileOptions<'_, '_> = plain_options(member)?;
        if let Some(password) = password {
            o = if options.zip_crypto {
                o.with_deprecated_encryption(password.as_bytes())?
            } else {
                o.with_aes_encryption(AesMode::Aes256, password)
            };
        }
        writer.start_file(member.name.as_str(), o)?;
        ctx::copy(&mut File::open(path)?, &mut writer, ctx)?;
        at += 1;
    }
    writer.finish()?;
    Ok(())
}

/// Opens its file only when it is read, so that a solid block of many files
/// does not hold them all open.
struct Lazy {
    path: PathBuf,
    text: Option<io::Cursor<Vec<u8>>>,
    file: Option<File>,
    finished: bool,
    name: String,
    size: u64,
    ctx: Arc<Ctx>,
}
impl Read for Lazy {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(text) = &mut self.text {
            return text.read(buf);
        }
        if self.finished {
            return Ok(0);
        }
        if self.file.is_none() {
            self.ctx.file(&self.name, self.size);
            self.file = Some(File::open(&self.path)?);
        }
        let n = self.file.as_mut().expect("opened above").read(buf)?;
        if n == 0 {
            self.file = None;
            self.finished = true;
        }
        self.ctx.advance(n as u64)?;
        Ok(n)
    }
}

/// The blocks of which every member is kept.
fn whole_blocks(old: &sevenz_rust2::Archive, members: &[Member]) -> HashSet<usize> {
    let kept: HashSet<usize> = members
        .iter()
        .filter_map(|m| match m.source {
            Source::Old(i) => Some(i),
            _ => None,
        })
        .collect();
    (0..old.blocks.len())
        .filter(|block| {
            old.stream_map
                .file_block_index
                .iter()
                .enumerate()
                .filter(|(i, b)| **b == Some(*block) && old.files[*i].has_stream)
                .all(|(i, _)| kept.contains(&i) && old.files[i].has_crc)
        })
        .collect()
}

fn write_7z<W: Write + Seek>(
    out: &mut W,
    members: &[Member],
    old: Option<(&sevenz_rust2::Archive, &mut Box<dyn volumes::Stream>)>,
    options: &Options,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    use sevenz_rust2::encoder_options as eo;
    use sevenz_rust2::{
        ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, NtTime, Password,
        SourceReader,
    };
    let mut writer = ArchiveWriter::new(out)?;
    let level = usize::from(options.level.min(5));
    let threads = stream::threads(options.threads) as u32;
    let methods = |store: bool| -> Vec<EncoderConfiguration> {
        let mut list = Vec::new();
        if let Some(password) = &options.password {
            list.push(eo::AesEncoderOptions::new(Password::from(password.as_str())).into());
        }
        list.push(match options.method {
            _ if store => EncoderConfiguration::new(EncoderMethod::COPY),
            Method::Bzip2 => eo::Bzip2Options::from_level([1, 1, 3, 6, 8, 9][level]).into(),
            Method::Deflate => eo::DeflateOptions::from_level([0, 1, 3, 6, 8, 9][level]).into(),
            Method::Ppmd => eo::PpmdOptions::from_level([1, 1, 3, 6, 8, 9][level]).into(),
            Method::Zstd => eo::ZstandardOptions::from_level([1, 2, 5, 9, 15, 19][level]).into(),
            Method::Auto | Method::Lzma => {
                let preset = [0, 1, 3, 6, 7, 9][level];
                let dict = options.dictionary.map(|d| d.clamp(1 << 16, 1 << 30) as u32);
                let mut lzma = if threads > 1 && options.level < 5 {
                    let block = u64::from(dict.unwrap_or(8 << 20)) * 4;
                    eo::Lzma2Options::from_level_mt(preset, threads, block)
                } else {
                    eo::Lzma2Options::from_level(preset)
                };
                if let Some(dict) = dict {
                    lzma.set_dictionary_size(dict);
                }
                lzma.into()
            }
        });
        list
    };
    writer.set_encrypt_header(options.password.is_some() && options.encrypt_names);

    let time = |t: Option<i128>| t.map(|t| NtTime::from(util::to_filetime(t)));
    let entry = |m: &Member| {
        let mut e = if m.is_dir {
            ArchiveEntry::new_directory(&m.name)
        } else {
            ArchiveEntry::new_file(&m.name)
        };
        if let Some(t) = time(m.times.modified) {
            e.has_last_modified_date = true;
            e.last_modified_date = t;
        }
        if let Some(t) = time(m.times.created) {
            e.has_creation_date = true;
            e.creation_date = t;
        }
        if let Some(t) = time(m.times.accessed) {
            e.has_access_date = true;
            e.access_date = t;
        }
        e.has_windows_attributes = true;
        e.windows_attributes = m.dos_attrs();
        if m.mode.is_some() || m.link.is_some() {
            e.windows_attributes |= 0x8000 | m.unix_mode() << 16;
        }
        e
    };
    let source = |m: &Member| Lazy {
        path: match &m.source {
            Source::Path(p) => p.clone(),
            _ => PathBuf::new(),
        },
        text: m.symlink().map(|t| io::Cursor::new(t.as_bytes().to_vec())),
        file: None,
        finished: false,
        name: m.name.clone(),
        size: m.size,
        ctx: ctx.clone(),
    };

    if let Some((archive, stream)) = old {
        let names: HashMap<usize, &str> = members
            .iter()
            .filter_map(|m| match m.source {
                Source::Old(i) => Some((i, m.name.as_str())),
                _ => None,
            })
            .collect();
        for block in 0..archive.blocks.len() {
            let mut inside = archive
                .stream_map
                .file_block_index
                .iter()
                .enumerate()
                .filter(|(i, b)| **b == Some(block) && archive.files[*i].has_stream)
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
                .into_iter();
            if inside.len() == 0 || !inside.clone().all(|i| names.contains_key(&i)) {
                continue;
            }
            ctx.check()?;
            writer.push_raw_block(archive, block, stream, |_| {
                let index = inside.next().expect("called once for each member");
                names[&index].to_string()
            })?;
        }
        let copied = members
            .iter()
            .filter(|m| matches!(m.source, Source::Old(_)))
            .map(|m| m.size)
            .sum();
        ctx.advance(copied)?;
    }

    let has_data =
        |m: &&Member| (matches!(m.source, Source::Path(_)) && m.size > 0) || m.symlink().is_some();
    let fresh = members
        .iter()
        .filter(|m| !matches!(m.source, Source::Old(_)));
    for m in fresh.clone().filter(|m| !has_data(m)) {
        writer.push_archive_entry::<&[u8]>(entry(m), None)?;
    }
    for store in [false, true] {
        let group: Vec<&Member> = fresh
            .clone()
            .filter(has_data)
            .filter(|m| stores(m, options) == store)
            .collect();
        if group.is_empty() {
            continue;
        }
        writer.set_content_methods(methods(store));
        if options.solid && group.len() > 1 {
            // Blocks of limited size keep damage and waiting within bounds.
            let limit = (options.dictionary.unwrap_or(32 << 20) * 16).max(256 << 20);
            let mut start = 0;
            while start < group.len() {
                let mut end = start;
                let mut bytes = 0;
                while end < group.len() && (end == start || bytes + group[end].size <= limit) {
                    bytes += group[end].size;
                    end += 1;
                }
                let part = &group[start..end];
                writer.push_archive_entries(
                    part.iter().map(|m| entry(m)).collect(),
                    part.iter().map(|m| SourceReader::from(source(m))).collect(),
                )?;
                start = end;
            }
        } else {
            for m in group {
                writer.push_archive_entry(entry(m), Some(source(m)))?;
            }
        }
    }
    writer.finish()?;
    Ok(())
}

/// Yields exactly the promised number of bytes, whatever the file does.
struct Exact<R> {
    inner: R,
    left: u64,
    short: bool,
}
impl<R: Read> Read for Exact<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let want = self.left.min(buf.len() as u64) as usize;
        if want == 0 {
            return Ok(0);
        }
        let mut n = if self.short {
            0
        } else {
            self.inner.read(&mut buf[..want])?
        };
        if n == 0 {
            self.short = true;
            buf[..want].fill(0);
            n = want;
        }
        self.left -= n as u64;
        Ok(n)
    }
}

fn write_tar<W: Write>(
    out: &mut W,
    comp: Comp,
    members: &[Member],
    options: &Options,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    let encoder = stream::encoder(
        comp,
        out,
        options.level,
        options.dictionary,
        options.threads,
    )?;
    let mut builder = tar::Builder::new(encoder);
    for m in members {
        ctx.check()?;
        let mut header = tar::Header::new_gnu();
        header.set_mode(m.unix_mode() & 0o7777);
        let seconds = m.times.modified.unwrap_or(0).div_euclid(NANOS);
        header.set_mtime(u64::try_from(seconds).unwrap_or(0));
        header.set_uid(0);
        header.set_gid(0);
        if m.is_dir {
            header.set_entry_type(tar::EntryType::Directory);
            header.set_size(0);
            builder.append_data(
                &mut header,
                format!("{}/", m.name.trim_start_matches('/')),
                io::empty(),
            )?;
        } else if let Some(target) = m.symlink() {
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            builder.append_link(&mut header, m.name.trim_start_matches('/'), target)?;
        } else if let Source::Path(path) = &m.source {
            ctx.file(&m.name, m.size);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(m.size);
            let mut reader = Exact {
                inner: Counted {
                    inner: File::open(path)?,
                    ctx: ctx.clone(),
                },
                left: m.size,
                short: false,
            };
            builder.append_data(&mut header, m.name.trim_start_matches('/'), &mut reader)?;
            if reader.short {
                ctx.error(format!(
                    "{}: {}",
                    m.name,
                    tr(
                        "file mengecil saat dibaca",
                        "the file shrank while it was read"
                    )
                ));
            }
        }
    }
    builder.into_inner()?.finish()
}

struct RarProgress<'a>(&'a Ctx);
impl rars::WriteProgress for RarProgress<'_> {
    fn report(&self, event: rars::WriteProgressEvent<'_>) {
        use rars::{WriteOperation as Op, WriteProgressEvent as Ev};
        match event {
            Ev::EntryStarted {
                operation: Op::Compression,
                name,
                input_bytes,
                ..
            } => self.0.file(&String::from_utf8_lossy(name), input_bytes),
            Ev::Advanced {
                operation: Op::Compression,
                completed_bytes,
                ..
            } => self.0.set_done(completed_bytes),
            Ev::OperationStarted {
                operation: Op::Recovery,
                total_bytes,
                ..
            } => self.0.stage(
                tr("Membuat data pemulihan", "Creating the recovery record"),
                total_bytes.unwrap_or(0),
            ),
            Ev::Advanced {
                operation: Op::Recovery,
                completed_bytes,
                ..
            } => self.0.set_done(completed_bytes),
            _ => {}
        }
    }
    fn is_cancelled(&self) -> bool {
        self.0.check().is_err()
    }
}

/// The link record of a symbolic link. The library makes one only inside an
/// archive, so a tiny archive is written and read back.
fn rar_symlink(target: &str) -> Result<rars::rar50::FileRedirection> {
    let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50);
    builder.add_unix_symlink(b"x".to_vec(), target.as_bytes().to_vec(), false, None, None)?;
    let archive = rars::ArchiveReader::read_owned(builder.to_bytes()?)?;
    let link = archive.members().find_map(|m| m.unix_symlink().cloned());
    link.ok_or_else(|| Error::corrupt(target))
}

fn write_rar(
    work: &Path,
    members: &[Member],
    options: &Options,
    temp: &Path,
    ctx: &Arc<Ctx>,
) -> Result<Vec<PathBuf>> {
    use rars::rar50::{ArchiveEntry, ArchiveExtras, ServiceEntry, WriterOptions};
    use rars::{ArchiveVersion, EntrySource, FeatureSet, FileTimes, FilterPolicy, WriterResources};

    let limit = 4u64 << 30;
    let dictionary = options.dictionary.map(|d| d.clamp(128 << 10, 64 << 30));
    // Larger dictionaries exist only in the RAR 7 format.
    let version = if dictionary.is_some_and(|d| d > limit) {
        ArchiveVersion::Rar70
    } else {
        ArchiveVersion::Rar50
    };
    let mut features = FeatureSet::store_only();
    features.solid = options.solid && options.level > 0;
    features.header_encryption = options.encrypt_names && options.password.is_some();
    features.quick_open =
        options.quick_open && options.volume_size.is_none() && !features.header_encryption;
    let mut writer_options =
        WriterOptions::new(version, features).with_compression_level(options.level.min(5));
    if let Some(d) = dictionary {
        writer_options = writer_options.with_dictionary_size(d);
    }

    let mut entries = Vec::with_capacity(members.len());
    for m in members {
        let source = match &m.source {
            Source::Path(path) => EntrySource::from_path(path),
            _ => EntrySource::from_bytes(Vec::new()),
        };
        let unix = m.mode.is_some() || m.symlink().is_some();
        let mut entry = ArchiveEntry::new(m.name.as_bytes(), source)
            .with_directory(m.is_dir)
            .with_host_os(u64::from(unix))
            .with_attributes(u64::from(if unix { m.unix_mode() } else { m.dos_attrs() }));
        if let Some(modified) = m.times.modified {
            let exact =
                FileTimes::from_unix_nanoseconds(Some(modified), m.times.created, m.times.accessed);
            // Windows counts in steps of 100 nanoseconds.
            let round = |t: i128| t.div_euclid(100) * 100;
            let times = exact.or_else(|_| {
                FileTimes::from_unix_nanoseconds(
                    Some(round(modified)),
                    m.times.created.map(round),
                    m.times.accessed.map(round),
                )
            });
            entry = match times {
                Ok(times) => entry.with_file_times(Some(times)),
                Err(_) => entry.with_mtime(u32::try_from(modified.div_euclid(NANOS)).ok()),
            };
        }
        if let Some(target) = m.symlink() {
            if options.volume_size.is_some() {
                ctx.error(format!(
                    "{}: {}",
                    m.name,
                    tr(
                        "tautan simbolik tidak bisa disimpan di volume RAR, dilewati",
                        "symbolic links cannot be stored in RAR volumes, skipped"
                    )
                ));
                continue;
            }
            entry = entry.with_redirection(Some(rar_symlink(target)?));
        }
        if let Some(password) = &options.password {
            entry = entry.with_password(password.as_bytes());
        }
        if let (Some(comment), None) = (&m.comment, options.volume_size) {
            entry = entry.with_service(ServiceEntry::new(*b"CMT", comment.as_bytes()));
        }
        entries.push(entry);
    }

    let policy = if options.solid || options.level == 0 {
        FilterPolicy::None
    } else {
        FilterPolicy::Auto
    };
    let percent = options.recovery_percent.min(100);
    let mut extras = ArchiveExtras::default()
        .with_filter_policy(policy)
        .with_recovery_percent((percent > 0).then_some(u64::from(percent)));
    extras.locked = options.lock;
    if features.header_encryption {
        extras.header_password = options.password.as_deref().map(str::as_bytes);
    }
    if let Some(comment) = options.comment.as_deref().filter(|c| !c.is_empty()) {
        if options.volume_size.is_some() {
            ctx.info(tr(
                "Komentar tidak bisa disimpan di volume RAR",
                "Comments cannot be stored in RAR volumes",
            ));
        } else {
            extras = match (&options.password, features.header_encryption) {
                (Some(password), true) => {
                    extras.with_encrypted_comment(comment.as_bytes(), password.as_bytes())
                }
                _ => extras.with_comment(comment.as_bytes()),
            };
        }
    }
    let resources = WriterResources::default().with_temp_dir(temp);
    let progress = RarProgress(ctx);
    let failed = |e: rars::Error| {
        if ctx.is_cancelled() {
            Error::Cancelled
        } else {
            Error::from(e)
        }
    };

    let Some(size) = options.volume_size else {
        let mut out = BufWriter::with_capacity(1 << 18, File::create(work)?);
        rars::rar50::write_streaming_archive_with_progress(
            &entries,
            writer_options,
            extras,
            &resources,
            Some(&progress),
            &mut out,
        )
        .map_err(failed)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        return Ok(vec![work.to_path_buf()]);
    };

    struct Volumes {
        folder: PathBuf,
        made: Vec<PathBuf>,
    }
    impl rars::rar50::VolumeSink for Volumes {
        fn start_volume(&mut self, index: u64) -> rars::Result<Box<dyn Write + Send>> {
            let path = self.folder.join(format!("volume{index}"));
            let file = File::create(&path)?;
            self.made.push(path);
            Ok(Box::new(BufWriter::new(file)))
        }
    }
    // The library limits the data of a volume; its headers come on top. How
    // many files share a volume shows only afterwards, so a volume that came
    // out too large means another round with less data in each.
    let secret = if options.password.is_some() { 96 } else { 0 };
    let headers: u64 = members
        .iter()
        .map(|m| m.name.len() as u64 + 90 + secret)
        .sum();
    let guess = members.iter().map(|m| m.size).sum::<u64>() / size + 1;
    let room = size * 100 / (100 + u64::from(percent) + u64::from(percent > 0));
    let spare = 256 + 2 * secret + headers.min(headers / guess * 2 + 1024);
    let least = 512.min(size / 2);
    let mut payload = room.saturating_sub(spare).max(least);
    let mut sink = Volumes {
        folder: temp.to_path_buf(),
        made: Vec::new(),
    };
    loop {
        rars::rar50::write_streaming_volumes_with_progress(
            &entries,
            writer_options,
            extras.clone(),
            payload,
            &mut sink,
            &resources,
            Some(&progress),
        )
        .map_err(failed)?;
        let mut largest = 0;
        for path in &sink.made {
            largest = largest.max(fs::metadata(path)?.len());
        }
        if largest <= size || payload <= least {
            break;
        }
        payload = payload.saturating_sub(largest - size + 64).max(least);
        for path in sink.made.drain(..) {
            fs::remove_file(path)?;
        }
        ctx.set_done(0);
    }
    if sink.made.len() == 1 {
        fs::rename(&sink.made[0], work)?;
        return Ok(vec![work.to_path_buf()]);
    }
    let width = sink.made.len().to_string().len();
    let stem = extract::stem(work);
    let mut out = Vec::new();
    for (i, path) in sink.made.iter().enumerate() {
        let to = temp.join(format!("{stem}.part{:0width$}.rar", i + 1));
        fs::rename(path, &to)?;
        out.push(to);
    }
    Ok(out)
}

/// Creates one archive for each input instead of one for all.
pub fn create_separate(
    folder: &Path,
    inputs: &[Input],
    options: &Options,
    ctx: &Arc<Ctx>,
) -> Result<Vec<Created>> {
    let format = options
        .target_format()
        .ok_or_else(|| Error::msg(tr("Format tidak dikenal", "Unknown format")))?;
    inputs
        .iter()
        .map(|input| {
            let name = format!("{}.{}", ctx::display(&input.path), format.ext());
            create(
                &folder.join(name),
                std::slice::from_ref(input),
                options,
                ctx,
            )
        })
        .collect()
}

/// The set a finished archive forms, for showing where it went.
pub fn first_file(created: &Created) -> Option<&Path> {
    created.files.first().map(PathBuf::as_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_make_names() {
        let name = |p: &str| {
            name_by_mask(Path::new("/nowhere/a.tar.gz"), p)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        let today = chrono::Local::now().format("%Y%m%d").to_string();
        assert_eq!(name("YYYYMMDD"), format!("a{today}.tar.gz"));
        assert_eq!(name("{-DAY-}NN"), "a-DAY-01.tar.gz");
    }

    #[test]
    fn versions_rotate() {
        let entry = |i: usize, n: &str| Entry {
            index: i,
            name: n.into(),
            ..Entry::default()
        };
        let old = [
            entry(0, "a;1"),
            entry(1, "a;2"),
            entry(2, "a"),
            entry(3, "b"),
        ];
        let fresh = Member::from_entry(&entry(9, "a"));
        let options = Options {
            keep_versions: 2,
            ..Options::default()
        };
        let out = merge(&old, vec![fresh], &options);
        let names: Vec<_> = out
            .iter()
            .map(|m| {
                (
                    m.name.as_str(),
                    match m.source {
                        Source::Old(i) => i,
                        _ => 99,
                    },
                )
            })
            .collect();
        assert_eq!(names, [("a;1", 1), ("a;2", 2), ("b", 3), ("a", 9)]);
    }
}
