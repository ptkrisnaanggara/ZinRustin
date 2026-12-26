//! Reading ZIP.

use super::{clean_name, feed, pump, Sink};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::i18n::tr;
use crate::model::{Entry, Format, Info, Link, Listing, Times};
use crate::util::{self, NANOS};
use crate::volumes::{self, Joined, Kind, Set, Stream};
use std::fs;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::RwLock;
use zip::read::HasZipMetadata;
use zip::{CompressionMethod, ZipArchive};

pub type Archive = ZipArchive<Box<dyn Stream>>;

/// Code page for names stored without one; empty means automatic.
static NAME_ENCODING: RwLock<String> = RwLock::new(String::new());
pub fn set_name_encoding(label: &str) {
    *NAME_ENCODING.write().unwrap() = label.to_string();
}

/// Decodes a name of unknown encoding.
pub fn decode_name(raw: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(raw) {
        return text.to_string();
    }
    let label = NAME_ENCODING.read().unwrap().clone();
    if let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes()) {
        return encoding.decode(raw).0.into_owned();
    }
    rars::filename::LegacyNameEncoding::Cp437
        .decode(raw)
        .unwrap_or_else(|_| String::from_utf8_lossy(raw).into_owned())
}

/// A stream whose end has been replaced.
struct Patched {
    base: Joined,
    keep: u64,
    tail: Cursor<Vec<u8>>,
    pos: u64,
}
impl Read for Patched {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = if self.pos < self.keep {
            let want = buf.len().min((self.keep - self.pos) as usize);
            self.base.seek(SeekFrom::Start(self.pos))?;
            self.base.read(&mut buf[..want])?
        } else {
            self.tail.set_position(self.pos - self.keep);
            self.tail.read(buf)?
        };
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Patched {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let len = self.keep + self.tail.get_ref().len() as u64;
        let target = match pos {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => len.checked_add_signed(n),
        };
        self.pos = target.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}

/// Offsets in a spanned ZIP count from the start of a volume. This rewrites
/// the central directory as if the volumes were one file.
fn join_span(set: &Set) -> Result<Box<dyn Stream>> {
    let bad = |what: &str| Error::corrupt(format!("ZIP: {what}"));
    let mut starts = Vec::new();
    let mut total = 0;
    for part in &set.parts {
        starts.push(total);
        total += fs::metadata(part)?.len();
    }
    let mut file = Joined::open(&set.parts)?;
    let tail_len = total.min(66_000);
    file.seek(SeekFrom::Start(total - tail_len))?;
    let mut tail = vec![0; tail_len as usize];
    file.read_exact(&mut tail)?;
    let end = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .filter(|at| at + 22 <= tail.len())
        .ok_or_else(|| bad("no end record"))?;
    let u16_at = |d: &[u8], at: usize| u16::from_le_bytes([d[at], d[at + 1]]);
    let u32_at = |d: &[u8], at: usize| u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
    let mut record = tail[end..].to_vec();
    let last_disk = usize::from(u16_at(&record, 4));
    let disk = usize::from(u16_at(&record, 6));
    let size = u64::from(u32_at(&record, 12));
    let offset = u64::from(u32_at(&record, 16));
    if last_disk + 1 != set.parts.len() || disk >= starts.len() {
        return Err(Error::MissingVolume(format!(
            "{} ({} / {})",
            crate::ctx::display(set.parts.last().expect("a set has parts")),
            set.parts.len(),
            last_disk + 1
        )));
    }
    let directory = starts[disk] + offset;
    if directory + size > total || total > u64::from(u32::MAX) {
        return Err(bad("spanned archives over 4 GB are not supported"));
    }
    file.seek(SeekFrom::Start(directory))?;
    let mut central = vec![0; size as usize];
    file.read_exact(&mut central)?;
    let mut at = 0;
    while at + 46 <= central.len() && central[at..].starts_with(b"PK\x01\x02") {
        let disk = usize::from(u16_at(&central, at + 34));
        let local = u64::from(u32_at(&central, at + 42));
        let start = *starts.get(disk).ok_or_else(|| bad("volume number"))?;
        central[at + 34..at + 36].fill(0);
        central[at + 42..at + 46].copy_from_slice(&((start + local) as u32).to_le_bytes());
        at += 46
            + usize::from(u16_at(&central, at + 28))
            + usize::from(u16_at(&central, at + 30))
            + usize::from(u16_at(&central, at + 32));
    }
    let entries = record[10..12].to_vec();
    record[4..8].fill(0);
    record[8..10].copy_from_slice(&entries);
    record[16..20].copy_from_slice(&(directory as u32).to_le_bytes());
    central.extend_from_slice(&record);
    Ok(Box::new(Patched {
        base: file,
        keep: directory,
        tail: Cursor::new(central),
        pos: 0,
    }))
}

pub fn open(set: &Set) -> Result<Archive> {
    let stream = if set.kind == Kind::ZipSpan {
        join_span(set)?
    } else {
        volumes::open(set)?
    };
    Ok(ZipArchive::new(stream)?)
}

pub fn method_name(method: CompressionMethod) -> &'static str {
    match method {
        CompressionMethod::Stored => "Store",
        CompressionMethod::Deflated => "Deflate",
        CompressionMethod::Deflate64 => "Deflate64",
        CompressionMethod::Bzip2 => "BZip2",
        CompressionMethod::Lzma => "LZMA",
        CompressionMethod::Zstd => "Zstandard",
        CompressionMethod::Xz => "XZ",
        CompressionMethod::Ppmd => "PPMd",
        CompressionMethod::Shrink => "Shrink",
        CompressionMethod::Reduce(_) => "Reduce",
        CompressionMethod::Implode => "Implode",
        _ => "?",
    }
}

