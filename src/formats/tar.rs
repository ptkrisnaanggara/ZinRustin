//! Reading TAR, plain or compressed.

use super::{clean_name, feed, pump, stream, Sink};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::model::{Comp, Entry, Format, Info, Link, Listing, Times};
use crate::util::NANOS;
use crate::volumes::{self, Set};
use std::io::Read;
use std::sync::Arc;
use tar::EntryType;

fn convert<R: Read>(index: usize, file: &mut tar::Entry<'_, R>) -> Result<Option<Entry>> {
    let kind = file.header().entry_type();
    let name = clean_name(&String::from_utf8_lossy(&file.path_bytes()));
    if name.is_empty() || name == "." {
        return Ok(None);
    }
    let target = file
        .link_name_bytes()
        .map(|t| String::from_utf8_lossy(&t).into_owned())
        .unwrap_or_default();
    let link = match kind {
        EntryType::Symlink => Some(Link::Symlink(target)),
        EntryType::Link => Some(Link::Hard(clean_name(&target))),
        EntryType::Regular
        | EntryType::Continuous
        | EntryType::GNUSparse
        | EntryType::Directory => None,
        // Devices and pipes have no place in an ordinary folder.
        _ => return Ok(None),
    };
    let mut modified = file
        .header()
        .mtime()
        .ok()
        .and_then(|t| i64::try_from(t).ok())
        .map(|t| i128::from(t) * NANOS);
    if let Ok(Some(extensions)) = file.pax_extensions() {
        for e in extensions.flatten() {
            if let (Ok("mtime"), Ok(value)) = (e.key(), e.value()) {
                let (secs, frac) = value.split_once('.').unwrap_or((value, ""));
                if let Ok(secs) = secs.parse::<i128>() {
                    let digits: String = frac.chars().chain("000000000".chars()).take(9).collect();
                    let nanos = digits.parse::<i128>().unwrap_or(0);
                    let sign = if value.starts_with('-') { -1 } else { 1 };
                    modified = Some(secs * NANOS + sign * nanos);
                }
            }
        }
    }
    let size = file.size();
    Ok(Some(Entry {
        index,
        name,
        is_dir: kind == EntryType::Directory,
        size: if link.is_some() { 0 } else { size },
        packed: Some(size),
        times: Times {
            modified,
            ..Times::default()
        },
        mode: file.header().mode().ok().map(|m| m & 0o7777),
        link,
        host: "Unix",
        ..Entry::default()
    }))
}

fn walk(
    set: &Set,
    comp: Comp,
    mut each: impl FnMut(Entry, &mut dyn Read) -> Result<bool>,
) -> Result<()> {
    let mut archive = tar::Archive::new(stream::decoder(comp, volumes::open(set)?)?);
    archive.set_ignore_zeros(false);
    for (index, file) in archive.entries()?.enumerate() {
        // The library reports a broken header as a plain I/O error.
        let mut file = file.map_err(|e| match Error::from(e) {
            Error::Io(e) if e.kind() == std::io::ErrorKind::Other => Error::Corrupt(e.to_string()),
            other => other,
        })?;
        if let Some(entry) = convert(index, &mut file)? {
            if !each(entry, &mut file)? {
                break;
            }
        }
    }
    Ok(())
}

pub fn list(set: &Set, comp: Comp) -> Result<Listing> {
    let mut entries = Vec::new();
    walk(set, comp, |mut entry, _| {
        entry.method = comp.ext().to_uppercase();
        if comp != Comp::None {
            entry.packed = None;
        }
        entries.push(entry);
        Ok(true)
    })?;
    let mut info = Info::new(Format::Tar(comp));
    info.solid = comp != Comp::None;
    Ok(Listing { info, entries })
}

pub fn read(set: &Set, comp: Comp, sink: &mut dyn Sink, ctx: &Arc<Ctx>) -> Result<()> {
    walk(set, comp, |entry, reader| {
        feed(sink, &entry, ctx, |out| {
            let mut counted = Tally(reader, 0);
            pump(&mut counted, out, ctx)?;
            if entry.link.is_none() && counted.1 < entry.size {
                return Err(Error::corrupt(crate::i18n::tr(
                    "akhir arsip tidak terduga",
                    "unexpected end of archive",
                )));
            }
            Ok(())
        })
    })
}

struct Tally<'a>(&'a mut dyn Read, u64);
impl Read for Tally<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1 += n as u64;
        Ok(n)
    }
}
