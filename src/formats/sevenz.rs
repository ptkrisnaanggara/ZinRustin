//! Reading 7z.

use super::{clean_name, feed, pump, Sink};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::model::{Entry, Format, Info, Link, Listing, Times};
use crate::util;
use crate::volumes::{self, Set, Stream, Window};
use sevenz_rust2::{Archive, BlockDecoder, EncoderMethod, Password};
use std::io::{self, Read, SeekFrom};
use std::sync::Arc;

pub fn open(set: &Set, password: Option<&str>) -> Result<(Archive, Box<dyn Stream>, Password)> {
    let mut source = volumes::open(set)?;
    let mut magic = [0; 2];
    source.read_exact(&mut magic)?;
    source.seek(SeekFrom::Start(0))?;
    if magic != *b"7z" {
        // A self-extracting program of another archiver.
        let mut head = Vec::new();
        (&mut source).take(8 << 20).read_to_end(&mut head)?;
        let start = super::find_7z(&head).ok_or_else(|| Error::corrupt("7z"))? as u64;
        let len = source.seek(SeekFrom::End(0))? - start;
        source = Box::new(Window::new(source, start, len)?);
    }
    let key = password.map_or_else(Password::empty, Password::from);
    let archive = match Archive::read(&mut source, &key) {
        Ok(archive) => archive,
        Err(e) => {
            // With names encrypted a wrong password shows up as broken data.
            return Err(match Error::from(e) {
                Error::Corrupt(_) if password.is_some() => Error::Password(true),
                other => other,
            });
        }
    };
    Ok((archive, source, key))
}

fn is_encrypted(archive: &Archive, block: usize) -> bool {
    archive.blocks[block]
        .coders
        .iter()
        .any(|c| c.encoder_method_id() == EncoderMethod::ID_AES256_SHA256)
}

