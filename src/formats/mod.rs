//! Reading archives: one interface over every format.

pub mod iso;
pub mod legacy;
pub mod rar;
pub mod sevenz;
pub mod stream;
pub mod tar;
pub mod uue;
pub mod zip;

use crate::ctx::{self, Ctx};
use crate::error::{Error, Result};
use crate::model::{Comp, Entry, Format, Listing};
use crate::sfx;
use crate::volumes::{self, Kind, Set, Stream};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use unarc_rs::unified::ArchiveFormat as Old;

pub enum Want {
    Write(Box<dyn Write>),
    Skip,
    /// No later member is needed.
    Stop,
}

/// Receives the members of an archive in archive order.
///
/// A symbolic link whose target is empty in the entry has it as its content.
pub trait Sink {
    /// Whether `want` might ask for this member, to skip whole solid blocks.
    fn needs(&self, _entry: &Entry) -> bool {
        true
    }
    fn want(&mut self, entry: &Entry) -> Result<Want>;
    /// The member was written completely, or failed. Returning an error stops
    /// the operation, `Ok` goes on with the next member.
    fn done(&mut self, entry: &Entry, result: Result<()>) -> Result<()>;
}

/// Hands one member to the sink. `false` means nothing more is wanted.
pub(crate) fn feed(
    sink: &mut dyn Sink,
    entry: &Entry,
    ctx: &Ctx,
    open: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<bool> {
    ctx.check()?;
    match sink.want(entry)? {
        Want::Stop => Ok(false),
        Want::Skip => Ok(true),
        Want::Write(mut writer) => {
            ctx.file(&entry.name, entry.size);
            let result = open(&mut *writer).and_then(|()| Ok(writer.flush()?));
            drop(writer);
            if matches!(result, Err(Error::Cancelled)) {
                let _ = sink.done(entry, Err(Error::Cancelled));
                return Err(Error::Cancelled);
            }
            sink.done(entry, result)?;
            Ok(true)
        }
    }
}

pub(crate) fn pump(reader: &mut dyn Read, writer: &mut dyn Write, ctx: &Ctx) -> Result<()> {
    ctx::copy(reader, writer, ctx).map(|_| ())
}

pub struct Detected {
    pub format: Format,
    pub set: Set,
}

fn looks_like_tar(block: &[u8]) -> bool {
    if block.len() < 512 || block[0] == 0 {
        return false;
    }
    let field: String = block[148..156]
        .iter()
        .map(|b| *b as char)
        .filter(char::is_ascii_digit)
        .collect();
    let Ok(expected) = u64::from_str_radix(&field, 8) else {
        return false;
    };
    let sum: u64 = block[..512]
        .iter()
        .enumerate()
        .map(|(i, b)| u64::from(if (148..156).contains(&i) { b' ' } else { *b }))
        .sum();
    !field.is_empty() && sum == expected
}

fn read_up_to(reader: &mut dyn Read, len: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = reader.take(len as u64).read_to_end(&mut out);
    out
}

/// Whether a compressed stream holds a TAR archive.
fn inside(comp: Comp, set: &Set, path: &Path) -> Format {
    let by_name = matches!(Format::from_name(path), Some(Format::Tar(_)));
    let head = volumes::open(set)
        .and_then(|s| stream::decoder(comp, s))
        .map(|mut d| read_up_to(&mut d, 512))
        .unwrap_or_default();
    if looks_like_tar(&head) || (by_name && (head.is_empty() || head.iter().all(|b| *b == 0))) {
        Format::Tar(comp)
    } else {
        Format::Single(comp)
    }
}

/// Recognises an archive by its content, and by its name where the content
/// carries no mark.
pub fn detect(path: &Path) -> Result<Detected> {
    let set = volumes::discover(path);
    let found = |format| Detected {
        format,
        set: set.clone(),
    };
    match set.kind {
        Kind::Rar => return Ok(found(Format::Rar)),
        Kind::ZipSpan => return Ok(found(Format::Zip)),
        Kind::Arj => return Ok(found(Format::Legacy(Old::Arj))),
        _ => {}
    }
    let mut file = volumes::open(&set)?;
    let head = read_up_to(&mut file, 1 << 16);
    let unknown = || Error::Unknown(path.to_string_lossy().into_owned());
    if head.is_empty() {
        return Err(unknown());
    }
    let by_name = Format::from_name(path);
    let starts = |magic: &[u8]| head.starts_with(magic);

    if starts(b"Rar!\x1a\x07") || starts(b"RE~^") {
        return Ok(found(Format::Rar));
    }
    if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") || starts(b"PK\x07\x08") {
        return Ok(found(Format::Zip));
    }
    if starts(b"7z\xbc\xaf\x27\x1c") {
        return Ok(found(Format::SevenZ));
    }
    for (magic, comp) in [
        (&b"\x1f\x8b"[..], Comp::Gz),
        (b"BZh", Comp::Bz2),
        (b"\xfd7zXZ\0", Comp::Xz),
        (b"\x28\xb5\x2f\xfd", Comp::Zst),
        (b"LZIP", Comp::Lz),
        (b"\x04\x22\x4d\x18", Comp::Lz4),
        (b"\x1f\x9d", Comp::Z),
    ] {
        if starts(magic) {
            return Ok(found(inside(comp, &set, path)));
        }
    }
    if looks_like_tar(&head) {
        return Ok(found(Format::Tar(Comp::None)));
    }
    if head.len() > 0x8006 && &head[0x8001..0x8006] == b"CD001" {
        return Ok(found(Format::Iso));
    }
    if uue::is_uue(&head) {
        return Ok(found(Format::Uue));
    }
    let old = [
        (0, &b"MSCF"[..], Old::Cab),
        (0, b"\x60\xea", Old::Arj),
        (7, b"**ACE**", Old::Ace),
        (0, b"ZOO ", Old::Zoo),
        (0, b"HLSQZ", Old::Sqz),
        (0, b"UC2\x1a", Old::Uc2),
        (0, b"DMS!", Old::Dms),
        (0, b"\x1aH", Old::Hyp),
        (0, b"\x1aS", Old::Hyp),
    ];
    for (at, magic, format) in old {
        if head.get(at..).is_some_and(|h| h.starts_with(magic)) {
            return Ok(found(Format::Legacy(format)));
        }
    }
    if head.len() > 7 && (&head[2..5] == b"-lh" || &head[2..5] == b"-lz") && head[6] == b'-' {
        return Ok(found(Format::Legacy(Old::Lha)));
    }

    // Programs may carry an archive behind their own code.
    if is_program(&head) {
        if let Some(format) = embedded(&mut *file)? {
            return Ok(found(format));
        }
    }
    // A ZIP is found from its end, so anything may stand before it.
    file.seek(SeekFrom::Start(0))?;
    if ::zip::ZipArchive::new(&mut file).is_ok_and(|z| !z.is_empty()) {
        return Ok(found(Format::Zip));
    }
    match by_name {
        // These two have no signature.
        Some(
            Format::Single(comp @ (Comp::Lzma | Comp::Br))
            | Format::Tar(comp @ (Comp::Lzma | Comp::Br)),
        ) => {
            return Ok(found(inside(comp, &set, path)));
        }
        Some(f @ (Format::Rar | Format::Zip | Format::SevenZ)) => {
            // The name says so, but the start is damaged.
            return Err(Error::Corrupt(format!(
                "{} ({})",
                ctx::display(path),
                f.name()
            )));
        }
        _ => {}
    }
    // What is left has weak marks or none, so the name has to agree.
    file.seek(SeekFrom::Start(0))?;
    if let Some(format) = Old::from_path(path) {
        let readable = matches!(Old::detect(&mut file, Some(path)), Ok(Some(f)) if f == format);
        if readable && !matches!(format, Old::Zip | Old::Rar | Old::SevenZ | Old::Tar) {
            return Ok(found(Format::Legacy(format)));
        }
    }
    Err(unknown())
}

