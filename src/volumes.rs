//! Archives split over several files, and archives inside a larger file.

use crate::error::{Error, Result};
use crate::sfx;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub trait Stream: Read + Seek + Send {}
impl<T: Read + Seek + Send> Stream for T {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Single,
    /// RAR volumes, each with headers of its own.
    Rar,
    /// `name.7z.001`: one file cut into pieces.
    Raw,
    /// `name.z01` … `name.zip`.
    ZipSpan,
    /// `name.arj`, `name.a01`.
    Arj,
}

#[derive(Clone, Debug)]
pub struct Set {
    pub kind: Kind,
    pub parts: Vec<PathBuf>,
}

impl Set {
    pub fn size(&self) -> u64 {
        self.parts
            .iter()
            .filter_map(|p| fs::metadata(p).ok())
            .map(|m| m.len())
            .sum()
    }
}

/// Splits `name.part03.rar` into (`name.part`, 3, digits, `.rar`).
pub fn split_part(name: &str) -> Option<(&str, u32, usize, &str)> {
    let lower = name.to_ascii_lowercase();
    let at = lower.rfind(".part")? + 5;
    let digits = lower[at..].bytes().take_while(u8::is_ascii_digit).count();
    let rest = &name[at + digits..];
    (digits > 0 && rest.starts_with('.') && !rest[1..].contains('.')).then(|| {
        Some((
            &name[..at],
            name[at..at + digits].parse().ok()?,
            digits,
            rest,
        ))
    })?
}

