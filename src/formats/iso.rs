//! Reading ISO 9660 images, with Joliet and Rock Ridge names.

use super::{feed, pump, Sink};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::model::{Entry, Format, Info, Link, Listing, Times};
use crate::util::NANOS;
use crate::volumes::{self, Set, Stream};
use std::collections::HashSet;
use std::io::{Read, SeekFrom};
use std::sync::Arc;

const SECTOR: u64 = 2048;
const MAX_ENTRIES: usize = 2_000_000;

struct Image {
    file: Box<dyn Stream>,
    len: u64,
    block: u64,
    joliet: bool,
    /// Bytes to skip in Rock Ridge areas; `None` without Rock Ridge.
    rock: Option<usize>,
}

struct Node {
    entry: Entry,
    /// Start and length of each piece.
    extents: Vec<(u64, u64)>,
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn time(d: &[u8]) -> Option<i128> {
    let date = chrono::NaiveDate::from_ymd_opt(1900 + i32::from(d[0]), d[1].into(), d[2].into())?
        .and_hms_opt(d[3].into(), d[4].into(), u32::from(d[5]).min(59))?;
    // The zone is counted in quarters of an hour.
    let zone = i64::from(d[6] as i8) * 900;
    Some(i128::from(date.and_utc().timestamp() - zone) * NANOS)
}

#[derive(Default)]
struct Rock {
    name: Option<String>,
    mode: Option<u32>,
    target: Option<String>,
    child: Option<u32>,
    relocated: bool,
}

impl Image {
    fn at(&mut self, offset: u64, len: u64) -> Result<Vec<u8>> {
        if offset.checked_add(len).is_none_or(|end| end > self.len) {
            return Err(Error::corrupt("ISO: end of image"));
        }
        self.file.seek(SeekFrom::Start(offset))?;
        let mut data = vec![0; len as usize];
        self.file.read_exact(&mut data)?;
        Ok(data)
    }

    fn rock(&mut self, area: &[u8]) -> Result<Rock> {
        let mut out = Rock::default();
        let mut area = area.to_vec();
        let mut target = String::new();
        let mut joined = true;
        for _ in 0..64 {
            let mut at = 0;
            let mut next = None;
            while at + 4 <= area.len() {
                let len = usize::from(area[at + 2]);
                if len < 4 || at + len > area.len() {
                    break;
                }
                let d = &area[at..at + len];
                match &d[..2] {
                    b"NM" if len > 5 && d[4] & 6 == 0 => {
                        let part = String::from_utf8_lossy(&d[5..]).into_owned();
                        out.name.get_or_insert_with(String::new).push_str(&part);
                    }
                    b"PX" if len >= 12 => out.mode = Some(u32_at(d, 4)),
                    b"SL" if len > 5 => {
                        let mut c = 5;
                        while c + 2 <= d.len() {
                            let (flags, n) = (d[c], usize::from(d[c + 1]));
                            let text = d.get(c + 2..c + 2 + n).unwrap_or_default();
                            if !joined && !target.ends_with('/') {
                                target.push('/');
                            }
                            match flags & 0x0e {
                                2 => target.push('.'),
                                4 => target.push_str(".."),
                                8 => target.push('/'),
                                _ => target.push_str(&String::from_utf8_lossy(text)),
                            }
                            joined = flags & 1 != 0;
                            c += 2 + n;
                        }
                        out.target = Some(target.clone());
                    }
                    b"CL" if len >= 12 => out.child = Some(u32_at(d, 4)),
                    b"RE" => out.relocated = true,
                    b"CE" if len >= 28 => {
                        next = Some((u32_at(d, 4), u32_at(d, 12), u32_at(d, 20)));
                    }
                    b"ST" => break,
                    _ => {}
                }
                at += len;
            }
            let Some((block, offset, len)) = next else {
                break;
            };
            area = self.at(
                u64::from(block) * self.block + u64::from(offset),
                u64::from(len).min(1 << 16),
            )?;
        }
        Ok(out)
    }