/// Looks for RAR and 7z data in the first megabytes of a program.
fn embedded(file: &mut dyn Stream) -> Result<Option<Format>> {
    file.seek(SeekFrom::Start(0))?;
    let data = read_up_to(file, rars::SFX_SCAN_LIMIT);
    if find_rar(&data).is_some() {
        return Ok(Some(Format::Rar));
    }
    Ok(find_7z(&data).map(|_| Format::SevenZ))
}

/// Whether a file starts like a program for Windows, Linux or macOS.
pub(crate) fn is_program(head: &[u8]) -> bool {
    [
        &b"MZ"[..],
        b"\x7fELF",
        b"#!",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
    ]
    .iter()
    .any(|magic| head.starts_with(magic))
}

/// The start of a RAR archive. The modules contain the signature themselves,
/// so a valid header has to follow it.
pub(crate) fn find_rar(data: &[u8]) -> Option<usize> {
    let mut at = 0;
    while let Some(n) = data[at..]
        .windows(7)
        .position(|w| w == b"Rar!\x1a\x07\x00" || w == b"Rar!\x1a\x07\x01")
    {
        let start = at + n;
        let valid = if data[start + 6] == 1 {
            // The archive header, or the one that says all are encrypted.
            data.get(start + 7) == Some(&0)
                && crate::repair::rar5_block(data, start + 8)
                    .is_some_and(|b| b.kind == 1 || b.kind == 4)
        } else {
            data.get(start + 7..start + 20).is_some_and(|h| {
                h[2] == 0x73 && crc32fast::hash(&h[2..]) as u16 == u16::from_le_bytes([h[0], h[1]])
            })
        };
        if valid {
            return Some(start);
        }
        at = start + 7;
    }
    None
}