fn exists(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// Finds all volumes of the set that `path` belongs to, from the first one on.
pub fn discover(path: &Path) -> Set {
    let single = Set {
        kind: Kind::Single,
        parts: vec![path.to_path_buf()],
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return single;
    };
    let run = |first: u32, make: &dyn Fn(u32) -> PathBuf| -> Vec<PathBuf> {
        (first..100_000)
            .map(make)
            .take_while(|p| exists(p))
            .collect()
    };

    if let Some((stem, number, width, ext)) = split_part(name) {
        let lower = ext.to_ascii_lowercase();
        if matches!(lower.as_str(), ".rar" | ".exe" | ".sfx" | ".cbr") {
            let make = |n: u32| {
                let rar = path.with_file_name(format!("{stem}{n:0width$}.rar"));
                // The first volume of a self-extracting set is a program.
                [".exe", ".sfx"]
                    .iter()
                    .map(|e| path.with_file_name(format!("{stem}{n:0width$}{e}")))
                    .find(|p| n == 1 && !exists(&rar) && exists(p))
                    .unwrap_or(rar)
            };
            // Without the first volume, begin where the opened run begins.
            let mut first = number;
            while first > 1 && exists(&make(first - 1)) {
                first -= 1;
            }
            let parts = run(first, &make);
            if !parts.is_empty() {
                return Set {
                    kind: Kind::Rar,
                    parts,
                };
            }
        }
    }

    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let lower = ext.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let digits_after_letter = bytes.len() == 3
        && bytes[0].is_ascii_lowercase()
        && bytes[1..].iter().all(u8::is_ascii_digit);

    if lower.len() >= 3 && lower.bytes().all(|b| b.is_ascii_digit()) {
        let width = ext.len();
        let make = |n: u32| path.with_file_name(format!("{stem}.{n:0width$}"));
        let parts = run(1, &make);
        if parts.iter().any(|p| p.as_path() == path) {
            return Set {
                kind: Kind::Raw,
                parts,
            };
        }
    }
    // name.rar, name.r00 … name.r99, name.s00 …
    if lower == "rar" || (digits_after_letter && bytes[0] >= b'r' && bytes[0] != b'z') {
        let first = [
            format!("{stem}.rar"),
            format!("{stem}.RAR"),
            format!("{stem}.exe"),
        ]
        .iter()
        .map(|n| path.with_file_name(n))
        .find(|p| exists(p));
        let upper = ext.starts_with(|c: char| c.is_ascii_uppercase());
        let make = |n: u32| {
            let letter = (b'r' + (n / 100).min(8) as u8) as char;
            let letter = if upper {
                letter.to_ascii_uppercase()
            } else {
                letter
            };
            path.with_file_name(format!("{stem}.{letter}{:02}", n % 100))
        };
        let rest = run(0, &make);
        if let (Some(first), false) = (first, rest.is_empty()) {
            let mut parts = vec![first];
            parts.extend(rest);
            return Set {
                kind: Kind::Rar,
                parts,
            };
        }
    }
    if lower == "zip" || (digits_after_letter && bytes[0] == b'z') {
        let last = [format!("{stem}.zip"), format!("{stem}.ZIP")]
            .iter()
            .map(|n| path.with_file_name(n))
            .find(|p| exists(p));
        let make = |n: u32| {
            let lower = path.with_file_name(format!("{stem}.z{n:02}"));
            let upper = path.with_file_name(format!("{stem}.Z{n:02}"));
            if !exists(&lower) && exists(&upper) {
                upper
            } else {
                lower
            }
        };
        let mut parts = run(1, &make);
        if let (Some(last), false) = (last, parts.is_empty()) {
            parts.push(last);
            return Set {
                kind: Kind::ZipSpan,
                parts,
            };
        }
    }
    if lower == "arj" || (digits_after_letter && bytes[0] == b'a') {
        let first = path.with_file_name(format!("{stem}.arj"));
        let rest = run(1, &|n| path.with_file_name(format!("{stem}.a{n:02}")));
        if exists(&first) && !rest.is_empty() {
            let mut parts = vec![first];
            parts.extend(rest);
            return Set {
                kind: Kind::Arj,
                parts,
            };
        }
    }
    single
}

/// The first volume of a set, which is what the file list should open.
pub fn first(path: &Path) -> PathBuf {
    let set = discover(path);
    match set.kind {
        Kind::ZipSpan => set.parts.last().cloned(),
        _ => set.parts.first().cloned(),
    }
    .unwrap_or_else(|| path.to_path_buf())
}

/// Reads several files as one.
pub struct Joined {
    parts: Vec<(File, u64)>,
    len: u64,
    pos: u64,
}

impl Joined {
    pub fn open(paths: &[PathBuf]) -> Result<Joined> {
        let mut parts = Vec::new();
        let mut len = 0;
        for path in paths {
            let file = File::open(path)
                .map_err(|_| Error::MissingVolume(path.to_string_lossy().into_owned()))?;
            let size = file.metadata()?.len();
            parts.push((file, len));
            len += size;
        }
        Ok(Joined { parts, len, pos: 0 })
    }
}

impl Read for Joined {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let at = self.parts.partition_point(|(_, start)| *start <= self.pos) - 1;
        let end = self.parts.get(at + 1).map_or(self.len, |p| p.1);
        let (file, start) = &mut self.parts[at];
        file.seek(SeekFrom::Start(self.pos - *start))?;
        let want = buf.len().min((end - self.pos) as usize);
        let n = file.read(&mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}

fn seek_to(pos: SeekFrom, current: u64, len: u64) -> io::Result<u64> {
    let target = match pos {
        SeekFrom::Start(n) => Some(n),
        SeekFrom::Current(n) => current.checked_add_signed(n),
        SeekFrom::End(n) => len.checked_add_signed(n),
    };
    target.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))
}

impl Seek for Joined {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.pos = seek_to(pos, self.pos, self.len)?;
        Ok(self.pos)
    }
}

/// A range of a file, for the archive in a self-extracting program.
pub struct Window<T> {
    inner: T,
    start: u64,
    len: u64,
    pos: u64,
}

impl<T: Seek> Window<T> {
    pub fn new(mut inner: T, start: u64, len: u64) -> io::Result<Self> {
        inner.seek(SeekFrom::Start(start))?;
        Ok(Window {
            inner,
            start,
            len,
            pos: 0,
        })
    }
}
impl<T: Read> Read for Window<T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let want = (self.len.saturating_sub(self.pos)).min(buf.len() as u64) as usize;
        let n = self.inner.read(&mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}
impl<T: Seek> Seek for Window<T> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.pos = seek_to(pos, self.pos, self.len)?;
        self.inner.seek(SeekFrom::Start(self.start + self.pos))?;
        Ok(self.pos)
    }
}