/// Exact times from the Unix and NTFS extra fields.
fn extra_times(extra: &[u8], times: &mut Times) {
    let mut at = 0;
    while at + 4 <= extra.len() {
        let id = u16::from_le_bytes([extra[at], extra[at + 1]]);
        let len = usize::from(u16::from_le_bytes([extra[at + 2], extra[at + 3]]));
        let Some(data) = extra.get(at + 4..at + 4 + len) else {
            return;
        };
        match id {
            0x5455 if !data.is_empty() => {
                let mut values = data[1..]
                    .chunks_exact(4)
                    .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .map(|t| Some(i128::from(t) * NANOS));
                let (m, a, c) = (data[0] & 1 != 0, data[0] & 2 != 0, data[0] & 4 != 0);
                if m {
                    // The finer NTFS time wins when both are there.
                    times.modified = match (values.next().flatten(), times.modified) {
                        (Some(t), Some(old)) if old.div_euclid(NANOS) == t / NANOS => Some(old),
                        (Some(t), _) => Some(t),
                        (None, old) => old,
                    };
                }
                if a {
                    times.accessed = values.next().flatten().or(times.accessed);
                }
                if c {
                    times.created = values.next().flatten().or(times.created);
                }
            }
            0x000a if data.len() >= 32 => {
                let value = |n: usize| {
                    util::from_filetime(u64::from_le_bytes(
                        data[8 + n * 8..16 + n * 8].try_into().expect("eight bytes"),
                    ))
                };
                times.modified = value(0).or(times.modified);
                times.accessed = value(1);
                times.created = value(2);
            }
            _ => {}
        }
        at += 4 + len;
    }
}

/// All members, in the order of the central directory.
pub fn entries(archive: &mut Archive) -> Result<Vec<Entry>> {
    let mut out = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let mut file = archive.by_index_raw(index)?;
        let raw = file.name_raw().to_vec();
        let system = file.version_made_by().0;
        let _ = system;
        let unix = file.unix_mode();
        let from_unix = matches!(file.system(), zip::System::Unix);
        let mut name = decode_name(&raw);
        // Some Windows programs store the wrong separator.
        if !name.contains('/') && !from_unix {
            name = name.replace('\\', "/");
        }
        let is_dir = file.is_dir() || name.ends_with('/');
        let mut times = Times {
            modified: file.last_modified().and_then(|t| {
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
        };
        if let Some(extra) = file.extra_data() {
            extra_times(&extra, &mut times);
        }
        let link = if file.is_symlink() && !file.encrypted() && file.size() < 1 << 16 {
            Some(Link::Symlink(String::new()))
        } else {
            None
        };
        let attrs = file.external_attributes() & 0xffff;
        let comment = decode_name(file.comment_raw());
        out.push(Entry {
            index,
            name: clean_name(&name),
            is_dir,
            size: file.size(),
            packed: Some(file.compressed_size()),
            times,
            crc: Some(file.crc32()),
            method: match (file.encrypted(), file.compression()) {
                (true, m) if file.get_metadata().aes_settings().is_some() => {
                    format!("{} AES", method_name(m))
                }
                (true, m) => format!("{} ZipCrypto", method_name(m)),
                (false, m) => method_name(m).into(),
            },
            encrypted: file.encrypted(),
            mode: unix.filter(|_| from_unix).map(|m| m & 0o7777),
            attrs: (!from_unix).then_some(attrs),
            link,
            host: if from_unix { "Unix" } else { "Windows" },
            comment: (!comment.is_empty()).then_some(comment),
        });
        // Reading to the end keeps the library from doing it on drop.
        let _ = file.read(&mut []);
    }
    for entry in &mut out {
        if entry.link.is_some() {
            let mut target = String::new();
            let read = archive
                .by_index(entry.index)
                .map_err(Error::from)
                .and_then(|mut f| Ok(f.read_to_string(&mut target)?));
            entry.link = read.is_ok().then_some(Link::Symlink(target));
        }
    }
    Ok(out)
}

pub fn list(set: &Set) -> Result<Listing> {
    let mut archive = open(set)?;
    let mut info = Info::new(Format::Zip);
    let comment = decode_name(archive.comment());
    info.comment = (!comment.is_empty()).then_some(comment);
    let entries = entries(&mut archive)?;
    info.encrypted = entries.iter().any(|e| e.encrypted);
    Ok(Listing { info, entries })
}

pub fn read(set: &Set, password: Option<&str>, sink: &mut dyn Sink, ctx: &Arc<Ctx>) -> Result<()> {
    let mut archive = open(set)?;
    for entry in entries(&mut archive)? {
        let go_on = feed(sink, &entry, ctx, |out| {
            if entry.is_dir {
                return Ok(());
            }
            let options = zip::read::ZipReadOptions::new().password(if entry.encrypted {
                Some(password.ok_or(Error::Password(false))?.as_bytes())
            } else {
                None
            });
            let mut file = archive.by_index_with_options(entry.index, options)?;
            match pump(&mut file, out, ctx) {
                // The old encryption notices most wrong passwords only here.
                Err(Error::Corrupt(_)) if entry.encrypted => Err(Error::Password(true)),
                Err(Error::Io(e)) if e.kind() == io::ErrorKind::Other => {
                    Err(Error::Corrupt(e.to_string()))
                }
                Err(Error::Corrupt(what)) if what.contains("checksum") => Err(Error::Corrupt(
                    tr("checksum tidak cocok", "the checksum does not match").into(),
                )),
                other => other,
            }
        })?;
        if !go_on {
            break;
        }
    }
    Ok(())
}
