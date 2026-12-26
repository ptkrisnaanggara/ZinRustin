//! Single compressed streams: gzip, bzip2, xz, Zstandard, lzip, LZMA, LZ4,
//! Brotli and `compress`.

use super::{feed, pump, Sink};
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::model::{Comp, Entry, Format, Info, Listing};
use crate::volumes::{self, Set, Stream};
use lzma_rust2 as lz;
use std::io::{self, Read, SeekFrom, Write};
use std::num::NonZeroU64;
use std::sync::Arc;

pub fn decoder(comp: Comp, mut input: Box<dyn Stream>) -> Result<Box<dyn Read>> {
    Ok(match comp {
        Comp::None => Box::new(input),
        Comp::Gz => Box::new(flate2::read::MultiGzDecoder::new(input)),
        Comp::Bz2 => Box::new(bzip2::read::MultiBzDecoder::new(input)),
        Comp::Xz => Box::new(lz::XzReader::new(input, true)),
        Comp::Zst => {
            let mut decoder = zstd::stream::read::Decoder::new(input)?;
            decoder.window_log_max(31)?;
            Box::new(decoder)
        }
        Comp::Lz => Box::new(lz::LzipReader::new(input)),
        Comp::Lzma => Box::new(lz::LzmaReader::new_mem_limit(input, 1 << 21, None)?),
        Comp::Lz4 => Box::new(lz4_flex::frame::FrameDecoder::new(input)),
        Comp::Br => Box::new(brotli::Decompressor::new(input, 1 << 16)),
        Comp::Z => {
            input.seek(SeekFrom::Start(0))?;
            let data = unarc_rs::z::ZArchive::new(input)?.read_with_limit(Some(4 << 30))?;
            Box::new(io::Cursor::new(data))
        }
    })
}

/// A compressor that has to be told when its input ends.
pub trait Encoder: Write {
    fn finish(self: Box<Self>) -> Result<()>;
}

macro_rules! encoder {
    ($name:ident, $type:ty, |$w:ident| $finish:expr) => {
        struct $name<W: Write>($type);
        impl<W: Write> Write for $name<W> {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.write(buf)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }
        impl<W: Write> Encoder for $name<W> {
            fn finish(self: Box<Self>) -> Result<()> {
                let $w = self.0;
                let mut out = $finish;
                out.flush()?;
                Ok(())
            }
        }
    };
}
encoder!(Plain, W, |w| w);
encoder!(Gz, flate2::write::GzEncoder<W>, |w| w.finish()?);
encoder!(Bz, bzip2::write::BzEncoder<W>, |w| w.finish()?);
encoder!(Xz, lz::XzWriterMt<W>, |w| w.finish()?);
encoder!(Zst, zstd::stream::write::Encoder<'static, W>, |w| w
    .finish()?);
encoder!(Lzip, lz::LzipWriterMt<W>, |w| w.finish()?);
encoder!(Lzma, lz::LzmaWriter<W>, |w| w.finish()?);
encoder!(Lz4, lz4_flex::frame::FrameEncoder<W>, |w| w
    .finish()
    .map_err(|e| Error::msg(e.to_string()))?);
encoder!(Br, brotli::CompressorWriter<W>, |w| w.into_inner());

pub fn threads(asked: usize) -> usize {
    if asked > 0 {
        asked.min(64)
    } else {
        std::thread::available_parallelism().map_or(1, usize::from)
    }
}

/// `level` runs from 0 (store) to 5 (best), as in WinRAR.
pub fn encoder<'a, W: Write + 'a>(
    comp: Comp,
    out: W,
    level: u8,
    dict: Option<u64>,
    workers: usize,
) -> Result<Box<dyn Encoder + 'a>> {
    let level = usize::from(level.min(5));
    let workers = threads(workers) as u32;
    let lzma = || {
        let mut options = lz::LzmaOptions::with_preset([0, 1, 3, 6, 7, 9][level]);
        if let Some(dict) = dict {
            options.dict_size = dict.clamp(4096, 1 << 30) as u32;
        }
        options
    };
    // Threads work on blocks, which may not be smaller than the dictionary.
    let block = |o: &lz::LzmaOptions| NonZeroU64::new((u64::from(o.dict_size) * 2).max(4 << 20));
    Ok(match comp {
        Comp::None => Box::new(Plain(out)),
        Comp::Gz => Box::new(Gz(flate2::write::GzEncoder::new(
            out,
            flate2::Compression::new([0, 1, 3, 6, 8, 9][level]),
        ))),
        Comp::Bz2 => Box::new(Bz(bzip2::write::BzEncoder::new(
            out,
            bzip2::Compression::new([1, 1, 3, 6, 8, 9][level]),
        ))),
        Comp::Xz => {
            let lzma_options = lzma();
            let options = lz::XzOptions {
                block_size: block(&lzma_options),
                lzma_options,
                ..lz::XzOptions::with_preset(6)
            };
            Box::new(Xz(lz::XzWriterMt::new(out, options, workers)?))
        }
        Comp::Zst => {
            let mut e = zstd::stream::write::Encoder::new(out, [1, 2, 5, 9, 15, 19][level])?;
            e.include_checksum(true)?;
            if workers > 1 {
                e.multithread(workers)?;
            }
            Box::new(Zst(e))
        }
        Comp::Lz => {
            let lzma_options = lzma();
            let options = lz::LzipOptions {
                member_size: block(&lzma_options),
                lzma_options,
            };
            Box::new(Lzip(lz::LzipWriterMt::new(out, options, workers)?))
        }
        Comp::Lzma => Box::new(Lzma(lz::LzmaWriter::new_use_header(out, &lzma(), None)?)),
        Comp::Lz4 => Box::new(Lz4(lz4_flex::frame::FrameEncoder::new(out))),
        Comp::Br => Box::new(Br(brotli::CompressorWriter::new(
            out,
            1 << 16,
            [1, 2, 5, 7, 9, 11][level],
            22,
        ))),
        Comp::Z => {
            return Err(Error::msg(crate::i18n::tr(
                "Format .Z hanya bisa dibuka",
                "The .Z format can only be opened",
            )))
        }
    })
}

