//! Reading RAR, through the `rars` library.

use super::{Sink, Want};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::i18n::tr;
use crate::model::{Entry, Format, Info, Link, Listing, Times};
use crate::util::{self, NANOS};
use crate::volumes::{self, Kind, Set};
use rars::rar50::Block;
use rars::{
    Archive, ArchiveMember, ArchiveMemberDetail, ArchiveReadOptions, ArchiveReader,
    ExtractionDecision, ExtractionErrorAction, FileTimestamp,
};
use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::Arc;

pub fn open(set: &Set, password: Option<&str>) -> Result<Vec<Archive>> {
    let options = ArchiveReadOptions::with_optional_password(password.map(str::as_bytes));
    let mut out = Vec::new();
    for part in &set.parts {
        let one = Set {
            kind: Kind::Single,
            parts: vec![part.clone()],
        };
        let stream = volumes::open(&one)
            .map_err(|_| Error::MissingVolume(part.to_string_lossy().into_owned()))?;
        out.push(ArchiveReader::read_reader_with_options(stream, options)?);
    }
    Ok(out)
}

/// Volumes named in the headers but not found on disk.
fn check_volumes(archives: &[Archive], set: &Set) -> Result<()> {
    let first = archives.first().and_then(|a| a.members().next());
    let last = archives.last().and_then(|a| a.members().last());
    let name = |n: usize| {
        let path = set.parts.last().expect("a set has parts");
        let shown = crate::ctx::display(path);
        match volumes::split_part(&shown) {
            Some((stem, number, width, ext)) => {
                format!("{stem}{:0width$}{ext}", number as usize + n)
            }
            None => shown,
        }
    };
    if first.is_some_and(|m| m.meta.is_split_before) {
        return Err(Error::MissingVolume(
            tr("volume pertama", "the first volume").into(),
        ));
    }
    if last.is_some_and(|m| m.meta.is_split_after) {
        return Err(Error::MissingVolume(name(1)));
    }
    Ok(())
}

fn times(member: &ArchiveMember) -> Times {
    let convert = |t: Option<FileTimestamp>| t.map(FileTimestamp::unix_nanoseconds);
    let mut out = Times::default();
    if let Ok(Some(full)) = member.file_times() {
        out.modified = convert(full.modified);
        out.created = convert(full.created);
        out.accessed = convert(full.accessed);
    }
    if out.modified.is_none() {
        out.modified = match member.meta.family {
            rars::ArchiveFamily::Rar50Plus => member.meta.file_time.map(|t| {
                let nanos = member.meta.mtime_refinement.map_or(0, |r| r.nanoseconds);
                i128::from(t) * NANOS + i128::from(nanos)
            }),
            _ => member.meta.file_time.and_then(util::from_dos),
        };
    }
    out
}

fn dictionary(info: u64) -> String {
    // Version 1 (RAR 7) has five bits of size and a fraction in 1/32 steps.
    let (power, fraction) = if info & 0x3f == 0 {
        (info >> 10 & 15, 0)
    } else {
        (info >> 10 & 31, info >> 15 & 31)
    };
    let size = (128u64 * 1024) << power;
    let size = size + size / 32 * fraction;
    match size {
        s if s >= 1 << 30 => format!("{}g", s >> 30),
        s if s >= 1 << 20 => format!("{}m", s >> 20),
        s => format!("{}k", s >> 10),
    }
}

fn entry(index: usize, member: &ArchiveMember) -> Entry {
    let meta = &member.meta;
    let modern = meta.family == rars::ArchiveFamily::Rar50Plus;
    let raw = member
        .decoded_name(None)
        .unwrap_or_else(|_| meta.name.clone().into());
    let mut name = if modern || member.name_is_unicode() {
        String::from_utf8_lossy(&raw).into_owned()
    } else {
        super::zip::decode_name(&raw)
    };
    if !modern {
        name = name.replace('\\', "/");
    }
    let unix = meta.attr_source() == rars::AttrSource::Unix;
    let mut link = None;
    let (method, crc) = match &member.detail {
        ArchiveMemberDetail::Rar50Plus {
            compression_info,
            crc32,
            redirection,
            ..
        } => {
            if let Some(r) = redirection {
                let target = String::from_utf8_lossy(&r.target_name).into_owned();
                link = match r.redirection_type {
                    // Windows links and junctions carry a device prefix.
                    1..=3 => Some(Link::Symlink(
                        target
                            .trim_start_matches("/??/")
                            .trim_start_matches("\\??\\")
                            .into(),
                    )),
                    4 => Some(Link::Hard(target)),
                    5 => Some(Link::Copy(target)),
                    _ => None,
                };
            }
            let method = compression_info >> 7 & 7;
            let text = if meta.is_directory || link.is_some() {
                String::new()
            } else if method == 0 {
                "m0".into()
            } else {
                format!("m{method}:{}", dictionary(*compression_info))
            };
            (text, *crc32)
        }
        ArchiveMemberDetail::Rar15To40 { method, crc32, .. } => {
            if member.is_legacy_unix_symlink() {
                link = Some(Link::Symlink(String::new()));
            }
            (format!("m{}", method.saturating_sub(0x30)), Some(*crc32))
        }
        ArchiveMemberDetail::Rar13 { method, .. } => (format!("m{method}"), None),
        _ => (String::new(), None),
    };
    Entry {
        index,
        name: super::clean_name(&name),
        is_dir: meta.is_directory,
        size: if link.is_some() && meta.packed_size == 0 {
            0
        } else {
            meta.unpacked_size
        },
        packed: Some(meta.packed_size),
        times: times(member),
        crc: crc.filter(|_| !meta.is_directory),
        method,
        encrypted: meta.is_encrypted,
        mode: unix.then_some(meta.file_attr as u32 & 0o7777),
        attrs: (!unix).then_some(meta.file_attr as u32),
        link,
        host: if unix { "Unix" } else { "Windows" },
        comment: None,
    }
}

