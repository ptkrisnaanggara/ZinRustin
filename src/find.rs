//! Finding files on disk and in archives, by name and content.

use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::formats::{self, Sink, Want};
use crate::mask;
use crate::model::{Entry, Format};
use std::cell::Cell;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub folder: PathBuf,
    pub masks: Vec<String>,
    pub text: String,
    pub match_case: bool,
    /// `text` is a series of hexadecimal bytes.
    pub hex: bool,
    pub subfolders: bool,
    pub in_archives: bool,
    /// Leave out files that are not in an archive.
    pub only_archives: bool,
    pub password: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub archive: Option<PathBuf>,
    /// The file, or the name inside the archive.
    pub name: String,
    pub index: usize,
    pub size: u64,
    pub modified: Option<i128>,
}

enum Needle {
    None,
    /// Any of these byte strings, compared without case when `true`.
    Bytes(Vec<Vec<u8>>, bool),
}

impl Needle {
    fn new(query: &Query) -> Result<Needle> {
        if query.text.is_empty() {
            return Ok(Needle::None);
        }
        if query.hex {
            let digits: String = query.text.chars().filter(|c| !c.is_whitespace()).collect();
            let bytes = (0..digits.len())
                .step_by(2)
                .map(|i| {
                    digits
                        .get(i..i + 2)
                        .and_then(|d| u8::from_str_radix(d, 16).ok())
                })
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(|| {
                    Error::msg(crate::i18n::tr(
                        "Teks heksadesimal tidak valid",
                        "The hexadecimal text is not valid",
                    ))
                })?;
            return Ok(Needle::Bytes(vec![bytes], false));
        }
        let fold = !query.match_case;
        let text = if fold {
            query.text.to_lowercase()
        } else {
            query.text.clone()
        };
        let wide = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        Ok(Needle::Bytes(vec![text.into_bytes(), wide], fold))
    }
    fn longest(&self) -> usize {
        match self {
            Needle::None => 0,
            Needle::Bytes(all, _) => all.iter().map(Vec::len).max().unwrap_or(0),
        }
    }
}

/// Searches a stream in pieces, keeping enough of each for the next.
struct Scanner {
    needle: Rc<Needle>,
    tail: Vec<u8>,
    hit: Rc<Cell<bool>>,
}
impl Write for Scanner {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let (Needle::Bytes(all, fold), false) = (&*self.needle, self.hit.get()) {
            if *fold {
                self.tail.extend(buf.iter().map(u8::to_ascii_lowercase));
            } else {
                self.tail.extend(buf);
            }
            let hit = all
                .iter()
                .any(|n| !n.is_empty() && self.tail.windows(n.len()).any(|w| w == n.as_slice()));
            if hit {
                self.hit.set(true);
            }
            let keep = self.needle.longest().saturating_sub(1);
            let cut = self.tail.len().saturating_sub(keep);
            self.tail.drain(..cut);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct InArchive<'a> {
    query: &'a Query,
    archive: &'a Path,
    needle: Rc<Needle>,
    hit: Rc<Cell<bool>>,
    report: &'a mut dyn FnMut(Found),
}
impl InArchive<'_> {
    fn found(&mut self, entry: &Entry) {
        (self.report)(Found {
            archive: Some(self.archive.to_path_buf()),
            name: entry.name.clone(),
            index: entry.index,
            size: entry.size,
            modified: entry.times.modified,
        });
    }
}
impl Sink for InArchive<'_> {
    fn needs(&self, entry: &Entry) -> bool {
        !entry.is_dir && mask::any(&self.query.masks, &entry.name)
    }
    fn want(&mut self, entry: &Entry) -> Result<Want> {
        if !self.needs(entry) || (entry.encrypted && self.query.password.is_none()) {
            return Ok(Want::Skip);
        }
        self.hit.set(false);
        Ok(Want::Write(Box::new(Scanner {
            needle: self.needle.clone(),
            tail: Vec::new(),
            hit: self.hit.clone(),
        })))
    }
    fn done(&mut self, entry: &Entry, result: Result<()>) -> Result<()> {
        if matches!(result, Err(Error::Cancelled)) {
            return result;
        }
        if self.hit.get() {
            self.found(entry);
        }
        Ok(())
    }
}

fn is_archive(path: &Path) -> bool {
    matches!(
        Format::from_name(path),
        Some(f) if !matches!(f, Format::Single(_))
    ) || crate::settings::is_archive_name(path)
}

/// Searches, reporting each find at once. Unreadable places are passed over.
pub fn search(query: &Query, ctx: &Arc<Ctx>, report: &mut dyn FnMut(Found)) -> Result<()> {
    let mut query = query.clone();
    if query.masks.is_empty() {
        query.masks.push("*".into());
    }
    let needle = Rc::new(Needle::new(&query)?);
    ctx.stage(crate::i18n::tr("Mencari", "Searching"), 0);
    let depth = if query.subfolders { usize::MAX } else { 1 };
    let files = walkdir::WalkDir::new(&query.folder)
        .max_depth(depth)
        .sort_by_file_name()
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file());
    for file in files {
        ctx.check()?;
        let path = file.path();
        let name = path.to_string_lossy().into_owned();
        ctx.file(&name, 0);
        if !query.only_archives && mask::any(&query.masks, &name) {
            let hit = Rc::new(Cell::new(matches!(*needle, Needle::None)));
            if !hit.get() {
                let mut scanner = Scanner {
                    needle: needle.clone(),
                    tail: Vec::new(),
                    hit: hit.clone(),
                };
                if let Ok(mut f) = File::open(path) {
                    let mut buf = vec![0; 1 << 17];
                    while let Ok(n @ 1..) = f.read(&mut buf) {
                        ctx.check()?;
                        scanner.write_all(&buf[..n])?;
                        if hit.get() {
                            break;
                        }
                    }
                }
            }
            if hit.get() {
                let meta = file.metadata().ok();
                report(Found {
                    archive: None,
                    name: name.clone(),
                    index: 0,
                    size: meta.as_ref().map_or(0, std::fs::Metadata::len),
                    modified: meta.and_then(|m| m.modified().ok()).map(crate::util::nanos),
                });
            }
        }
        if !(query.in_archives || query.only_archives) || !is_archive(path) {
            continue;
        }
        if crate::volumes::first(path) != path {
            // Later volumes are searched with the first one.
            continue;
        }
        let password = query.password.as_deref();
        let mut inside = InArchive {
            query: &query,
            archive: path,
            needle: needle.clone(),
            hit: Rc::default(),
            report,
        };
        let result = if matches!(*needle, Needle::None) {
            formats::list(path, password).map(|l| {
                for entry in &l.entries {
                    if inside.needs(entry) {
                        inside.found(entry);
                    }
                }
            })
        } else {
            formats::read(path, password, &mut inside, ctx)
        };
        if let Err(Error::Cancelled) = result {
            return Err(Error::Cancelled);
        }
    }
    Ok(())
}