fn entries(archive: &Archive) -> Vec<Entry> {
    archive
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let block = archive
                .stream_map
                .file_block_index
                .get(index)
                .copied()
                .flatten()
                .filter(|_| file.has_stream);
            let attrs = file.windows_attributes;
            let mode = (file.has_windows_attributes && attrs & 0x8000 != 0).then_some(attrs >> 16);
            let time =
                |has: bool, t: sevenz_rust2::NtTime| util::from_filetime(t.into()).filter(|_| has);
            let is_link = mode.is_some_and(|m| m & 0o170000 == 0o120000);
            let method = block.map_or(String::new(), |b| {
                archive.blocks[b]
                    .coders
                    .iter()
                    .filter_map(|c| EncoderMethod::by_id(c.encoder_method_id()))
                    .map(|m| match m.name() {
                        "AES256_SHA256" => "AES",
                        name => name,
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            Entry {
                index,
                name: clean_name(&file.name),
                is_dir: file.is_directory,
                size: file.size,
                packed: None,
                times: Times {
                    modified: time(file.has_last_modified_date, file.last_modified_date),
                    created: time(file.has_creation_date, file.creation_date),
                    accessed: time(file.has_access_date, file.access_date),
                },
                crc: file.has_crc.then_some(file.crc as u32),
                method,
                encrypted: block.is_some_and(|b| is_encrypted(archive, b)),
                mode: mode.map(|m| m & 0o7777),
                attrs: file.has_windows_attributes.then_some(attrs & 0x7fff),
                link: is_link.then(|| Link::Symlink(String::new())),
                host: if mode.is_some() { "Unix" } else { "Windows" },
                comment: None,
            }
        })
        .collect()
}

pub fn list(set: &Set, password: Option<&str>) -> Result<Listing> {
    let (archive, mut source, key) = open(set, password)?;
    let mut info = Info::new(Format::SevenZ);
    let mut entries = entries(&archive);
    info.solid = archive.is_solid;
    info.encrypted = entries.iter().any(|e| e.encrypted);
    // Only a password makes the header of such an archive readable.
    info.names_encrypted =
        info.encrypted && Archive::read(&mut volumes::open(set)?, &Password::empty()).is_err();
    // A lone member knows how much its block takes.
    for block in 0..archive.blocks.len() {
        let mut members = (0..entries.len())
            .filter(|i| archive.stream_map.file_block_index.get(*i) == Some(&Some(block)))
            .filter(|i| archive.files[*i].has_stream);
        if let (Some(only), None) = (members.next(), members.next()) {
            let packed = archive.files[only].compressed_size;
            entries[only].packed = (packed > 0).then_some(packed);
        }
    }
    let links: Vec<usize> = entries
        .iter()
        .filter(|e| e.link.is_some() && e.size < 1 << 16 && (!e.encrypted || password.is_some()))
        .map(|e| e.index)
        .collect();
    if !links.is_empty() {
        visit(
            &archive,
            &mut source,
            &key,
            |index| links.contains(&index),
            |index, reader| {
                if links.contains(&index) {
                    let mut target = String::new();
                    if reader.read_to_string(&mut target).is_ok() {
                        entries[index].link = Some(Link::Symlink(target));
                    }
                }
                Ok(true)
            },
        )?;
    }
    Ok(Listing { info, entries })
}

/// Decodes the blocks that hold a member `needed` asks for.
fn visit(
    archive: &Archive,
    source: &mut Box<dyn Stream>,
    key: &Password,
    needed: impl Fn(usize) -> bool,
    mut each: impl FnMut(usize, &mut dyn Read) -> Result<bool>,
) -> Result<()> {
    let base = archive.files.as_ptr() as usize;
    let size = std::mem::size_of::<sevenz_rust2::ArchiveEntry>();
    let map = &archive.stream_map.file_block_index;
    let threads = super::stream::threads(0) as u32;
    let mut failed = None;
    for block in 0..archive.blocks.len() {
        if !(0..archive.files.len()).any(|i| map.get(i) == Some(&Some(block)) && needed(i)) {
            continue;
        }
        let mut go_on = true;
        let result = BlockDecoder::new(threads, block, archive, key, source).for_each_entries(
            &mut |file, reader| {
                let index = (std::ptr::from_ref(file) as usize - base) / size;
                match each(index, reader) {
                    Ok(true) => {
                        // Later members of the block follow this one's data.
                        io::copy(reader, &mut io::sink())?;
                        Ok(true)
                    }
                    Ok(false) => {
                        go_on = false;
                        Ok(false)
                    }
                    Err(e) => {
                        failed = Some(e);
                        Ok(false)
                    }
                }
            },
        );
        if let Some(e) = failed {
            return Err(e);
        }
        if let Err(e) = result {
            return Err(match Error::from(e) {
                Error::Corrupt(_) if is_encrypted(archive, block) => Error::Password(true),
                other => other,
            });
        }
        if !go_on {
            break;
        }
    }
    Ok(())
}

pub fn read(set: &Set, password: Option<&str>, sink: &mut dyn Sink, ctx: &Arc<Ctx>) -> Result<()> {
    let (archive, mut source, key) = open(set, password)?;
    let entries = entries(&archive);
    let map = &archive.stream_map.file_block_index;
    // Members without data are not part of any block.
    let empty = |i: usize| map.get(i).copied().flatten().is_none() || !archive.files[i].has_stream;
    for entry in entries.iter().filter(|e| empty(e.index)) {
        if !feed(sink, entry, ctx, |_| Ok(()))? {
            return Ok(());
        }
    }
    let needed: Vec<bool> = entries.iter().map(|e| sink.needs(e)).collect();
    visit(
        &archive,
        &mut source,
        &key,
        |i| needed[i],
        |index, reader| {
            if empty(index) {
                return Ok(true);
            }
            let entry = &entries[index];
            feed(sink, entry, ctx, |out| match pump(reader, out, ctx) {
                Err(Error::Corrupt(_)) if entry.encrypted => Err(Error::Password(true)),
                Err(Error::Io(e)) if e.kind() == io::ErrorKind::Other => {
                    Err(Error::Corrupt(e.to_string()))
                }
                other => other,
            })
        },
    )
}