fn entry(set: &Set, comp: Comp) -> Result<Entry> {
    let path = &set.parts[0];
    let mut name = crate::ctx::display(path);
    if set.parts.len() > 1 {
        name = name.rsplit_once('.').map_or(name.clone(), |n| n.0.into());
    }
    let ext = format!(".{}", comp.ext().to_lowercase());
    if name.to_lowercase().ends_with(&ext) {
        name.truncate(name.len() - ext.len());
    } else if let Some((stem, _)) = name.clone().rsplit_once('.') {
        name = stem.to_string();
    }
    let mut packed = set.size();
    let mut size = 0;
    let mut crc = None;
    let mut times = crate::util::times_of(&std::fs::metadata(path)?);
    times.created = None;
    times.accessed = None;
    let mut input = volumes::open(set)?;
    match comp {
        Comp::Gz => {
            // The header may keep the original name and time.
            let mut gz = flate2::read::GzDecoder::new(&mut input);
            let _ = gz.read(&mut [0; 1]);
            if let Some(header) = gz.header() {
                if let Some(stored) = header.filename() {
                    let stored = String::from_utf8_lossy(stored);
                    let stored = stored.rsplit(['/', '\\']).next().unwrap_or("");
                    if !stored.is_empty() {
                        name = stored.to_string();
                    }
                }
                if header.mtime() != 0 {
                    times.modified = Some(i128::from(header.mtime()) * crate::util::NANOS);
                }
            }
            drop(gz);
            if packed >= 18 {
                input.seek(SeekFrom::End(-8))?;
                let mut tail = [0; 8];
                input.read_exact(&mut tail)?;
                crc = Some(u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]));
                size = u64::from(u32::from_le_bytes([tail[4], tail[5], tail[6], tail[7]]));
            }
        }
        Comp::Zst => {
            let mut head = [0; 18];
            let n = input.read(&mut head)?;
            if let Ok(Some(n)) = zstd::zstd_safe::get_frame_content_size(&head[..n]) {
                size = n;
            }
        }
        Comp::Lzma => {
            let mut head = [0; 13];
            input.read_exact(&mut head)?;
            let n = u64::from_le_bytes(head[5..13].try_into().expect("eight bytes"));
            size = if n == u64::MAX { 0 } else { n };
        }
        Comp::Lz if packed >= 26 => {
            // A trailer holds CRC, data size and member size.
            while packed >= 26 {
                input.seek(SeekFrom::Start(packed - 20))?;
                let mut tail = [0; 20];
                input.read_exact(&mut tail)?;
                size += u64::from_le_bytes(tail[4..12].try_into().expect("eight bytes"));
                let member = u64::from_le_bytes(tail[12..20].try_into().expect("eight bytes"));
                if member < 26 || member > packed {
                    break;
                }
                packed -= member;
            }
        }
        Comp::Xz => size = lz::xz_uncompressed_size(&mut input).unwrap_or(0),
        _ => {}
    }
    if name.is_empty() {
        name = "data".into();
    }
    Ok(Entry {
        name,
        size,
        packed: Some(set.size()),
        times,
        crc,
        method: comp.ext().to_uppercase(),
        ..Entry::default()
    })
}

pub fn list(set: &Set, comp: Comp) -> Result<Listing> {
    Ok(Listing {
        info: Info::new(Format::Single(comp)),
        entries: vec![entry(set, comp)?],
    })
}

pub fn read(set: &Set, comp: Comp, sink: &mut dyn Sink, ctx: &Arc<Ctx>) -> Result<()> {
    let entry = entry(set, comp)?;
    feed(sink, &entry, ctx, |out| {
        pump(&mut decoder(comp, volumes::open(set)?)?, out, ctx)
    })?;
    Ok(())
}