    fn walk(&mut self, root: (u64, u64)) -> Result<Vec<Node>> {
        let mut out: Vec<Node> = Vec::new();
        let mut seen = HashSet::new();
        let mut todo = vec![(String::new(), root)];
        while let Some((parent, (start, len))) = todo.pop() {
            if !seen.insert(start) {
                continue;
            }
            let data = self.at(start, len.min(256 << 20))?;
            let mut at = 0;
            let mut more = false;
            while at < data.len() {
                let size = usize::from(data[at]);
                if size == 0 {
                    // Records do not cross sectors.
                    at = (at / SECTOR as usize + 1) * SECTOR as usize;
                    continue;
                }
                if size < 34 || at + size > data.len() {
                    return Err(Error::corrupt("ISO: directory record"));
                }
                let r = data[at..at + size].to_vec();
                at += size;
                let n = usize::from(r[32]);
                if 33 + n > r.len() {
                    return Err(Error::corrupt("ISO: directory record"));
                }
                let id = &r[33..33 + n];
                if id == [0] || id == [1] {
                    continue;
                }
                let mut name = if self.joliet {
                    let units: Vec<u16> = id
                        .chunks_exact(2)
                        .map(|c| u16::from_be_bytes([c[0], c[1]]))
                        .collect();
                    String::from_utf16_lossy(&units)
                } else {
                    String::from_utf8_lossy(id).into_owned()
                };
                if let Some((stem, version)) = name.rsplit_once(';') {
                    if version.bytes().all(|b| b.is_ascii_digit()) {
                        name = stem.trim_end_matches('.').to_string();
                    }
                }
                let mut rock = Rock::default();
                if let Some(skip) = self.rock {
                    let area = r.get(33 + n + (n + 1) % 2 + skip..).unwrap_or_default();
                    rock = self.rock(area)?;
                    if rock.relocated {
                        continue;
                    }
                    if let Some(own) = rock.name.take() {
                        name = own;
                    }
                }
                let flags = r[25];
                let mut is_dir = flags & 2 != 0;
                let extent = (
                    (u64::from(u32_at(&r, 2)) + u64::from(r[1])) * self.block,
                    u64::from(u32_at(&r, 10)),
                );
                let full = if parent.is_empty() {
                    name.replace('/', "_")
                } else {
                    format!("{parent}/{}", name.replace('/', "_"))
                };
                // Files over 4 GB continue in the next records.
                if more {
                    if let Some(last) = out.last_mut() {
                        last.entry.size += extent.1;
                        last.extents.push(extent);
                    }
                    more = flags & 0x80 != 0;
                    continue;
                }
                more = flags & 0x80 != 0;
                if let Some(block) = rock.child {
                    // A deep folder that was moved up; its size is in its own
                    // first record.
                    let start = u64::from(block) * self.block;
                    let own = self.at(start, 34)?;
                    todo.push((full.clone(), (start, u64::from(u32_at(&own, 10)))));
                    is_dir = true;
                } else if is_dir {
                    todo.push((full.clone(), extent));
                }
                if out.len() >= MAX_ENTRIES {
                    return Err(Error::corrupt("ISO: too many files"));
                }
                out.push(Node {
                    entry: Entry {
                        name: full,
                        is_dir,
                        size: if is_dir { 0 } else { extent.1 },
                        packed: Some(if is_dir { 0 } else { extent.1 }),
                        times: Times {
                            modified: time(&r[18..25]),
                            ..Times::default()
                        },
                        mode: rock.mode.map(|m| m & 0o7777),
                        link: rock.target.map(Link::Symlink),
                        host: "ISO",
                        ..Entry::default()
                    },
                    extents: vec![extent],
                });
            }
        }
        out.sort_by(|a, b| a.entry.name.cmp(&b.entry.name));
        for (index, node) in out.iter_mut().enumerate() {
            node.entry.index = index;
        }
        Ok(out)
    }
}

fn open(set: &Set) -> Result<(Image, Vec<Node>, Option<String>)> {
    let mut file = volumes::open(set)?;
    let len = file.seek(SeekFrom::End(0))?;
    let mut image = Image {
        file,
        len,
        block: SECTOR,
        joliet: false,
        rock: None,
    };
    let mut primary = None;
    let mut joliet = None;
    for sector in 16..80 {
        let d = image.at(sector * SECTOR, SECTOR)?;
        if &d[1..6] != b"CD001" {
            break;
        }
        let root =
            |d: &[u8], block: u64| (u64::from(u32_at(d, 158)) * block, u64::from(u32_at(d, 166)));
        let block = u64::from(u16::from_le_bytes([d[128], d[129]])).max(512);
        match d[0] {
            1 if primary.is_none() => {
                let label = String::from_utf8_lossy(&d[40..72]).trim().to_string();
                primary = Some((root(&d, block), block, label));
            }
            2 if matches!(&d[88..91], b"%/@" | b"%/C" | b"%/E") => {
                joliet = Some((root(&d, block), block));
            }
            255 => break,
            _ => {}
        }
    }
    let (root, block, label) = primary.ok_or_else(|| Error::corrupt("ISO"))?;
    image.block = block;
    // Rock Ridge announces itself in the first record of the root folder.
    let head = image.at(root.0, root.1.min(SECTOR))?;
    let own = usize::from(head[0]);
    if own > 34 {
        let area = head[34..own].to_vec();
        if area.len() >= 7 && &area[..2] == b"SP" {
            image.rock = Some(usize::from(area[6]));
        } else if area.len() >= 21 && &area[14..16] == b"SP" {
            image.rock = Some(14);
        }
    }
    let mut root = root;
    if let (None, Some((other, block))) = (image.rock, joliet) {
        root = other;
        image.block = block;
        image.joliet = true;
    }
    let nodes = image.walk(root)?;
    Ok((image, nodes, (!label.is_empty()).then_some(label)))
}

pub fn list(set: &Set) -> Result<Listing> {
    let (image, nodes, label) = open(set)?;
    let mut info = Info::new(Format::Iso);
    info.version = match (image.rock, image.joliet) {
        (Some(_), _) => "ISO 9660 Rock Ridge",
        (_, true) => "ISO 9660 Joliet",
        _ => "ISO 9660",
    }
    .into();
    if let Some(label) = label {
        info.version = format!("{} ({label})", info.version);
    }
    Ok(Listing {
        info,
        entries: nodes.into_iter().map(|n| n.entry).collect(),
    })
}

pub fn read(set: &Set, sink: &mut dyn Sink, ctx: &Arc<Ctx>) -> Result<()> {
    let (mut image, nodes, _) = open(set)?;
    for node in nodes {
        let go_on = feed(sink, &node.entry, ctx, |out| {
            if node.entry.is_dir || node.entry.link.is_some() {
                return Ok(());
            }
            for (start, len) in &node.extents {
                if start.saturating_add(*len) > image.len {
                    return Err(Error::corrupt("ISO: end of image"));
                }
                image.file.seek(SeekFrom::Start(*start))?;
                pump(&mut (&mut image.file).take(*len), out, ctx)?;
            }
            Ok(())
        })?;
        if !go_on {
            break;
        }
    }
    Ok(())
}