fn entries(archives: &[Archive]) -> Result<Vec<Entry>> {
    // A set without its first volume still lists what begins later on.
    let skip = archives
        .iter()
        .position(|a| a.members().next().is_some_and(|m| !m.meta.is_split_before))
        .unwrap_or(0);
    Ok(
        rars::volume_members(&archives[skip.min(archives.len() - 1)..])
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(index, member)| entry(index, member))
            .collect(),
    )
}

pub fn info(archives: &[Archive], password: Option<&str>) -> Info {
    let first = &archives[0];
    let mut info = Info::new(Format::Rar);
    match first {
        Archive::Rar50Plus(a) => {
            let seven = a.files().any(|f| f.compression_info & 0x3f == 1);
            info.version = if seven { "RAR 7.0" } else { "RAR 5.0" }.into();
            info.solid = a.main.is_solid();
            info.locked = a.main.is_locked();
            info.names_encrypted = a.main.encrypted_headers;
            for block in &a.blocks {
                if let Block::Service(service) = block {
                    if let Ok(Some(record)) = service.recovery_record() {
                        info.recovery = Some(record.percent);
                    }
                }
            }
            if info.recovery.is_none() && a.main.has_recovery_record() {
                info.recovery = Some(0);
            }
        }
        Archive::Rar15To40(a) => {
            info.version = "RAR 4.x".into();
            info.solid = a.main.is_solid();
            info.locked = a.main.flags & 4 != 0;
            info.names_encrypted = a.main.has_encrypted_headers();
            info.recovery = a.main.has_recovery_record().then_some(0);
        }
        _ => info.version = "RAR 1.4".into(),
    }
    info.comment = first
        .comment(password.map(str::as_bytes))
        .ok()
        .flatten()
        .map(|c| {
            super::zip::decode_name(&c)
                .trim_end_matches('\0')
                .to_string()
        })
        .filter(|c| !c.is_empty());
    info
}

pub fn list(set: &Set, password: Option<&str>) -> Result<Listing> {
    let archives = open(set, password)?;
    let mut info = info(&archives, password);
    let entries = entries(&archives)?;
    info.encrypted = info.names_encrypted || entries.iter().any(|e| e.encrypted);
    Ok(Listing { info, entries })
}

type Slot = Rc<RefCell<Option<Box<dyn Write>>>>;

/// Writes into the slot, so that the file can be closed from outside.
struct SlotWriter {
    slot: Slot,
    failure: Rc<RefCell<Option<Error>>>,
    ctx: Arc<Ctx>,
}
impl Write for SlotWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut slot = self.slot.borrow_mut();
        let result = match slot.as_mut() {
            Some(writer) => writer.write(buf).map_err(Error::from).and_then(|n| {
                self.ctx.advance(n as u64)?;
                Ok(n)
            }),
            None => return Ok(buf.len()),
        };
        result.map_err(|e| {
            let text = e.to_string();
            *self.failure.borrow_mut() = Some(e);
            io::Error::other(text)
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Follows the library through the members and talks to the sink.
struct Drive<'a> {
    sink: &'a mut dyn Sink,
    entries: &'a [Entry],
    ctx: &'a Arc<Ctx>,
    slot: Slot,
    failure: Rc<RefCell<Option<Error>>>,
    next: usize,
    open: Option<usize>,
    stopped: bool,
}

impl Drive<'_> {
    fn fail(&self, error: Error) -> rars::Error {
        *self.failure.borrow_mut() = Some(error);
        rars::Error::WriterFailure("stopped")
    }
    fn finish(&mut self, result: Result<()>) -> Result<()> {
        let writer = self.slot.borrow_mut().take();
        let Some(index) = self.open.take() else {
            return result;
        };
        let flushed = writer.map_or(Ok(()), |mut w| w.flush().map_err(Error::from));
        self.sink.done(&self.entries[index], result.and(flushed))
    }
    /// Begins the next member and says whether its data is wanted.
    fn begin(&mut self) -> Result<Option<SlotWriter>> {
        self.finish(Ok(()))?;
        self.ctx.check()?;
        let Some(entry) = self.entries.get(self.next) else {
            return Ok(None);
        };
        self.next += 1;
        if self.stopped {
            return Ok(None);
        }
        match self.sink.want(entry)? {
            Want::Stop => {
                self.stopped = true;
                Ok(None)
            }
            Want::Skip => Ok(None),
            Want::Write(writer) => {
                self.ctx.file(&entry.name, entry.size);
                *self.slot.borrow_mut() = Some(writer);
                self.open = Some(entry.index);
                Ok(Some(SlotWriter {
                    slot: self.slot.clone(),
                    failure: self.failure.clone(),
                    ctx: self.ctx.clone(),
                }))
            }
        }
    }
}

