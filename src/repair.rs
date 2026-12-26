//! Repairing damaged archives.

use crate::ctx::{self, Ctx};
use crate::error::{Error, Result};
use crate::i18n::tr;
use crate::model::Format;
use crate::recovery;
use crate::util;
use std::fs;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug)]
pub enum Outcome {
    /// Nothing was wrong.
    Intact,
    /// Restored completely, with recovery data.
    Fixed(Vec<PathBuf>),
    /// Readable members were copied into a new archive.
    Rebuilt { file: PathBuf, members: usize },
}

/// Repairs `archive`, writing `fixed.NAME` or `rebuilt.NAME` into `folder`.
pub fn repair(archive: &Path, folder: &Path, ctx: &Arc<Ctx>) -> Result<Outcome> {
    let name = ctx::display(archive);
    let fixed = folder.join(format!("fixed.{name}"));
    let rebuilt = folder.join(format!("rebuilt.{name}"));
    fs::create_dir_all(folder)?;

    if recovery::sidecar_name(archive).exists() {
        let count = recovery::repair_sidecar(archive, &fixed, ctx)?;
        return Ok(if count == 0 {
            Outcome::Intact
        } else {
            Outcome::Fixed(vec![fixed])
        });
    }
    if !recovery::find_volumes(archive).is_empty() {
        let files = recovery::restore_volumes(archive, ctx)?;
        return Ok(if files.is_empty() {
            Outcome::Intact
        } else {
            Outcome::Fixed(files)
        });
    }
    let size = fs::metadata(archive)?.len();
    if size > 2 << 30 {
        return Err(Error::msg(tr(
            "Arsip di atas 2 GB hanya bisa diperbaiki dengan data pemulihan",
            "Archives over 2 GB can only be repaired with recovery data",
        )));
    }
    ctx.stage(tr("Memperbaiki", "Repairing"), 0);
    let data = fs::read(archive)?;
    let by_name = Format::from_name(archive);
    let rar5 = find(&data, b"Rar!\x1a\x07\x01\x00").filter(|_| by_name != Some(Format::Zip));
    let rar4 = find(&data, b"Rar!\x1a\x07\x00").filter(|_| by_name != Some(Format::Zip));

    if rar5.is_some() || rar4.is_some() || by_name == Some(Format::Rar) {
        let repaired = repair_rar(archive, &data);
        if let Some(bytes) = repaired {
            if bytes == data {
                // The record says the archive is as it was made.
                return Ok(Outcome::Intact);
            }
            fs::write(&fixed, bytes)?;
            return Ok(Outcome::Fixed(vec![fixed]));
        }
        ctx.check()?;
        if rar4.is_some() && rar5.is_none() {
            return Err(Error::corrupt(tr(
                "arsip RAR 4 tanpa data pemulihan tidak bisa diperbaiki",
                "a RAR 4 archive without a recovery record cannot be repaired",
            )));
        }
        let (bytes, members) = rebuild_rar(&data);
        return finish(rebuilt, bytes, members);
    }
    if by_name == Some(Format::Zip) || find(&data, b"PK\x03\x04").is_some() {
        let (bytes, members) = rebuild_zip(&data);
        return finish(rebuilt, bytes, members);
    }
    Err(Error::msg(tr(
        "Tanpa data pemulihan, hanya arsip RAR dan ZIP yang bisa diperbaiki",
        "Without recovery data only RAR and ZIP archives can be repaired",
    )))
}