/// The start of a 7z archive: signature, version 0 and a valid header CRC.
pub(crate) fn find_7z(data: &[u8]) -> Option<usize> {
    let magic = b"7z\xbc\xaf\x27\x1c\0";
    data.windows(32).position(|w| {
        w.starts_with(magic)
            && crc32fast::hash(&w[12..32]) == u32::from_le_bytes([w[8], w[9], w[10], w[11]])
    })
}

/// Lists an archive.
pub fn list(path: &Path, password: Option<&str>) -> Result<Listing> {
    let d = detect(path)?;
    let mut listing = match d.format {
        Format::Rar => rar::list(&d.set, password)?,
        Format::Zip => zip::list(&d.set)?,
        Format::SevenZ => sevenz::list(&d.set, password)?,
        Format::Tar(comp) => tar::list(&d.set, comp)?,
        Format::Single(comp) => stream::list(&d.set, comp)?,
        Format::Iso => iso::list(&d.set)?,
        Format::Uue => uue::list(&d.set)?,
        Format::Legacy(f) => legacy::list(&d.set, f, password)?,
    };
    listing.info.volumes = d.set.parts.len();
    listing.info.archive_size = d.set.size();
    if d.set.parts.len() == 1 {
        let mut file = std::fs::File::open(&d.set.parts[0])?;
        let mut magic = [0; 4];
        let _ = file.read(&mut magic);
        listing.info.sfx =
            magic.starts_with(b"MZ") || magic == *b"\x7fELF" || sfx::locate(&mut file)?.is_some();
    }
    Ok(listing)
}

/// Sends the members of an archive to `sink`.
pub fn read(
    path: &Path,
    password: Option<&str>,
    sink: &mut dyn Sink,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    let d = detect(path)?;
    match d.format {
        Format::Rar => rar::read(&d.set, password, sink, ctx),
        Format::Zip => zip::read(&d.set, password, sink, ctx),
        Format::SevenZ => sevenz::read(&d.set, password, sink, ctx),
        Format::Tar(comp) => tar::read(&d.set, comp, sink, ctx),
        Format::Single(comp) => stream::read(&d.set, comp, sink, ctx),
        Format::Iso => iso::read(&d.set, sink, ctx),
        Format::Uue => uue::read(&d.set, sink, ctx),
        Format::Legacy(f) => legacy::read(&d.set, f, password, sink, ctx),
    }
}

/// Lists, asking for a password as long as one is needed and given.
pub fn list_asking(path: &Path, password: &mut Option<String>, ctx: &Ctx) -> Result<Listing> {
    loop {
        match list(path, password.as_deref()) {
            Err(Error::Password(wrong)) => match ctx.ui.password(&ctx::display(path), wrong) {
                Some(given) => *password = Some(given),
                None => return Err(Error::Password(wrong)),
            },
            other => return other,
        }
    }
}

/// Reads one member into memory.
pub fn read_one(
    path: &Path,
    password: Option<&str>,
    index: usize,
    ctx: &Arc<Ctx>,
) -> Result<Vec<u8>> {
    use std::cell::RefCell;
    use std::rc::Rc;
    struct Shared(Rc<RefCell<Vec<u8>>>);
    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    struct One(usize, Rc<RefCell<Vec<u8>>>, bool);
    impl Sink for One {
        fn needs(&self, entry: &Entry) -> bool {
            entry.index == self.0
        }
        fn want(&mut self, entry: &Entry) -> Result<Want> {
            Ok(if self.2 {
                Want::Stop
            } else if entry.index == self.0 {
                Want::Write(Box::new(Shared(self.1.clone())))
            } else {
                Want::Skip
            })
        }
        fn done(&mut self, _: &Entry, result: Result<()>) -> Result<()> {
            self.2 = true;
            result
        }
    }
    let data = Rc::new(RefCell::new(Vec::new()));
    let mut sink = One(index, data.clone(), false);
    read(path, password, &mut sink, ctx)?;
    let bytes = std::mem::take(&mut *data.borrow_mut());
    Ok(bytes)
}

/// Normalises a stored path: `/` between parts, none at either end.
pub(crate) fn clean_name(name: &str) -> String {
    let mut name = name.trim_end_matches('/');
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    name.to_string()
}