fn wrong_password(error: Error, entry: Option<&Entry>) -> Error {
    match error {
        // Old RAR versions cannot tell a wrong password from damage.
        Error::Corrupt(_) if entry.is_some_and(|e| e.encrypted) => Error::Password(true),
        other => other,
    }
}

pub fn read(set: &Set, password: Option<&str>, sink: &mut dyn Sink, ctx: &Arc<Ctx>) -> Result<()> {
    let archives = open(set, password)?;
    let entries = entries(&archives)?;
    if set.parts.len() > 1
        || archives[0]
            .members()
            .any(|m| m.meta.is_split_after || m.meta.is_split_before)
    {
        check_volumes(&archives, set)?;
    }
    let cancel = rars::ReadCancellation::new();
    let mut options = ArchiveReadOptions::with_optional_password(password.map(str::as_bytes));
    options.cancellation = Some(&cancel);
    let failure = Rc::new(RefCell::new(None));
    let drive = RefCell::new(Drive {
        sink,
        entries: &entries,
        ctx,
        slot: Rc::default(),
        failure: failure.clone(),
        next: 0,
        open: None,
        stopped: false,
    });

    let outcome = if archives.len() == 1 {
        let solid = info(&archives, password).solid;
        archives[0]
            .extract_with_control_and_errors(
                options,
                |member| {
                    let mut drive = drive.borrow_mut();
                    let writer = drive.begin().map_err(|e| drive.fail(e))?;
                    if drive.stopped {
                        return Ok(ExtractionDecision::Stop);
                    }
                    Ok(match writer {
                        Some(w) if !member.meta.is_directory && !member.meta.is_redirection => {
                            ExtractionDecision::Extract(Box::new(w))
                        }
                        None if solid
                            && !member.meta.is_directory
                            && !member.meta.is_redirection =>
                        {
                            ExtractionDecision::Extract(Box::new(io::sink()))
                        }
                        _ => ExtractionDecision::Skip,
                    })
                },
                |_, error| {
                    let mut drive = drive.borrow_mut();
                    let mine = drive.failure.borrow_mut().take();
                    let entry = drive.open.map(|i| &entries[i]);
                    let error = mine.unwrap_or_else(|| wrong_password(error.clone().into(), entry));
                    match drive.finish(Err(error)) {
                        Ok(()) => Ok(ExtractionErrorAction::Continue),
                        Err(e) => {
                            drive.fail(e);
                            Ok(ExtractionErrorAction::Abort)
                        }
                    }
                },
            )
            .map(|_| ())
    } else {
        // Every member of a volume set reports either as data or as a link,
        // and always in order.
        rars::extract_volumes_with_links(
            &archives,
            options,
            |_| {
                let mut drive = drive.borrow_mut();
                let writer = drive.begin().map_err(|e| drive.fail(e))?;
                Ok(match writer {
                    Some(w) => Box::new(w) as Box<dyn Write>,
                    None => Box::new(io::sink()),
                })
            },
            |_, _| {
                let mut drive = drive.borrow_mut();
                drive.begin().map(|_| ()).map_err(|e| drive.fail(e))
            },
        )
    };
    let mut drive = drive.into_inner();
    if ctx.is_cancelled() {
        let _ = drive.finish(Err(Error::Cancelled));
        return Err(Error::Cancelled);
    }
    match outcome {
        Ok(()) => drive.finish(Ok(())),
        Err(e) => {
            let mine = failure.borrow_mut().take();
            let entry = drive.open.map(|i| &entries[i]);
            let error = mine.unwrap_or_else(|| wrong_password(e.into(), entry));
            if drive.open.is_some() {
                let text = error.to_string();
                let retry = matches!(error, Error::Password(_));
                drive.finish(Err(error))?;
                return Err(if retry {
                    Error::Password(true)
                } else {
                    Error::Corrupt(text)
                });
            }
            Err(error)
        }
    }
}