fn finish(path: PathBuf, bytes: Vec<u8>, members: usize) -> Result<Outcome> {
    if members == 0 {
        return Err(Error::corrupt(tr(
            "tidak ada file yang bisa diselamatkan",
            "no files could be recovered",
        )));
    }
    fs::write(&path, bytes)?;
    Ok(Outcome::Rebuilt {
        file: path,
        members,
    })
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

/// Uses the recovery record. `None` without one, or when it does not help.
fn repair_rar(path: &Path, data: &[u8]) -> Option<Vec<u8>> {
    let parsed = rars::ArchiveReader::read_path(path).ok();
    if let Some(archive) = &parsed {
        let mut out = BufWriter::new(Vec::new());
        if archive.repair_recovery_to(&mut out).is_ok() {
            return out.into_inner().ok();
        }
    }
    rars::rar50::repair_inline_recovery_bytes(data).ok()
}

fn vint(data: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in 0..10 {
        let byte = *data.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f).checked_shl(shift * 7)?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

pub(crate) struct Block {
    pub(crate) kind: u64,
    end: usize,
}

/// A RAR 5 block at `at`, if its header checksum is right.
pub(crate) fn rar5_block(data: &[u8], at: usize) -> Option<Block> {
    let crc = u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?);
    let mut p = at + 4;
    let size = usize::try_from(vint(data, &mut p)?).ok()?;
    let body = p;
    let end = body.checked_add(size)?;
    if !(2..=2 << 20).contains(&size) || crc32fast::hash(data.get(at + 4..end)?) != crc {
        return None;
    }
    let kind = vint(data, &mut p)?;
    let flags = vint(data, &mut p)?;
    if flags & 1 != 0 {
        vint(data, &mut p)?;
    }
    let end = end.checked_add(usize::try_from(extra_data(data, flags, body)?).ok()?)?;
    ((1..=5).contains(&kind)).then_some(Block { kind, end })
}

fn extra_data(data: &[u8], flags: u64, body: usize) -> Option<u64> {
    let mut p = body;
    vint(data, &mut p)?;
    vint(data, &mut p)?;
    if flags & 1 != 0 {
        vint(data, &mut p)?;
    }
    if flags & 2 != 0 {
        vint(data, &mut p)
    } else {
        Some(0)
    }
}

/// Copies every block with a valid header and complete data.
fn rebuild_rar(data: &[u8]) -> (Vec<u8>, usize) {
    let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
    let mut blocks = Vec::new();
    let mut main = None;
    let mut at = 0;
    while at + 7 < data.len() {
        match rar5_block(data, at) {
            Some(block) if block.end <= data.len() => {
                match block.kind {
                    1 => main = main.or(Some(at..block.end)),
                    2 => blocks.push((true, at..block.end)),
                    _ => {}
                }
                at = block.end;
            }
            _ => at += 1,
        }
    }
    // The old main header points at an index and a record that are gone, so
    // only its archive flags for a solid archive are kept.
    let solid = main
        .and_then(|m| {
            let mut p = m.start + 4;
            vint(data, &mut p)?;
            vint(data, &mut p)?;
            let flags = vint(data, &mut p)?;
            if flags & 1 != 0 {
                vint(data, &mut p)?;
            }
            vint(data, &mut p)
        })
        .map_or(0, |flags| flags & 4);
    let mut push = |body: &[u8]| {
        let mut block = vec![body.len() as u8];
        block.extend(body);
        out.extend(crc32fast::hash(&block).to_le_bytes());
        out.extend(block);
    };
    push(&[1, 0, solid as u8]);
    let count = blocks.len();
    for (_, range) in blocks {
        out.extend(&data[range]);
    }
    let end = [5u8, 0, 0];
    let mut block = vec![end.len() as u8];
    block.extend(end);
    out.extend(crc32fast::hash(&block).to_le_bytes());
    out.extend(block);
    (out, count)
}

/// Writes a new central directory from the local headers.
fn rebuild_zip(data: &[u8]) -> (Vec<u8>, usize) {
    let half = |at: usize| u16::from_le_bytes([data[at], data[at + 1]]);
    let word = |at: usize| u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
    // An intact central record knows sizes that the local one may lack.
    let mut central = std::collections::HashMap::new();
    let mut at = 0;
    while let Some(n) = find(&data[at..], b"PK\x01\x02") {
        let p = at + n;
        at = p + 4;
        if p + 46 <= data.len() {
            let name = p + 46..p + 46 + usize::from(half(p + 28));
            if name.end <= data.len() {
                central.insert(word(p + 42) as usize, p);
            }
        }
    }
    let mut out = Vec::new();
    let mut directory = Vec::new();
    let mut count = 0usize;
    let mut at = 0;
    while let Some(n) = find(&data[at..], b"PK\x03\x04") {
        let p = at + n;
        at = p + 4;
        if p + 30 > data.len() {
            break;
        }
        let flags = half(p + 6);
        let method = half(p + 8);
        let (name_len, extra_len) = (usize::from(half(p + 26)), usize::from(half(p + 28)));
        let start = p + 30 + name_len + extra_len;
        if name_len == 0 || start > data.len() {
            continue;
        }
        let mut crc = word(p + 14);
        let mut packed = word(p + 18) as usize;
        let mut size = word(p + 22);
        let known = central.get(&p).copied().filter(|c| {
            data[c + 46..c + 46 + usize::from(half(c + 28))] == data[p + 30..p + 30 + name_len]
        });
        if flags & 8 != 0 || known.is_some() {
            if let Some(c) = known {
                crc = word(c + 16);
                packed = word(c + 20) as usize;
                size = word(c + 24);
            } else {
                // The sizes follow the data; look for a record that agrees.
                let mut q = start;
                let descriptor = loop {
                    let Some(n) = find(&data[q..], b"PK\x07\x08") else {
                        break None;
                    };
                    let d = q + n;
                    if d + 16 <= data.len() && word(d + 8) as usize == d - start {
                        break Some(d);
                    }
                    q = d + 4;
                };
                let Some(d) = descriptor else {
                    continue;
                };
                crc = word(d + 4);
                packed = d - start;
                size = word(d + 12);
            }
        }
        // Zip64 sizes and incomplete data cannot be taken over.
        if packed == 0xffff_ffff || start + packed > data.len() {
            continue;
        }
        let offset = out.len() as u32;
        let mut local = data[p..start].to_vec();
        local[6..8].copy_from_slice(&(flags & !8).to_le_bytes());
        local[14..18].copy_from_slice(&crc.to_le_bytes());
        local[18..22].copy_from_slice(&(packed as u32).to_le_bytes());
        local[22..26].copy_from_slice(&size.to_le_bytes());
        out.extend(&local);
        out.extend(&data[start..start + packed]);
        let name = &data[p + 30..p + 30 + name_len];
        directory.extend(b"PK\x01\x02");
        directory.extend(known.map_or([20, 0], |c| [data[c + 4], data[c + 5]]));
        directory.extend(half(p + 4).to_le_bytes());
        directory.extend((flags & !8).to_le_bytes());
        directory.extend(method.to_le_bytes());
        directory.extend(&data[p + 10..p + 14]);
        directory.extend(crc.to_le_bytes());
        directory.extend((packed as u32).to_le_bytes());
        directory.extend(size.to_le_bytes());
        directory.extend((name_len as u16).to_le_bytes());
        directory.extend((extra_len as u16).to_le_bytes());
        directory.extend([0; 6]);
        let attributes = known.map_or(if name.ends_with(b"/") { 0x10 } else { 0x20 }, |c| {
            word(c + 38)
        });
        directory.extend(attributes.to_le_bytes());
        directory.extend(offset.to_le_bytes());
        directory.extend(name);
        directory.extend(&data[p + 30 + name_len..start]);
        count += 1;
        at = start + packed;
    }
    let start = out.len() as u32;
    let entries = (count.min(65_535) as u16).to_le_bytes();
    out.extend(&directory);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(entries);
    out.extend(entries);
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    (out, count)
}

/// Text for the outcome, for the message window and the command line.
pub fn describe(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Intact => tr("Tidak ada kerusakan", "No damage was found").into(),
        Outcome::Fixed(files) => {
            let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
            format!("{}: {}", tr("Diperbaiki", "Repaired"), names.join(", "))
        }
        Outcome::Rebuilt { file, members } => format!(
            "{}: {} ({} {})",
            tr("Arsip dibangun ulang", "Archive rebuilt"),
            file.display(),
            util::group(*members as u64),
            tr("file", "files")
        ),
    }
}