/// Opens a set as one stream. RAR volumes are opened one by one instead.
pub fn open(set: &Set) -> Result<Box<dyn Stream>> {
    if set.parts.len() > 1 {
        return Ok(Box::new(io::BufReader::with_capacity(
            1 << 16,
            Joined::open(&set.parts)?,
        )));
    }
    let path = &set.parts[0];
    if fs::metadata(path)?.is_dir() {
        return Err(Error::Unknown(path.to_string_lossy().into_owned()));
    }
    let mut file = File::open(path)?;
    if let Some(module) = sfx::locate(&mut file)? {
        let window = Window::new(file, module.start, module.len)?;
        return Ok(Box::new(io::BufReader::with_capacity(1 << 16, window)));
    }
    // The module of another program: RAR data begins somewhere behind it.
    file.seek(SeekFrom::Start(0))?;
    let mut head = Vec::new();
    (&mut file).take(4).read_to_end(&mut head)?;
    if crate::formats::is_program(&head) {
        (&mut file)
            .take(rars::SFX_SCAN_LIMIT as u64)
            .read_to_end(&mut head)?;
        if let Some(start) = crate::formats::find_rar(&head) {
            let start = start as u64;
            let len = file.metadata()?.len() - start;
            let window = Window::new(file, start, len)?;
            return Ok(Box::new(io::BufReader::with_capacity(1 << 16, window)));
        }
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(Box::new(io::BufReader::with_capacity(1 << 16, file)))
}

/// Writes one stream into files of a fixed size: `name.001`, `name.002`.
/// Seeking back is allowed, since some formats fill in their header last.
pub struct Splitter {
    base: PathBuf,
    size: u64,
    parts: Vec<File>,
    len: u64,
    pos: u64,
}

impl Splitter {
    pub fn new(base: &Path, size: u64) -> Splitter {
        Splitter {
            base: base.to_path_buf(),
            size: size.max(1),
            parts: Vec::new(),
            len: 0,
            pos: 0,
        }
    }
    pub fn part_name(base: &Path, index: usize) -> PathBuf {
        crate::util::with_suffix(base, &format!(".{:03}", index + 1))
    }
}

impl Write for Splitter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let at = (self.pos / self.size) as usize;
        while self.parts.len() <= at {
            let path = Splitter::part_name(&self.base, self.parts.len());
            let file = File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)?;
            self.parts.push(file);
        }
        let offset = self.pos % self.size;
        let want = buf.len().min((self.size - offset) as usize);
        self.parts[at].seek(SeekFrom::Start(offset))?;
        self.parts[at].write_all(&buf[..want])?;
        self.pos += want as u64;
        self.len = self.len.max(self.pos);
        Ok(want)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Seek for Splitter {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.pos = seek_to(pos, self.pos, self.len)?;
        Ok(self.pos)
    }
}
impl Read for Splitter {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let offset = self.pos % self.size;
        let want = (buf.len() as u64)
            .min(self.size - offset)
            .min(self.len - self.pos) as usize;
        let part = &mut self.parts[(self.pos / self.size) as usize];
        part.seek(SeekFrom::Start(offset))?;
        let n = part.read(&mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_join() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("a.7z");
        let data: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        let mut out = Splitter::new(&base, 300);
        out.write_all(&data).unwrap();
        out.seek(SeekFrom::Start(299)).unwrap();
        out.write_all(&[7, 8]).unwrap();
        drop(out);
        let set = discover(&dir.path().join("a.7z.003"));
        assert_eq!((set.kind, set.parts.len()), (Kind::Raw, 4));
        let mut back = Vec::new();
        Joined::open(&set.parts)
            .unwrap()
            .read_to_end(&mut back)
            .unwrap();
        assert_eq!(back.len(), 1000);
        assert_eq!(&back[298..302], &[42, 7, 8, 45]);
    }

    #[test]
    fn finds_volume_names() {
        let dir = tempfile::tempdir().unwrap();
        let touch = |n: &str| fs::write(dir.path().join(n), b"x").unwrap();
        for n in ["a.part01.rar", "a.part02.rar", "a.part03.rar"] {
            touch(n);
        }
        for n in [
            "b.rar", "b.r00", "b.r01", "c.rar", "d.zip", "d.z01", "d.z02",
        ] {
            touch(n);
        }
        let at = |n: &str| discover(&dir.path().join(n));
        assert_eq!(at("a.part02.rar").parts.len(), 3);
        assert_eq!(at("b.r01").parts.len(), 3);
        assert!(at("b.r01").parts[0].ends_with("b.rar"));
        assert_eq!(at("c.rar").kind, Kind::Single);
        assert_eq!(at("d.zip").kind, Kind::ZipSpan);
        assert!(at("d.z01").parts[2].ends_with("d.zip"));
    }
}
