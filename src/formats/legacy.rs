//! Formats that can only be opened: ARJ, LHA, CAB, ACE, ARC, ZOO and others,
//! through the `unarc-rs` library.

use super::{clean_name, feed, Sink};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::model::{Entry, Format, Info, Link, Listing, Times};
use crate::util;
use crate::volumes::{self, Kind, Set, Stream};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use unarc_rs::unified::{ArchiveEntry, ArchiveEntryKind, ArchiveFormat, UnifiedArchive};
use unarc_rs::{ArchiveOptions, VolumeProvider};

const LIMIT: u64 = 64 << 30;

struct Files(Vec<PathBuf>);
impl VolumeProvider for Files {
    fn open_volume(&self, number: u32) -> Option<Box<dyn Read + Send>> {
        let file = File::open(self.0.get(number as usize)?).ok()?;
        Some(Box::new(BufReader::new(file)))
    }
}

fn open(
    set: &Set,
    format: ArchiveFormat,
    password: Option<&str>,
) -> Result<UnifiedArchive<Box<dyn Stream>>> {
    let mut options = ArchiveOptions::new()
        .with_verify_crc(true)
        .with_max_entry_size(Some(LIMIT))
        .with_max_total_size(Some(LIMIT));
    if let Some(password) = password {
        options = options.with_password(password);
    }
    let mut source = Set {
        kind: set.kind,
        parts: set.parts.clone(),
    };
    if set.kind == Kind::Arj {
        options = options.with_volume_provider(Files(set.parts.clone()));
        source.parts.truncate(1);
    }
    let mut archive = format.open_with_options(volumes::open(&source)?, options)?;
    if let Some(stem) = set.parts[0].file_stem() {
        archive.set_single_file_name(stem.to_string_lossy().into_owned());
    }
    Ok(archive)
}

fn convert(index: usize, e: &ArchiveEntry) -> Option<Entry> {
    let kind = e.kind();
    let link = match kind {
        ArchiveEntryKind::Special => return None,
        ArchiveEntryKind::SymbolicLink => {
            Some(Link::Symlink(e.link_target().unwrap_or_default().into()))
        }
        ArchiveEntryKind::HardLink => Some(Link::Hard(clean_name(e.link_target()?))),
        _ => None,
    };
    let name = clean_name(&e.name().replace('\\', "/"));
    (!name.is_empty()).then(|| Entry {
        index,
        name,
        is_dir: e.is_directory(),
        size: e.original_size(),
        packed: Some(e.compressed_size()),
        times: Times {
            modified: e.modified_time().and_then(|t| {
                util::from_local(
                    i32::from(t.year()),
                    u32::from(t.month()),
                    u32::from(t.day()),
                    u32::from(t.hour()),
                    u32::from(t.minute()),
                    u32::from(t.second()),
                )
            }),
            ..Times::default()
        },
        crc: u32::try_from(e.crc()).ok().filter(|c| *c != 0),
        method: e.compression_method().to_string(),
        encrypted: e.is_encrypted(),
        link,
        host: "",
        ..Entry::default()
    })
}

pub fn list(set: &Set, format: ArchiveFormat, password: Option<&str>) -> Result<Listing> {
    let mut archive = open(set, format, password)?;
    let mut entries = Vec::new();
    let mut index = 0;
    while let Some(e) = archive.next_entry()? {
        entries.extend(convert(index, &e));
        index += 1;
        archive.skip(&e)?;
    }
    let mut info = Info::new(Format::Legacy(format));
    info.encrypted = entries.iter().any(|e| e.encrypted);
    Ok(Listing { info, entries })
}

struct Progress<'a>(&'a mut dyn Write, &'a Ctx);
impl Write for Progress<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.0.write(buf)?;
        self.1.advance(n as u64)?;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

pub fn read(
    set: &Set,
    format: ArchiveFormat,
    password: Option<&str>,
    sink: &mut dyn Sink,
    ctx: &Arc<Ctx>,
) -> Result<()> {
    let mut archive = open(set, format, password)?;
    let mut index = 0;
    while let Some(e) = archive.next_entry()? {
        let entry = convert(index, &e);
        index += 1;
        let mut consumed = false;
        let go_on = match &entry {
            None => true,
            Some(entry) => feed(sink, entry, ctx, |out| {
                if entry.is_dir {
                    return Ok(());
                }
                if entry.encrypted && password.is_none() {
                    return Err(Error::Password(false));
                }
                consumed = true;
                archive
                    .read_to(&e, &mut Progress(out, ctx))
                    .map_err(Error::from)?;
                Ok(())
            })?,
        };
        if !go_on {
            break;
        }
        if !consumed {
            archive.skip(&e)?;
        }
    }
    Ok(())
}
